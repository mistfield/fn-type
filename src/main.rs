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
use speech::{Model, Recognizer};
use std::sync::atomic::AtomicBool;
use std::time::Instant;
use std::{env, path::Path};

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    match args.next().as_deref().and_then(|s| s.to_str()) {
        Some("--transcribe") => {
            let model = args
                .next()
                .and_then(|s| Model::parse(s.to_str()?))
                .context("Нужно указать gigaam, ru, en или auto")?;
            ensure!(args.len() > 0, "Нужен путь к WAV");
            let start = Instant::now();
            let mut model = Recognizer::load(model)?;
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
        Some("--stream") => {
            let file = args.next().context("Нужен путь к WAV")?;
            ensure!(args.len() == 0, "Нужен один файл WAV");
            let audio = audio::Audio::read(Path::new(&file))?;
            let mut model = gigaam::GigaAm::load()?;
            let cancel = AtomicBool::new(false);
            let mut draft = gigaam::Draft::default();
            for i in 0.. {
                let range = audio::packet_range(audio.rate, i);
                let Some(window) = audio.samples.get(range.clone()) else {
                    break;
                };
                let start = Instant::now();
                let packet = audio::Audio {
                    samples: window.to_owned(),
                    rate: audio.rate,
                };
                if let Some(text) = draft.push(&mut model, packet, &cancel)? {
                    println!("{:.3}\t{text}", range.end as f64 / audio.rate as f64);
                }
                eprintln!("Пакет за {} мс", start.elapsed().as_millis());
            }
            let start = Instant::now();
            let text = model.transcribe(audio, &cancel)?;
            eprintln!("Уточнение за {} мс", start.elapsed().as_millis());
            println!("final\t{text}");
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
                "FnType — диктовка по двойному Fn\n  fntype\n  fntype --transcribe <gigaam|ru|en|auto> <файл.wav>…\n  fntype --stream <файл.wav>"
            );
            Ok(())
        }
        Some(_) => anyhow::bail!("Неизвестный параметр. См. --help"),
        None => app::run(app::Mode::Live),
    }
}
