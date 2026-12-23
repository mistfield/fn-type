use std::cell::{OnceCell, RefCell};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::{
    MainThreadMarker, MainThreadOnly, define_class,
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
    sel,
};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSButton, NSSound,
    NSWindowDelegate, NSWorkspace, NSWorkspaceActiveSpaceDidChangeNotification,
    NSWorkspaceScreensDidSleepNotification, NSWorkspaceSessionDidResignActiveNotification,
    NSWorkspaceWillSleepNotification,
};
use objc2_av_foundation::AVAuthorizationStatus;
use objc2_core_graphics::CGRequestListenEventAccess;
use objc2_foundation::{
    NSActivityOptions, NSNotification, NSObject, NSObjectProtocol, NSProcessInfo, NSUserDefaults,
    ns_string,
};

use crate::{
    diagnostics::status,
    engine::{Engine, Session, Transcript, Update},
    hotkey::{Action, Tap},
    input::{self, Target},
    permissions,
    ui::{self, Access, Hud, Setup, Stage, action},
};

thread_local! {
    static APP: OnceCell<RefCell<App>> = const { OnceCell::new() };
}

// Finish AppKit and event-tap callbacks before changing application state.
// Only values like a session number or the transcript cross a thread boundary.
fn dispatch(delay_ms: u64, f: impl FnOnce(&mut App) + Send + 'static) {
    let task = move || {
        APP.with(|cell| {
            if let Some(app) = cell.get() {
                f(&mut app.borrow_mut());
            }
        })
    };
    if delay_ms == 0 {
        DispatchQueue::main().exec_async(task);
    } else {
        let when = DispatchTime::try_from(Duration::from_millis(delay_ms)).unwrap();
        DispatchQueue::main()
            .after(when, task)
            .expect("Invalid dispatch delay");
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn launched(&self, _: &NSNotification) {
            let app = App::new(self.mtm(), self);
            app.setup.window.setDelegate(Some(ProtocolObject::from_ref(self)));
            APP.with(|cell| { let _ = cell.set(RefCell::new(app)); });
            // SAFETY: this delegate remains alive for the application lifetime,
            // and both notification handlers take an NSNotification.
            unsafe {
                for event in [NSWorkspaceWillSleepNotification, NSWorkspaceScreensDidSleepNotification,
                    NSWorkspaceSessionDidResignActiveNotification] {
                    NSWorkspace::sharedWorkspace().notificationCenter()
                        .addObserver_selector_name_object(self, sel!(suspend:), Some(event), None);
                }
                NSWorkspace::sharedWorkspace().notificationCenter()
                    .addObserver_selector_name_object(self, sel!(spaceChanged:),
                        Some(NSWorkspaceActiveSpaceDidChangeNotification), None);
            }
            dispatch(0, |app| {
                app.poll();
                if !app.access.ready() { app.setup.show(); }
            });
        }

        #[unsafe(method(applicationDidChangeScreenParameters:))]
        fn screens_changed(&self, _: &NSNotification) {
            dispatch(0, App::reanchor);
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _: &NSApplication, _: bool) -> bool {
            dispatch(0, |app| app.command(action::SETUP));
            false
        }
    }

    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowWillClose:))]
        fn closed(&self, _: &NSNotification) {
            dispatch(0, |app| app.finish_setup());
        }
    }

    impl Delegate {
        #[unsafe(method(spaceChanged:))]
        fn space_changed(&self, _: &NSNotification) {
            dispatch(0, App::reanchor);
            // A full-screen transition may finish ordering its windows later.
            dispatch(300, App::reanchor);
        }

        #[unsafe(method(buttonAction:))]
        fn button_action(&self, button: &NSButton) {
            let tag = button.tag();
            dispatch(0, move |app| app.command(tag));
        }

        #[unsafe(method(suspend:))]
        fn suspend(&self, _: &NSNotification) {
            dispatch(0, |app| {
                app.hud_token+=1;
                app.active = None;
                app.history.clear();
                app.hud.hide();
                app.setup.clear();
                app.setup.issue(None);
                app.update_controls();
            });
        }
    }
);

pub enum Mode<'a> {
    Live,
    Preview(&'a Path),
    VerifyField(&'a str),
}

pub fn run(mode: Mode<'_>) -> Result<()> {
    let mtm = MainThreadMarker::new().context("FnType должен запускаться в основном потоке")?;
    autoreleasepool(|_| {
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let delegate: Retained<Delegate> = unsafe { objc2::msg_send![Delegate::alloc(mtm), init] };
        match mode {
            Mode::Preview(path) => {
                app.finishLaunching();
                return ui::preview::render(mtm, &delegate, path);
            }
            Mode::VerifyField(text) => {
                app.finishLaunching();
                let setup = Setup::new(mtm, &delegate);
                return input::verify_editor(&setup.window, text);
            }
            Mode::Live => {}
        }
        app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        app.run();
        Ok(())
    })
}

enum Destination {
    LocalTest,
    External(Target),
}

struct WakeGuard(Retained<ProtocolObject<dyn NSObjectProtocol>>);
impl WakeGuard {
    fn new() -> Self {
        Self(
            NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                NSActivityOptions::IdleDisplaySleepDisabled
                    | NSActivityOptions::IdleSystemSleepDisabled,
                ns_string!("FnType записывает диктовку"),
            ),
        )
    }
}
impl Drop for WakeGuard {
    fn drop(&mut self) {
        // SAFETY: this token was acquired once in new and is released once.
        unsafe { NSProcessInfo::processInfo().endActivity(&self.0) };
    }
}

#[derive(Default)]
struct History {
    entries: std::collections::VecDeque<String>,
    index: usize,
}
impl History {
    fn push(&mut self, text: String) {
        self.entries.push_front(text);
        self.entries.truncate(10);
        self.index = 0;
    }
    fn clear(&mut self) {
        *self = Self::default();
    }
    fn older(&mut self) {
        self.index = (self.index + 1).min(self.entries.len().saturating_sub(1));
    }
    fn newer(&mut self) {
        self.index = self.index.saturating_sub(1);
    }
    fn current(&self) -> Option<&str> {
        self.entries.get(self.index).map(String::as_str)
    }
}

struct Live {
    _awake: WakeGuard,
    interrupted: bool,
    session: Session,
    to: Destination,
    stage: Stage,
    since: Instant,
}

struct App {
    mtm: MainThreadMarker,
    engine: Result<Engine>,
    active: Option<Live>,
    history: History,
    serial: u64,
    hud_token: u64,
    sound: bool,
    access: Access,
    asked_ax: bool,
    initial_poll: bool,
    tap: Option<Tap>,

    setup: Setup,
    hud: Hud,
}

impl App {
    fn new(mtm: MainThreadMarker, delegate: &Delegate) -> Self {
        Self {
            mtm,
            active: None,
            history: History::default(),
            serial: 0,
            hud_token: 0,
            engine: Engine::new(|event| dispatch(0, move |app| app.received(event))),
            access: Access::default(),
            sound: !NSUserDefaults::standardUserDefaults().boolForKey(ns_string!("MuteReady")),
            asked_ax: false,
            initial_poll: true,
            tap: None,

            setup: Setup::new(mtm, delegate),
            hud: Hud::new(mtm),
        }
    }

    fn reanchor(&mut self) {
        if self.active.is_some() {
            self.hud.reanchor();
        }
    }

    fn poll(&mut self) {
        self.refresh_access();
        let delay = if self.setup.window.isVisible() {
            1000
        } else {
            5000
        };
        dispatch(delay, Self::poll);
    }

    fn refresh_access(&mut self) {
        let ax = permissions::trusted();
        if !ax {
            self.tap = None;
        } else if !self.tap.as_ref().is_some_and(Tap::refresh) {
            self.tap = Tap::attach(self.mtm, |cmd| {
                dispatch(0, move |app| match cmd {
                    Action::Toggle => {
                        status("double Fn");
                        app.toggle()
                    }
                    Action::Cancel => app.cancel(),
                    Action::Disabled => app.refresh_access(),
                })
            });
        }
        let mic = permissions::microphone() == AVAuthorizationStatus::Authorized;
        let current = Access {
            mic,
            ax,
            tap: self.tap.is_some(),
        };
        if !current.ready()
            && let Some(live) = self.active.as_mut()
            && live.stage != Stage::Processing
        {
            live.interrupted = true;
            live.session.stop();
            live.stage = Stage::Processing;
            self.warn("Доступ потерян. Сохраняю доступный текст.");
            self.alert();
        }
        if self.initial_poll || current != self.access {
            // Give ASR a head start as soon as setup completes. The engine
            // never opens the microphone here and evicts the model when idle.
            if current.ready()
                && let Ok(engine) = &self.engine
            {
                engine.prepare();
            }
            status(if mic {
                "microphone allowed"
            } else {
                "microphone not allowed"
            });
            status(if ax {
                "accessibility allowed"
            } else {
                "accessibility not allowed"
            });
            status(if current.tap {
                "keyboard ready"
            } else {
                "keyboard unavailable"
            });
            self.initial_poll = false;
            self.access = current;
            self.setup.update(current);
            self.update_controls();
        } else if let Some(tap) = &self.tap {
            tap.set_busy(self.active.is_some());
        }
    }

    fn update_controls(&self) {
        if let Some(tap) = &self.tap {
            tap.set_busy(self.active.is_some());
        }
        self.setup.controls(self.sound, self.active.is_some());
        self.setup
            .history(&self.history.entries, self.history.index);
    }

    fn alert(&self) {
        if let Some(sound) = NSSound::soundNamed(ns_string!("Basso")) {
            sound.setVolume(0.7);
            sound.play();
        }
    }

    fn command(&mut self, tag: isize) {
        use action::*;
        match tag {
            COPY => {
                if let Some(text) = self.history.current() {
                    if input::copy(text).is_ok() {
                        self.setup.copied(true);
                        dispatch(1200, |app| app.setup.copied(false));
                    } else {
                        self.setup.copied(false);
                        self.setup.issue(Some("Не удалось скопировать текст."));
                    }
                }
            }
            OLDER => self.history.older(),
            NEWER => self.history.newer(),
            CLEAR => self.history.clear(),
            SOUND => {
                self.sound = !self.sound;
                NSUserDefaults::standardUserDefaults()
                    .setBool_forKey(!self.sound, ns_string!("MuteReady"));
            }
            SETUP if self.active.is_none() => {
                self.refresh_access();
                self.setup.show();
            }
            MIC => permissions::request_microphone(),
            ACCESS if self.access.ax => {
                if !CGRequestListenEventAccess() {
                    permissions::open("preference.security?Privacy_ListenEvent");
                }
            }
            ACCESS if !self.asked_ax => {
                self.asked_ax = true;
                permissions::request_accessibility();
            }
            ACCESS => permissions::open("preference.security?Privacy_Accessibility"),
            KEYBOARD => permissions::open("Keyboard-Settings.extension"),
            DONE => {
                self.finish_setup();
                self.setup.hide();
            }
            QUIT if self.active.is_none() => {
                NSApplication::sharedApplication(self.mtm).terminate(None);
            }
            _ => {}
        }
        self.update_controls();
    }

    fn finish_setup(&mut self) {
        if self
            .active
            .as_ref()
            .is_some_and(|live| matches!(live.to, Destination::LocalTest))
        {
            self.cancel();
        }
        self.setup.clear();
    }

    fn toggle(&mut self) {
        if let Some(live) = &mut self.active {
            if matches!(live.stage, Stage::Starting | Stage::Listening) {
                live.session.stop();
                live.stage = Stage::Processing;
                live.since = Instant::now();
                self.hud.processing(0.);
                self.update_controls();
            }
            return;
        }
        self.refresh_access();
        if !self.access.ready() {
            self.setup.show();
            return;
        }
        if let Err(err) = self.begin() {
            status("start failed");
            self.warn(&err.to_string());
        }
    }

    fn begin(&mut self) -> Result<()> {
        let to = if self.setup.begin_test() {
            Destination::LocalTest
        } else {
            Destination::External(Target::capture()?)
        };
        self.serial += 1;
        let id = self.serial;
        let engine = self.engine.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?;
        let session = engine.start(id)?;
        self.active = Some(Live {
            session,
            to,
            stage: Stage::Starting,
            since: Instant::now(),
            _awake: WakeGuard::new(),
            interrupted: false,
        });
        self.hud_token += 1;
        status("starting");
        let transition = self.hud.start();
        self.move_panel(self.hud_token, transition, Instant::now());
        self.update_controls();
        self.animate(id);
        Ok(())
    }

    fn animate(&mut self, id: u64) {
        let Some(live) = self.active.as_mut().filter(|l| l.session.id == id) else {
            return;
        };
        match live.stage {
            Stage::Listening => {
                self.hud.meter(live.session.meter.level());
            }
            Stage::Starting => {}
            Stage::Processing if live.interrupted => return,
            Stage::Processing => self.hud.processing(live.since.elapsed().as_secs_f64()),
        }
        let delay = if live.stage == Stage::Processing {
            16
        } else {
            33
        };
        dispatch(delay, move |app| app.animate(id));
    }

    fn cancel(&mut self) {
        if self.active.take().is_some() {
            status("cancelled");
            self.dismiss(self.hud_token);
            self.update_controls();
        }
    }

    fn received(&mut self, update: Update) {
        let id = match &update {
            Update::Listening(id) | Update::Interrupted(id) | Update::Finished(id, _) => *id,
        };
        // Discard late completions after Esc, sleep, or the next dictation.
        let Some(live) = self.active.as_mut().filter(|l| l.session.id == id) else {
            return;
        };
        match update {
            Update::Listening(_) if live.stage == Stage::Starting => {
                status("listening");
                live.stage = Stage::Listening;
                self.hud.meter(0.);
                if self.sound
                    && let Some(sound) = NSSound::soundNamed(ns_string!("Tink"))
                {
                    sound.setVolume(0.35);
                    sound.play();
                }
            }
            Update::Interrupted(_) => {
                live.stage = Stage::Processing;
                live.interrupted = true;
                self.alert();
                self.warn("Запись прервана. Сохраняю доступный текст.");
            }
            Update::Finished(_, result) => {
                let live = self.active.take().unwrap();
                match result {
                    Err(err) => {
                        status("capture or transcription failed");
                        if !live.interrupted {
                            self.alert();
                        }
                        self.warn(&err.to_string());
                    }
                    Ok(output) => self.deliver(live, output),
                }
            }
            _ => {}
        }
        self.update_controls();
    }

    fn deliver(&mut self, live: Live, output: Transcript) {
        let incomplete = live.interrupted || output.incomplete;
        if incomplete && !live.interrupted {
            self.alert();
        }
        let Some(text) = input::dictation(&output.text) else {
            if incomplete {
                self.warn("Запись прервана. Сохранить текст не удалось.");
            } else {
                // Reverse immediately even if the second pair arrived mid-opening.
                self.dismiss(self.hud_token);
            }
            return;
        };
        let copied = input::copy(&text);
        let delivery = match copied {
            Ok(_) if incomplete => Some("Запись неполная · текст в буфере".to_owned()),
            Ok(change) => {
                let inserted = match live.to {
                    Destination::LocalTest => self.setup.insert_test(&text),
                    Destination::External(target) => target.paste(change),
                };
                inserted
                    .err()
                    .map(|err| format!("{err} · текст в истории FnType"))
            }
            Err(_) => Some("Ошибка буфера · текст в истории FnType".to_owned()),
        };
        self.history.push(text);
        if let Some(message) = delivery {
            self.warn(&message);
        } else {
            status("input delivered");
            self.setup.issue(None);
            // Paste immediately. Only the visual sweep may outlive the session.
            self.finish_sweep(self.hud_token, live.since);
        }
    }

    fn finish_sweep(&mut self, token: u64, start: Instant) {
        if token != self.hud_token || self.active.is_some() {
            return;
        }
        let elapsed = start.elapsed().as_secs_f64();
        if elapsed >= ui::SWEEP {
            self.dismiss(token);
        } else {
            self.hud.processing(elapsed);
            dispatch(16, move |app| app.finish_sweep(token, start));
        }
    }

    fn move_panel(&mut self, token: u64, transition: ui::Transition, start: Instant) {
        if token != self.hud_token {
            return;
        }
        if self.hud.step(transition, start.elapsed().as_secs_f64()) {
            dispatch(16, move |app| app.move_panel(token, transition, start));
        }
    }

    fn dismiss(&mut self, token: u64) {
        if token == self.hud_token && self.active.is_none() {
            self.hud_token += 1;
            self.move_panel(self.hud_token, self.hud.transition(false), Instant::now());
        }
    }

    fn warn(&mut self, text: &str) {
        self.setup.issue(Some(text));
        self.hud_token += 1;
        let token = self.hud_token;
        let transition = self.hud.start();
        self.hud.warning();
        self.move_panel(token, transition, Instant::now());
        if self.active.is_none() {
            dispatch(2500, move |app| app.dismiss(token));
        }
    }
}

#[test]
fn recent_dictations_are_independent_and_clearable() {
    let mut history = History::default();
    history.older();
    assert_eq!(history.current(), None);
    for n in 1..=11 {
        history.push(n.to_string());
    }
    history.older();
    assert_eq!(history.current(), Some("10"));
    history.newer();
    assert_eq!(history.current(), Some("11"));
    for _ in 0..15 {
        history.older();
    }
    assert_eq!(history.current(), Some("2"));
    history.push("новая".into());
    assert_eq!(history.current(), Some("новая"));
    history.clear();
    assert_eq!(history.current(), None);
}
