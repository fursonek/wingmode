//! Plays speech on the default output device, and says how much of it has been heard.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

use crate::{Result, echo, err};

struct Shared {
    queue: Mutex<VecDeque<f32>>,
    /// Frames (at the device rate) that reached the speakers.
    played: Arc<AtomicU64>,
}

/// An open output stream. Push mono audio at any rate; it is resampled for the device.
pub struct Player {
    stream: cpal::Stream,
    shared: Arc<Shared>,
    rate: u32,
}

impl Player {
    pub fn start() -> Result<Self> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .map(|d| crate::capture::itself(&host, d))
            .ok_or_else(|| err("No speakers found."))?;
        let supported = device
            .default_output_config()
            .map_err(|e| err(format!("The speakers cannot be opened: {e}")))?;
        let channels = usize::from(supported.channels()).max(1);
        let rate = supported.sample_rate();
        let config = supported.config();
        let shared = Arc::new(Shared {
            queue: Mutex::new(VecDeque::new()),
            played: Arc::new(AtomicU64::new(0)),
        });
        let s = shared.clone();
        let id = echo::open(rate);
        let stream = match supported.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, config, s, channels, id),
            SampleFormat::I16 => build::<i16>(&device, config, s, channels, id),
            SampleFormat::I32 => build::<i32>(&device, config, s, channels, id),
            SampleFormat::U16 => build::<u16>(&device, config, s, channels, id),
            SampleFormat::F64 => build::<f64>(&device, config, s, channels, id),
            other => return Err(err(format!("Unsupported speaker format {other}."))),
        }?;
        stream
            .play()
            .map_err(|e| err(format!("The speakers cannot start: {e}")))?;
        Ok(Self {
            stream,
            shared,
            rate,
        })
    }

    /// The device's rate: [`Player::played`] counts frames at this rate.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Queue mono `samples` made at `rate`. Returns how many device frames they take.
    pub fn push(&self, samples: &[f32], rate: u32) -> u64 {
        let out = resample(samples, rate, self.rate);
        let n = out.len() as u64;
        self.shared
            .queue
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .extend(out);
        n
    }

    pub fn played(&self) -> u64 {
        self.shared.played.load(Ordering::Relaxed)
    }

    /// The played-frames counter, to watch from another thread.
    pub fn counter(&self) -> Arc<AtomicU64> {
        self.shared.played.clone()
    }

    /// Frames still waiting to be played.
    pub fn pending(&self) -> usize {
        self.shared
            .queue
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .len()
    }

    /// Cut off whatever is still queued.
    pub fn clear(&self) {
        self.shared
            .queue
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.stream.pause();
    }
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    shared: Arc<Shared>,
    channels: usize,
    id: u64,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
    f32: FromSample<T>,
{
    device
        .build_output_stream::<T, _, _>(
            config,
            move |data: &mut [T], _| {
                let mut q = shared.queue.lock().unwrap_or_else(|p| p.into_inner());
                let mut real = 0u64;
                for frame in data.chunks_mut(channels) {
                    let v = match q.pop_front() {
                        Some(v) => {
                            real += 1;
                            v
                        }
                        None => 0.0,
                    };
                    let s = <T as FromSample<f32>>::from_sample_(v);
                    frame.iter_mut().for_each(|o| *o = s);
                }
                drop(q);
                shared.played.fetch_add(real, Ordering::Relaxed);
                let mono = data.iter().step_by(channels);
                echo::note(id, mono.map(|s| f32::from_sample_(*s)));
            },
            |e| tracing::warn!("speakers: {e}"),
            None,
        )
        .map_err(|e| err(format!("The speakers cannot be opened: {e}")))
}

/// Linear resampling: plenty for speech going to speakers.
fn resample(samples: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || samples.is_empty() || from == 0 || to == 0 {
        return samples.to_vec();
    }
    let ratio = f64::from(from) / f64::from(to);
    let n = ((samples.len() as f64) / ratio).floor() as usize;
    (0..n)
        .map(|i| {
            let pos = i as f64 * ratio;
            let k = pos as usize;
            let frac = (pos - k as f64) as f32;
            let a = samples[k.min(samples.len() - 1)];
            let b = samples[(k + 1).min(samples.len() - 1)];
            a + (b - a) * frac
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opens the speakers and plays half a second of silence: `cargo test -p wingmode-voice
    /// silence_plays -- --ignored`.
    #[test]
    #[ignore]
    fn silence_plays() {
        let p = Player::start().unwrap();
        let n = p.push(&vec![0.0; 22_050], 44_100);
        let t0 = std::time::Instant::now();
        while p.played() < n && t0.elapsed() < std::time::Duration::from_secs(3) {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(p.played(), n);
        assert_eq!(p.pending(), 0);
        println!("device {} Hz, {n} frames in {:?}", p.rate(), t0.elapsed());
    }

    #[test]
    fn resampling_keeps_length_in_time() {
        let one_second = vec![0.5f32; 44_100];
        assert_eq!(resample(&one_second, 44_100, 48_000).len(), 48_000);
        assert_eq!(resample(&one_second, 44_100, 44_100).len(), 44_100);
        let ramp: Vec<f32> = (0..4).map(|i| i as f32).collect();
        assert_eq!(
            resample(&ramp, 2, 4),
            vec![0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.0]
        );
    }
}
