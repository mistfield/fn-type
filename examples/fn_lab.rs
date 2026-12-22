// Diagnostic for an installed Quartz session callback, with no microphone.
// Run only with the main FnType app closed.
#[path = "../src/hotkey.rs"]
mod hotkey;
use objc2::MainThreadMarker;
use objc2_core_foundation::{CFMachPort, CFRunLoop, kCFRunLoopDefaultMode};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventTapLocation, CGEventTapOptions,
    CGEventTapPlacement, CGEventTapProxy, CGEventType,
};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
static TOGGLES: AtomicUsize = AtomicUsize::new(0);
const MARK: i64 = 831527493;
unsafe extern "C-unwind" fn discard_fixture(
    _: CGEventTapProxy,
    _: CGEventType,
    event: NonNull<CGEvent>,
    _: *mut std::ffi::c_void,
) -> *mut CGEvent {
    let ev = Some(unsafe { event.as_ref() });
    if CGEvent::integer_value_field(ev, CGEventField::EventSourceUserData) == MARK {
        return std::ptr::null_mut();
    }
    event.as_ptr()
}
fn main() {
    let mtm = MainThreadMarker::new().unwrap();
    assert!(
        objc2_app_kit::NSRunningApplication::runningApplicationsWithBundleIdentifier(
            &objc2_foundation::NSString::from_str("dev.mist.FnType")
        )
        .is_empty(),
        "Quit FnType before running the fixture"
    );
    let stopper = unsafe {
        CGEvent::tap_create(
            CGEventTapLocation::SessionEventTap,
            CGEventTapPlacement::TailAppendEventTap,
            CGEventTapOptions::Default,
            1u64 << CGEventType::FlagsChanged.0,
            Some(discard_fixture),
            std::ptr::null_mut(),
        )
    }
    .unwrap();
    let source = CFMachPort::new_run_loop_source(None, Some(&stopper), 0).unwrap();
    CFRunLoop::main()
        .unwrap()
        .add_source(Some(&source), unsafe { kCFRunLoopDefaultMode });
    let tap = hotkey::Tap::attach(mtm, |act| {
        if act == hotkey::Action::Toggle {
            TOGGLES.fetch_add(1, Ordering::SeqCst);
        }
        println!("action {act:?}");
    })
    .unwrap();
    tap.set_busy(false);
    assert!(tap.refresh());
    // Physical timings measured on the MacBook, in milliseconds.
    std::thread::spawn(|| {
        for interval in [104, 74, 89, 670, 102, 86, 87, 200].into_iter().enumerate() {
            let down = interval.0 % 2 == 0;
            let ev = CGEvent::new_keyboard_event(None, 63, down).unwrap();
            CGEvent::set_type(Some(&ev), CGEventType::FlagsChanged);
            CGEvent::set_flags(
                Some(&ev),
                if down {
                    CGEventFlags::MaskSecondaryFn
                } else {
                    CGEventFlags::empty()
                },
            );
            CGEvent::set_integer_value_field(Some(&ev), CGEventField::EventSourceUserData, MARK);
            CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&ev));
            std::thread::sleep(Duration::from_millis(interval.1));
        }
    });
    CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 2., false);
    assert_eq!(TOGGLES.load(Ordering::SeqCst), 2);
}
