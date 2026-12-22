//! The icon, guide and recording overlay use the same native vector artwork.
use std::cell::Cell;

use super::rect;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained};
use objc2_app_kit::{NSBezierPath, NSColor, NSView};
use objc2_foundation::{NSObjectProtocol, NSRect};

pub const WIDTH: f64 = 500.;
pub const HEIGHT: f64 = 496.;

#[derive(Clone, Copy)]
pub enum Art {
    Icon,
    Guide,
    Pill([f32; 9]),
}

define_class!(
    // SAFETY: initWithFrame: initializes NSView, which is main-thread-only.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<Art>]
    pub struct Surface;

    unsafe impl NSObjectProtocol for Surface {}

    impl Surface {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _dirty: NSRect) {
            let size = self.bounds().size;
            match self.ivars().get() {
                Art::Icon => logo(size.width * 0.09, size.height * 0.09, size.width * 0.82),
                Art::Guide => guide(),
                Art::Pill(wave) => {
                    let expanded = size.height > 48.;
                    let radius = if expanded { 18. } else { size.height / 2. };
                    let center = if expanded { size.height - 23. } else { size.height / 2. };
                    rounded(self.bounds(), radius, &rgb(0x13191e, 0.97));
                    let rim = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                        rect(0.5, 0.5, size.width-1., size.height-1.), radius-0.5, radius-0.5);
                    rim.setLineWidth(1.);
                    rgb(0xffffff, 0.16).setStroke();
                    rim.stroke();
                    for (i, level) in wave.iter().enumerate() {
                        let h = 3. + f64::from(*level) * if expanded { 15. } else { 21. };
                        rounded(rect(18. + i as f64 * 4.5, center-h/2., 2.7, h),
                            1.35, &rgb(0x74f4c0, 1.));
                    }
                }
            }
        }
    }
);

impl Surface {
    pub fn create(mtm: MainThreadMarker, bounds: NSRect, art: Art) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Cell::new(art));
        unsafe { msg_send![super(this), initWithFrame: bounds] }
    }

    pub fn waveform(&self, wave: [f32; 9]) {
        self.ivars().set(Art::Pill(wave));
        self.setNeedsDisplay(true);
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

fn logo(x: f64, y: f64, size: f64) {
    rounded(rect(x, y, size, size), size * 0.23, &rgb(0x112727, 1.));
    let heights = [0.15, 0.41, 0.67, 0.34, 0.55, 0.29, 0.12];
    for (i, height) in heights.into_iter().enumerate() {
        let color = [
            0x5eddb0, 0x68eab3, 0x8af5b5, 0xa5f8b8, 0xc6fab5, 0xe4f9ae, 0xf3fbbe,
        ][i];
        let w = size * 0.07;
        let h = size * height;
        let center = x + size * (0.5 + (i as f64 - 3.) * 0.108);
        rounded(
            rect(center - w / 2., y + (size - h) / 2., w, h),
            w / 2.,
            &rgb(color, 1.),
        );
    }
}

fn guide() {
    NSColor::windowBackgroundColor().setFill();
    NSBezierPath::fillRect(rect(0., 0., WIDTH, HEIGHT));
    logo(28., 406., 52.);
    rounded(rect(28., 306., WIDTH - 56., 78.), 17., &rgb(0x132a2a, 1.));
    for x in [46., 89.] {
        rounded(rect(x, 325., 37., 38.), 9., &rgb(0x397d6b, 1.));
        rounded(rect(x, 328., 37., 36.), 9., &rgb(0xa8f8cc, 1.));
    }
    for y in [234., 174., 63.] {
        rounded(
            rect(28., y, WIDTH - 56., 0.5),
            0.,
            &NSColor::separatorColor(),
        );
    }
}
