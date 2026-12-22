//! One line of live text. Full transcripts stay in the recognition engine.
use super::{art::rgb, rect};
use objc2::{AnyThread, rc::Retained, runtime::AnyObject};
use objc2_app_kit::{
    NSAttributedStringNSStringDrawing, NSColor, NSFont, NSFontAttributeName,
    NSForegroundColorAttributeName, NSGradient, NSGraphicsContext,
};
use objc2_core_graphics::{CGBlendMode, CGContext};
use objc2_foundation::{NSAttributedString, NSDictionary, NSPoint, NSRect, NSSize, NSString};

const INSET: f64 = 70.;
const FADE: f64 = 14.;
pub const SLIDE_SECONDS: f64 = 0.30;

#[derive(Debug, PartialEq)]
struct Tail<'a> {
    previous: Option<&'a str>,
    latest: &'a str,
    count: usize,
}

impl<'a> Tail<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        let mut words = text.split_whitespace().rev();
        let latest = words.next()?;
        let previous = words.next();
        Some(Self {
            previous,
            latest,
            count: 1 + usize::from(previous.is_some()) + words.count(),
        })
    }
}

struct Word {
    text: Retained<NSAttributedString>,
    size: NSSize,
    x: f64,
}

impl Word {
    fn new(value: &str, font: &NSFont) -> Self {
        // SAFETY: AppKit defines these two keys for NSFont and NSColor respectively.
        let text = unsafe {
            let attrs = NSDictionary::<NSString, AnyObject>::from_slices(
                &[NSFontAttributeName, NSForegroundColorAttributeName],
                &[font, &NSColor::whiteColor()],
            );
            NSAttributedString::initWithString_attributes(
                NSAttributedString::alloc(),
                &NSString::from_str(value),
                Some(&attrs),
            )
        };
        let size = text.size();
        Self { text, size, x: 0. }
    }

    fn paint(&self, mid: f64, offset: f64) {
        self.text.drawAtPoint(NSPoint::new(
            self.x + offset,
            (mid - self.size.height * 0.5).round(),
        ));
    }

    fn paint_previous(&self, context: &CGContext, area: NSRect, shift: f64, dim: f64) {
        let cg = Some(context);
        // SAFETY: no metadata, and the mask only affects this word's layer.
        unsafe { CGContext::begin_transparency_layer_with_rect(cg, area, None) };
        self.paint(area.size.height / 2., shift);
        let mask = rect(
            self.x + shift - 1.,
            0.,
            self.size.width + 2.,
            area.size.height,
        );
        gradient_mask(context, mask, 1. - 0.63 * dim, 1. - 0.19 * dim);
        CGContext::end_transparency_layer(cg);
    }
}

struct Pair {
    previous: Option<Word>,
    latest: Word,
    count: usize,
}

impl Pair {
    fn fit(tail: Tail<'_>, width: f64) -> Self {
        let available = (width - 2. * (INSET + FADE)).max(1.);
        let mut size = 19.;
        loop {
            let font = NSFont::systemFontOfSize_weight(size, 0.17);
            let mut latest = Word::new(tail.latest, &font);
            let mut previous = tail.previous.map(|s| Word::new(s, &font));
            let lead = previous
                .as_ref()
                .map_or(0., |w| w.size.width + size * 0.285);
            let length = lead + latest.size.width;
            if length <= available || size <= 14. {
                // For a very long URL keep the newest end in view. Clip glyphs at
                // the edge during drawing instead of slicing UTF-8 or graphemes.
                let start = ((width - length) * 0.5).min(width - INSET - FADE - length);
                if let Some(prev) = &mut previous {
                    prev.x = start;
                }
                latest.x = start + lead;
                return Self {
                    previous,
                    latest,
                    count: tail.count,
                };
            }
            size = (size * available / length).floor().max(14.);
        }
    }
}

#[derive(Default)]
pub(super) struct Caption {
    pair: Option<Pair>,
    outgoing: Option<Pair>,
    progress: f64,
}

impl Caption {
    pub fn update(&mut self, text: &str, width: f64, animate: bool) -> bool {
        let Some(tail) = Tail::parse(text) else {
            *self = Self::default();
            return false;
        };
        let pair = Pair::fit(tail, width);
        let count = pair.count;
        self.outgoing = self
            .pair
            .replace(pair)
            .filter(|old| animate && old.count < count);
        self.progress = if self.outgoing.is_some() { 0. } else { 1. };
        self.outgoing.is_some()
    }

    pub fn seek(&mut self, progress: f64) {
        self.progress = progress.clamp(0., 1.);
        if self.progress >= 1. {
            self.outgoing = None;
        }
    }

    pub fn draw(&self, bounds: NSRect) {
        let Some(pair) = &self.pair else { return };
        let Some(graphics) = NSGraphicsContext::currentContext() else {
            return;
        };
        let context = graphics.CGContext();
        let cg = Some(&*context);
        let mid = bounds.size.height / 2.;
        let area = rect(
            INSET,
            0.,
            bounds.size.width - 2. * INSET,
            bounds.size.height,
        );
        let t = self.progress;
        let ease = 1. - (1. - t).powi(3);
        CGContext::save_g_state(cg);
        CGContext::clip_to_rect(cg, area);
        // SAFETY: no layer metadata. Isolate the two edge masks from the panel.
        unsafe { CGContext::begin_transparency_layer_with_rect(cg, area, None) };
        let mut shift = 0.;
        let mut carry = false;
        if let (Some(old), Some(prev)) = (&self.outgoing, &pair.previous) {
            // A recognizer packet can contain several words. Skip straight to the
            // latest pair, and only slide a shared word when advancing by one.
            carry = old.count + 1 == pair.count;
            let travel = if carry {
                (old.latest.x - prev.x).max(4.)
            } else {
                36.
            };
            shift = travel * (1. - ease);
            if t < 0.45 {
                CGContext::set_alpha(cg, 1. - t / 0.45);
                if let Some(w) = &old.previous {
                    w.paint_previous(&context, area, -travel * ease, 1.);
                }
                if !carry {
                    old.latest.paint(mid, -travel * ease);
                }
            }
        }
        let entering = ((t - 0.38) / 0.41).clamp(0., 1.);
        if let Some(prev) = &pair.previous {
            let dim = if carry { ease } else { 1. };
            CGContext::set_alpha(cg, if carry { 1. } else { entering });
            prev.paint_previous(&context, area, shift, dim);
        }
        CGContext::set_alpha(cg, entering);
        pair.latest.paint(mid, shift);
        CGContext::set_alpha(cg, 1.);
        gradient_mask(&context, rect(INSET, 0., FADE, bounds.size.height), 0., 1.);
        gradient_mask(
            &context,
            rect(
                bounds.size.width - INSET - FADE,
                0.,
                FADE,
                bounds.size.height,
            ),
            1.,
            0.,
        );
        CGContext::end_transparency_layer(cg);
        CGContext::restore_g_state(cg);
    }
}

fn gradient_mask(cg: &CGContext, area: NSRect, left: f64, right: f64) {
    if let Some(gradient) = NSGradient::initWithStartingColor_endingColor(
        NSGradient::alloc(),
        &rgb(0xffffff, left),
        &rgb(0xffffff, right),
    ) {
        CGContext::save_g_state(Some(cg));
        CGContext::set_blend_mode(Some(cg), CGBlendMode::DestinationIn);
        gradient.drawInRect_angle(area, 0.);
        CGContext::restore_g_state(Some(cg));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_two_words_including_punctuation() {
        assert_eq!(Tail::parse("   "), None);
        assert_eq!(
            Tail::parse("Привет!").unwrap(),
            Tail {
                previous: None,
                latest: "Привет!",
                count: 1
            }
        );
        assert_eq!(
            Tail::parse("Я\tвижу   своё  слово… ").unwrap(),
            Tail {
                previous: Some("своё"),
                latest: "слово…",
                count: 4
            }
        );
    }
    #[test]
    fn repeated_and_revised_words() {
        let a = Tail::parse("да да").unwrap();
        let b = Tail::parse("да да да").unwrap();
        assert_eq!(a.latest, b.latest);
        assert_eq!(a.count + 1, b.count);
        assert_eq!(Tail::parse("да да давай!").unwrap().count, b.count);
    }
}
