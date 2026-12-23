mod app;
mod audio;
mod diagnostics;
mod engine;
mod gigaam;
mod hotkey;
mod input;
mod permissions;
mod speech;
mod ui;

use anyhow::{Context, Result, ensure};
use gigaam::GigaAm;
use std::sync::atomic::AtomicBool;
use std::time::Instant;
use std::{env, path::Path};

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    match args.next().as_deref().and_then(|s| s.to_str()) {
        Some("--transcribe") => {
            ensure!(
                args.next().as_deref() == Some(std::ffi::OsStr::new("gigaam")),
                "Укажите gigaam"
            );
            ensure!(args.len() > 0, "Нужен путь к WAV");
            let start = Instant::now();
            let mut model = GigaAm::load()?;
            eprintln!("Загрузка модели за {:.2} с", start.elapsed().as_secs_f32());
            for path in args {
                let start = Instant::now();
                let audio = audio::Audio::read(Path::new(&path))?;
                let text = model.transcribe(audio, &AtomicBool::new(false))?;
                eprintln!("Распознавание за {:.2} с", start.elapsed().as_secs_f32());
                println!("{text}");
            }
            Ok(())
        }
        Some("--render-ui") => {
            let dir = args.next().context("Нужна папка для предпросмотра")?;
            app::run(app::Mode::Preview(Path::new(&dir)))
        }
        Some("--test-field") => {
            let mut text = String::new();
            std::io::stdin().read_line(&mut text)?;
            let text = text.trim_end();
            ensure!(
                !text.is_empty() && !text.contains(char::is_control),
                "Нужна строка текста"
            );
            app::run(app::Mode::VerifyField(text))
        }
        Some("--version" | "-V") => {
            println!("FnType {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("--help" | "-h") => {
            println!(
                "FnType — диктовка по двойному Fn\n  fntype\n  fntype --transcribe gigaam <файл.wav>…"
            );
            Ok(())
        }
        Some(_) => anyhow::bail!("Неизвестный параметр. См. --help"),
        None => app::run(app::Mode::Live),
    }
}
