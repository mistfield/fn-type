//! Shared native vector artwork for the guide, app icon, live panel.
use std::cell::Cell;

use super::rect;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
};
use objc2_app_kit::{
    NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSBezierPath,
    NSColor, NSCompositingOperation, NSGradient, NSRectFillUsingOperation, NSView,
};
use objc2_foundation::{NSArray, NSObjectProtocol, NSPoint, NSRect};

pub const WIDTH: f64 = 500.;
pub const HEIGHT: f64 = 622.;

#[derive(Clone, Copy)]
pub enum Art {
    Icon,
    Guide,
    Pill(Indicator),
}

#[derive(Clone, Copy)]
pub enum Indicator {
    Opening,
    Listening([f32; 9]),
    Processing(f64, [f32; 9]),
    Warning,
}

pub struct Drawing {
    art: Cell<Art>,
    reveal: Cell<f64>,
}

define_class!(
    // SAFETY: initWithFrame: initializes NSView, which is main-thread-only.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Drawing]
    pub struct Surface;

    unsafe impl NSObjectProtocol for Surface {}

    impl Surface {
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            // SAFETY: preserve NSView's normal response to a theme change.
            unsafe { let _: () = msg_send![super(self), viewDidChangeEffectiveAppearance]; }
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(drawRect:))]
        fn draw(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            let size = bounds.size;
            match self.ivars().art.get() {
                Art::Icon => logo(size.width * 0.09, size.height * 0.09, size.width * 0.82),
                Art::Guide => guide(),
                Art::Pill(indicator) => {
                    NSRectFillUsingOperation(bounds,NSCompositingOperation::Clear);
                    pill(bounds,self.design(),indicator,self.ivars().reveal.get());
                }
            }
        }
    }
);

// A single soft crest travels left to right. The trailing dots rest before
// it loops, so a short completion still reads as one continuous gesture.
pub const SWEEP: f64 = 0.48;
fn crest(seconds: f64, i: usize) -> f64 {
    let phase = (seconds.rem_euclid(0.64) - i as f64 * 0.032) / 0.224;
    (std::f64::consts::PI * phase.clamp(0., 1.)).sin().powi(2)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Design {
    Pearl,
    Dusk,
}

// Keep the window fixed while the droplet stretches past the resting 76 x 32
// capsule. The padding is transparent even during the spring's overshoot.
pub const CANVAS_WIDTH: f64 = 88.;
pub const CANVAS_HEIGHT: f64 = 48.;
pub const TRAVEL: f64 = 9.;

pub fn smooth(a: f64, b: f64, t: f64) -> f64 {
    let u = ((t - a) / (b - a)).clamp(0., 1.);
    u * u * (3. - 2. * u)
}
fn pulse(a: f64, b: f64, t: f64) -> f64 {
    let u = ((t - a) / (b - a)).clamp(0., 1.);
    (u * std::f64::consts::PI).sin().powi(2)
}

struct DropShape {
    y: f64,
    radius: f64,
    span: f64,
    pinch: f64,
}

impl DropShape {
    fn at(t: f64) -> Self {
        let seed = smooth(0., 0.22, t);
        let stretch = smooth(0.16, 0.70, t);
        let settle = pulse(0.49, 0.95, t);
        Self {
            y: 10. + 15. * smooth(0., 0.56, t) + 2.3 * pulse(0.30, 0.78, t),
            radius: 2. + 7. * seed + 7. * smooth(0.25, 0.84, t) - 1.6 * settle,
            span: 22. * stretch + 4.8 * settle,
            pinch: 0.46 * pulse(0.24, 0.69, t),
        }
    }

    fn path(&self, x: f64) -> Retained<NSBezierPath> {
        let r = self.radius;
        let d = self.span;
        let waist = r * (1. - self.pinch);
        let p = |dx, dy| NSPoint::new(x + dx, self.y + dy);
        let path = NSBezierPath::bezierPath();
        // Matched tangents along the liquid bridge and circular end caps.
        let arc = r * 0.5522847498;
        path.moveToPoint(p(0., waist));
        let curve = |a, b, c| path.curveToPoint_controlPoint1_controlPoint2(c, a, b);
        for sign in [1., -1.] {
            let q = |dx, dy| p(sign * dx, sign * dy);
            curve(q(0.43 * d, waist), q(0.57 * d, r), q(d, r));
            curve(q(d + arc, r), q(d + r, arc), q(d + r, 0.));
            curve(q(d + r, -arc), q(d + arc, -r), q(d, -r));
            curve(q(0.57 * d, -r), q(0.43 * d, -waist), q(0., -waist));
        }
        path.closePath();
        path
    }
}

fn palette(design: Design) -> (u32, u32, u32) {
    match design {
        Design::Dusk => (0x000000, 0x000000, 0xffffff),
        Design::Pearl => (0xffffff, 0xf2f2f2, 0x101010),
    }
}

fn pill(bounds: NSRect, design: Design, indicator: Indicator, reveal: f64) {
    let mid = bounds.size.width * 0.5;
    let shape = DropShape::at(reveal);
    let path = shape.path(mid);
    let (light, shade, ink) = palette(design);
    if light != shade
        && let Some(fill) = NSGradient::initWithStartingColor_endingColor(
            NSGradient::alloc(),
            &rgb(light, 1.),
            &rgb(shade, 1.),
        )
    {
        fill.drawInBezierPath_angle(&path, -90.);
    } else {
        rgb(light, 1.).setFill();
        path.fill();
    }
    path.addClip();
    if matches!(indicator, Indicator::Warning) {
        // Keep the warning inside the drop as it folds back into the center.
        let s = smooth(0.34, 0.83, reveal);
        if s > 0. {
            let color = rgb(ink, s);
            let y = shape.y;
            let ring = NSBezierPath::bezierPathWithOvalInRect(rect(
                mid - 8. * s,
                y - 8. * s,
                16. * s,
                16. * s,
            ));
            color.setStroke();
            ring.setLineWidth(1.5 * s);
            ring.stroke();
            rounded(rect(mid - s, y - s, 2. * s, 5.5 * s), s, &color);
            rounded(
                rect(mid - 1.1 * s, y - 4.8 * s, 2.2 * s, 2.2 * s),
                1.1 * s,
                &color,
            );
        }
        return;
    }
    // The seed follows the moving center. The remaining dots fan out in
    // pairs, with a short delay between neighbours. On exit they converge.
    let spread = smooth(0.20, 0.64, reveal);
    for i in 0..9 {
        let index = i as f64 - 4.;
        let delay = index.abs() * 0.04;
        let appear = if i == 4 {
            smooth(0.16, 0.34, reveal)
        } else {
            smooth(0.38 + delay, 0.54 + delay, reveal)
        };
        if appear == 0. {
            continue;
        }
        let wave = pulse(0.44 + delay, 0.78 + delay, reveal);
        let x = mid + index * (5.5 * spread + 0.55 * wave);
        let (w, h, lift, opacity) = match indicator {
            Indicator::Warning => unreachable!(),
            Indicator::Opening => (2.5, 2.5, 0., 0.43),
            Indicator::Listening(levels) => (3., 4. + f64::from(levels[i]) * 17., 0., 1.),
            Indicator::Processing(seconds, levels) => {
                let k = crest(seconds, i);
                // Roll the last microphone amplitudes into the traveling dots.
                let blend = smooth(0., 0.09, seconds);
                let diameter = 3. + 0.5 * blend;
                (
                    diameter,
                    diameter + (1. + f64::from(levels[i]) * 17.) * (1. - blend),
                    (k * 6. - 1.5) * blend,
                    1. - 0.46 * (1. - k) * blend,
                )
            }
        };
        let ready = smooth(0.45 + delay, 0.78 + delay, reveal);
        let seed = if i == 4 { 1. - ready } else { 0. };
        let width = (w + (4. - w) * seed) * appear;
        let height = width
            + (h - w) * ready
            + if matches!(indicator, Indicator::Listening(_)) {
                wave * (7. - index.abs()) * (1. - ready)
            } else {
                0.
            };
        let y = shape.y
            + lift * ready
            + wave
                * if matches!(indicator, Indicator::Processing(..)) {
                    3.6
                } else {
                    1.2
                };
        // Keep tall input peaks inside the waist during the elastic stretch.
        let clearance = shape.radius * (1. - shape.pinch) - (y - shape.y).abs() - 1.;
        let height = height.min((2. * clearance).max(width));
        rounded(
            rect(x - width / 2., y - height / 2., width, height),
            width / 2.,
            &rgb(ink, appear * (opacity + (1. - opacity) * seed)),
        );
    }
}

#[test]
fn liquid_bridge_keeps_clearance_and_returns_to_the_original_size() {
    for i in 0..=1000 {
        let shape = DropShape::at(i as f64 / 1000.);
        assert!(shape.y >= shape.radius && shape.y + shape.radius < CANVAS_HEIGHT);
        assert!(shape.span + shape.radius < CANVAS_WIDTH / 2.);
        assert!(shape.radius * (1. - shape.pinch) > 1.99);
    }
    let rest = DropShape::at(1.);
    assert_eq!(
        (rest.span + rest.radius, rest.radius, rest.y),
        (38., 16., 25.)
    );
    assert!(DropShape::at(0.47).pinch > 0.44);
    assert!(DropShape::at(0.72).span + DropShape::at(0.72).radius > 38.);
}

#[test]
fn both_palettes_are_achromatic() {
    assert_eq!(palette(Design::Dusk), (0, 0, 0xffffff));
    for design in [Design::Pearl, Design::Dusk] {
        let (top, bottom, ink) = palette(design);
        for color in [top, bottom, ink] {
            assert_eq!(color, (color & 255) * 0x010101);
        }
    }
}

#[test]
fn crest_moves_in_order_and_rests_at_wrap() {
    for i in 0..9 {
        let peak = 0.112 + i as f64 * 0.032;
        assert!((crest(peak, i) - 1.).abs() < 1e-9);
        assert!((crest(peak + 0.64, i) - 1.).abs() < 1e-9);
        assert!(crest(0., i) < 1e-9 && crest(SWEEP, i) < 1e-9);
        if i < 8 {
            assert!(crest(peak, i) > crest(peak, i + 1));
        }
    }
}

impl Surface {
    pub fn create(mtm: MainThreadMarker, bounds: NSRect, art: Art) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Drawing {
            art: Cell::new(art),
            reveal: Cell::new(1.),
        });
        unsafe { msg_send![super(this), initWithFrame: bounds] }
    }

    // Resolve at draw time so a visible waveform keeps its current samples
    // when AppKit switches themes, including high-contrast appearances.
    pub(super) fn design(&self) -> Design {
        let (light, dark) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
        let options = NSArray::from_slice(&[light, dark]);
        if self
            .effectiveAppearance()
            .bestMatchFromAppearancesWithNames(&options)
            .as_deref()
            == Some(dark)
        {
            Design::Dusk
        } else {
            Design::Pearl
        }
    }

    pub fn reveal(&self, position: f64) {
        self.ivars().reveal.set(position);
        self.setNeedsDisplay(true);
    }

    pub fn indicator(&self, indicator: Indicator) {
        self.ivars().art.set(Art::Pill(indicator));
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
    logo(28., 532., 52.);
    rounded(rect(28., 432., WIDTH - 56., 78.), 17., &rgb(0x141414, 1.));
    for x in [46., 89.] {
        rounded(rect(x, 451., 37., 38.), 9., &rgb(0x868686, 1.));
        rounded(rect(x, 454., 37., 36.), 9., &rgb(0xf8f8f8, 1.));
    }
    for y in [360., 300., 189., 64.] {
        rounded(
            rect(28., y, WIDTH - 56., 0.5),
            0.,
            &NSColor::separatorColor(),
        );
    }
}
