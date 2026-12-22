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
    art::{Art, Surface},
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
    hud.layout("Слушаю    0:08");
    hud.wait(0.3);
    save(&hud.surface, &dir.join("listening.png"))?;
    hud.transcript("Привет! Давай проверим голосовой ввод.");
    save(&hud.surface, &dir.join("draft-short.png"))?;
    hud.transcript("Привет! Давай проверим голосовой ввод. Теперь я вижу слова, пока говорю");
    hud.listening(9);
    save(&hud.surface, &dir.join("draft.png"))?;
    hud.processing();
    save(&hud.surface, &dir.join("finalizing.png"))?;
    hud.layout("Готово");
    save(&hud.surface, &dir.join("done.png"))?;
    Ok(())
}
