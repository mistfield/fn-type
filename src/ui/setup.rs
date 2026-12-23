use super::{
    Access,
    action::*,
    art::{Art, HEIGHT, Surface, WIDTH, rgb},
    label, rect,
};
use anyhow::{Context, Result, ensure};
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained, runtime::AnyObject, sel};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSButton, NSColor, NSFont, NSTextAlignment, NSTextField,
    NSWindow, NSWindowStyleMask as Style, NSWindowTitleVisibility,
};
use objc2_foundation::{NSRange, NSString, ns_string};

pub struct Setup {
    pub window: Retained<NSWindow>,
    subtitle: Retained<NSTextField>,
    mic: Retained<NSButton>,
    access: Retained<NSButton>,
    access_caption: Retained<NSTextField>,
    granted: [Retained<NSTextField>; 2],
    close: Retained<NSButton>,
    test: Retained<NSTextField>,
    history: Retained<NSTextField>,
    older: Retained<NSButton>,
    newer: Retained<NSButton>,
    copy: Retained<NSButton>,
    clear: Retained<NSButton>,
    sound: Retained<NSButton>,
    quit: Retained<NSButton>,
}

impl Setup {
    pub fn new(mtm: MainThreadMarker, target: &AnyObject) -> Self {
        let frame = rect(0., 0., WIDTH, HEIGHT);
        // SAFETY: we keep a strong reference and reuse this window after closing.
        let window = unsafe {
            let win = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                Style::Titled | Style::Closable | Style::FullSizeContentView,
                NSBackingStoreType::Buffered,
                false,
            );
            win.setReleasedWhenClosed(false);
            win
        };
        window.setTitle(ns_string!("FnType"));
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setTitlebarAppearsTransparent(true);
        window.setMovableByWindowBackground(true);
        let view = Surface::create(mtm, frame, Art::Guide);
        window.setContentView(Some(&view));
        let primary = NSColor::labelColor();
        let secondary = NSColor::secondaryLabelColor();
        let button = |tag, text: &str, y| {
            // SAFETY: the app delegate has a buttonAction: selector taking NSButton.
            let b = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(text),
                    Some(target),
                    Some(sel!(buttonAction:)),
                    mtm,
                )
            };
            b.setTag(tag);
            b.setFrame(rect(342., y, 134., 32.));
            view.addSubview(&b);
            b
        };
        let title = |s, y| label(mtm, &view, s, rect(28., y, 306., 20.), 14., 0.27, &primary);
        let body = |s, y| label(mtm, &view, s, rect(28., y, 312., 18.), 12.5, 0., &secondary);

        label(
            mtm,
            &view,
            "FnType",
            rect(94., 556., 330., 33.),
            26.,
            0.39,
            &primary,
        );
        let subtitle = label(
            mtm,
            &view,
            "Голосовой ввод без интернета",
            rect(95., 533., 368., 20.),
            14.,
            0.,
            &secondary,
        );
        for x in [46., 89.] {
            let key = label(
                mtm,
                &view,
                "fn",
                rect(x, 462., 37., 22.),
                16.,
                0.35,
                &rgb(0x141414, 1.),
            );
            key.setAlignment(NSTextAlignment::Center);
        }
        label(
            mtm,
            &view,
            "Дважды нажмите Fn",
            rect(145., 473., 320., 22.),
            16.,
            0.28,
            &NSColor::whiteColor(),
        );
        label(
            mtm,
            &view,
            "Говорите после сигнала. Ещё два Fn для вставки.",
            rect(145., 450., 320., 18.),
            12.1,
            0.,
            &rgb(0xd2d2d2, 1.),
        );

        title("Микрофон", 393.);
        body("Запись только во время диктовки", 374.);
        let mic = button(MIC, "Разрешить", 377.);
        title("Универсальный доступ", 332.);
        let access_caption = body("Для двойного Fn и ввода текста", 313.);
        let access = button(ACCESS, "Разрешить", 316.);
        let granted = [383., 322.].map(|y| {
            let state = label(
                mtm,
                &view,
                "✓ Разрешено",
                rect(342., y, 134., 20.),
                13.,
                0.3,
                &NSColor::systemGreenColor(),
            );
            state.setAlignment(NSTextAlignment::Center);
            state.setHidden(true);
            state
        });
        title("Клавиша Fn / Globe", 273.);
        body("Выберите «Ничего не делать» (Do Nothing)", 254.);
        button(KEYBOARD, "Клавиатура…", 257.);

        let test = NSTextField::textFieldWithString(ns_string!(""), mtm);
        test.setFrame(rect(28., 206., WIDTH - 56., 29.));
        test.setFont(Some(&NSFont::systemFontOfSize(14.)));
        test.setEnabled(false);
        view.addSubview(&test);

        title("Сигнал готовности микрофона", 151.);
        let sound = button(SOUND, "", 146.);
        title("Последние диктовки", 116.);
        let history = label(
            mtm,
            &view,
            "",
            rect(28., 84., 294., 20.),
            13.,
            0.,
            &secondary,
        );
        history.setUsesSingleLineMode(true);
        history.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
        let older = button(OLDER, "‹", 110.);
        older.setFrame(rect(322., 110., 35., 32.));
        let newer = button(NEWER, "›", 110.);
        newer.setFrame(rect(360., 110., 35., 32.));
        let clear = button(CLEAR, "Очистить", 110.);
        clear.setFrame(rect(398., 110., 78., 32.));
        let copy = button(COPY, "Скопировать", 77.);
        let quit = button(QUIT, "Выйти", 15.);
        quit.setFrame(rect(22., 15., 86., 32.));
        label(
            mtm,
            &view,
            "FnType работает в фоне",
            rect(120., 22., 215., 18.),
            12.,
            0.,
            &secondary,
        );

        let close = button(DONE, "Позже", 15.);
        window.center();
        Self {
            window,
            subtitle,
            mic,
            access,
            access_caption,
            granted,
            close,
            test,
            history,
            older,
            newer,
            copy,
            sound,
            clear,
            quit,
        }
    }

    // Keep error details accessible without bringing the settings window
    // to the front or covering the user's editor with a line of text.
    pub fn issue(&self, message: Option<&str>) {
        let label = &self.subtitle;
        if let Some(message) = message {
            let text = NSString::from_str(message);
            label.setFrame(rect(95., 519., 380., 34.));
            label.setFont(Some(&NSFont::systemFontOfSize(12.5)));
            label.setUsesSingleLineMode(false);
            label.setMaximumNumberOfLines(2);
            label.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByWordWrapping);
            label.setTextColor(Some(&NSColor::labelColor()));
            label.setStringValue(&text);
            label.setToolTip(Some(&text));
        } else {
            label.setFrame(rect(95., 533., 368., 20.));
            label.setFont(Some(&NSFont::systemFontOfSize(14.)));
            label.setTextColor(Some(&NSColor::secondaryLabelColor()));
            label.setStringValue(ns_string!("Голосовой ввод без интернета"));
            label.setToolTip(None);
        }
    }

    pub fn copied(&self, copied: bool) {
        self.copy.setTitle(if copied {
            ns_string!("Скопировано")
        } else {
            ns_string!("Скопировать")
        });
    }

    pub fn controls(&self, sound: bool, busy: bool) {
        self.sound.setTitle(if sound {
            ns_string!("Сигнал вкл.")
        } else {
            ns_string!("Сигнал выкл.")
        });
        self.quit.setEnabled(!busy);
    }

    pub fn history(&self, entries: &std::collections::VecDeque<String>, index: usize) {
        self.older.setEnabled(index + 1 < entries.len());
        self.newer.setEnabled(index > 0);
        self.clear.setEnabled(!entries.is_empty());
        self.copy.setEnabled(!entries.is_empty());
        let value = match entries.get(index) {
            Some(text) => format!(
                "{} / {}   {}",
                index + 1,
                entries.len(),
                text.chars().take(60).collect::<String>()
            ),
            None => "До 10 текстов в памяти до сна или выхода".into(),
        };
        self.history.setStringValue(&NSString::from_str(&value));
    }

    pub fn update(&self, info: Access) {
        self.mic.setHidden(info.mic);
        self.access.setHidden(info.ax && info.tap);
        self.granted[0].setHidden(!info.mic);
        self.granted[1].setHidden(!info.ax || !info.tap);
        self.access.setTitle(if info.ax {
            ns_string!("Разрешить ввод")
        } else {
            ns_string!("Разрешить")
        });
        self.access_caption.setStringValue(if info.ax && !info.tap {
            ns_string!("Нужен доступ к мониторингу ввода")
        } else {
            ns_string!("Для двойного Fn и ввода текста")
        });
        self.test.setEnabled(info.ready());
        self.test.setPlaceholderString(Some(if info.ready() {
            ns_string!("Нажмите здесь и дважды нажмите Fn для проверки")
        } else {
            ns_string!("Разрешите доступ, чтобы проверить диктовку здесь")
        }));
        self.close.setKeyEquivalent(if info.ready() {
            ns_string!("\r")
        } else {
            ns_string!("")
        });
        self.close.setTitle(if info.ready() {
            ns_string!("Готово")
        } else {
            ns_string!("Позже")
        });
    }

    pub fn show(&self) {
        let app = NSApplication::sharedApplication(self.window.mtm());
        self.window.makeKeyAndOrderFront(None);
        app.activate();
    }

    pub fn hide(&self) {
        self.window.orderOut(None);
        NSApplication::sharedApplication(self.window.mtm()).deactivate();
    }

    pub fn clear(&self) {
        self.test.setStringValue(ns_string!(""));
    }

    pub fn begin_test(&self) -> bool {
        if !self.window.isKeyWindow() {
            return false;
        }
        self.window.makeFirstResponder(Some(&self.test)) && self.test.currentEditor().is_some()
    }

    pub fn insert_test(&self, text: &str) -> Result<()> {
        ensure!(self.window.isKeyWindow(), "Фокус изменился");
        let editor = self.test.currentEditor().context("Фокус изменился")?;
        let selected = editor.selectedRange();
        let value = NSString::from_str(text);
        editor.replaceCharactersInRange_withString(selected, &value);
        editor.setSelectedRange(NSRange::new(selected.location + value.length(), 0));
        Ok(())
    }
}
