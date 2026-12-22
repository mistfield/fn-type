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
    mic: Retained<NSButton>,
    access: Retained<NSButton>,
    access_caption: Retained<NSTextField>,
    granted: [Retained<NSTextField>; 2],
    close: Retained<NSButton>,
    test: Retained<NSTextField>,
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
            rect(94., 430., 330., 33.),
            26.,
            0.39,
            &primary,
        );
        label(
            mtm,
            &view,
            "Голосовой ввод без интернета",
            rect(95., 407., 368., 20.),
            14.,
            0.,
            &secondary,
        );
        for x in [46., 89.] {
            let key = label(
                mtm,
                &view,
                "fn",
                rect(x, 336., 37., 22.),
                16.,
                0.35,
                &rgb(0x133730, 1.),
            );
            key.setAlignment(NSTextAlignment::Center);
        }
        label(
            mtm,
            &view,
            "Нажмите дважды и говорите",
            rect(145., 347., 320., 22.),
            16.,
            0.28,
            &NSColor::whiteColor(),
        );
        label(
            mtm,
            &view,
            "Ещё два нажатия вставят текст. Esc для отмены.",
            rect(145., 324., 320., 18.),
            12.1,
            0.,
            &rgb(0xc5dfdb, 1.),
        );

        title("Микрофон", 267.);
        body("Запись только во время диктовки", 248.);
        let mic = button(MIC, "Разрешить", 251.);
        title("Универсальный доступ", 206.);
        let access_caption = body("Для двойного Fn и ввода текста", 187.);
        let access = button(ACCESS, "Разрешить", 190.);
        let granted = [257., 196.].map(|y| {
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
        title("Клавиша Fn / Globe", 147.);
        body("Выберите «Ничего не делать» (Do Nothing)", 128.);
        button(KEYBOARD, "Клавиатура…", 131.);

        let test = NSTextField::textFieldWithString(ns_string!(""), mtm);
        test.setFrame(rect(28., 80., WIDTH - 56., 29.));
        test.setFont(Some(&NSFont::systemFontOfSize(14.)));
        test.setEnabled(false);
        view.addSubview(&test);

        body("FnType останется в строке меню", 22.);
        let close = button(DONE, "Позже", 15.);
        window.center();
        Self {
            window,
            mic,
            access,
            access_caption,
            granted,
            close,
            test,
        }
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
