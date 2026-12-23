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
    Access, Hud, Setup, Transition,
    art::{Art, Design, Surface},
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
        setup.controls(true, false);
        setup.history(
            &if ready {
                [
                    "Запланируй на завтра встречу с командой".into(),
                    "Доброе утро".into(),
                ]
                .into()
            } else {
                Default::default()
            },
            0,
        );
        let view = setup.window.contentView().context("Missing view")?;
        view.layoutSubtreeIfNeeded();
        save(&view, &dir.join(name))?;
        if ready {
            setup.issue(Some(
                "Фокус изменился. Последний текст можно скопировать из истории FnType.",
            ));
            view.layoutSubtreeIfNeeded();
            save(&view, &dir.join("issue.png"))?;
            setup.issue(None);
        }
    }
    let levels = std::env::var_os("FNTYPE_DEMO_WAV")
        .map(|path| crate::audio::demo_levels(Path::new(&path)))
        .transpose()?;
    let mut hud = Hud::new(mtm);
    let light = NSAppearance::appearanceNamed(unsafe { NSAppearanceNameAqua }).context("Aqua")?;
    let dark =
        NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }).context("Dark Aqua")?;
    for (name, appearance, expected) in [
        ("pearl", &light, Design::Pearl),
        ("dusk", &dark, Design::Dusk),
    ] {
        hud.surface.setAppearance(Some(appearance));
        anyhow::ensure!(hud.surface.design() == expected, "Unexpected panel theme");
        hud.reset();
        hud.step(Transition::new(0., true, false), 1.);
        save(&hud.surface, &dir.join(format!("{name}-starting.png")))?;
        hud.meter(0.);
        save(&hud.surface, &dir.join(format!("{name}-silent.png")))?;
        for level in [0.33, 0.52, 0.36, 0.24, 0.62, 0.44, 0.26, 0.41, 0.79] {
            hud.meter(level);
        }
        save(&hud.surface, &dir.join(format!("{name}.png")))?;
        if expected == Design::Pearl {
            // Switch the same view without feeding new samples or resetting the meter.
            hud.surface.setAppearance(Some(&dark));
            save(&hud.surface, &dir.join("switch-dark.png"))?;
            hud.surface.setAppearance(Some(&light));
            save(&hud.surface, &dir.join("switch-light.png"))?;
        }
        if let Some(levels) = &levels {
            hud.reset();
            for (i, level) in levels.iter().enumerate() {
                objc2::rc::autoreleasepool(|_| {
                    hud.meter(*level);
                    save(&hud.surface, &dir.join(format!("{name}-{i:04}.png")))
                })?;
            }
        }
        hud.processing(0.24);
        save(&hud.surface, &dir.join(format!("{name}-processing.png")))?;
        hud.warning();
        save(&hud.surface, &dir.join(format!("{name}-warning.png")))?;
        if levels.is_some() {
            for frame in 0..60 {
                hud.processing(f64::from(frame) / 30.);
                save(
                    &hud.surface,
                    &dir.join(format!("{name}-dots-{frame:02}.png")),
                )?;
            }
            let mut alpha = String::new();
            for (stage, entering) in [("in", true), ("out", false)] {
                hud.reset();
                let transition = Transition::new(if entering { 0. } else { 1. }, entering, false);
                for frame in 0..=36 {
                    let seconds = f64::from(frame) / 60.;
                    if entering && frame >= 7 {
                        hud.meter(0.);
                    }
                    if !entering {
                        hud.processing(0.48);
                    }
                    let running = hud.step(transition, seconds);
                    if !running && !entering {
                        // The ordered-out window is transparent in the composited demo.
                        hud.processing(0.48);
                    }
                    alpha.push_str(&format!("{stage}-{frame:02} {}\n", hud.opacity()));
                    save(
                        &hud.surface,
                        &dir.join(format!("{name}-{stage}-{frame:02}.png")),
                    )?;
                    if !running {
                        break;
                    }
                }
            }
            // A second pair of taps can arrive before the opening spring settles.
            hud.reset();
            hud.meter(0.);
            hud.step(Transition::new(0., true, false), 0.25);
            hud.processing(0.);
            let exit = hud.transition(false);
            for frame in 0..=24 {
                let running = hud.step(exit, f64::from(frame) / 60.);
                alpha.push_str(&format!("quiet-{frame:02} {}\n", hud.opacity()));
                save(
                    &hud.surface,
                    &dir.join(format!("{name}-quiet-{frame:02}.png")),
                )?;
                anyhow::ensure!(
                    hud.surface.subviews().count() == 0,
                    "Unexpected panel label"
                );
                if !running {
                    break;
                }
            }
            anyhow::ensure!(hud.opacity() == 0., "Silent stop left the panel visible");
            std::fs::write(dir.join(format!("{name}-alpha.txt")), alpha)?;
        }
    }
    for (actual, reference) in [
        ("switch-dark.png", "dusk.png"),
        ("switch-light.png", "pearl.png"),
    ] {
        anyhow::ensure!(
            std::fs::read(dir.join(actual))? == std::fs::read(dir.join(reference))?,
            "Theme change reset the waveform"
        );
    }
    anyhow::ensure!(
        std::fs::read(dir.join("pearl.png"))? != std::fs::read(dir.join("dusk.png"))?,
        "Panel themes are identical"
    );
    Ok(())
}
