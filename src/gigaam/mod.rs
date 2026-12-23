//! GigaAM v4 E2E RNN-T with full context per utterance.
mod features;
mod vad;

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
use vad::Vad;

use crate::{
    audio::{Audio, RATE},
    speech::{model_path, normalize, suspicious, vad_signal},
};
use features::{BANDS, Features};

// ort permits a single environment for the process, even after every session
// has been dropped. Only the model sessions should expire on idle or a switch.
static ORT_ENV: LazyLock<ort::Result<Environment>> =
    LazyLock::new(|| ort::init().with_telemetry(false).build());

const BLANK: usize = 1024;
const HIDDEN: usize = 320;
const CHANNELS: usize = 768;
const MAX_SEGMENT: usize = 24 * RATE;

pub struct GigaAm {
    features: Features,
    front: Session,
    encoder: Session,
    decoder: Session,
    joint: Session,
    pieces: Vec<String>,
    vad: Vad,
}

struct Stream {
    front: Vec<DynValue>,
    encoder: Vec<DynValue>,
    predictor: [DynValue; 3],
    text: String,
}

fn session(env: &Environment, name: &str, threads: usize) -> Result<Session> {
    let path = model_path(name)?;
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
        .with_context(|| format!("Ошибка загрузки модели ({name})"))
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
            front: session(env, "gigaam-v4/frontend.onnx", 1)?,
            encoder: session(env, "gigaam-v4/step.onnx", 2)?,
            decoder: session(env, "gigaam-v4/decoder.onnx", 1)?,
            joint: session(env, "gigaam-v4/joint.onnx", 1)?,
            pieces,
            vad: Vad::load(env)?,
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

    fn decode(&mut self, state: &mut Stream, pcm: &[f32], cancel: &AtomicBool) -> Result<()> {
        let (mel, valid) = self.features.extract(pcm)?;
        let features = Tensor::from_array(([1, BANDS, mel.len() / BANDS], mel))?.into_dyn();
        let (features, count) = advance(
            &mut self.front,
            [features, scalar(valid as i64)?],
            &mut state.front,
        )?;
        let (encoded, length) = advance(
            &mut self.encoder,
            [features, count, scalar(-1)?],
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

    pub fn transcribe(&mut self, audio: Audio, cancel: &AtomicBool) -> Result<String> {
        let pcm = audio.at_16k()?;
        if pcm.len() < RATE / 10 || cancel.load(Relaxed) {
            return Ok(String::new());
        }
        let speech = self.vad.ranges(&vad_signal(&pcm))?;
        let mut text = String::new();
        for range in utterances(&pcm, &speech) {
            if cancel.load(Relaxed) {
                return Ok(String::new());
            }
            let mut part = self.stream()?;
            self.decode(&mut part, &pcm[range.clone()], cancel)?;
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
