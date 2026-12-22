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
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSButton, NSMenuItem,
    NSWindowDelegate, NSWorkspace, NSWorkspaceActiveSpaceDidChangeNotification,
    NSWorkspaceScreensDidSleepNotification, NSWorkspaceSessionDidResignActiveNotification,
    NSWorkspaceWillSleepNotification,
};
use objc2_av_foundation::AVAuthorizationStatus;
use objc2_core_graphics::CGRequestListenEventAccess;
use objc2_foundation::{NSNotification, NSObject, NSObjectProtocol};

use crate::{
    diagnostics::status,
    engine::{Engine, Session, Update},
    hotkey::{Action, Tap},
    input::{self, Target},
    permissions,
    speech::Model,
    ui::{self, Access, Hud, Menu, Preferences, Setup, Stage, action},
};

thread_local! {
    static APP: OnceCell<RefCell<App>> = const { OnceCell::new() };
}

// Complete menu tracking and event-tap callbacks before starting any work.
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

        #[unsafe(method(menuAction:))]
        fn menu_action(&self, item: &NSMenuItem) {
            let tag = item.tag();
            dispatch(0, move |app| app.command(tag));
        }

        #[unsafe(method(buttonAction:))]
        fn button_action(&self, button: &NSButton) {
            let tag = button.tag();
            dispatch(0, move |app| app.command(tag));
        }

        #[unsafe(method(suspend:))]
        fn suspend(&self, _: &NSNotification) {
            dispatch(0, |app| {
                app.active = None;
                app.last = None;
                app.hud.hide();
                app.setup.clear();
                app.update_menu();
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

struct Live {
    session: Session,
    to: Destination,
    stage: Stage,
    since: Instant,
    shown_second: Option<u64>,
    next_meter: Duration,
}

struct App {
    mtm: MainThreadMarker,
    engine: Result<Engine>,
    active: Option<Live>,
    last: Option<(Instant, String)>,
    serial: u64,
    hud_token: u64,
    prefs: Preferences,
    access: Access,
    asked_ax: bool,
    initial_poll: bool,
    tap: Option<Tap>,
    menu: Menu,
    setup: Setup,
    hud: Hud,
}

impl App {
    fn new(mtm: MainThreadMarker, delegate: &Delegate) -> Self {
        Self {
            mtm,
            active: None,
            last: None,
            serial: 0,
            hud_token: 0,
            engine: Engine::new(|event| dispatch(0, move |app| app.received(event))),
            access: Access::default(),
            prefs: Preferences::load(),
            asked_ax: false,
            initial_poll: true,
            tap: None,
            menu: Menu::new(mtm, delegate),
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
        if self
            .last
            .as_ref()
            .is_some_and(|(when, _)| when.elapsed() >= Duration::from_secs(300))
        {
            self.last = None;
            self.update_menu();
        }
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
        if !current.ready() && self.active.is_some() {
            self.cancel();
        }
        if self.initial_poll || current != self.access {
            // Give ASR a head start as soon as setup completes. The engine
            // never opens the microphone here and evicts the model when idle.
            if current.ready()
                && let Ok(engine) = &self.engine
            {
                engine.prepare(self.prefs.model);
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
            self.update_menu();
        } else if let Some(tap) = &self.tap {
            tap.set_busy(self.active.is_some());
        }
    }

    fn update_menu(&self) {
        let stage = self.active.as_ref().map_or(Stage::Idle, |live| live.stage);
        if let Some(tap) = &self.tap {
            tap.set_busy(stage != Stage::Idle);
        }
        self.menu.update(
            self.mtm,
            self.access,
            stage,
            self.prefs,
            self.last.is_some(),
        );
    }

    fn command(&mut self, tag: isize) {
        use action::*;
        match tag {
            TOGGLE => {
                status("menu toggle");
                self.toggle()
            }
            CANCEL => self.cancel(),
            COPY => {
                if let Some((_, text)) = &self.last {
                    if input::copy(text).is_ok() {
                        self.notice("Текст скопирован", 1400);
                    } else {
                        self.notice("Не удалось скопировать текст", 2600);
                    }
                }
            }
            PAUSE | CLIPBOARD | PREVIEW | MODEL..=LAST_MODEL if self.active.is_none() => {
                match tag {
                    PAUSE => self.prefs.pause = !self.prefs.pause,
                    CLIPBOARD => self.prefs.clipboard = !self.prefs.clipboard,
                    PREVIEW => self.prefs.preview = !self.prefs.preview,
                    _ => {
                        self.prefs.model = Model::ALL[(tag - MODEL) as usize];
                        if self.access.ready()
                            && let Ok(engine) = &self.engine
                        {
                            engine.prepare(self.prefs.model);
                        }
                    }
                }
                self.prefs.save();
                self.update_menu();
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
            QUIT => {
                self.active = None;
                NSApplication::sharedApplication(self.mtm).terminate(None);
            }
            _ => {}
        }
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
                self.hud.processing();
                self.update_menu();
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
            self.notice(&err.to_string(), 2500);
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
        let session = engine.start(id, self.prefs.model, self.prefs.pause, self.prefs.preview)?;
        self.active = Some(Live {
            session,
            to,
            stage: Stage::Starting,
            since: Instant::now(),
            shown_second: None,
            next_meter: Duration::ZERO,
        });
        self.hud_token += 1;
        status("starting");
        self.hud.start();
        self.update_menu();
        self.animate(id);
        Ok(())
    }

    fn animate(&mut self, id: u64) {
        let Some(live) = self.active.as_mut().filter(|l| l.session.id == id) else {
            return;
        };
        let elapsed = live.since.elapsed();
        let mut delay = 50;
        match live.stage {
            Stage::Listening => {
                let sec = elapsed.as_secs();
                if live.shown_second != Some(sec) {
                    self.hud.listening(sec);
                    live.shown_second = Some(sec);
                }
                if elapsed >= live.next_meter {
                    // level() drains the last audio peak. Share the result.
                    let wave = self.hud.meter(live.session.meter.level());
                    self.menu.meter(self.mtm, Some(wave));
                    live.next_meter = elapsed + Duration::from_millis(45);
                }
                if self.hud.animate_words() {
                    delay = 16;
                }
            }
            Stage::Starting => {}
            Stage::Processing | Stage::Idle => return,
        }
        dispatch(delay, move |app| app.animate(id));
    }

    fn cancel(&mut self) {
        if self.active.take().is_some() {
            status("cancelled");
            self.notice("Отменено", 900);
            self.update_menu();
        }
    }

    fn received(&mut self, update: Update) {
        let id = match &update {
            Update::Listening(id)
            | Update::Partial(id, _)
            | Update::Processing(id)
            | Update::Finished(id, _) => *id,
        };
        // Discard late completions after Esc, sleep, or the next dictation.
        let Some(live) = self.active.as_mut().filter(|l| l.session.id == id) else {
            return;
        };
        match update {
            Update::Listening(_) if live.stage == Stage::Starting => {
                status("listening");
                live.stage = Stage::Listening;
                live.since = Instant::now();
                self.hud.listening(0);
            }
            Update::Partial(_, text) if live.stage == Stage::Listening => {
                self.hud.transcript(&text);
                return;
            }
            Update::Processing(_) => {
                status("processing");
                live.stage = Stage::Processing;
                live.since = Instant::now();
                self.hud.processing();
            }
            Update::Finished(_, result) => {
                let live = self.active.take().unwrap();
                status(match &result {
                    Err(_) => "capture or transcription failed",
                    Ok(text) if text.is_empty() => "no speech",
                    Ok(_) => "speech recognized",
                });
                match result {
                    Err(err) => self.notice(&err.to_string(), 3000),
                    Ok(text) if text.is_empty() => self.notice("Не слышно речи", 1800),
                    Ok(text) => {
                        let inserted = match live.to {
                            Destination::LocalTest => self.setup.insert_test(&text),
                            Destination::External(target) => {
                                target.insert(&text, self.prefs.clipboard)
                            }
                        };
                        status(if inserted.is_ok() {
                            "input delivered"
                        } else {
                            "input skipped"
                        });
                        self.last = Some((Instant::now(), text));
                        if let Err(err) = inserted {
                            self.notice(&format!("{err} · Скопируйте текст из меню FnType"), 4400);
                        } else {
                            self.hud.hide();
                        }
                    }
                }
            }
            _ => {}
        }
        self.update_menu();
    }

    fn notice(&mut self, text: &str, ms: u64) {
        if self.active.is_some() {
            return;
        }
        self.hud_token += 1;
        let token = self.hud_token;
        self.hud.show(text);
        dispatch(ms, move |app| {
            if token == app.hud_token {
                app.hud.hide();
            }
        });
    }
}
