//! GigaAM v4 uses an uncentred, periodic Hann window and unnormalised HTK
//! filters. One hop overlaps the next packet. Whisper's mel bank differs.
use anyhow::{Result, ensure};
use realfft::{RealFftPlanner, RealToComplex};
use std::{f32::consts::TAU, sync::Arc};

use crate::audio::RATE;

pub(super) const BANDS: usize = 64;
pub(super) const HOP: usize = RATE / 100;
const WINDOW: usize = HOP * 2;

pub(super) struct Features {
    fft: Arc<dyn RealToComplex<f32>>,
    window: [f32; WINDOW],
    filters: [Vec<(usize, f32)>; BANDS],
}

impl Features {
    pub fn new() -> Self {
        let mut plan = RealFftPlanner::new();
        let high = (1. + RATE as f64 / 1400.).ln();
        let edges: [f64; BANDS + 2] =
            std::array::from_fn(|i| 700. * (high * i as f64 / (BANDS + 1) as f64).exp_m1());
        let filters = std::array::from_fn(|band| {
            let (lo, mid, hi) = (edges[band], edges[band + 1], edges[band + 2]);
            (0..=WINDOW / 2)
                .filter_map(|bin| {
                    let hz = (bin * RATE) as f64 / WINDOW as f64;
                    let weight = ((hz - lo) / (mid - lo)).min((hi - hz) / (hi - mid));
                    (weight > 0.).then_some((bin, weight as f32))
                })
                .collect()
        });
        Self {
            fft: plan.plan_fft_forward(WINDOW),
            window: std::array::from_fn(|i| 0.5 - 0.5 * (TAU * i as f32 / WINDOW as f32).cos()),
            filters,
        }
    }

    /// Return a row-major [1, 64, T] matrix and the unpadded length. The
    /// convolutional frontend subsamples by four, including the last packet.
    pub fn extract(&self, samples: &[f32]) -> Result<(Vec<f32>, usize)> {
        ensure!(samples.len() >= WINDOW, "Слишком короткий фрагмент звука");
        let frames = samples.len() / HOP - 1;
        let stride = frames.next_multiple_of(4);
        let mut features = vec![0.; BANDS * stride];
        let mut input = [0.; WINDOW];
        let mut output = self.fft.make_output_vec();
        let mut scratch = self.fft.make_scratch_vec();
        for (t, frame) in samples.windows(WINDOW).step_by(HOP).enumerate() {
            for i in 0..WINDOW {
                input[i] = frame[i] * self.window[i];
            }
            self.fft
                .process_with_scratch(&mut input, &mut output, &mut scratch)?;
            for (band, filter) in self.filters.iter().enumerate() {
                let power: f32 = filter
                    .iter()
                    .map(|&(bin, weight)| output[bin].norm_sqr() * weight)
                    .sum();
                features[band * stride + t] = power.clamp(1e-9, 1e9).ln();
            }
        }
        Ok((features, frames))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_have_the_same_features_as_continuous_audio() {
        let bank = Features::new();
        let input: Vec<_> = (0..65 * HOP).map(|i| (i as f32 * 0.24).sin()).collect();
        let (all, n) = bank.extract(&input).unwrap();
        assert_eq!(n, 64);
        for start in [0, 32] {
            let (part, len) = bank
                .extract(&input[start * HOP..(start + 33) * HOP])
                .unwrap();
            assert_eq!(len, 32);
            for band in 0..BANDS {
                assert_eq!(&part[band * 32..][..32], &all[band * n + start..][..32]);
            }
        }
        let (zero, n) = bank.extract(&[0.; 2 * HOP]).unwrap();
        assert_eq!(n, 1);
        assert_eq!(&zero[..4], &[1e-9_f32.ln(), 0., 0., 0.]);
    }
}
