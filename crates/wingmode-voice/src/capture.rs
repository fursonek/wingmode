//! Microphone capture: push to talk, mono f32, with a live level for the waveform.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

use crate::endpoint::{Endpoint, State};
use crate::{Result, err};

/// Longest recording kept; anything after it is dropped.
pub const MAX: Duration = Duration::from_secs(120);

/// Audio taken from the microphone.
#[derive(Debug, Clone, Default)]
pub struct Recording {
    pub rate: u32,
    pub samples: Vec<f32>,
}

impl Recording {
    pub fn duration(&self) -> Duration {
        if self.rate == 0 {
            return Duration::ZERO;
        }
        Duration::from_secs_f64(self.samples.len() as f64 / f64::from(self.rate))
    }
}

/// A live microphone recording. It records from [`Recorder::start`] until
/// [`Recorder::stop`] or until it is dropped.
pub struct Recorder {
    stream: cpal::Stream,
    buf: Arc<Mutex<Vec<f32>>>,
    level: Arc<AtomicU32>,
    state: Arc<AtomicU8>,
    spoke: Arc<AtomicBool>,
    rate: u32,
    started: Instant,
    pub device: String,
}

impl Recorder {
    /// Open the default microphone and start recording.
    pub fn start() -> Result<Self> {
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .ok_or_else(|| err("No microphone found."))?;
        let name = device
            .description()
            .map(|d| d.name().to_owned())
            .unwrap_or_else(|_| "Microphone".into());
        let supported = device
            .default_input_config()
            .map_err(|e| err(format!("The microphone cannot be opened: {e}")))?;
        let channels = usize::from(supported.channels()).max(1);
        let rate = supported.sample_rate();
        let config = supported.config();
        let cap = (rate as usize) * (MAX.as_secs() as usize);
        let buf = Arc::new(Mutex::new(Vec::with_capacity(rate as usize * 10)));
        let level = Arc::new(AtomicU32::new(0));
        let state = Arc::new(AtomicU8::new(0));
        let spoke = Arc::new(AtomicBool::new(false));

        let sink = Sink {
            buf: buf.clone(),
            level: level.clone(),
            state: state.clone(),
            spoke: spoke.clone(),
            endpoint: Mutex::new(Endpoint::new()),
            rate,
            channels,
            cap,
        };
        let stream = match supported.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, config, sink),
            SampleFormat::I16 => build::<i16>(&device, config, sink),
            SampleFormat::I32 => build::<i32>(&device, config, sink),
            SampleFormat::U16 => build::<u16>(&device, config, sink),
            SampleFormat::U8 => build::<u8>(&device, config, sink),
            SampleFormat::I8 => build::<i8>(&device, config, sink),
            SampleFormat::F64 => build::<f64>(&device, config, sink),
            other => return Err(err(format!("Unsupported microphone format {other}."))),
        }?;
        stream
            .play()
            .map_err(|e| err(format!("The microphone cannot start: {e}")))?;
        Ok(Self {
            stream,
            buf,
            level,
            state,
            spoke,
            rate,
            started: Instant::now(),
            device: name,
        })
    }

    /// Loudness of the latest audio, 0 to 1.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    /// Whether the person has stopped talking (see [`crate::endpoint`]).
    pub fn state(&self) -> State {
        match self.state.load(Ordering::Relaxed) {
            1 => State::Ended,
            2 => State::Nothing,
            _ => State::Listening,
        }
    }

    /// Whether real speech has been heard yet (not just a click or the room).
    pub fn heard(&self) -> bool {
        self.spoke.load(Ordering::Relaxed)
    }

    /// The audio so far, without stopping: for a live transcript while the person talks.
    pub fn snapshot(&self) -> Recording {
        Recording {
            rate: self.rate,
            samples: self.buf.lock().unwrap_or_else(|p| p.into_inner()).clone(),
        }
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    /// Stop recording and hand over the audio.
    pub fn stop(self) -> Recording {
        let _ = self.stream.pause();
        drop(self.stream);
        let samples = std::mem::take(&mut *self.buf.lock().unwrap_or_else(|p| p.into_inner()));
        Recording {
            rate: self.rate,
            samples,
        }
    }
}

struct Sink {
    buf: Arc<Mutex<Vec<f32>>>,
    level: Arc<AtomicU32>,
    state: Arc<AtomicU8>,
    spoke: Arc<AtomicBool>,
    endpoint: Mutex<Endpoint>,
    rate: u32,
    channels: usize,
    cap: usize,
}

impl Sink {
    fn push<T: SizedSample>(&self, data: &[T])
    where
        f32: FromSample<T>,
    {
        let mut sum = 0.0f32;
        let mut n = 0usize;
        let mut buf = self.buf.lock().unwrap_or_else(|p| p.into_inner());
        for frame in data.chunks(self.channels) {
            let mono = frame
                .iter()
                .map(|s| <f32 as FromSample<T>>::from_sample_(*s))
                .sum::<f32>()
                / frame.len() as f32;
            sum += mono * mono;
            n += 1;
            if buf.len() < self.cap {
                buf.push(mono);
            }
        }
        if n > 0 {
            // RMS, lifted so ordinary speech (about 0.05 RMS) fills most of the meter.
            let rms = (sum / n as f32).sqrt();
            let shown = (rms * 8.0).sqrt().min(1.0);
            self.level.store(shown.to_bits(), Ordering::Relaxed);
            let ms = n as f32 * 1000.0 / self.rate.max(1) as f32;
            let mut ep = self.endpoint.lock().unwrap_or_else(|p| p.into_inner());
            let s = match ep.feed(rms, ms) {
                State::Listening => 0,
                State::Ended => 1,
                State::Nothing => 2,
            };
            if ep.heard() {
                self.spoke.store(true, Ordering::Relaxed);
            }
            if self.state.load(Ordering::Relaxed) == 0 {
                self.state.store(s, Ordering::Relaxed);
            }
        }
    }
}

fn build<T>(device: &cpal::Device, config: cpal::StreamConfig, sink: Sink) -> Result<cpal::Stream>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let warned = AtomicBool::new(false);
    device
        .build_input_stream::<T, _, _>(
            config,
            move |data: &[T], _| sink.push(data),
            move |e| {
                if !warned.swap(true, Ordering::Relaxed) {
                    tracing::warn!("microphone: {e}");
                }
            },
            None,
        )
        .map_err(|e| err(format!("The microphone cannot be opened: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_is_mixed_down_and_capped() {
        let sink = Sink {
            buf: Arc::new(Mutex::new(Vec::new())),
            level: Arc::new(AtomicU32::new(0)),
            state: Arc::new(AtomicU8::new(0)),
            spoke: Arc::default(),
            endpoint: Mutex::new(Endpoint::new()),
            rate: 16_000,
            channels: 2,
            cap: 3,
        };
        sink.push(&[1.0f32, 0.0, 0.5, 0.5, -1.0, -1.0, 0.2, 0.2]);
        assert_eq!(*sink.buf.lock().unwrap(), vec![0.5, 0.5, -1.0]);
        assert!(f32::from_bits(sink.level.load(Ordering::Relaxed)) > 0.5);
    }

    #[test]
    fn i16_becomes_unit_range() {
        let sink = Sink {
            buf: Arc::new(Mutex::new(Vec::new())),
            level: Arc::new(AtomicU32::new(0)),
            state: Arc::new(AtomicU8::new(0)),
            spoke: Arc::default(),
            endpoint: Mutex::new(Endpoint::new()),
            rate: 16_000,
            channels: 1,
            cap: 10,
        };
        sink.push(&[i16::MAX, 0, i16::MIN]);
        let b = sink.buf.lock().unwrap();
        assert!((b[0] - 1.0).abs() < 1e-3 && b[1] == 0.0 && (b[2] + 1.0).abs() < 1e-3);
    }
}
