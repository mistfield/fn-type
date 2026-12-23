//! Mono capture on the default Core Audio input. No files or sockets on the live path.
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
};

use anyhow::{Context, Result, bail, ensure};
use cpal::{
    FromSample, Sample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use rtrb::{Consumer, Producer, RingBuffer};
use rubato::{FftFixedInOut, Resampler};

pub const RATE: usize = 16_000;

pub struct Audio {
    pub samples: Vec<f32>,
    pub rate: usize,
}

#[derive(Default)]
pub struct Meter {
    amplitude: AtomicU32,
    pub failed: AtomicBool,
}

impl Meter {
    /// Peak of the RMS levels since the last UI frame, scaled to 0..1.
    pub fn level(&self) -> f32 {
        let rms = f32::from_bits(self.amplitude.swap(0, Relaxed));
        scale(rms)
    }
}

fn scale(rms: f32) -> f32 {
    ((rms.max(1e-4).log10() + 3.0) / 2.4).clamp(0.0, 1.0)
}

pub fn demo_levels(path: &Path) -> Result<Vec<f32>> {
    let audio = Audio::read(path)?;
    Ok(audio
        .samples
        .chunks(audio.rate / 30)
        .map(|samples| {
            scale((samples.iter().map(|v| v * v).sum::<f32>() / samples.len() as f32).sqrt())
        })
        .collect())
}

pub struct Microphone {
    stream: cpal::Stream,
    buffer: Consumer<f32>,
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

        // The real-time callback never allocates, waits or competes for a lock.
        let (writer, buffer) = RingBuffer::new(rate * 4);
        let stream = match config.sample_format() {
            SampleFormat::F32 => input::<f32>,
            SampleFormat::F64 => input::<f64>,
            SampleFormat::I16 => input::<i16>,
            SampleFormat::I32 => input::<i32>,
            SampleFormat::U16 => input::<u16>,
            _ => bail!("Формат микрофона не поддерживается"),
        }(&device, config.into(), writer, meter)
        .context("Не удалось открыть микрофон")?;
        stream.play().context("Не удалось включить микрофон")?;
        Ok(Self {
            stream,
            buffer,
            rate,
        })
    }

    pub fn drain(&mut self, out: &mut Vec<f32>) {
        drain(&mut self.buffer, out);
    }

    pub fn finish(mut self, out: &mut Vec<f32>) {
        drop(self.stream);
        drain(&mut self.buffer, out);
    }
}

fn drain(buffer: &mut Consumer<f32>, out: &mut Vec<f32>) {
    let count = buffer.slots();
    if let Ok(chunk) = buffer.read_chunk(count) {
        let (a, b) = chunk.as_slices();
        out.extend_from_slice(a);
        out.extend_from_slice(b);
        chunk.commit_all();
    }
}

fn input<T: SizedSample + Sample>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut buffer: Producer<f32>,
    meter: Arc<Meter>,
) -> Result<cpal::Stream, cpal::Error>
where
    f32: FromSample<T>,
{
    let channels = config.channels as usize;

    let errors = meter.clone();
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            let mut power = 0.;
            let mut count = 0;
            for frame in data.chunks_exact(channels) {
                let value = mono(frame);
                if buffer.push(value).is_err() {
                    meter.failed.store(true, Relaxed);
                    break;
                }
                power += value * value;
                count += 1;
            }
            if count > 0 {
                meter
                    .amplitude
                    .fetch_max((power / count as f32).sqrt().to_bits(), Relaxed);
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
    fn wrapped_capture_ring_drains_in_order_including_final_samples() {
        let (mut tx, mut rx) = RingBuffer::new(5);
        let mut out = vec![];
        for n in 1..=4 {
            tx.push(n as f32).unwrap();
        }
        drain(&mut rx, &mut out);
        for n in 5..=9 {
            tx.push(n as f32).unwrap();
        }
        drop(tx);
        drain(&mut rx, &mut out);
        drain(&mut rx, &mut out);
        assert_eq!(out, vec![1., 2., 3., 4., 5., 6., 7., 8., 9.]);
    }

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
