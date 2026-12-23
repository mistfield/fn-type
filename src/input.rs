//! Remember where dictation started without reading the contents of the field.
//! Copy first, then send a single paste command to the original target.
use std::ptr::{self, NonNull};

use anyhow::{Context, Result, bail, ensure};
use objc2_app_kit::{
    NSPasteboard, NSPasteboardContentsOptions, NSPasteboardTypeString, NSWorkspace,
};
use objc2_application_services::{AXError, AXUIElement};
use objc2_core_foundation::{CFRetained, CFString, CFType};
use objc2_core_graphics::{CGEvent, CGEventFlags, CGPreflightPostEventAccess};
use objc2_foundation::NSString;

use crate::permissions;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn IsSecureEventInputEnabled() -> u8;
}

fn attr(element: &AXUIElement, name: &str) -> Option<CFRetained<CFType>> {
    let mut value = ptr::null();
    // SAFETY: copy_attribute_value returns a +1 object into a valid out pointer.
    let err = unsafe {
        element.copy_attribute_value(&CFString::from_str(name), NonNull::from(&mut value))
    };
    if err != AXError::Success {
        return None;
    }
    Some(unsafe { CFRetained::from_raw(NonNull::new(value.cast_mut())?) })
}

fn focus(app: &AXUIElement, key: &str) -> Option<CFRetained<AXUIElement>> {
    let element = attr(app, key)?.downcast::<AXUIElement>().ok()?;
    // SAFETY: this only sets the IPC timeout of our own AX reference.
    unsafe { element.set_messaging_timeout(0.15) };
    Some(element)
}

fn front_pid() -> Option<i32> {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|app| app.processIdentifier())
}

pub struct Target {
    pid: i32,
    field: Option<CFRetained<AXUIElement>>,
    window: Option<CFRetained<AXUIElement>>,
}

impl Target {
    pub fn capture() -> Result<Self> {
        ensure!(permissions::trusted(), "Разрешите универсальный доступ");
        ensure!(
            unsafe { IsSecureEventInputEnabled() } == 0,
            "Защищённый ввод включён"
        );
        let pid = front_pid().context("Сначала выберите поле ввода")?;
        ensure!(
            pid > 0 && pid != std::process::id() as i32,
            "Выберите поле в другом приложении"
        );
        // SAFETY: the PID comes from NSWorkspace. All AX failures are handled.
        let app = unsafe { AXUIElement::new_application(pid) };
        unsafe { app.set_messaging_timeout(0.15) };
        let field = focus(&app, "AXFocusedUIElement");
        let window = focus(&app, "AXFocusedWindow");
        if let Some(field) = &field
            && let Some(subrole) =
                attr(field, "AXSubrole").and_then(|v| v.downcast::<CFString>().ok())
            && subrole.to_string() == "AXSecureTextField"
        {
            bail!("Диктовка в поле пароля отключена");
        }
        Ok(Self { pid, field, window })
    }

    pub fn paste(&self, change: isize) -> Result<()> {
        let current = Self::capture()?;
        ensure!(
            self.pid == current.pid
                && unchanged(&self.field, &current.field)
                && unchanged(&self.window, &current.window)
                && Some(self.pid) == front_pid(),
            "Фокус изменился"
        );
        ensure!(CGPreflightPostEventAccess(), "Отправка ввода недоступна");
        ensure!(Some(self.pid) == front_pid(), "Фокус изменился");
        ensure!(
            NSPasteboard::generalPasteboard().changeCount() == change,
            "Буфер изменился"
        );
        for event in paste_keys()? {
            CGEvent::post_to_pid(self.pid, Some(&event));
        }
        Ok(())
    }
}

fn unchanged<T: PartialEq>(old: &Option<T>, new: &Option<T>) -> bool {
    // Some editors only expose a window. Never fall back if a *known* field disappeared.
    old.is_none() || old == new
}

fn paste_keys() -> Result<[CFRetained<CGEvent>; 2]> {
    let key = 0x09;
    let down = CGEvent::new_keyboard_event(None, key, true).context("Ошибка ввода")?;
    let up = CGEvent::new_keyboard_event(None, key, false).context("Ошибка ввода")?;
    for event in [&down, &up] {
        CGEvent::set_flags(Some(event), CGEventFlags::MaskCommand);
    }
    Ok([down, up])
}

/// Include the separator in the same paste, so a focus change cannot
/// deliver a separate Space keystroke to another application.
pub fn dictation(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| format!("{text} "))
}

/// Exercise a private pasteboard and editor without posting physical keys.
pub fn verify_editor(window: &objc2_app_kit::NSWindow, text: &str) -> Result<()> {
    use objc2_foundation::{NSRange, ns_string};
    let editor = unsafe { window.fieldEditor_forObject(true, None) }.context("No editor")?;
    editor.setEditable(true);
    editor.setString(ns_string!("до [текст]после"));
    editor.setSelectedRange(NSRange::new(3, 7));
    let board = NSPasteboard::pasteboardWithUniqueName();
    write(&board, "previous")?;
    let paste = |phrase: &str| -> Result<()> {
        let Some(payload) = dictation(phrase) else {
            return Ok(());
        };
        let change = write(&board, &payload)?;
        ensure!(change == board.changeCount(), "Unexpected change");
        let value = board
            .stringForType(unsafe { NSPasteboardTypeString })
            .context("Missing string")?;
        ensure!(value.to_string() == payload, "Clipboard altered text");
        let selection = editor.selectedRange();
        editor.replaceCharactersInRange_withString(selection, &value);
        editor.setSelectedRange(NSRange::new(selection.location + value.length(), 0));
        Ok(())
    };
    let initial = board.changeCount();
    for silent in ["", " ", "\n\t", "\u{a0}"] {
        paste(silent)?;
        ensure!(
            board.changeCount() == initial
                && editor.string().to_string() == "до [текст]после"
                && editor.selectedRange() == NSRange::new(3, 7),
            "Silent dictation changed clipboard, text or selection"
        );
    }
    paste(text)?;
    let expected = format!("до {} после", text.trim());
    ensure!(
        editor.string().to_string() == expected,
        "Unexpected local text"
    );
    ensure!(
        editor.selectedRange() == NSRange::new(4 + text.trim().encode_utf16().count(), 0),
        "Unexpected caret position"
    );
    editor.setString(ns_string!(""));
    editor.setSelectedRange(NSRange::new(0, 0));
    for phrase in ["Первая.", "Вторая!  ", "Третья?", "Четвёртая 🌐."]
    {
        paste(phrase)?;
    }
    let joined = "Первая. Вторая! Третья? Четвёртая 🌐. ";
    ensure!(
        editor.string().to_string() == joined
            && editor.selectedRange() == NSRange::new(joined.encode_utf16().count(), 0),
        "Repeated dictation spacing failed"
    );
    // SAFETY: release only the private board created for this check.
    unsafe {
        let _: () = objc2::msg_send![&*board, releaseGlobally];
    }
    let [down, up] = paste_keys()?;
    for key in [&down, &up] {
        ensure!(
            CGEvent::flags(Some(key)).contains(CGEventFlags::MaskCommand)
                && CGEvent::integer_value_field(
                    Some(key),
                    objc2_core_graphics::CGEventField::KeyboardEventKeycode
                ) == 9,
            "Expected Cmd+V"
        );
    }
    println!("{expected}");
    Ok(())
}

pub fn copy(text: &str) -> Result<isize> {
    write(&NSPasteboard::generalPasteboard(), text)
}

fn write(pb: &NSPasteboard, text: &str) -> Result<isize> {
    ensure!(!text.is_empty(), "Нет текста для вставки");
    pb.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
    ensure!(
        pb.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString }),
        "Не удалось скопировать текст"
    );
    Ok(pb.changeCount())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_space_per_dictation_including_the_last() {
        let parts = ["Первое.", "Второе!  ", "Третье?", " Четвёртое"];
        assert_eq!(
            parts.map(|text| dictation(text).unwrap()).concat(),
            "Первое. Второе! Третье? Четвёртое "
        );
        assert_eq!(dictation("Hello 🌐 ").as_deref(), Some("Hello 🌐 "));
    }

    #[test]
    fn silence_never_produces_a_paste_or_separator() {
        for silent in ["", " ", "\r\n", "\t  ", "\u{a0}"] {
            assert!(dictation(silent).is_none());
        }
        let joined: String = ["До.", "", " ", "После."]
            .into_iter()
            .filter_map(dictation)
            .collect();
        assert_eq!(joined, "До. После. ");
    }

    #[test]
    fn known_focus_must_match() {
        assert!(!unchanged(&Some(1), &None));
        assert!(!unchanged(&Some(1), &Some(2)));
        assert!(unchanged(&Some(1), &Some(1)));
        assert!(unchanged(&None::<u8>, &None));
    }
}
