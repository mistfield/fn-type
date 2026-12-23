//! A tap is a complete, unchorded press AND release. Keep the event tap small:
//! even starting Core Audio here could cause macOS to disable the tap.
use std::{
    cell::Cell,
    ffi::c_void,
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use objc2::MainThreadMarker;
use objc2_core_foundation::{CFMachPort, CFRunLoop, kCFRunLoopDefaultMode};
use objc2_core_graphics::{
    CGEvent, CGEventField as Field, CGEventFlags as Flags, CGEventSource, CGEventSourceStateID,
    CGEventTapLocation as Location, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy,
    CGEventType as Kind,
};

const FN: i64 = 0x3f;
// The built-in MacBook keyboard sends this keyDown/keyUp after releasing Fn.
const GLOBE: i64 = 0xb3;
const ESC: i64 = 0x35;
const MAX_HOLD_MS: u64 = 450;
const MAX_GAP_MS: u64 = 520;

#[derive(Default, Debug, Clone, Copy)]
struct DoubleFn {
    down: Option<u64>,
    last_up: Option<u64>,
    physical_down: bool,
}

impl DoubleFn {
    fn transition(&mut self, down: bool, now_ms: u64) -> bool {
        if self.physical_down == down {
            return false;
        }
        self.physical_down = down;
        if down {
            // Duplicate flagsChanged notifications must not count as two taps.
            self.down.get_or_insert(now_ms);
            return false;
        }
        let Some(start) = self.down.take() else {
            return false;
        };
        if !matches!(now_ms.checked_sub(start), Some(0..=MAX_HOLD_MS)) {
            self.last_up = None;
            return false;
        }
        if let Some(gap) = self.last_up.and_then(|last| start.checked_sub(last))
            && gap <= MAX_GAP_MS
        {
            self.last_up = None;
            return true;
        }
        self.last_up = Some(now_ms);
        false
    }

    fn handle(&mut self, kind: Kind, code: i64, flags: Flags, time: u64) -> bool {
        let modified = flags.intersects(
            Flags::MaskShift | Flags::MaskControl | Flags::MaskAlternate | Flags::MaskCommand,
        );
        if code == FN || code == GLOBE {
            if modified {
                self.down = None;
                self.last_up = None;
                self.physical_down = flags.contains(Flags::MaskSecondaryFn);
                return false;
            }
            if kind == Kind::FlagsChanged {
                return self.transition(flags.contains(Flags::MaskSecondaryFn), time);
            }
            // The Globe action can generate additional keyDown/keyUp reports
            // beside the modifier events. They must not reset the pair.
            return false;
        }
        if kind == Kind::KeyDown || (kind == Kind::FlagsChanged && modified) {
            self.down = None;
            self.last_up = None;
        }
        false
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Toggle,
    Cancel,
    Disabled,
}

struct Handler {
    gesture: Cell<DoubleFn>,
    busy: Arc<AtomicBool>,
    swallow_escape: Cell<bool>,
    enqueue: fn(Action),
    started: Instant,
}

impl Handler {
    fn handle(&self, kind: Kind, code: i64, flags: Flags) {
        // Use a single monotonic clock for both Quartz reports and physical
        // state. Time units on the HID and session paths need not match.
        let mut gesture = self.gesture.get();
        let toggle = gesture.handle(kind, code, flags, self.started.elapsed().as_millis() as u64);
        self.gesture.set(gesture);
        if toggle {
            (self.enqueue)(Action::Toggle);
        }
    }

    fn sample(&self) {
        // Query only kVK_Function. Looking at the global Fn flag alone also
        // catches navigation keys. Deduplication happens in transition().
        let state = CGEventSourceStateID::CombinedSessionState;
        let down = CGEventSource::key_state(state, FN as u16);
        if down != self.gesture.get().physical_down {
            let mut flags = CGEventSource::flags_state(state);
            flags.set(Flags::MaskSecondaryFn, down);
            self.handle(Kind::FlagsChanged, FN, flags);
        }
    }
}

unsafe extern "C-unwind" fn callback(
    _: CGEventTapProxy,
    kind: Kind,
    event: NonNull<CGEvent>,
    user: *mut c_void,
) -> *mut CGEvent {
    // SAFETY: Handler lives until the event source is invalidated. The
    // source is installed exclusively on the keyboard thread.
    let handler = unsafe { &*user.cast::<Handler>() };
    if kind == Kind::TapDisabledByTimeout || kind == Kind::TapDisabledByUserInput {
        handler.gesture.set(DoubleFn::default());
        handler.swallow_escape.set(false);
        (handler.enqueue)(Action::Disabled);
        return event.as_ptr();
    }
    // SAFETY: CGEventTap owns this event for the duration of the callback.
    let ev = Some(unsafe { event.as_ref() });
    let code = CGEvent::integer_value_field(ev, Field::KeyboardEventKeycode);
    let flags = CGEvent::flags(ev);
    handler.handle(kind, code, flags);

    if code == ESC {
        if kind == Kind::KeyDown
            && handler.busy.load(Relaxed)
            && !flags.intersects(
                Flags::MaskShift | Flags::MaskControl | Flags::MaskAlternate | Flags::MaskCommand,
            )
            && !handler.swallow_escape.replace(true)
        {
            (handler.enqueue)(Action::Cancel);
        }
        if handler.swallow_escape.get() {
            if kind == Kind::KeyUp {
                handler.swallow_escape.set(false);
            }
            return std::ptr::null_mut();
        }
    }
    event.as_ptr()
}

/// The tap lives on its own run loop. AX calls, menus, and the main thread
/// cannot stall keyboard event delivery or the physical Fn fallback.
pub struct Tap {
    busy: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    worker: thread::JoinHandle<()>,
}

impl Tap {
    pub fn attach(_: MainThreadMarker, enqueue: fn(Action)) -> Option<Self> {
        let busy = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let (ready, ack) = mpsc::sync_channel(1);
        let signal = stop.clone();
        let active = busy.clone();
        let worker = thread::Builder::new()
            .name("FnType keyboard".into())
            .spawn(move || {
                let handler = Handler {
                    gesture: Cell::default(),
                    busy: active,
                    swallow_escape: Cell::new(false),
                    enqueue,
                    started: Instant::now(),
                };
                let mask = (1u64 << Kind::FlagsChanged.0)
                    | (1u64 << Kind::KeyDown.0)
                    | (1u64 << Kind::KeyUp.0);
                // SAFETY: handler stays on this thread until the port is invalidated.
                let Some(port) = (unsafe {
                    CGEvent::tap_create(
                        Location::SessionEventTap,
                        CGEventTapPlacement::HeadInsertEventTap,
                        CGEventTapOptions::Default,
                        mask,
                        Some(callback),
                        std::ptr::from_ref(&handler).cast_mut().cast(),
                    )
                }) else {
                    return;
                };
                let Some(source) = CFMachPort::new_run_loop_source(None, Some(&port), 0) else {
                    return;
                };
                let Some(run_loop) = CFRunLoop::current() else {
                    return;
                };
                let mode = unsafe { kCFRunLoopDefaultMode };
                run_loop.add_source(Some(&source), mode);
                CGEvent::tap_enable(&port, true);
                if ready.send(()).is_ok() {
                    while !signal.load(Relaxed) && port.is_valid() {
                        // An idle keyboard should sleep until an event. For the
                        // duration of a gesture also sample the Fn key state.
                        let before = handler.gesture.get();
                        let pending = before.physical_down
                            || before.last_up.is_some_and(|at| {
                                (handler.started.elapsed().as_millis() as u64).saturating_sub(at)
                                    <= MAX_GAP_MS
                            });
                        CFRunLoop::run_in_mode(mode, if pending { 0.016 } else { 0.5 }, !pending);
                        if !CGEvent::tap_is_enabled(&port) {
                            handler.gesture.set(DoubleFn::default());
                            CGEvent::tap_enable(&port, true);
                            if !CGEvent::tap_is_enabled(&port) {
                                break;
                            }
                        }
                        if pending {
                            handler.sample();
                        }
                    }
                }
                source.invalidate();
                port.invalidate();
            })
            .ok()?;
        let tap = Self { busy, stop, worker };
        ack.recv_timeout(Duration::from_millis(700)).ok()?;
        Some(tap)
    }

    pub fn set_busy(&self, busy: bool) {
        self.busy.store(busy, Relaxed);
    }

    pub fn refresh(&self) -> bool {
        !self.worker.is_finished()
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_core_foundation::CFRetained;

    fn tap(d: &mut DoubleFn, at: u64) -> bool {
        assert!(!d.handle(Kind::FlagsChanged, FN, Flags::MaskSecondaryFn, at));
        d.handle(Kind::FlagsChanged, FN, Flags::empty(), at + 55)
    }

    #[test]
    fn real_fn_timings_with_duplicate_reports_and_globe_echoes() {
        let mut d = DoubleFn::default();
        let mut toggles = 0;
        for (index, time) in [0, 104, 178, 267, 5069, 5171, 5257, 5344]
            .into_iter()
            .enumerate()
        {
            let pressed = index % 2 == 0;
            let flags = if pressed {
                Flags::MaskSecondaryFn
            } else {
                Flags::empty()
            };
            toggles += usize::from(d.handle(Kind::FlagsChanged, FN, flags, time));
            assert!(!d.transition(pressed, time + 3));
            assert!(!d.handle(
                if pressed { Kind::KeyDown } else { Kind::KeyUp },
                179,
                flags,
                time + 4
            ));
        }
        assert_eq!(toggles, 2);
    }

    #[test]
    fn a_chord_cannot_become_a_tap_on_the_next_poll() {
        let mut d = DoubleFn::default();
        assert!(!d.transition(true, 0));
        assert!(!d.handle(Kind::KeyDown, 124, Flags::MaskSecondaryFn, 20));
        assert!(!d.transition(true, 34));
        assert!(!d.transition(false, 72));
        assert!(!tap(&mut d, 120));
    }

    #[test]
    fn globe_key_down_after_fn_release_does_not_break_pair() {
        // Two real presses observed on the built-in keyboard. Key 179 after
        // either release used to clear the first tap. No other keys involved.
        let mut d = DoubleFn::default();
        for (at, down, expected) in [
            (0, true, false),
            (105, false, false),
            (236, true, false),
            (297, false, true),
        ] {
            let flags = if down {
                Flags::MaskSecondaryFn
            } else {
                Flags::empty()
            };
            assert_eq!(d.handle(Kind::FlagsChanged, FN, flags, at), expected);
            if !down {
                assert!(!d.handle(Kind::KeyDown, GLOBE, Flags::empty(), at + 1));
                assert!(!d.handle(Kind::KeyUp, GLOBE, Flags::empty(), at + 2));
            }
        }
    }

    #[test]
    fn two_distinct_pairs_toggle_exactly_twice() {
        for times in [[0, 182, 4000, 4235], [0, 125, 250, 375], [0, 80, 160, 240]] {
            let mut d = DoubleFn::default();
            let sequence = times.map(|at| tap(&mut d, at));
            assert_eq!(sequence, [false, true, false, true]);
        }
    }

    #[test]
    fn expired_first_tap_can_be_followed_by_a_fresh_pair() {
        let mut d = DoubleFn::default();
        assert!(!tap(&mut d, 0));
        assert!(!tap(&mut d, 750));
        assert!(tap(&mut d, 900));
    }

    #[test]
    fn ignore_chords_arrow_keys_and_intervening_typing() {
        for (kind, code, flags) in [
            (Kind::KeyDown, 123, Flags::MaskSecondaryFn),
            (
                Kind::FlagsChanged,
                FN,
                Flags::MaskSecondaryFn | Flags::MaskShift,
            ),
            (Kind::KeyDown, 0, Flags::empty()),
            (Kind::FlagsChanged, 56, Flags::MaskShift),
        ] {
            let mut d = DoubleFn::default();
            assert!(!tap(&mut d, 0));
            assert!(!d.handle(kind, code, flags, 90));
            assert!(!tap(&mut d, 150));
        }
    }

    #[test]
    fn repeats_long_hold_and_unmatched_releases_are_not_taps() {
        let mut d = DoubleFn::default();
        assert!(!d.transition(false, 10));
        assert!(!d.transition(true, 20));
        assert!(!d.transition(true, 30));
        assert!(!d.transition(false, 502));
        assert!(!tap(&mut d, 570));
        assert!(!d.transition(false, 640));
        assert!(tap(&mut d, 710));
    }

    #[test]
    fn real_quartz_events_trigger_toggle_and_swallow_only_active_escape() {
        thread_local! {
            static ACTIONS: std::cell::RefCell<Vec<Action>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        let handler = Handler {
            gesture: Cell::default(),
            busy: Arc::new(AtomicBool::new(false)),
            started: Instant::now(),
            swallow_escape: Cell::new(false),
            enqueue: |action| ACTIONS.with_borrow_mut(|log| log.push(action)),
        };
        let send = |kind: Kind, code: i64, flags: Flags, millis: u64| {
            let e = CGEvent::new_keyboard_event(None, code as u16, kind != Kind::KeyUp).unwrap();
            CGEvent::set_type(Some(&e), kind);
            CGEvent::set_flags(Some(&e), flags);
            CGEvent::set_timestamp(Some(&e), millis * 1_000_000);
            // Exercise the real callback with a local event only, never post it.
            let output = unsafe {
                callback(
                    std::ptr::null_mut(),
                    kind,
                    CFRetained::as_ptr(&e),
                    std::ptr::from_ref(&handler).cast_mut().cast(),
                )
            };
            !output.is_null()
        };
        for t in [12, 181] {
            assert!(send(Kind::FlagsChanged, FN, Flags::MaskSecondaryFn, t));
            assert!(send(Kind::FlagsChanged, FN, Flags::empty(), t + 75));
        }
        assert!(send(Kind::KeyDown, ESC, Flags::empty(), 350));
        assert!(send(Kind::KeyUp, ESC, Flags::empty(), 380));
        handler.busy.store(true, Relaxed);
        assert!(send(Kind::KeyDown, ESC, Flags::MaskCommand, 390));
        assert!(!send(Kind::KeyDown, ESC, Flags::empty(), 420));
        handler.busy.store(false, Relaxed);
        assert!(!send(Kind::KeyUp, ESC, Flags::empty(), 480));
        assert!(send(Kind::KeyDown, ESC, Flags::empty(), 520));
        ACTIONS.with_borrow(|a| assert_eq!(a, &[Action::Toggle, Action::Cancel]));
    }
}
