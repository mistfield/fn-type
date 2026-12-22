//! Remember where dictation started without reading the contents of the field.
//! The default path leaves the system pasteboard completely alone.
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

    pub fn insert(&self, text: &str, via_clipboard: bool) -> Result<()> {
        ensure!(!text.is_empty(), "Нет текста для вставки");
        let current = Self::capture()?;
        ensure!(
            self.pid == current.pid
                && unchanged(&self.field, &current.field)
                && unchanged(&self.window, &current.window)
                && Some(self.pid) == front_pid(),
            "Фокус изменился"
        );
        if !via_clipboard
            && let Some(field) = current.field
            && set_selection(&field, text)?
        {
            return Ok(());
        }
        ensure!(CGPreflightPostEventAccess(), "Отправка ввода недоступна");
        ensure!(Some(self.pid) == front_pid(), "Фокус изменился");
        if via_clipboard {
            copy(text)?;
            post_keys(self.pid, 0x09, CGEventFlags::MaskCommand, &[])?;
        } else {
            for chunk in unicode_chunks(text) {
                post_keys(self.pid, 0, CGEventFlags::empty(), &chunk)?;
            }
        }
        Ok(())
    }
}

fn unchanged<T: PartialEq>(old: &Option<T>, new: &Option<T>) -> bool {
    // Some editors only expose a window. Never fall back if a *known* field disappeared.
    old.is_none() || old == new
}

fn set_selection(field: &AXUIElement, text: &str) -> Result<bool> {
    let key = CFString::from_str("AXSelectedText");
    let mut writable = 0;
    // SAFETY: the out pointer is valid. Only replace the current selection,
    // never AXValue, which would overwrite the entire field.
    let result = unsafe { field.is_attribute_settable(&key, NonNull::from(&mut writable)) };
    if result != AXError::Success || writable == 0 {
        return Ok(false);
    }
    let result = unsafe { field.set_attribute_value(&key, &CFString::from_str(text)) };
    match result {
        AXError::Success => Ok(true),
        // A timeout may mean the editor has already accepted the change.
        AXError::CannotComplete => bail!("Редактор не ответил"),
        AXError::InvalidUIElement => bail!("Поле ввода закрылось"),
        _ => Ok(false),
    }
}

/// CGEvents can carry only a short UTF-16 payload. Never split a surrogate pair.
fn unicode_chunks(text: &str) -> Vec<Vec<u16>> {
    let mut chunks = Vec::new();
    let mut chunk = Vec::with_capacity(20);
    for ch in text.chars() {
        if chunk.len() + ch.len_utf16() > 20 {
            chunks.push(chunk);
            chunk = Vec::with_capacity(20);
        }
        chunk.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
    }
    if !chunk.is_empty() {
        chunks.push(chunk);
    }
    chunks
}

fn key_pair(key: u16, flags: CGEventFlags, text: &[u16]) -> Result<[CFRetained<CGEvent>; 2]> {
    let down = CGEvent::new_keyboard_event(None, key, true).context("Ошибка ввода")?;
    let up = CGEvent::new_keyboard_event(None, key, false).context("Ошибка ввода")?;
    for event in [&down, &up] {
        CGEvent::set_flags(Some(event), flags);
        if !text.is_empty() {
            // SAFETY: text remains valid for the call, length is in UTF-16 units.
            unsafe {
                CGEvent::keyboard_set_unicode_string(Some(event), text.len() as _, text.as_ptr())
            };
        }
    }
    Ok([down, up])
}

fn post_keys(pid: i32, key: u16, flags: CGEventFlags, text: &[u16]) -> Result<()> {
    for event in key_pair(key, flags, text)? {
        // Pin both events to the original process even on a last-moment app switch.
        CGEvent::post_to_pid(pid, Some(&event));
    }
    Ok(())
}

/// Exercise the Quartz -> AppKit conversion in a private offscreen field editor.
/// No events are posted to the system and no user content is accessed.
pub fn verify_editor(window: &objc2_app_kit::NSWindow, text: &str) -> Result<()> {
    use objc2_app_kit::NSEvent;
    use objc2_foundation::{NSRange, ns_string};
    // SAFETY: nil requests this window's own default field editor.
    let editor = unsafe { window.fieldEditor_forObject(true, None) }.context("No editor")?;
    editor.setEditable(true);
    editor.setString(ns_string!("до [текст] после"));
    editor.setSelectedRange(NSRange::new(3, 7));
    for chunk in unicode_chunks(text) {
        let [down, up] = key_pair(0, CGEventFlags::empty(), &chunk)?;
        let event = NSEvent::eventWithCGEvent(&down).context("No AppKit keyDown")?;
        ensure!(
            event.characters().context("No characters")?.to_string() == String::from_utf16(&chunk)?,
            "Quartz altered Unicode"
        );
        editor.keyDown(&event);
        editor.keyUp(&*NSEvent::eventWithCGEvent(&up).context("No AppKit keyUp")?);
    }
    let expected = format!("до {text} после");
    let result = editor.string().to_string();
    ensure!(
        expected == result,
        "Unexpected local text field value: {result:?}"
    );
    ensure!(
        editor.selectedRange() == NSRange::new(3 + text.encode_utf16().count(), 0),
        "Unexpected caret position"
    );
    println!("{result}");
    Ok(())
}

/// Used only on explicit Copy, or with the user-selected compatibility mode.
pub fn copy(text: &str) -> Result<()> {
    let pb = NSPasteboard::generalPasteboard();
    pb.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
    ensure!(
        pb.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString }),
        "Не удалось скопировать текст"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_round_trip_across_chunk_boundaries() {
        let text = "а".repeat(19) + "😀 Здравствуйте! Это тест. 🗣️";
        let parts = unicode_chunks(&text);
        assert!(parts.iter().all(|p| !p.is_empty() && p.len() <= 20));
        assert_eq!(
            parts
                .iter()
                .map(|p| String::from_utf16(p).unwrap())
                .collect::<String>(),
            text
        );
    }

    #[test]
    fn known_focus_must_match() {
        assert!(!unchanged(&Some(1), &None));
        assert!(!unchanged(&Some(1), &Some(2)));
        assert!(unchanged(&Some(1), &Some(1)));
        assert!(unchanged(&None::<u8>, &None));
    }
}
