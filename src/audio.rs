//! Mono capture on the default Core Audio input. No files or sockets on the live path.
use std::path::Path;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed},
};

use anyhow::{Context, Result, bail, ensure};
use cpal::{
    FromSample, Sample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use rubato::{FftFixedInOut, Resampler};

pub const RATE: usize = 16_000;
pub const LIMIT_SECONDS: usize = 300;

pub struct Audio {
    pub samples: Vec<f32>,
    pub rate: usize,
}

#[derive(Default)]
pub struct Meter {
    amplitude: AtomicU32,
    pub frames: AtomicUsize,
    pub failed: AtomicBool,
}

impl Meter {
    /// Peak of the RMS levels since the last UI frame, scaled to 0..1.
    pub fn level(&self) -> f32 {
        let rms = f32::from_bits(self.amplitude.swap(0, Relaxed));
        ((rms.max(1e-4).log10() + 3.0) / 2.4).clamp(0.0, 1.0)
    }
}

pub struct Microphone {
    stream: cpal::Stream,
    buffer: Arc<Mutex<Vec<f32>>>,
    rate: usize,
}

impl Microphone {
    pub fn rate(&self) -> usize {
        self.rate
    }
    pub fn open(meter: Arc<Meter>) -> Result<Self> {
        let device = cpal::default_host()
            .default_input_device()
            .context("Нет доступного микрофона")?;
        let config = device
            .default_input_config()
            .context("Проверьте микрофон в настройках звука")?;
        let rate = config.sample_rate() as usize;
        ensure!(
            (8000..=384000).contains(&rate) && config.channels() > 0,
            "Неизвестный формат микрофона"
        );

        // Reserve virtual memory once. The audio callback never reallocates or waits.
        let buffer = Arc::new(Mutex::new(Vec::with_capacity(rate * LIMIT_SECONDS)));
        let stream = match config.sample_format() {
            SampleFormat::F32 => input::<f32>,
            SampleFormat::F64 => input::<f64>,
            SampleFormat::I16 => input::<i16>,
            SampleFormat::I32 => input::<i32>,
            SampleFormat::U16 => input::<u16>,
            _ => bail!("Формат микрофона не поддерживается"),
        }(&device, config.into(), buffer.clone(), meter)
        .context("Не удалось открыть микрофон")?;
        stream.play().context("Не удалось включить микрофон")?;
        Ok(Self {
            stream,
            buffer,
            rate,
        })
    }

    // Copy only a short rolling window. Do not hold the audio lock during VAD.
    pub fn tail(&self) -> Option<(usize, Audio)> {
        let mut samples = Vec::with_capacity(self.rate);
        let buffer = self.buffer.try_lock().ok()?;
        let offset = buffer.len().saturating_sub(self.rate);
        samples.extend_from_slice(&buffer[offset..]);
        Some((
            buffer.len(),
            Audio {
                samples,
                rate: self.rate,
            },
        ))
    }

    pub fn finish(self) -> Result<Audio> {
        drop(self.stream);
        let mut samples = self
            .buffer
            .lock()
            .map_err(|_| anyhow::anyhow!("Ошибка записи"))?;
        ensure!(!samples.is_empty(), "Нет звука с микрофона");
        Ok(Audio {
            samples: std::mem::take(&mut *samples),
            rate: self.rate,
        })
    }

    /// Reserve outside the lock. Only one short copy competes with Core Audio.
    pub fn packet(&self, index: usize) -> Option<Audio> {
        let range = packet_range(self.rate, index);
        let mut samples = Vec::with_capacity(range.len());
        samples.extend_from_slice(self.buffer.try_lock().ok()?.get(range)?);
        Some(Audio {
            samples,
            rate: self.rate,
        })
    }
}

pub fn packet_range(rate: usize, index: usize) -> std::ops::Range<usize> {
    use crate::gigaam::{PACKET, STRIDE};
    // Calculate each edge from the absolute sample clock, including 44.1 kHz.
    let at = |i| (i * rate + RATE / 2) / RATE;
    at(index * STRIDE)..at(index * STRIDE + PACKET)
}

fn input<T: SizedSample + Sample>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    buffer: Arc<Mutex<Vec<f32>>>,
    meter: Arc<Meter>,
) -> Result<cpal::Stream, cpal::Error>
where
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let max_len = config.sample_rate as usize * LIMIT_SECONDS;
    let errors = meter.clone();
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            let Ok(mut buf) = buffer.try_lock() else {
                return;
            };
            let start = buf.len();
            for frame in data.chunks_exact(channels).take(max_len - start) {
                buf.push(mono(frame));
            }
            if buf.len() != start {
                let power =
                    buf[start..].iter().map(|s| s * s).sum::<f32>() / (buf.len() - start) as f32;
                meter.amplitude.fetch_max(power.sqrt().to_bits(), Relaxed);
                meter.frames.store(buf.len(), Relaxed);
            }
        },
        move |error| {
            if !matches!(
                error.kind(),
                cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied
            ) {
                errors.failed.store(true, Relaxed);
            }
        },
        None,
    )
}

fn mono<T: Sample>(frame: &[T]) -> f32
where
    f32: FromSample<T>,
{
    let sample = frame.iter().copied().map(f32::from_sample).sum::<f32>() / frame.len() as f32;
    if sample.is_finite() {
        sample.clamp(-1., 1.)
    } else {
        0.
    }
}

impl Audio {
    /// The CLI follows the same channel mixing and resampling path as the microphone.
    pub fn read(path: &Path) -> Result<Self> {
        let mut reader = hound::WavReader::open(path)?;
        let spec = reader.spec();
        let rate = spec.sample_rate as usize;
        let channels = spec.channels as usize;
        ensure!(
            (8000..=384000).contains(&rate) && channels > 0,
            "Неподдерживаемая частота или число каналов"
        );
        ensure!(
            reader.duration() as usize <= rate * LIMIT_SECONDS,
            "Файл длиннее 5 минут"
        );
        let data = match spec.sample_format {
            hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<Vec<_>, _>>()?,
            hound::SampleFormat::Int => {
                let scale = 2.0f32.powi(spec.bits_per_sample as i32 - 1);
                reader
                    .samples::<i32>()
                    .map(|s| s.map(|x| x as f32 / scale))
                    .collect::<Result<Vec<_>, _>>()?
            }
        };
        let samples = data.chunks_exact(channels).map(mono).collect();
        Ok(Self { samples, rate })
    }

    pub fn at_16k(self) -> Result<Vec<f32>> {
        if self.rate == RATE || self.samples.is_empty() {
            return Ok(self.samples);
        }
        let mut fft = FftFixedInOut::<f32>::new(self.rate, RATE, 2048, 1)?;
        let len = (self.samples.len() * RATE + self.rate / 2) / self.rate;
        let delay = fft.output_delay();
        let step = fft.input_frames_next();
        let mut out = fft.output_buffer_allocate(true);
        let mut samples = Vec::with_capacity(len + delay + fft.output_frames_max());
        let mut scratch = vec![0.; step];
        // Pad the last block and drain the filter delay, including a trailing partial word.
        for chunk in self.samples.chunks(step).chain(std::iter::once(&[][..])) {
            let block = if chunk.len() == step {
                chunk
            } else {
                scratch.fill(0.);
                scratch[..chunk.len()].copy_from_slice(chunk);
                &scratch
            };
            let (_, count) = fft.process_into_buffer(&[block], &mut out, None)?;
            samples.extend_from_slice(&out[0][..count]);
        }
        samples.drain(..delay);
        samples.truncate(len);
        Ok(samples)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_and_formats() {
        assert_eq!(mono(&[1f32, -1.]), 0.);
        assert_eq!(mono(&[f32::NAN, 0.2]), 0.);
        assert_eq!(mono(&[i16::MIN]), -1.);
        assert_eq!(mono(&[16384i16, 0]), 0.25);
    }

    #[test]
    fn resampling_handles_device_rates_and_does_not_clip_the_tail() {
        for rate in [8000, 16000, 22050, 44100, 48000, 96000] {
            let mut samples = vec![0.0; rate + 137];
            samples[rate..].fill(0.4);
            let audio = Audio { samples, rate }.at_16k().unwrap();
            assert_eq!(audio.len(), ((rate + 137) * RATE + rate / 2) / rate);
            assert!(audio[RATE + 6] > 0.35);
            assert!(audio[RATE - 6].abs() < 0.05);
        }
    }

    #[test]
    fn reject_frequencies_above_nyquist() {
        let samples = (0..48000)
            .map(|i| (i as f32 * std::f32::consts::FRAC_PI_2).sin())
            .collect();
        let audio = Audio {
            samples,
            rate: 48000,
        }
        .at_16k()
        .unwrap();
        assert!(audio[300..15700].iter().all(|x| x.abs() < 0.01));
    }
}
