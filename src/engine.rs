//! Core Audio and inference run independently. Previews use a bounded channel.
//! The final pass always gets the original recording, even when preview lags.
use crate::{
    audio::{Audio, LIMIT_SECONDS, Meter, Microphone, packet_range},
    diagnostics::status,
    gigaam::Draft,
    speech::{Model, PauseDetector, Recognizer},
};
use anyhow::{Context, Result, bail};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

pub enum Update {
    Listening(u64),
    Partial(u64, String),
    Processing(u64),
    Finished(u64, Result<String>),
}

type Notify = fn(Update);

struct Request {
    id: u64,
    cancel: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    packets: Receiver<Packet>,
}

enum Packet {
    Audio(Audio),
    Final(Audio),
}

enum Job {
    Prepare(Model),
    Record(Model, Request),
}

pub struct Engine {
    tx: Sender<Job>,
    notify: Notify,
}

pub struct Session {
    pub id: u64,
    pub meter: Arc<Meter>,
    cancel: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    stop: Sender<()>,
}

impl Session {
    pub fn stop(&self) {
        self.stopped.store(true, Relaxed);
        let _ = self.stop.send(());
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed);
        self.stop();
    }
}

fn process(
    request: &Request,
    model: &mut Recognizer,
    mut notify: impl FnMut(Update),
) -> Option<Result<String>> {
    let mut draft = Some(Draft::default());
    while let Ok(packet) = request.packets.recv() {
        if request.cancel.load(Relaxed) {
            break;
        }
        match packet {
            Packet::Audio(chunk) if !request.stopped.load(Relaxed) => {
                if let (Some(state), Recognizer::GigaAm(giga)) = (&mut draft, &mut *model) {
                    match state.push(giga, chunk, &request.cancel) {
                        Ok(Some(text)) if !request.stopped.load(Relaxed) => {
                            notify(Update::Partial(request.id, text));
                        }
                        Err(_) => {
                            status("preview unavailable");
                            draft = None;
                        }
                        _ => {}
                    }
                }
            }
            Packet::Audio(_) => {}
            Packet::Final(audio) => {
                drop(draft);
                return Some(model.transcribe(audio, &request.cancel));
            }
        }
    }
    None // Capture was cancelled or reported its own error.
}

fn worker(rx: Receiver<Job>, notify: Notify) {
    let mut cached = None;
    loop {
        let job = match rx.recv_timeout(Duration::from_secs(120)) {
            Ok(job) => job,
            Err(RecvTimeoutError::Timeout) => {
                cached = None;
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let (model, request) = match job {
            Job::Prepare(model) => (model, None),
            Job::Record(model, request) => (model, Some(request)),
        };
        if request.as_ref().is_some_and(|r| r.cancel.load(Relaxed)) {
            continue;
        }
        if !matches!(cached, Some((key, _)) if key == model) {
            drop(cached.take());
            cached = Some((model, Recognizer::load(model)));
        }
        let Some(request) = request else { continue };
        let result = match cached.take().unwrap().1 {
            Ok(mut decoder) => {
                let result = process(&request, &mut decoder, notify);
                if !matches!(result, Some(Err(_)))
                    && (!request.cancel.load(Relaxed) || model == Model::GigaAm)
                {
                    cached = Some((model, Ok(decoder)));
                }
                result
            }
            Err(e) => Some(Err(e)),
        };
        if let Some(result) = result
            && !request.cancel.load(Relaxed)
        {
            notify(Update::Finished(request.id, result));
        }
    }
}

impl Engine {
    pub fn new(notify: Notify) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("FnType ASR".into())
            .spawn(move || worker(rx, notify))?;
        Ok(Self { tx, notify })
    }

    pub fn prepare(&self, model: Model) {
        let _ = self.tx.send(Job::Prepare(model));
    }

    pub fn start(&self, id: u64, model: Model, auto_stop: bool, preview: bool) -> Result<Session> {
        let (stop, rx) = mpsc::channel();
        let meter = Arc::new(Meter::default());
        let cancel = Arc::new(AtomicBool::new(false));
        let stopped = Arc::new(AtomicBool::new(false));
        let session = Session {
            id,
            meter: meter.clone(),
            cancel: cancel.clone(),
            stopped: stopped.clone(),
            stop,
        };
        let tx = self.tx.clone();
        let notify = self.notify;
        thread::Builder::new()
            .name("Microphone".into())
            .spawn(move || {
                let record = || -> Result<()> {
                    if cancel.load(Relaxed) {
                        return Ok(());
                    }
                    let mic = Microphone::open(meter.clone())?;
                    let started = Instant::now();
                    let (feed, packets) = mpsc::sync_channel(3);
                    let request = Request {
                        id,
                        cancel: cancel.clone(),
                        stopped: stopped.clone(),
                        packets,
                    };
                    tx.send(Job::Record(model, request))
                        .map_err(|_| anyhow::anyhow!("Модуль распознавания недоступен"))?;
                    let mut detector = if auto_stop {
                        Some(PauseDetector::new()?)
                    } else {
                        None
                    };
                    let preview = preview && model == Model::GigaAm;
                    let interval = Duration::from_millis(if preview { 60 } else { 380 });
                    notify(Update::Listening(id));
                    let mut last_sample = 0;
                    let mut last_change = started;
                    let mut last_check = started;
                    let mut index = 0;
                    loop {
                        match rx.recv_timeout(interval) {
                            Ok(()) => break,
                            Err(RecvTimeoutError::Disconnected) => return Ok(()),
                            Err(RecvTimeoutError::Timeout) => {}
                        }
                        if meter.failed.load(Relaxed) {
                            bail!("Микрофон отключён");
                        }
                        let frames = meter.frames.load(Relaxed);
                        if frames != last_sample {
                            last_sample = frames;
                            last_change = Instant::now();
                        } else if last_change.elapsed() > Duration::from_secs(4) {
                            bail!("Нет сигнала с микрофона");
                        }
                        if started.elapsed().as_secs() >= LIMIT_SECONDS as u64 {
                            break;
                        }
                        if last_check.elapsed() >= Duration::from_millis(320)
                            && let Some(detector) = &mut detector
                            && let Some((len, tail)) = mic.tail()
                        {
                            last_check = Instant::now();
                            if detector.ended(len, tail)? {
                                break;
                            }
                        }
                        if preview {
                            // A slow cold start cannot block stop/Esc. Retry the
                            // same packet on the next tick, never skip a word.
                            for _ in 0..3 {
                                if frames < packet_range(mic.rate(), index).end {
                                    break;
                                }
                                let Some(window) = mic.packet(index) else {
                                    break;
                                };
                                if feed.try_send(Packet::Audio(window)).is_err() {
                                    break;
                                }
                                index += 1;
                            }
                        }
                    }
                    stopped.store(true, Relaxed);
                    if cancel.load(Relaxed) {
                        return Ok(());
                    }
                    let audio = mic.finish()?;
                    notify(Update::Processing(id));
                    feed.send(Packet::Final(audio))
                        .context("Модуль распознавания недоступен")?;
                    Ok(())
                };
                if let Err(err) = record()
                    && !cancel.load(Relaxed)
                {
                    notify(Update::Finished(id, Err(err)));
                }
            })?;
        Ok(session)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{RATE, packet_range};
    use crate::gigaam::PACKET;
    use std::path::Path;

    fn request(audio: Audio, stopped: bool, cancel: bool) -> Request {
        let (tx, packets) = mpsc::channel();
        for i in 0.. {
            let Some(data) = audio.samples.get(packet_range(audio.rate, i)) else {
                break;
            };
            tx.send(Packet::Audio(Audio {
                rate: audio.rate,
                samples: data.to_vec(),
            }))
            .unwrap();
        }
        tx.send(Packet::Final(audio)).unwrap();
        Request {
            id: 19,
            packets,
            cancel: Arc::new(AtomicBool::new(cancel)),
            stopped: Arc::new(AtomicBool::new(stopped)),
        }
    }

    #[test]
    fn packet_clock_stays_aligned_for_five_minutes() {
        for rate in [8000, 16000, 22050, 44100, 48000, 96000, 192000, 384000] {
            let range = packet_range(rate, 900);
            assert_eq!(range.start, rate * 288);
            assert_eq!(range.end, rate * 288 + (rate * 33 + 50) / 100);
            let count = (range.len() * RATE + rate / 2) / rate;
            assert!(count.abs_diff(PACKET) <= 1);
        }
    }

    #[test]
    #[ignore = "uses the speech fixture and the bundled models from scripts/test.sh"]
    fn gigaam_reloads_after_idle_and_model_switch() -> Result<()> {
        let path = std::env::var_os("FNTYPE_TEST_WAV").context("missing FNTYPE_TEST_WAV")?;
        // The worker drops the entire recognizer on timeout or a model change.
        // Keep all loads in the same process, just like the menu bar app.
        drop(Recognizer::load(Model::GigaAm)?);
        for pass in 0..2 {
            if pass == 1 {
                drop(Recognizer::load(Model::Whisper(
                    crate::speech::Language::Russian,
                ))?);
            }
            let mut model = Recognizer::load(Model::GigaAm)?;
            let recording = request(Audio::read(Path::new(&path))?, false, false);
            let mut preview = false;
            let text = process(&recording, &mut model, |update| {
                preview |= matches!(update, Update::Partial(19, ref s) if !s.is_empty());
            })
            .unwrap()?;
            assert!(preview);
            assert!(text.contains("голосового ввода"));
        }
        Ok(())
    }

    #[test]
    #[ignore = "uses the speech fixture and the bundled models from scripts/test.sh"]
    fn preview_stop_cancel_noise_and_fresh_state() -> Result<()> {
        let path = std::env::var_os("FNTYPE_TEST_WAV").context("missing FNTYPE_TEST_WAV")?;
        let read = || Audio::read(Path::new(&path));
        let mut model = Recognizer::load(Model::GigaAm)?;
        let no_partial = |_: Update| panic!("late or spurious partial");
        let cancelled = request(read()?, false, true);
        assert!(process(&cancelled, &mut model, no_partial).is_none());
        let stopped = request(read()?, true, false);
        let final_text = process(&stopped, &mut model, no_partial).unwrap()?;
        assert!(final_text.contains("голосового ввода"));
        let mut partials = vec![];
        let recording = request(read()?, false, false);
        let result = process(&recording, &mut model, |update| {
            let Update::Partial(19, draft) = update else {
                panic!("unexpected update");
            };
            assert!(!draft.is_empty());
            assert_ne!(partials.last(), Some(&draft));
            partials.push(draft);
        })
        .unwrap()?;
        assert!(partials.len() >= 3);
        assert!(partials.first().unwrap().len() < final_text.len());
        assert!(partials.last().unwrap().contains("голосового ввода"));
        assert_eq!(result, final_text);
        let mut seed = 1u32;
        for amplitude in [0., 0.0001, 0.002, 0.08] {
            let samples = (0..2 * RATE)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed as i32 as f32 / i32::MAX as f32) * amplitude
                })
                .collect();
            let noise = request(
                Audio {
                    samples,
                    rate: RATE,
                },
                false,
                false,
            );
            assert_eq!(process(&noise, &mut model, no_partial).unwrap()?, "");
        }
        let mut quiet = read()?.at_16k()?;
        for x in &mut quiet {
            *x *= 0.015;
        }
        let mut samples = vec![0.; 2 * RATE];
        samples.extend_from_slice(&quiet);
        samples.resize(samples.len() + 3 * RATE, 0.);
        samples.extend_from_slice(&quiet);
        let paused = request(
            Audio {
                samples,
                rate: RATE,
            },
            false,
            false,
        );
        let mut last = String::new();
        let text = process(&paused, &mut model, |update| {
            if let Update::Partial(_, text) = update {
                last = text;
            }
        })
        .unwrap()?;
        assert_eq!(text.matches("голосового ввода").count(), 2);
        assert_eq!(last.matches("голосового ввода").count(), 2);
        let mid = request(read()?, false, false);
        let mut seen = 0;
        assert!(
            process(&mid, &mut model, |_| {
                seen += 1;
                mid.cancel.store(true, Relaxed);
            })
            .is_none()
        );
        assert_eq!(seen, 1);
        Ok(())
    }
}
