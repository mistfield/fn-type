mod art;
mod caption;
mod hud;
mod menu;
pub mod preview;
mod setup;

use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::{NSColor, NSFont, NSTextField, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

pub use hud::Hud;
pub use menu::{Menu, Preferences};
pub use setup::Setup;

pub mod action {
    pub const TOGGLE: isize = 1;
    pub const CANCEL: isize = 2;
    pub const COPY: isize = 3;
    pub const PAUSE: isize = 4;
    pub const CLIPBOARD: isize = 5;
    pub const SETUP: isize = 6;
    pub const QUIT: isize = 7;
    pub const PREVIEW: isize = 8;
    pub const MODEL: isize = 10;
    pub const LAST_MODEL: isize = MODEL + crate::speech::Model::ALL.len() as isize - 1;
    pub const MIC: isize = 21;
    pub const ACCESS: isize = 22;
    pub const KEYBOARD: isize = 23;
    pub const DONE: isize = 24;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    Idle,
    Starting,
    Listening,
    Processing,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Access {
    pub mic: bool,
    pub ax: bool,
    pub tap: bool,
}

impl Access {
    pub fn ready(self) -> bool {
        self.mic && self.ax && self.tap
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn label(
    mtm: MainThreadMarker,
    view: &NSView,
    text: &str,
    frame: NSRect,
    size: f64,
    weight: f64,
    color: &NSColor,
) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    label.setFrame(frame);
    label.setFont(Some(&NSFont::systemFontOfSize_weight(size, weight)));
    label.setTextColor(Some(color));
    view.addSubview(&label);
    label
}
