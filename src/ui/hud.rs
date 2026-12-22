use super::{
    art::{Art, Surface, rgb},
    label, rect,
};
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSFont, NSPanel, NSScreen, NSStatusWindowLevel, NSTextField,
    NSWindowCollectionBehavior as Behavior, NSWindowStyleMask as Style,
};
use objc2_foundation::{NSPoint, NSSize, NSString};

const HEIGHT: f64 = 48.;
const DRAFT_WIDTH: f64 = 510.;

/// Keep the last two lines, wrapping forward so old words do not move on
/// every token. A correction from the recognizer rebuilds the line breaks.
#[derive(Default)]
struct Caption {
    seen: String,
    previous: String,
    current: String,
}

impl Caption {
    fn update(&mut self, text: &str, mut fits: impl FnMut(&str) -> bool) {
        if let Some(extra) = text.strip_prefix(&self.seen) {
            self.current.push_str(extra);
        } else {
            self.previous.clear();
            self.current = text.to_owned();
        }
        text.clone_into(&mut self.seen);
        while !fits(&self.current) {
            // A long URL or a word without spaces must not clip the latest
            // syllable. Only split at valid Unicode scalar boundaries.
            let mut split = 0;
            let mut space = None;
            for (i, ch) in self.current.char_indices().skip(1) {
                if !fits(&self.current[..i]) {
                    break;
                }
                split = i;
                if ch == ' ' {
                    space = Some(i);
                }
            }
            let Some(at) = space.or((split > 0).then_some(split)) else {
                break;
            };
            self.previous = self.current[..at].to_owned();
            self.current = self.current[at..].trim_start().to_owned();
        }
    }
}

pub struct Hud {
    panel: Retained<NSPanel>,
    pub(super) surface: Retained<Surface>,
    title: Retained<NSTextField>,
    levels: [f32; 9],
    caption: Caption,
    lines: [Retained<NSTextField>; 2],
    hint: Retained<NSTextField>,
}

impl Hud {
    pub fn new(mtm: MainThreadMarker) -> Self {
        let frame = rect(0., 0., 210., HEIGHT);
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
        panel.setLevel(NSStatusWindowLevel);
        panel.setCollectionBehavior(
            Behavior::CanJoinAllSpaces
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
            rect(72., 14., 132., 20.),
            14.,
            0.23,
            &rgb(0xf7faf9, 1.),
        );
        let lines = std::array::from_fn(|_| {
            label(
                mtm,
                &surface,
                "",
                rect(0., 0., 0., 0.),
                17.,
                0.05,
                &rgb(0xf7faf9, 1.),
            )
        });
        let hint = label(
            mtm,
            &surface,
            "fn fn  Вставить     esc  Отменить",
            rect(0., 0., 0., 0.),
            12.,
            0.10,
            &rgb(0xb1bfbd, 1.),
        );
        hint.sizeToFit();
        hint.setHidden(true);
        Self {
            caption: Caption::default(),
            lines,
            hint,
            panel,
            surface,
            title,
            levels: [0.; 9],
        }
    }

    pub(super) fn layout(&mut self, value: &str) {
        self.clear_draft();
        self.title
            .setFont(Some(&NSFont::systemFontOfSize_weight(14., 0.23)));
        self.title.setTextColor(Some(&rgb(0xf7faf9, 1.)));
        self.title.setStringValue(&NSString::from_str(value));
        self.title.sizeToFit();
        let size = self.title.frame().size;
        let width = (size.width + 93.).ceil().max(178.);
        self.place(width, HEIGHT);
        self.title
            .setFrameOrigin(NSPoint::new(72., ((HEIGHT - size.height) / 2.).floor()));
    }

    fn place(&self, width: f64, height: f64) {
        self.panel.setContentSize(NSSize::new(width, height));
        if let Some(screen) = NSScreen::mainScreen(self.panel.mtm()) {
            let bounds = screen.visibleFrame();
            self.panel.setFrameOrigin(NSPoint::new(
                (bounds.origin.x + (bounds.size.width - width) / 2.).round(),
                bounds.origin.y + 32.,
            ));
        }
    }

    fn clear_draft(&mut self) {
        self.caption = Caption::default();
        self.hint.setHidden(true);
        for line in &self.lines {
            line.setHidden(true);
            line.setStringValue(objc2_foundation::ns_string!(""));
        }
    }

    pub fn listening(&mut self, sec: u64) {
        let value = format!("Слушаю    {}:{:02}", sec / 60, sec % 60);
        if self.caption.seen.is_empty() {
            self.show(&value);
        } else {
            self.title.setStringValue(&NSString::from_str(&value));
        }
    }

    pub fn processing(&mut self) {
        if self.caption.seen.is_empty() {
            self.show("Распознаю…");
        } else {
            self.title
                .setStringValue(objc2_foundation::ns_string!("Уточняю…"));
            self.hint.setHidden(true);
        }
    }

    pub fn transcript(&mut self, text: &str) {
        let width = NSScreen::mainScreen(self.panel.mtm())
            .map(|s| s.visibleFrame().size.width - 44.)
            .unwrap_or(DRAFT_WIDTH)
            .clamp(220., DRAFT_WIDTH);
        let measure = &self.lines[1];
        self.caption.update(text, |s| {
            measure.setStringValue(&NSString::from_str(s));
            measure.sizeToFit();
            measure.frame().size.width <= width - 36.
        });
        let two = !self.caption.previous.is_empty();
        let height = if two { 100. } else { 77. };
        self.place(width, height);
        self.title
            .setFont(Some(&NSFont::systemFontOfSize_weight(13., 0.25)));
        self.title.setTextColor(Some(&rgb(0x84f2c5, 1.)));
        self.title.setFrame(rect(65., height - 32., 135., 18.));
        let hint_x = width - self.hint.frame().size.width - 17.;
        self.hint.setFrameOrigin(NSPoint::new(hint_x, height - 31.));
        self.hint.setHidden(hint_x < 200.);
        let rows = [&self.caption.previous, &self.caption.current];
        for (i, (line, label)) in rows.into_iter().zip(&self.lines).enumerate() {
            label.setStringValue(&NSString::from_str(line));
            label.setFrame(rect(16., 14. + (1 - i) as f64 * 23., width - 32., 23.));
            label.setHidden(line.is_empty());
        }
        self.surface.setNeedsDisplay(true);
    }

    pub fn show(&mut self, value: &str) {
        self.layout(value);
        if !self.panel.isVisible() {
            self.levels = [0.08, 0.22, 0.6, 0.32, 0.9, 0.22, 0.53, 0.19, 0.07];
            self.surface.waveform(self.levels);
            self.panel.orderFrontRegardless();
        }
    }

    pub fn meter(&mut self, level: f32) {
        self.levels.rotate_left(1);
        self.levels[8] = level.max(self.levels[7] * 0.58);
        self.surface.waveform(self.levels);
    }

    pub fn wait(&mut self, seconds: f32) {
        self.levels = std::array::from_fn(|i| (seconds * 6. - i as f32 * 0.7).sin() * 0.29 + 0.37);
        self.surface.waveform(self.levels);
    }

    pub fn hide(&mut self) {
        self.panel.orderOut(None);
        self.clear_draft();
    }
}

#[cfg(test)]
mod tests {
    use super::Caption;

    #[test]
    fn latest_words_stay_visible_and_a_correction_reflows() {
        let mut c = Caption::default();
        let fits = |s: &str| s.chars().count() <= 12;
        for text in [
            "Привет",
            "Привет, мир!",
            "Привет, мир! Вот",
            "Привет, мир! Вот и всё.",
        ] {
            c.update(text, fits);
        }
        assert_eq!(c.previous, "Привет, мир!");
        assert_eq!(c.current, "Вот и всё.");
        c.update("Привет, мир! Вот и всё. Пора домой", fits);
        assert_eq!(c.previous, "Вот и всё.");
        assert_eq!(c.current, "Пора домой");
        c.update("Исправлено", fits);
        assert_eq!(c.previous, "");
        assert_eq!(c.current, "Исправлено");
    }

    #[test]
    fn wraps_long_words_at_utf8_boundaries() {
        let mut c = Caption::default();
        c.update("миллисекунда🌐", |s| s.chars().count() <= 5);
        assert_eq!(c.previous, "секун");
        assert_eq!(c.current, "да🌐");
        c.update("😀", |_| false);
        assert_eq!(c.current, "😀");
    }
}
