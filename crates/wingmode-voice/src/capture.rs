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
    endpoint: Arc<Mutex<Endpoint>>,
    rate: u32,
    started: Instant,
    id: Option<cpal::DeviceId>,
    pub device: String,
}

impl Recorder {
    /// Open the default microphone and start recording.
    pub fn start() -> Result<Self> {
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .map(|d| itself(&host, d))
            .ok_or_else(|| err("No microphone found."))?;
        let id = device.id().ok();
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
        let endpoint = Arc::new(Mutex::new(Endpoint::new()));

        let sink = Sink {
            buf: buf.clone(),
            level: level.clone(),
            state: state.clone(),
            spoke: spoke.clone(),
            endpoint: endpoint.clone(),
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
            endpoint,
            rate,
            started: Instant::now(),
            id,
            device: name,
        })
    }

    /// Whether Windows still has this as its default microphone.
    pub fn is_default(&self) -> bool {
        let now = cpal::default_host().default_input_device();
        now.and_then(|d| d.id().ok()) == self.id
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

    /// The audio after the first `from` of what is kept.
    pub fn since(&self, from: Duration) -> Recording {
        let buf = self.buf.lock().unwrap_or_else(|p| p.into_inner());
        Recording {
            rate: self.rate,
            samples: buf[samples_in(self.rate, from).min(buf.len())..].to_vec(),
        }
    }

    /// Of the first `seen`, keeps only the last `keep`. Returns how much of it is left.
    pub fn keep_last(&self, keep: Duration, seen: Duration) -> Duration {
        let mut buf = self.buf.lock().unwrap_or_else(|p| p.into_inner());
        trim(&mut buf, self.rate, keep, seen)
    }

    /// Waits for speech and its end afresh; the audio that is there stays.
    pub fn begin_again(&mut self) {
        // The microphone thread holds the endpoint while it writes the other two.
        let mut ep = self.endpoint.lock().unwrap_or_else(|p| p.into_inner());
        *ep = Endpoint::new();
        self.state.store(0, Ordering::Relaxed);
        self.spoke.store(false, Ordering::Relaxed);
        self.started = Instant::now();
    }

    pub fn rate(&self) -> u32 {
        self.rate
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

/// The device behind "the default device". cpal opens the default one on threads that Windows
/// lends out, and one of those in the wrong mode ("Cannot change thread mode after it is set")
/// leaves the app without sound and microphone until it is restarted. This one opens on ours.
pub(crate) fn itself(host: &cpal::Host, default: cpal::Device) -> cpal::Device {
    let id = default.id().ok();
    id.and_then(|id| host.device_by_id(&id)).unwrap_or(default)
}

fn samples_in(rate: u32, d: Duration) -> usize {
    (d.as_secs_f64() * f64::from(rate)).round() as usize
}

fn trim(buf: &mut Vec<f32>, rate: u32, keep: Duration, seen: Duration) -> Duration {
    let old = samples_in(rate, seen.saturating_sub(keep)).min(buf.len());
    buf.drain(..old);
    seen.min(keep)
}

struct Sink {
    buf: Arc<Mutex<Vec<f32>>>,
    level: Arc<AtomicU32>,
    state: Arc<AtomicU8>,
    spoke: Arc<AtomicBool>,
    endpoint: Arc<Mutex<Endpoint>>,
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
    device
        .build_input_stream::<T, _, _>(
            config,
            move |data: &[T], _| sink.push(data),
            |e| tracing::warn!("microphone: {e}"),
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
            endpoint: Arc::new(Mutex::new(Endpoint::new())),
            rate: 16_000,
            channels: 2,
            cap: 3,
        };
        sink.push(&[1.0f32, 0.0, 0.5, 0.5, -1.0, -1.0, 0.2, 0.2]);
        assert_eq!(*sink.buf.lock().unwrap(), vec![0.5, 0.5, -1.0]);
        assert!(f32::from_bits(sink.level.load(Ordering::Relaxed)) > 0.5);
    }

    /// What the wake word does for hours: every sample is seen once, the memory stays small.
    #[test]
    fn trimming_loses_no_new_audio() {
        let keep = Duration::from_millis(1800);
        for rate in [16_000, 44_100, 48_000] {
            let (mut buf, mut fed, mut next) = (Vec::new(), Duration::ZERO, 0);
            for i in 0..20_000 {
                buf.extend((0..441 + i % 7).map(|k| ((next + k) % 1000) as f32));
                let from = samples_in(rate, fed);
                for x in &buf[from..] {
                    assert_eq!(*x, (next % 1000) as f32);
                    next += 1;
                }
                let new = (buf.len() - from) as f64 / f64::from(rate);
                let seen = fed + Duration::from_secs_f64(new);
                fed = trim(&mut buf, rate, keep, seen);
                assert!(buf.len() <= samples_in(rate, keep) + 1);
            }
        }
    }

    #[test]
    fn i16_becomes_unit_range() {
        let sink = Sink {
            buf: Arc::new(Mutex::new(Vec::new())),
            level: Arc::new(AtomicU32::new(0)),
            state: Arc::new(AtomicU8::new(0)),
            spoke: Arc::default(),
            endpoint: Arc::new(Mutex::new(Endpoint::new())),
            rate: 16_000,
            channels: 1,
            cap: 10,
        };
        sink.push(&[i16::MAX, 0, i16::MIN]);
        let b = sink.buf.lock().unwrap();
        assert!((b[0] - 1.0).abs() < 1e-3 && b[1] == 0.0 && (b[2] + 1.0).abs() < 1e-3);
    }
}
