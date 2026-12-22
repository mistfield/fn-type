//! GigaAM v4 E2E RNN-T. One set of weights handles 320 ms streaming packets
//! and the final full-context pass. Caches belong only to a single utterance.
mod features;

use anyhow::{Context, Result, ensure};
use ort::{
    environment::Environment,
    ep::CPU,
    session::{Session, SessionInputValue, builder::AutoDevicePolicy},
    value::{DynValue, Tensor, TensorRef},
};
use std::{
    ops::Range,
    sync::LazyLock,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};
use whisper_rs::WhisperVadContext;

use crate::{
    audio::{Audio, RATE},
    speech::{load_vad, model_path, normalize, speech_ranges, suspicious, vad_signal},
};
use features::{BANDS, Features, HOP};

// ort permits a single environment for the process, even after every session
// has been dropped. Only the model sessions should expire on idle or a switch.
static ORT_ENV: LazyLock<ort::Result<Environment>> =
    LazyLock::new(|| ort::init().with_telemetry(false).build());

const BLANK: usize = 1024;
const HIDDEN: usize = 320;
const CHANNELS: usize = 768;
const CONTEXT: usize = 8; // 8 encoder frames × 40 ms.
pub const STRIDE: usize = CONTEXT * 4 * HOP;
pub const PACKET: usize = STRIDE + HOP;
const MAX_SEGMENT: usize = 24 * RATE;

pub struct GigaAm {
    features: Features,
    front: Session,
    encoder: Session,
    decoder: Session,
    joint: Session,
    pieces: Vec<String>,
    vad: WhisperVadContext,
}

struct Stream {
    front: Vec<DynValue>,
    encoder: Vec<DynValue>,
    predictor: [DynValue; 3],
    text: String,
}

#[derive(Default)]
pub struct Draft {
    state: Option<Stream>,
    previous: Vec<f32>,
    quiet: usize,
    published: String,
}

impl Draft {
    /// Avoid spurious words on noise. Keep one packet of pre-roll for quiet
    /// consonants, then run a short tail for punctuation at a pause.
    pub fn push(
        &mut self,
        model: &mut GigaAm,
        audio: Audio,
        cancel: &AtomicBool,
    ) -> Result<Option<String>> {
        let mut pcm = audio.at_16k()?;
        pcm.resize(PACKET, 0.);
        let mut tail = Vec::with_capacity(2 * STRIDE);
        if !self.previous.is_empty() {
            tail.extend_from_slice(&self.previous[..STRIDE]);
        }
        tail.extend_from_slice(&pcm[..STRIDE]);
        model.vad.detect_speech(&vad_signal(&tail))?;
        let voiced = model
            .vad
            .probabilities()
            .windows(3)
            .any(|w| w.iter().all(|&p| p >= 0.38));
        if voiced {
            let resume = self.state.is_none() || self.quiet > 2;
            if self.state.is_none() {
                self.state = Some(model.stream()?);
            }
            if resume
                && !self.previous.is_empty()
                && let Some(state) = &mut self.state
            {
                model.partial(state, &self.previous, cancel)?;
            }
            self.quiet = 0;
        } else {
            self.quiet += 1;
        }
        self.previous = pcm;
        if self.quiet > 2 || cancel.load(Relaxed) {
            return Ok(None);
        }
        let Some(state) = &mut self.state else {
            return Ok(None);
        };
        model.partial(state, &self.previous, cancel)?;
        let text = normalize(&state.text);
        if text.is_empty() || text == self.published {
            return Ok(None);
        }
        self.published.clone_from(&text);
        Ok(Some(text))
    }
}

fn session(env: &Environment, name: &str, threads: usize) -> Result<Session> {
    let path = model_path(&format!("gigaam-v4/{name}.onnx"))?;
    // On macOS ort otherwise adds Core ML even with CPU configured. Partitioning
    // this dynamic INT8 graph costs more than running it entirely on CPU.
    let options = || -> ort::Result<_> {
        Session::builder(env)?
            .with_auto_device(AutoDevicePolicy::PreferCPU)?
            .with_intra_threads(threads)?
            .with_intra_op_spinning(false)?
            .with_execution_providers([CPU::default().with_arena_allocator(false).build()])
            .map_err(Into::into)
    };
    options()?
        .commit_from_file(path)
        .with_context(|| format!("Ошибка загрузки GigaAM ({name})"))
}

fn scalar(n: i64) -> ort::Result<DynValue> {
    Ok(Tensor::from_array(([1], vec![n]))?.into_dyn())
}

fn empty_caches(session: &Session, offset: usize) -> Result<Vec<DynValue>> {
    session
        .inputs()
        .iter()
        .skip(offset)
        .map(|input| {
            let shape = input
                .dtype()
                .tensor_shape()
                .context("Нет формы тензора GigaAM")?;
            ensure!(
                shape.iter().all(|&dim| dim > 0 && dim <= 1024),
                "Неверная форма тензора GigaAM"
            );
            Ok(Tensor::from_array((shape.clone(), vec![0f32; shape.num_elements()]))?.into_dyn())
        })
        .collect()
}

// Both the frontend and the encoder return two values followed by the state
// for the next call. Move the ONNX buffers without copying their contents.
fn advance(
    session: &mut Session,
    frame: impl IntoIterator<Item = DynValue>,
    caches: &mut Vec<DynValue>,
) -> Result<(DynValue, DynValue)> {
    let mut inputs: Vec<SessionInputValue<'_>> = frame.into_iter().map(Into::into).collect();
    inputs.extend(caches.iter().map(SessionInputValue::from));
    let mut result = session.run(inputs.as_slice())?.into_iter().map(|(_, v)| v);
    let data = result.next().context("Нет сигнала GigaAM")?;
    let len = result.next().context("Нет длины сигнала GigaAM")?;
    *caches = result.collect();
    Ok((data, len))
}

impl GigaAm {
    pub fn load() -> Result<Self> {
        let env = ORT_ENV
            .as_ref()
            .context("Не удалось запустить движок GigaAM")?;
        let pieces: Vec<_> = std::fs::read_to_string(model_path("gigaam-v4/pieces.txt")?)?
            .lines()
            .map(|piece| piece.replace('▁', " "))
            .collect();
        ensure!(pieces.len() == BLANK, "Неизвестный словарь GigaAM");
        Ok(Self {
            features: Features::new(),
            front: session(env, "frontend", 1)?,
            encoder: session(env, "step", 2)?,
            decoder: session(env, "decoder", 1)?,
            joint: session(env, "joint", 1)?,
            pieces,
            vad: load_vad()?,
        })
    }

    fn predict(
        &mut self,
        token: usize,
        hidden: &DynValue,
        cell: &DynValue,
    ) -> Result<[DynValue; 3]> {
        let label = Tensor::from_array(([1, 1], vec![token as i64]))?;
        let mut output = self.decoder.run(ort::inputs![label, hidden, cell])?;
        Ok([
            output.remove("dec").context("Нет прогноза GigaAM")?,
            output.remove("ho").context("Нет состояния GigaAM")?,
            output.remove("co").context("Нет памяти GigaAM")?,
        ])
    }

    fn stream(&mut self) -> Result<Stream> {
        let zero = Tensor::from_array(([1, 1, HIDDEN], vec![0f32; HIDDEN]))?.into_dyn();
        let mut encoder = vec![scalar(0)?, scalar(0)?]; // position, cache_valid
        encoder.extend(empty_caches(&self.encoder, 5)?);
        Ok(Stream {
            front: empty_caches(&self.front, 2)?,
            encoder,
            predictor: self.predict(BLANK, &zero, &zero)?,
            text: String::new(),
        })
    }

    fn decode(
        &mut self,
        state: &mut Stream,
        pcm: &[f32],
        context: i64,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let (mel, valid) = self.features.extract(pcm)?;
        let features = Tensor::from_array(([1, BANDS, mel.len() / BANDS], mel))?.into_dyn();
        let (features, count) = advance(
            &mut self.front,
            [features, scalar(valid as i64)?],
            &mut state.front,
        )?;
        let (encoded, length) = advance(
            &mut self.encoder,
            [features, count, scalar(context)?],
            &mut state.encoder,
        )?;
        let (shape, data) = encoded.try_extract_tensor::<f32>()?;
        let frames = *length
            .try_extract_tensor::<i64>()?
            .1
            .first()
            .context("Нет длины пакета GigaAM")? as usize;
        let stride = data.len() / CHANNELS;
        ensure!(
            shape.len() == 3 && shape[0] == 1 && shape[1] == CHANNELS as i64 && frames <= stride,
            "Неверная форма выхода GigaAM"
        );
        let mut column = [0f32; CHANNELS];
        for t in 0..frames {
            if cancel.load(Relaxed) {
                break;
            }
            for (c, value) in column.iter_mut().enumerate() {
                *value = data[c * stride + t];
            }
            // A blank advances the acoustic frame, never the recurrent state.
            for _ in 0..10 {
                let [pred, hidden, cell] = &state.predictor;
                let frame = TensorRef::from_array_view(([1, CHANNELS, 1], column.as_slice()))?;
                let prediction = TensorRef::from_array_view((
                    [1, HIDDEN, 1],
                    pred.try_extract_tensor::<f32>()?.1,
                ))?;
                let logits = self.joint.run(ort::inputs![frame, prediction])?;
                let (_, values) = logits[0].try_extract_tensor::<f32>()?;
                ensure!(values.len() == BLANK + 1, "Неизвестная модель GigaAM");
                let mut token = 0;
                for i in 1..values.len() {
                    if values[i] > values[token] {
                        token = i;
                    }
                }
                if token == BLANK {
                    break;
                }
                drop(logits);
                if token != 0 {
                    state.text.push_str(&self.pieces[token]);
                }
                state.predictor = self.predict(token, hidden, cell)?;
            }
        }
        Ok(())
    }

    fn partial(&mut self, state: &mut Stream, pcm: &[f32], cancel: &AtomicBool) -> Result<()> {
        ensure!(pcm.len() == PACKET, "Неверная длина пакета GigaAM");
        self.decode(state, pcm, CONTEXT as i64, cancel)
    }

    pub fn transcribe(&mut self, audio: Audio, cancel: &AtomicBool) -> Result<String> {
        let pcm = audio.at_16k()?;
        if pcm.len() < RATE / 10 || cancel.load(Relaxed) {
            return Ok(String::new());
        }
        let speech = speech_ranges(&mut self.vad, &vad_signal(&pcm))?;
        let mut text = String::new();
        for range in utterances(&pcm, &speech) {
            if cancel.load(Relaxed) {
                return Ok(String::new());
            }
            let mut part = self.stream()?;
            self.decode(&mut part, &pcm[range.clone()], -1, cancel)?;
            ensure!(
                !suspicious(&part.text, range.len()),
                "Не удалось надёжно распознать речь"
            );
            text.push(' ');
            text.push_str(&part.text);
        }
        Ok(normalize(&text))
    }
}

/// Keep pauses within a sentence. Bound quadratic attention on long notes,
/// preferring VAD boundaries and then a low-energy 40 ms region.
fn utterances(pcm: &[f32], speech: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    let Some(first) = speech.first() else {
        return parts;
    };
    let mut start = first.start;
    let mut end = start;
    for voice in speech {
        if end > start && (voice.end - start > MAX_SEGMENT || voice.start - end > 2 * RATE) {
            parts.push(start..end);
            start = voice.start;
        }
        end = voice.end;
        while end - start > MAX_SEGMENT {
            let from = start + MAX_SEGMENT - 4 * RATE;
            let block = RATE / 25;
            let i = pcm[from..start + MAX_SEGMENT]
                .chunks_exact(block)
                .enumerate()
                .min_by_key(|(_, w)| w.iter().map(|x| x * x).sum::<f32>().to_bits())
                .map_or(0, |(i, _)| i);
            let split = from + i * block + block / 2;
            parts.push(start..split);
            start = split;
        }
    }
    if end > start {
        parts.push(start..end);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_notes_use_pauses_or_quiet_splits_without_overlapping() {
        let pcm = vec![0.; RATE * 62];
        let parts = utterances(
            &pcm,
            &[0..12 * RATE, 13 * RATE..23 * RATE, 24 * RATE..62 * RATE],
        );
        assert_eq!(parts[0], 0..23 * RATE);
        assert_eq!(parts[1].start, 24 * RATE);
        assert_eq!(parts[1].end, parts[2].start);
        assert_eq!(parts[2].end, pcm.len());
        assert!(parts.iter().all(|part| part.len() <= MAX_SEGMENT));
        assert!(utterances(&pcm, &[]).is_empty());
    }
}
