//! Silero v6.2 at 16 kHz. Recurrent state is private to one audio block.
use super::{Environment, RATE, Session, Tensor, TensorRef, session};
use anyhow::{Result, ensure};
use std::ops::Range;

const FRAME: usize = 512;
const LOOKBACK: usize = 64;
pub(super) struct Vad(Session);

impl Vad {
    pub fn load(env: &Environment) -> Result<Self> {
        Ok(Self(session(env, "silero.onnx", 1)?))
    }

    pub fn ranges(&mut self, pcm: &[f32]) -> Result<Vec<Range<usize>>> {
        let mut input = [0f32; LOOKBACK + FRAME];
        let mut state = Tensor::from_array(([2, 1, 128], vec![0f32; 256]))?;
        let rate = Tensor::from_array(((), vec![RATE as i64]))?;
        let mut voiced = Vec::new();
        for samples in pcm.chunks(FRAME) {
            input.copy_within(FRAME.., 0);
            input[LOOKBACK..].fill(0.);
            input[LOOKBACK..LOOKBACK + samples.len()].copy_from_slice(samples);
            let frame = TensorRef::from_array_view(([1, input.len()], input.as_slice()))?;
            let out = self
                .0
                .run(ort::inputs!["input"=>frame,"sr"=>&rate,"state"=>&state])?;
            let probability = out[0].try_extract_tensor::<f32>()?.1[0];
            ensure!(probability.is_finite(), "Ошибка детектора речи");
            voiced.push(probability >= 0.38);
            state
                .try_extract_tensor_mut::<f32>()?
                .1
                .copy_from_slice(out[1].try_extract_tensor::<f32>()?.1);
        }
        Ok(regions(&voiced, pcm.len()))
    }
}

fn regions(voiced: &[bool], len: usize) -> Vec<Range<usize>> {
    // Require 96 ms of speech. Keep 240 ms of context on either side.
    const PAD: usize = RATE * 240 / 1000;
    let mut ranges: Vec<Range<usize>> = vec![];
    for (i, window) in voiced.windows(3).enumerate() {
        if !window.iter().all(|&x| x) {
            continue;
        }
        let start = (i * FRAME).saturating_sub(PAD);
        let end = ((i + 3) * FRAME + PAD).min(len);
        if let Some(last) = ranges.last_mut()
            && last.end >= start
        {
            last.end = end;
        } else {
            ranges.push(start..end);
        }
    }
    ranges
}

#[test]
fn padding_is_clipped_and_never_duplicates_speech() {
    let mut flags = [false; 50];
    flags[..3].fill(true);
    flags[6..10].fill(true);
    flags[47..].fill(true);
    let ranges = regions(&flags, 49 * FRAME + 1);
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[0].start, 0);
    assert_eq!(ranges[1].end, 49 * FRAME + 1);
    assert!(regions(&[true, false, true, true], 4 * FRAME).is_empty());
}
