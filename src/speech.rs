//! Shared voice detection, engine selection and Whisper inference.
use std::env;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use anyhow::{Context, Result, bail};
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperVadContext,
    WhisperVadContextParams, WhisperVadParams,
};

use crate::audio::{Audio, RATE};
use crate::gigaam::GigaAm;
use std::borrow::Cow;

const WHISPER: &str = "ggml-large-v3-turbo-q5_0.bin";
const SILERO: &str = "ggml-silero-v6.2.0.bin";

#[derive(Clone, Copy, Default, Eq, PartialEq, Debug)]
pub enum Language {
    #[default]
    Russian,
    English,
    Auto,
}

impl Language {
    pub const ALL: [Language; 3] = [Self::Russian, Self::English, Self::Auto];

    pub fn code(self) -> &'static str {
        match self {
            Self::Russian => "ru",
            Self::English => "en",
            Self::Auto => "auto",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|language| language.code() == s)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Model {
    #[default]
    GigaAm,
    Whisper(Language),
}

impl Model {
    pub const ALL: [Self; 4] = [
        Self::GigaAm,
        Self::Whisper(Language::Russian),
        Self::Whisper(Language::English),
        Self::Whisper(Language::Auto),
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::GigaAm => "gigaam",
            Self::Whisper(language) => language.code(),
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|model| model.code() == s)
    }
}

// Only one set of weights stays resident on an 8 GB Mac.
pub enum Recognizer {
    GigaAm(Box<GigaAm>),
    Whisper(Box<Whisper>, Language),
}

impl Recognizer {
    pub fn load(model: Model) -> Result<Self> {
        Ok(match model {
            Model::GigaAm => Self::GigaAm(Box::new(GigaAm::load()?)),
            Model::Whisper(lang) => Self::Whisper(Box::new(Whisper::load()?), lang),
        })
    }

    pub fn transcribe(&mut self, audio: Audio, cancel: &AtomicBool) -> Result<String> {
        match self {
            Self::GigaAm(gigaam) => gigaam.transcribe(audio, cancel),
            Self::Whisper(whisper, lang) => whisper.transcribe(audio, *lang, cancel),
        }
    }
}

pub(crate) fn model_path(name: &str) -> Result<PathBuf> {
    if let Some(dir) = env::var_os("FNTYPE_MODEL_DIR") {
        return Ok(PathBuf::from(dir).join(name));
    }
    let exe = env::current_exe()?;
    if let Some(dir) = exe.parent().filter(|d| d.ends_with("Contents/MacOS")) {
        return Ok(dir.join("../Resources/Models").join(name));
    }
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("models")
        .join(name);
    if project.is_file() {
        return Ok(project);
    }
    if let Some(home) = env::var_os("HOME") {
        let cache = PathBuf::from(home).join(".cache/whisper.cpp").join(name);
        if cache.is_file() {
            return Ok(cache);
        }
    }
    bail!("Модель {name} не найдена. Запустите scripts/models.sh")
}

pub(crate) fn load_vad() -> Result<WhisperVadContext> {
    whisper_rs::install_logging_hooks();
    let mut params = WhisperVadContextParams::default();
    params.set_n_threads(1);
    params.set_use_gpu(false);
    WhisperVadContext::new(
        model_path(SILERO)?
            .to_str()
            .context("Некорректный путь к Silero")?,
        params,
    )
    .context("Не удалось загрузить Silero")
}

/// Optional hands-free stop. A quiet room before the first word must never
/// cause a premature submit. Use sample time, not time spent running inference.
pub struct PauseDetector {
    vad: WhisperVadContext,
    last_voice: Option<usize>,
}

impl PauseDetector {
    pub fn new() -> Result<Self> {
        Ok(Self {
            vad: load_vad()?,
            last_voice: None,
        })
    }

    pub fn ended(&mut self, frames: usize, tail: Audio) -> Result<bool> {
        let now = frames * RATE / tail.rate;
        let samples = tail.at_16k()?;
        if samples.len() < 2048 {
            return Ok(false);
        }
        self.vad.detect_speech(&vad_signal(&samples))?;
        // Silero returns a probability for each 32 ms frame of 16 kHz input.
        let probs = self.vad.probabilities();
        if let Some(i) = probs.windows(3).rposition(|w| w.iter().all(|&p| p >= 0.36)) {
            self.last_voice = Some(now.saturating_sub(samples.len()) + (i + 3) * 512);
        }
        Ok(self
            .last_voice
            .is_some_and(|at| now.saturating_sub(at) >= RATE * 2))
    }
}

/// Silero can miss entire words on a low-gain input. Give only the detector
/// bounded gain. The ASR model still gets the original waveform.
pub(crate) fn vad_signal(samples: &[f32]) -> Cow<'_, [f32]> {
    let peak = samples.iter().fold(0f32, |p, x| p.max(x.abs()));
    if (0.00025..0.1).contains(&peak) {
        let gain = (0.1 / peak).min(20.);
        Cow::Owned(samples.iter().map(|x| x * gain).collect())
    } else {
        Cow::Borrowed(samples)
    }
}

pub(crate) fn speech_ranges(
    vad: &mut WhisperVadContext,
    input: &[f32],
) -> Result<Vec<std::ops::Range<usize>>> {
    let mut params = WhisperVadParams::new();
    params.set_threshold(0.38);
    params.set_min_speech_duration(96);
    params.set_min_silence_duration(480);
    params.set_speech_pad(240);
    let mut ranges = Vec::new();
    let mut last = 0;
    for segment in vad.segments_from_samples(params, input)? {
        let start = ((segment.start * 160.0) as usize).max(last);
        let end = ((segment.end * 160.0).ceil() as usize).min(input.len());
        if end > start {
            ranges.push(start..end);
            last = end;
        }
    }
    Ok(ranges)
}

pub struct Whisper {
    vad: WhisperVadContext,
    context: WhisperContext,
}

impl Whisper {
    pub fn load() -> Result<Self> {
        whisper_rs::install_logging_hooks();
        let mut params = WhisperContextParameters::default();
        params.use_gpu(true).flash_attn(true);
        let path = model_path(WHISPER)?;
        let context = WhisperContext::new_with_params(path, params)
            .context("Не удалось загрузить Whisper")?;
        let vad = load_vad()?;
        Ok(Self { context, vad })
    }

    pub fn transcribe(
        &mut self,
        audio: Audio,
        lang: Language,
        cancel: &AtomicBool,
    ) -> Result<String> {
        let input = audio.at_16k()?;
        if input.len() < RATE / 10 || cancel.load(Relaxed) {
            return Ok(String::new());
        }
        let mut samples = Vec::with_capacity(input.len());
        for range in speech_ranges(&mut self.vad, &input)? {
            samples.extend_from_slice(&input[range]);
        }
        if samples.is_empty() || cancel.load(Relaxed) {
            return Ok(String::new());
        }
        // Whisper needs a short tail and enough material for one-word utterances.
        samples.resize((samples.len() + RATE / 5).max(RATE * 3 / 2), 0.);
        let language = if lang == Language::Auto {
            // Detection needs the full encoder window. Do not reuse its KV cache
            // for a shorter utterance or inherit a previous dictation's context.
            let mut detection = self.context.create_state()?;
            detection.pcm_to_mel(&samples[..samples.len().min(RATE * 30)], 4)?;
            let (id, _) = detection.lang_detect(0, 4)?;
            whisper_rs::get_lang_str(id).context("Язык не определён")?
        } else {
            lang.code()
        };
        let mut text = self.decode(&samples, language, cancel, false)?;
        if suspicious(&text, samples.len()) {
            text = self.decode(&samples, language, cancel, true)?;
            if suspicious(&text, samples.len()) {
                bail!("Не удалось надёжно распознать речь");
            }
        }
        Ok(text)
    }

    fn decode(
        &self,
        samples: &[f32],
        language: &str,
        cancel: &AtomicBool,
        retry: bool,
    ) -> Result<String> {
        if cancel.load(Relaxed) {
            return Ok(String::new());
        }
        let mut state = self
            .context
            .create_state()
            .context("Недостаточно памяти для Whisper")?;
        let strategy = if retry {
            SamplingStrategy::BeamSearch {
                beam_size: 3,
                patience: -1.,
            }
        } else {
            SamplingStrategy::Greedy { best_of: 1 }
        };
        let mut p = FullParams::new(strategy);
        p.set_language(Some(language));
        p.set_n_threads(4);
        p.set_no_context(true);
        if samples.len() <= RATE * 24 {
            p.set_single_segment(true);
            p.set_no_timestamps(true);
        }
        p.set_translate(false);
        p.set_print_progress(false);
        p.set_print_timestamps(false);
        p.set_print_realtime(false);
        p.set_print_special(false);
        p.set_suppress_nst(true);
        p.set_temperature_inc(0.);
        // Truncate unused silence in the encoder, never the spoken audio.
        let frames = (samples.len().div_ceil(320) + 128).next_multiple_of(64);
        if !retry {
            p.set_audio_ctx(frames.clamp(640, 1500) as i32);
        }
        // SAFETY: full() invokes the callback synchronously. The shared AtomicBool
        // outlives the call and can be read by all inference threads.
        unsafe {
            p.set_abort_callback(Some(aborted));
            p.set_abort_callback_user_data(std::ptr::from_ref(cancel).cast_mut().cast());
        }
        let result = state.full(p, samples);
        if cancel.load(Relaxed) {
            return Ok(String::new());
        }
        result.context("Ошибка распознавания")?;
        let mut text = String::new();
        for segment in state.as_iter() {
            text.push_str(&segment.to_str_lossy()?);
        }
        Ok(normalize(&text))
    }
}

/// Reject pathological loops, including fragments repeated without spaces.
/// Do not edit the speaker's words when an ordinary repetition is intentional.
pub(crate) fn suspicious(text: &str, samples: usize) -> bool {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > 32 + 36 * samples / RATE {
        return true;
    }
    for stride in 1..=64.min(chars.len() / 4) {
        let mut matched = 0;
        for i in stride..chars.len() {
            if chars[i] == chars[i - stride] {
                matched += 1;
                if matched >= (3 * stride).max(24) {
                    return true;
                }
            } else {
                matched = 0;
            }
        }
    }
    false
}

unsafe extern "C" fn aborted(data: *mut c_void) -> bool {
    // SAFETY: see the callback registration in transcribe().
    unsafe { (*data.cast::<AtomicBool>()).load(Relaxed) }
}

/// Convert line breaks and control codes to spaces so dictation cannot press Return.
pub(crate) fn normalize(text: &str) -> String {
    let mut result = String::new();
    let mut space = false;
    for ch in text.chars() {
        if ch.is_whitespace() || ch.is_control() {
            space = !result.is_empty();
        } else {
            if space && !",.!?;:…)]}".contains(ch) {
                result.push(' ');
            }
            result.push(ch);
            space = false;
        }
    }
    if result.chars().any(char::is_alphanumeric) {
        result
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_decoder_loops_without_deduplicating_real_speech() {
        assert!(suspicious(&"D.O.".repeat(12), RATE * 5));
        assert!(suspicious(&"Эта фраза повторяется. ".repeat(4), RATE * 10));
        assert!(!suspicious("Да, да, да. Очень-очень хорошо!", RATE * 3));
    }

    #[test]
    fn output_is_safe_for_a_single_input_field() {
        assert_eq!(
            normalize("  Привет , мир!\r\n  Как\tдела ? "),
            "Привет, мир! Как дела?"
        );
        assert_eq!(normalize(" Rust  и Swift.  \0"), "Rust и Swift.");
        assert_eq!(normalize(" … "), "");
        assert_eq!(normalize(" 100,5 ₽"), "100,5 ₽");
    }
}

#[cfg(test)]
mod audio_tests {
    use super::*;

    #[test]
    #[ignore = "uses the speech fixture and the Silero model from scripts/test.sh"]
    fn auto_stop_survives_initial_silence_and_detects_pause() -> Result<()> {
        let path = std::env::var_os("FNTYPE_TEST_WAV").context("missing FNTYPE_TEST_WAV")?;
        let speech = Audio::read(std::path::Path::new(&path))?.at_16k()?;
        let mut input = vec![0.0; RATE * 3];
        input.extend_from_slice(&speech);
        let spoken_end = input.len();
        input.resize(input.len() + RATE * 4, 0.0);

        let mut detector = PauseDetector::new()?;
        let mut stopped = None;
        for frames in (0..input.len()).step_by(380 * RATE / 1000) {
            let start = frames.saturating_sub(RATE);
            let tail = Audio {
                samples: input[start..frames].to_vec(),
                rate: RATE,
            };
            if detector.ended(frames, tail)? {
                stopped = Some(frames);
                break;
            }
        }
        let frames = stopped.context("No pause detected")?;
        // macOS speech synthesis can add a short trailing pause of its own.
        assert!(frames > spoken_end + RATE && frames <= spoken_end + 3 * RATE);
        Ok(())
    }
}
