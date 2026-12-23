//! Installer helper. Ask only the installed copy to quit, never force it.
use std::{env, path::Path};

use anyhow::{Context, Result, ensure};
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSRunningApplication;
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFString, CFType};
use objc2_core_graphics::{
    CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID, kCGWindowLayer,
    kCGWindowOwnerPID,
};
use objc2_foundation::ns_string;

type Window = CFDictionary<CFString, CFType>;

fn ensure_idle(pid: i32, windows: &CFArray<Window>) -> Result<()> {
    // NSRunningApplication can report -1 when no process is associated with it.
    ensure!(pid > 0, "Не удалось определить процесс FnType");
    // Only read the owner and layer. The dictation panel floats above setup.
    ensure!(!windows.is_empty(), "Не удалось получить список окон macOS");
    // SAFETY: Both symbols are immutable Core Graphics dictionary keys.
    let (owner, layer) = unsafe { (kCGWindowOwnerPID, kCGWindowLayer) };
    for window in windows.iter() {
        let number = |key: &CFString| window.get(key)?.downcast::<CFNumber>().ok()?.as_i32();
        let owner_pid = number(owner).context("Не удалось определить владельца окна")?;
        if owner_pid == pid {
            ensure!(
                number(layer).context("Не удалось определить уровень окна FnType")? <= 0,
                "Сейчас открыта панель диктовки. Повторите после её закрытия."
            );
        }
    }
    Ok(())
}

fn quit_installed(path: &Path) -> Result<()> {
    let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(ns_string!(
        "dev.mist.FnType"
    ));
    for app in apps.iter() {
        let bundle = app.bundleURL().and_then(|url| url.to_file_path());
        if bundle.as_deref() != Some(path) {
            continue;
        }
        let windows =
            CGWindowListCopyWindowInfo(CGWindowListOption::OptionOnScreenOnly, kCGNullWindowID)
                .context("Не удалось проверить активность FnType")?;
        // SAFETY: Core Graphics returns window dictionaries keyed by CFString.
        // Each value is checked for its actual type before conversion.
        ensure_idle(app.processIdentifier(), unsafe {
            windows.cast_unchecked::<Window>()
        })?;
        ensure!(app.terminate(), "Не удалось завершить FnType.");
    }
    Ok(())
}

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let usage = "Использование: quit-idle /путь/FnType.app";
    let arg = args.next().context(usage)?;
    let path = Path::new(&arg);
    ensure!(path.is_absolute() && args.next().is_none(), usage);
    autoreleasepool(|_| quit_installed(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_core_foundation::CFRetained;

    fn window(pid: i32, layer: i32) -> CFRetained<Window> {
        // SAFETY: These are the same system keys used in the window list.
        let keys = unsafe { [kCGWindowOwnerPID, kCGWindowLayer] };
        Window::from_slices(&keys, &[&CFNumber::new_i32(pid), &CFNumber::new_i32(layer)])
    }

    #[test]
    fn only_the_target_panel_blocks_an_update() {
        let windows = CFArray::from_retained_objects(&[window(1, 0), window(2, 0), window(2, 25)]);
        assert!(ensure_idle(1, &windows).is_ok());
        assert!(ensure_idle(2, &windows).is_err());
        assert!(ensure_idle(3, &windows).is_ok());
    }

    #[test]
    fn incomplete_window_info_cannot_authorize_a_restart() {
        let normal = CFArray::from_retained_objects(&[window(1, 0)]);
        assert!(ensure_idle(-1, &normal).is_err());
        assert!(ensure_idle(1, &CFArray::empty()).is_err());
        let windows = CFArray::from_retained_objects(&[Window::empty()]);
        assert!(ensure_idle(1, &windows).is_err());
    }

    #[test]
    fn missing_layer_only_blocks_the_target_app() {
        // SAFETY: The owner key is an immutable system constant.
        let owner_only =
            Window::from_slices(&[unsafe { kCGWindowOwnerPID }], &[&CFNumber::new_i32(1)]);
        let windows = CFArray::from_retained_objects(&[owner_only]);
        assert!(ensure_idle(1, &windows).is_err());
        assert!(ensure_idle(2, &windows).is_ok());
    }
}
