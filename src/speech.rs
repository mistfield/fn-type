//! Local model paths and transcript validation.
use crate::audio::RATE;
use anyhow::{Result, bail};
use std::{borrow::Cow, env, path::PathBuf};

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
    bail!("Модель {name} не найдена. Запустите scripts/models.sh")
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
