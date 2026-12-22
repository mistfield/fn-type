use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_app_kit::NSWorkspace;
use objc2_application_services::{
    AXIsProcessTrusted, AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt,
};
use objc2_av_foundation::{AVAuthorizationStatus as Status, AVCaptureDevice, AVMediaTypeAudio};
use objc2_core_foundation::{CFDictionary, kCFBooleanTrue};
use objc2_foundation::{NSString, NSURL};

pub fn trusted() -> bool {
    // SAFETY: this query has no side effects and takes no arguments.
    unsafe { AXIsProcessTrusted() }
}

pub fn microphone() -> Status {
    // SAFETY: AVMediaTypeAudio is a valid capture authorization media type.
    unsafe { AVCaptureDevice::authorizationStatusForMediaType(AVMediaTypeAudio.unwrap()) }
}

pub fn request_microphone() {
    if microphone() != Status::NotDetermined {
        open("preference.security?Privacy_Microphone");
        return;
    }
    // macOS copies the block, invokes it on a background queue and releases it.
    // The setup window observes permission changes on the main queue.
    let callback = RcBlock::new(|_: Bool| {});
    unsafe {
        AVCaptureDevice::requestAccessForMediaType_completionHandler(
            AVMediaTypeAudio.unwrap(),
            &callback,
        )
    }
}

pub fn request_accessibility() {
    // SAFETY: the dictionary has the type CFString -> CFBoolean as required by AX.
    unsafe {
        let options =
            CFDictionary::from_slices(&[kAXTrustedCheckOptionPrompt], &[kCFBooleanTrue.unwrap()]);
        AXIsProcessTrustedWithOptions(Some(options.as_ref()));
    }
}

pub fn open(pane: &str) {
    let url = format!("x-apple.systempreferences:com.apple.{pane}");
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(&url)) {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}
