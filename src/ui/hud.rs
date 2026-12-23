use super::{
    art::{Art, CANVAS_HEIGHT, CANVAS_WIDTH, Indicator, Surface, TRAVEL, smooth},
    rect,
};
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSPanel, NSScreen, NSStatusWindowLevel, NSWindowAnimationBehavior,
    NSWindowCollectionBehavior as Behavior, NSWindowStyleMask as Style, NSWorkspace,
};
use objc2_foundation::NSPoint;

#[derive(Clone, Copy)]
pub struct Transition {
    from: f64,
    entering: bool,
    reduced: bool,
}
impl Transition {
    pub(super) fn new(from: f64, entering: bool, reduced: bool) -> Self {
        Self {
            from,
            entering,
            reduced,
        }
    }
    fn duration(self) -> f64 {
        if self.reduced {
            0.12
        } else if self.entering {
            0.46
        } else {
            0.39
        }
    }
    fn frame(self, seconds: f64) -> (f64, f64) {
        // A common timeline allows immediate reversal from any visible shape.
        let distance = seconds.max(0.) / self.duration();
        let level = if self.entering {
            (self.from + distance).min(1.)
        } else {
            (self.from - distance).max(0.)
        };
        (level, if self.reduced { 1. } else { level })
    }
}

#[derive(Default)]
struct Meter {
    history: [f32; 9],
}

impl Meter {
    fn sample(&mut self, level: f32) -> [f32; 9] {
        // Immediate center attack with progressively delayed outer bars.
        let level = ((level - 0.07) * 1.52).clamp(0., 1.).powf(0.82);
        self.history.rotate_right(1);
        let peak = level.max(self.history[1] * 0.62);
        self.history[0] = if peak < 0.015 { 0. } else { peak };
        let shape = [0.26, 0.54, 0.88, 0.61, 1., 0.72, 0.94, 0.55, 0.29];
        let lag = [8, 5, 3, 1, 0, 2, 4, 6, 7];
        std::array::from_fn(|i| shape[i] * (0.82 * self.history[lag[i]] + 0.18 * level))
    }
}

pub struct Hud {
    panel: Retained<NSPanel>,
    pub(super) surface: Retained<Surface>,
    meter: Meter,
    last_wave: [f32; 9],
    level: f64,
}

impl Hud {
    pub fn new(mtm: MainThreadMarker) -> Self {
        let frame = rect(0., 0., CANVAS_WIDTH, CANVAS_HEIGHT);
        // SAFETY: the panel stays owned by this struct and is never auto-released on close.
        let panel = unsafe {
            let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
                NSPanel::alloc(mtm),
                frame,
                Style::Borderless | Style::NonactivatingPanel,
                NSBackingStoreType::Buffered,
                false,
            );
            panel.setReleasedWhenClosed(false);
            panel
        };
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        panel.setIgnoresMouseEvents(true);
        panel.setBecomesKeyOnlyIfNeeded(true);
        panel.setHidesOnDeactivate(false);
        panel.setCanHide(false);
        panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
        panel.setLevel(NSStatusWindowLevel);
        panel.setCollectionBehavior(
            Behavior::CanJoinAllSpaces
                | Behavior::CanJoinAllApplications
                | Behavior::FullScreenAuxiliary
                | Behavior::IgnoresCycle
                | Behavior::Stationary,
        );

        let surface = Surface::create(mtm, frame, Art::Pill(Indicator::Opening));
        panel.setContentView(Some(&surface));
        Self {
            panel,
            surface,
            meter: Meter::default(),
            last_wave: [0.; 9],
            level: 0.,
        }
    }

    fn anchor(&self) {
        if let Some(screen) = NSScreen::mainScreen(self.panel.mtm()) {
            let bounds = screen.visibleFrame();
            self.panel.setFrameOrigin(NSPoint::new(
                (bounds.origin.x + (bounds.size.width - self.panel.frame().size.width) / 2.)
                    .round(),
                bounds.origin.y + 14. - TRAVEL,
            ));
        }
    }

    // A panel can be ordered in on an inactive Space. isVisible alone does
    // not establish that the current desktop actually contains the panel.
    pub fn reanchor(&self) {
        let rejoin = self.panel.isVisible() && !self.panel.isOnActiveSpace();
        if rejoin {
            self.panel.orderOut(None);
        }
        self.anchor();
        self.panel.orderFrontRegardless();
    }

    pub(super) fn reset(&mut self) {
        self.meter = Meter::default();
        self.last_wave = [0.; 9];
        self.surface.indicator(Indicator::Opening);
    }

    pub fn warning(&self) {
        self.surface.indicator(Indicator::Warning);
    }

    pub fn start(&mut self) -> Transition {
        self.reset();
        let transition = self.transition(true);
        self.step(transition, 0.);
        self.reanchor();
        transition
    }

    pub fn transition(&self, entering: bool) -> Transition {
        Transition::new(
            self.level,
            entering,
            NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion(),
        )
    }

    pub fn step(&mut self, transition: Transition, seconds: f64) -> bool {
        let (level, position) = transition.frame(seconds);
        self.level = level;
        let opacity = if transition.reduced {
            smooth(0., 1., level)
        } else {
            smooth(0., 0.14, level)
        };
        self.panel.setAlphaValue(opacity);
        self.surface.reveal(position);
        self.panel.invalidateShadow();
        let running = if transition.entering {
            level < 1.
        } else {
            level > 0.
        };
        if !running && !transition.entering {
            self.hide();
        }
        running
    }

    pub(super) fn opacity(&self) -> f64 {
        self.panel.alphaValue()
    }

    pub fn processing(&self, seconds: f64) {
        self.surface
            .indicator(Indicator::Processing(seconds, self.last_wave));
    }

    pub fn meter(&mut self, level: f32) {
        self.last_wave = self.meter.sample(level);
        self.surface.indicator(Indicator::Listening(self.last_wave));
    }

    pub fn hide(&mut self) {
        self.panel.orderOut(None);
        self.level = 0.;
        self.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::{Meter, Transition};

    #[test]
    fn motion_is_bounded_and_reversible() {
        let enter = Transition::new(0., true, false);
        let exit = Transition::new(1., false, false);
        assert_eq!(enter.frame(0.), (0., 0.));
        assert_eq!(enter.frame(0.46), (1., 1.));
        assert_eq!(exit.frame(0.39), (0., 0.));
        for ms in 0..=500 {
            let t = ms as f64 / 1000.;
            assert!(enter.frame(t).0 <= enter.frame(t + 0.001).0);
            assert!(exit.frame(t).0 >= exit.frame(t + 0.001).0);
            let (level, position) = exit.frame(t);
            let resumed = Transition::new(level, true, false);
            assert_eq!(resumed.frame(0.), (level, position));
            assert_eq!(resumed.frame(1.), (1., 1.));
        }
    }

    #[test]
    fn reduced_motion_only_changes_opacity() {
        let enter = Transition::new(0., true, true);
        let exit = Transition::new(1., false, true);
        for t in [0., 0.03, 0.06, 0.09, 0.12, 0.2] {
            assert_eq!(enter.frame(t).1, 1.);
            assert_eq!(exit.frame(t).1, 1.);
        }
        assert_eq!(exit.frame(0.12).0, 0.);
    }
    #[test]
    fn level_traces_speech_and_releases_to_silence() {
        let mut meter = Meter::default();
        assert_eq!(meter.sample(0.04), [0.; 9]);
        let soft = meter.sample(0.25);
        let loud = meter.sample(1.);
        assert!(loud[4] > soft[4] && soft[4] > 0.);
        for _ in 0..8 {
            meter.sample(1.);
        }
        let maximum = meter.sample(1.);
        assert_eq!(maximum[4], 1.);
        assert!(maximum.iter().all(|&h| (0.0..=1.0).contains(&h)));
        for _ in 0..18 {
            meter.sample(0.);
        }
        assert_eq!(meter.sample(0.), [0.; 9]);
    }
}
