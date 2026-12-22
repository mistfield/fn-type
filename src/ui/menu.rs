use block2::RcBlock;
use objc2::{
    MainThreadMarker, MainThreadOnly,
    rc::Retained,
    runtime::{AnyObject, Bool},
    sel,
};
use objc2_app_kit::{
    NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{NSRect, NSSize, NSString, NSUserDefaults, ns_string};
use std::cell::Cell;

use super::{
    Access, Stage,
    action::*,
    art::{draw_status, status_heights},
};
use crate::speech::{Language, Model};

#[derive(Clone, Copy)]
pub struct Preferences {
    pub model: Model,
    pub preview: bool,
    pub pause: bool,
    pub clipboard: bool,
}

impl Preferences {
    pub fn load() -> Self {
        let defaults = NSUserDefaults::standardUserDefaults();
        Self {
            model: defaults
                .stringForKey(ns_string!("SpeechModel"))
                .and_then(|s| Model::parse(&s.to_string()))
                .or_else(|| {
                    defaults
                        .stringForKey(ns_string!("SpeechLanguage"))
                        .and_then(|s| Language::parse(&s.to_string()))
                        .filter(|lang| *lang != Language::Russian)
                        .map(Model::Whisper)
                })
                .unwrap_or_default(),
            preview: !defaults.boolForKey(ns_string!("HideDraft")),
            pause: defaults.boolForKey(ns_string!("StopAfterPause")),
            clipboard: defaults.boolForKey(ns_string!("PasteWithClipboard")),
        }
    }
    pub fn save(self) {
        let defaults = NSUserDefaults::standardUserDefaults();
        let code = NSString::from_str(self.model.code());
        // SAFETY: NSString is a valid property list value.
        unsafe { defaults.setObject_forKey(Some(&code), ns_string!("SpeechModel")) };
        defaults.setBool_forKey(!self.preview, ns_string!("HideDraft"));
        defaults.setBool_forKey(self.pause, ns_string!("StopAfterPause"));
        defaults.setBool_forKey(self.clipboard, ns_string!("PasteWithClipboard"));
    }
}

pub struct Menu {
    item: Retained<NSStatusItem>,
    bars: Cell<Option<[u8; 5]>>,
    toggle: Retained<NSMenuItem>,
    cancel: Retained<NSMenuItem>,
    copy: Retained<NSMenuItem>,
    model: Retained<NSMenuItem>,
    models: [Retained<NSMenuItem>; Model::ALL.len()],
    preview: Retained<NSMenuItem>,
    pause: Retained<NSMenuItem>,
    clipboard: Retained<NSMenuItem>,
}

fn symbol(name: &str) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(name),
        Some(ns_string!("FnType")),
    )
}

fn entry(
    menu: &NSMenu,
    target: &AnyObject,
    tag: isize,
    title: &str,
    icon: &str,
) -> Retained<NSMenuItem> {
    // SAFETY: target is the app delegate, which implements menuAction: and is
    // kept alive until NSApplication.run returns.
    let item = unsafe {
        let item = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(menu.mtm()),
            &NSString::from_str(title),
            Some(sel!(menuAction:)),
            ns_string!(""),
        );
        item.setTarget(Some(target));
        item
    };
    item.setTag(tag);
    if !icon.is_empty() {
        item.setImage(symbol(icon).as_deref());
    }
    menu.addItem(&item);
    item
}

const MODELS: [&str; Model::ALL.len()] = [
    "GigaAM v4 · Русский и английский",
    "Whisper · Русский",
    "Whisper · English",
    "Whisper · Автоопределение",
];

impl Menu {
    pub fn new(mtm: MainThreadMarker, target: &AnyObject) -> Self {
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        let add = |tag, title, icon| entry(&menu, target, tag, title, icon);
        let separator = || menu.addItem(&NSMenuItem::separatorItem(mtm));
        let toggle = add(TOGGLE, "Начать диктовку", "mic");
        let cancel = add(CANCEL, "Отменить запись    Esc", "xmark.circle");
        let copy = add(COPY, "Скопировать последний текст", "doc.on.doc");
        separator();
        let model = add(0, "Модель", "waveform");
        let submenu = NSMenu::new(mtm);
        submenu.setAutoenablesItems(false);
        let models =
            std::array::from_fn(|i| entry(&submenu, target, MODEL + i as isize, MODELS[i], ""));
        model.setSubmenu(Some(&submenu));
        let preview = add(PREVIEW, "Показывать текст во время диктовки", "");
        preview.setToolTip(Some(ns_string!(
            "GigaAM показывает черновик на панели. В поле попадёт только итоговый текст."
        )));
        let pause = add(PAUSE, "Остановить после 2 с тишины", "");
        let clipboard = add(CLIPBOARD, "Вставлять через буфер (⌘V)", "");
        clipboard.setToolTip(Some(ns_string!(
            "Для несовместимых редакторов. Расшифровка заменит содержимое буфера обмена."
        )));
        separator();
        add(SETUP, "Настройка и проверка…", "slider.horizontal.3");
        add(QUIT, "Завершить FnType", "power");
        item.setMenu(Some(&menu));
        Self {
            item,
            bars: Cell::new(None),
            toggle,
            cancel,
            copy,
            model,
            models,
            preview,
            pause,
            clipboard,
        }
    }

    pub fn meter(&self, mtm: MainThreadMarker, wave: Option<[f32; 9]>) {
        let bars = status_heights(wave);
        if self.bars.get() == Some(bars) {
            return;
        }
        if let Some(button) = self.item.button(mtm) {
            // The drawing handler can outlive this frame. Only capture values.
            let painter = RcBlock::new(move |rect: NSRect| {
                draw_status(rect, bars);
                Bool::YES
            });
            let image = NSImage::imageWithSize_flipped_drawingHandler(
                NSSize::new(21., 18.),
                false,
                &painter,
            );
            image.setTemplate(true);
            image.setAccessibilityDescription(Some(ns_string!("FnType")));
            button.setImage(Some(&image));
            self.bars.set(Some(bars));
        }
    }

    pub fn update(
        &self,
        mtm: MainThreadMarker,
        access: Access,
        stage: Stage,
        prefs: Preferences,
        recent: bool,
    ) {
        let (title, button) = match stage {
            Stage::Idle if !access.ready() => ("Настроить диктовку…", "gearshape"),
            Stage::Idle => ("Начать диктовку    fn fn", "mic"),
            Stage::Starting => ("Включаю микрофон…", "mic"),
            Stage::Listening => ("Завершить и вставить    fn fn", "stop.fill"),
            Stage::Processing => ("Распознаю речь…", "waveform"),
        };
        if let Some(b) = self.item.button(mtm) {
            if stage == Stage::Idle && !access.ready() {
                self.bars.set(None);
                b.setImage(symbol("waveform.badge.exclamationmark").as_deref());
            } else {
                self.meter(mtm, (stage == Stage::Listening).then_some([0.; 9]));
            }
            b.setToolTip(Some(&NSString::from_str(&format!(
                "FnType {} · {title}",
                env!("CARGO_PKG_VERSION")
            ))));
        }
        self.toggle.setTitle(&NSString::from_str(title));
        self.toggle.setImage(symbol(button).as_deref());
        self.toggle
            .setEnabled(matches!(stage, Stage::Idle | Stage::Listening));
        self.cancel.setHidden(stage == Stage::Idle);
        self.copy.setEnabled(recent);
        for (i, item) in self.models.iter().enumerate() {
            let selected = prefs.model == Model::ALL[i];
            item.setState(isize::from(selected));
            if selected {
                self.model
                    .setTitle(&NSString::from_str(&format!("Модель · {}", MODELS[i])));
            }
        }
        for entry in [&self.pause, &self.clipboard, &self.model] {
            entry.setEnabled(stage == Stage::Idle);
        }
        self.preview
            .setEnabled(stage == Stage::Idle && prefs.model == Model::GigaAm);
        self.preview
            .setState(isize::from(prefs.preview && prefs.model == Model::GigaAm));
        self.pause.setState(isize::from(prefs.pause));
        self.clipboard.setState(isize::from(prefs.clipboard));
    }
}
