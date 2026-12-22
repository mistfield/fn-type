//! Shared native vector artwork for the guide, app icon, live panel and menu.
use std::cell::{Cell, RefCell, RefMut};

use super::{caption::Caption, rect};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
};
use objc2_app_kit::{NSBezierPath, NSColor, NSGradient, NSView};
use objc2_foundation::{NSObjectProtocol, NSRect};

pub const WIDTH: f64 = 500.;
pub const HEIGHT: f64 = 496.;

#[derive(Clone, Copy)]
pub enum Art {
    Icon,
    Guide,
    Pill([f32; 9]),
    Status([u8; 5]),
}

pub struct Drawing {
    art: Cell<Art>,
    caption: RefCell<Caption>,
}

define_class!(
    // SAFETY: initWithFrame: initializes NSView, which is main-thread-only.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Drawing]
    pub struct Surface;

    unsafe impl NSObjectProtocol for Surface {}

    impl Surface {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            let size = bounds.size;
            match self.ivars().art.get() {
                Art::Icon => logo(size.width * 0.09, size.height * 0.09, size.width * 0.82),
                Art::Guide => guide(),
                Art::Status(bars) => draw_status(bounds, bars),
                Art::Pill(wave) => {
                    pill(bounds, wave);
                    self.ivars().caption.borrow().draw(bounds);
                }
            }
        }
    }
);

fn pill(bounds: NSRect, wave: [f32; 9]) {
    let size = bounds.size;
    let radius = size.height / 2.;
    let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
        rect(0.5, 0.5, size.width - 1., size.height - 1.),
        radius - 0.5,
        radius - 0.5,
    );
    if let Some(fill) = NSGradient::initWithStartingColor_endingColor(
        NSGradient::alloc(),
        &rgb(0x1a1a1a, 1.),
        &rgb(0x0e0e0e, 1.),
    ) {
        fill.drawInBezierPath_angle(&path, -15.);
    } else {
        rgb(0x111111, 1.).setFill();
        path.fill();
    }
    path.setLineWidth(1.);
    rgb(0xffffff, 0.19).setStroke();
    path.stroke();
    let white = NSColor::whiteColor();
    for (i, level) in wave.iter().enumerate() {
        let h = 3. + f64::from(*level) * 18.;
        rounded(
            rect(18. + i as f64 * 5.2, radius - h / 2., 3., h),
            1.5,
            &white,
        );
    }
}

impl Surface {
    pub fn create(mtm: MainThreadMarker, bounds: NSRect, art: Art) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Drawing {
            art: Cell::new(art),
            caption: RefCell::default(),
        });
        unsafe { msg_send![super(this), initWithFrame: bounds] }
    }

    pub fn waveform(&self, wave: [f32; 9]) {
        self.ivars().art.set(Art::Pill(wave));
        self.setNeedsDisplay(true);
    }

    pub(super) fn caption(&self) -> RefMut<'_, Caption> {
        self.ivars().caption.borrow_mut()
    }
}

pub fn rgb(hex: u32, alpha: f64) -> Retained<NSColor> {
    let channel = |shift| ((hex >> shift) & 255u32) as f64 / 255.;
    NSColor::colorWithSRGBRed_green_blue_alpha(channel(16), channel(8), channel(0), alpha)
}

fn rounded(bounds: NSRect, radius: f64, color: &NSColor) {
    color.setFill();
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(bounds, radius, radius).fill();
}

// Heights are in half-points so the template only changes on visible differences.
pub fn status_heights(wave: Option<[f32; 9]>) -> [u8; 5] {
    match wave {
        None => [5; 5],
        Some(levels) => std::array::from_fn(|i| (9. + 24. * levels[i * 2]).round() as u8),
    }
}

pub fn draw_status(bounds: NSRect, bars: [u8; 5]) {
    let ink = NSColor::blackColor();
    for (i, bar) in bars.iter().enumerate() {
        let height = f64::from(*bar) / 2.;
        let x = bounds.origin.x + (bounds.size.width - 20.5) * 0.5 + i as f64 * 4.5;
        let y = bounds.origin.y + (bounds.size.height - height) * 0.5;
        rounded(rect(x, y, 2.5, height), 1.25, &ink);
    }
}

fn logo(x: f64, y: f64, size: f64) {
    rounded(rect(x, y, size, size), size * 0.23, &rgb(0x141414, 1.));
    let heights = [0.15, 0.41, 0.67, 0.34, 0.55, 0.29, 0.12];
    for (i, height) in heights.into_iter().enumerate() {
        let w = size * 0.07;
        let h = size * height;
        let center = x + size * (0.5 + (i as f64 - 3.) * 0.108);
        rounded(
            rect(center - w / 2., y + (size - h) / 2., w, h),
            w / 2.,
            &NSColor::whiteColor(),
        );
    }
}

fn guide() {
    NSColor::windowBackgroundColor().setFill();
    NSBezierPath::fillRect(rect(0., 0., WIDTH, HEIGHT));
    logo(28., 406., 52.);
    rounded(rect(28., 306., WIDTH - 56., 78.), 17., &rgb(0x141414, 1.));
    for x in [46., 89.] {
        rounded(rect(x, 325., 37., 38.), 9., &rgb(0x868686, 1.));
        rounded(rect(x, 328., 37., 36.), 9., &rgb(0xf8f8f8, 1.));
    }
    for y in [234., 174., 63.] {
        rounded(
            rect(28., y, WIDTH - 56., 0.5),
            0.,
            &NSColor::separatorColor(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn menu_distinguishes_idle_silence_and_loud_speech() {
        assert_eq!(status_heights(None), [5; 5]);
        assert_eq!(status_heights(Some([0.; 9])), [9; 5]);
        assert_eq!(
            status_heights(Some([0., 0., 0.5, 0., 1., 0., 0.5, 0., 0.])),
            [9, 21, 33, 21, 9]
        );
    }
}
