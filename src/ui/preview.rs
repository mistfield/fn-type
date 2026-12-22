//! Render our own views into memory. No Screen Recording permission or screen capture.
use anyhow::{Context, Result};
use objc2::{MainThreadMarker, MainThreadOnly, runtime::AnyObject};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSBackingStoreType, NSBitmapImageFileType, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::NSDictionary;
use std::path::Path;

use super::{
    Access, Hud, Setup,
    art::{Art, Surface, status_heights},
    rect,
};

fn save(view: &NSView, file: &Path) -> Result<()> {
    let bounds = view.bounds();
    let bitmap = view
        .bitmapImageRepForCachingDisplayInRect(bounds)
        .context("NSBitmapImageRep")?;
    view.cacheDisplayInRect_toBitmapImageRep(bounds, &bitmap);
    // SAFETY: no optional encoder properties.
    let png = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }
    .context("PNG")?;
    std::fs::write(file, png.to_vec())?;
    Ok(())
}

pub fn render(mtm: MainThreadMarker, delegate: &AnyObject, dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let frame = rect(0., 0., 1024., 1024.);
    let window = unsafe {
        let win = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            frame,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        );
        win.setReleasedWhenClosed(false);
        win
    };
    window.setOpaque(false);
    window.setBackgroundColor(Some(&objc2_app_kit::NSColor::clearColor()));
    let icon = Surface::create(mtm, frame, Art::Icon);
    window.setContentView(Some(&icon));
    save(&icon, &dir.join("icon.png"))?;
    let setup = Setup::new(mtm, delegate);
    for (name, appearance, ready) in [
        ("setup.png", unsafe { NSAppearanceNameAqua }, false),
        ("ready.png", unsafe { NSAppearanceNameDarkAqua }, true),
    ] {
        setup
            .window
            .setAppearance(NSAppearance::appearanceNamed(appearance).as_deref());
        setup.update(Access {
            mic: ready,
            ax: ready,
            tap: ready,
        });
        let view = setup.window.contentView().context("Missing view")?;
        view.layoutSubtreeIfNeeded();
        save(&view, &dir.join(name))?;
    }
    let mut hud = Hud::new(mtm);
    hud.compact();
    save(&hud.surface, &dir.join("starting.png"))?;
    hud.listening(0);
    save(&hud.surface, &dir.join("silent-panel.png"))?;
    hud.listening(8);
    let mut wave = [0.; 9];
    for level in [0.52, 0.92, 0.77, 0.55, 0.98, 0.44, 0.73, 0.95, 0.56] {
        wave = hud.meter(level);
    }
    save(&hud.surface, &dir.join("listening.png"))?;
    hud.transcript("Давай");
    save(&hud.surface, &dir.join("draft-short.png"))?;
    hud.transcript("Давай попробуем");
    hud.finish_slide();
    hud.listening(9);
    save(&hud.surface, &dir.join("draft.png"))?;
    hud.transcript("Давай попробуем ещё");
    hud.surface.caption().seek(0.22);
    save(&hud.surface, &dir.join("slide.png"))?;
    hud.processing();
    save(&hud.surface, &dir.join("finalizing.png"))?;
    hud.transcript("Продолжаю переключаться");
    hud.finish_slide();
    save(&hud.surface, &dir.join("long.png"))?;
    hud.layout("Отменено");
    save(&hud.surface, &dir.join("cancelled.png"))?;
    for (name, levels) in [
        ("idle.png", None),
        ("silent.png", Some([0.; 9])),
        ("speaking.png", Some(wave)),
    ] {
        let view = Surface::create(
            mtm,
            rect(0., 0., 21., 18.),
            Art::Status(status_heights(levels)),
        );
        window.setContentSize(view.frame().size);
        window.setContentView(Some(&view));
        save(&view, &dir.join(name))?;
    }
    Ok(())
}
