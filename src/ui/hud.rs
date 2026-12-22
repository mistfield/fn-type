use super::{
    art::{Art, Surface, rgb},
    caption::SLIDE_SECONDS,
    label, rect,
};
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSFont, NSPanel, NSScreen, NSStatusWindowLevel, NSTextField,
    NSWindowAnimationBehavior, NSWindowCollectionBehavior as Behavior, NSWindowStyleMask as Style,
    NSWorkspace,
};
use objc2_foundation::{NSPoint, NSSize, NSString};
use std::time::Instant;

const WIDTH: f64 = 365.;
const HEIGHT: f64 = 56.;
const COMPACT: f64 = 137.;

#[derive(Default)]
struct Meter {
    history: [f32; 9],
}

impl Meter {
    fn sample(&mut self, level: f32) -> [f32; 9] {
        // A fast attack, short release and a small noise floor. The two views
        // use the same samples, including a true resting state during silence.
        let level = ((level - 0.07) / 0.93).clamp(0., 1.);
        self.history.rotate_left(1);
        let peak = level.max(self.history[7] * 0.56);
        self.history[8] = if peak < 0.015 { 0. } else { peak };
        let shape = [0.19, 0.43, 0.82, 0.54, 1., 0.49, 0.78, 0.38, 0.17];
        std::array::from_fn(|i| shape[i] * (0.72 * self.history[i] + 0.28 * level))
    }
}

pub struct Hud {
    panel: Retained<NSPanel>,
    pub(super) surface: Retained<Surface>,
    title: Retained<NSTextField>,
    meter: Meter,
    expanded: bool,
    slide: Option<Instant>,
}

impl Hud {
    pub fn new(mtm: MainThreadMarker) -> Self {
        let frame = rect(0., 0., COMPACT, 46.);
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
        let surface = Surface::create(mtm, frame, Art::Pill([0.; 9]));
        panel.setContentView(Some(&surface));
        let title = label(
            mtm,
            &surface,
            "",
            rect(0., 0., 0., 0.),
            13.,
            0.12,
            &rgb(0xc0c0c0, 1.),
        );
        Self {
            panel,
            surface,
            title,
            meter: Meter::default(),
            expanded: false,
            slide: None,
        }
    }

    fn anchor(&self) {
        if let Some(screen) = NSScreen::mainScreen(self.panel.mtm()) {
            let bounds = screen.visibleFrame();
            self.panel.setFrameOrigin(NSPoint::new(
                (bounds.origin.x + (bounds.size.width - self.panel.frame().size.width) / 2.)
                    .round(),
                bounds.origin.y + 32.,
            ));
        }
    }

    fn place(&self, width: f64, height: f64) {
        self.panel.setContentSize(NSSize::new(width, height));
        self.anchor();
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

    fn clear(&mut self) {
        self.expanded = false;
        self.slide = None;
        *self.surface.caption() = Default::default();
        self.meter = Meter::default();
        self.surface.waveform([0.; 9]);
    }

    pub(super) fn layout(&mut self, value: &str) {
        self.clear();
        self.title
            .setFont(Some(&NSFont::systemFontOfSize_weight(14., 0.19)));
        self.title.setTextColor(Some(&NSColor::whiteColor()));
        self.title.setStringValue(&NSString::from_str(value));
        self.title.sizeToFit();
        let size = self.title.frame().size;
        self.place((size.width + 94.).ceil().max(154.), 48.);
        self.title
            .setFrameOrigin(NSPoint::new(74., ((48. - size.height) / 2.).floor()));
    }

    pub fn show(&mut self, value: &str) {
        self.layout(value);
        self.reanchor();
    }

    pub(super) fn compact(&mut self) {
        self.clear();
        self.place(COMPACT, 46.);
        self.title
            .setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
                13., 0.15,
            )));
        self.title.setTextColor(Some(&rgb(0xc0c0c0, 1.)));
        // Opening the audio device is asynchronous. Only a confirmed
        // listening session can show a running clock, including 0:00.
        self.set_timer("–:––");
    }

    pub fn start(&mut self) {
        self.compact();
        self.reanchor();
    }

    fn place_timer(&self) {
        let area = self.surface.bounds().size;
        let size = self.title.frame().size;
        self.title.setFrameOrigin(NSPoint::new(
            area.width - size.width - 16.,
            ((area.height - size.height) * 0.5).round(),
        ));
    }

    fn set_timer(&self, value: &str) {
        self.title.setStringValue(&NSString::from_str(value));
        self.title.sizeToFit();
        self.place_timer();
    }

    pub fn listening(&self, sec: u64) {
        self.set_timer(&format!("{}:{:02}", sec / 60, sec % 60));
    }

    pub fn processing(&mut self) {
        self.finish_slide();
        self.surface.waveform([0.; 9]);
    }

    pub fn transcript(&mut self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        if !self.expanded {
            self.place(WIDTH, HEIGHT);
            self.place_timer();
            self.expanded = true;
        }
        let motion = !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        self.slide = self
            .surface
            .caption()
            .update(text, WIDTH, motion)
            .then(Instant::now);
        self.surface.setNeedsDisplay(true);
    }

    pub(super) fn finish_slide(&mut self) {
        self.slide = None;
        self.surface.caption().seek(1.);
        self.surface.setNeedsDisplay(true);
    }

    pub fn animate_words(&mut self) -> bool {
        if let Some(start) = self.slide {
            let progress = start.elapsed().as_secs_f64() / SLIDE_SECONDS;
            if progress >= 1. {
                self.finish_slide();
            } else {
                self.surface.caption().seek(progress);
                self.surface.setNeedsDisplay(true);
            }
        }
        self.slide.is_some()
    }

    pub fn meter(&mut self, level: f32) -> [f32; 9] {
        let wave = self.meter.sample(level);
        self.surface.waveform(wave);
        wave
    }

    pub fn hide(&mut self) {
        self.panel.orderOut(None);
        self.clear();
        self.title.setStringValue(objc2_foundation::ns_string!(""));
    }
}

#[cfg(test)]
mod tests {
    use super::Meter;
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
