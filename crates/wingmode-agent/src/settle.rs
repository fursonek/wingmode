//! Settle detection: after a batch of actions, wait until the screen stops changing instead of
//! a fixed pause.
//!
//! The wait is at least `min` (an app needs a moment to start reacting), then ends once no
//! meaningful change has arrived for `quiet`, and never lasts longer than `ceiling` (a video or
//! a spinner keeps changing forever). A change is meaningful when its dirty rectangles cover
//! more than `tiny` pixels, so a blinking caret does not keep the wait going.

use std::time::{Duration, Instant};

use wingmode_core::{Result, ScreenSource};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettlePolicy {
    pub min: Duration,
    pub quiet: Duration,
    pub ceiling: Duration,
    /// Changes covering at most this many pixels do not count.
    pub tiny: u64,
}

impl Default for SettlePolicy {
    fn default() -> Self {
        Self {
            min: Duration::from_millis(100),
            quiet: Duration::from_millis(80),
            ceiling: Duration::from_millis(1500),
            tiny: 600,
        }
    }
}

impl SettlePolicy {
    /// No wait at all (tests, and replays).
    pub const fn none() -> Self {
        Self {
            min: Duration::ZERO,
            quiet: Duration::ZERO,
            ceiling: Duration::ZERO,
            tiny: 0,
        }
    }
}

/// How a settle wait went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settled {
    pub waited: Duration,
    /// Meaningful changes seen while waiting.
    pub changes: u32,
    /// The ceiling ended the wait, not quiet.
    pub hit_ceiling: bool,
    /// `stop` asked to end the wait.
    pub stopped: bool,
}

/// How often a wait checks `stop`.
const POLL: Duration = Duration::from_millis(20);
/// Largest repeating identical region treated as a background spinner/ad rather than real progress.
const SPINNER_MAX_AREA: u64 = 25_000;
/// Minimum elapsed time before a repeating spinner can end the wait early.
const SPINNER_MIN_WAIT: Duration = Duration::from_millis(550);
/// Consecutive identical dirty regions required to classify a change as a looping spinner.
const SPINNER_STREAK: u32 = 8;

/// Waits for the screen to settle. `stop` is checked every 20 ms.
pub fn settle<S: ScreenSource + ?Sized>(
    screen: &mut S,
    policy: SettlePolicy,
    mut stop: impl FnMut() -> bool,
) -> Result<Settled> {
    let start = Instant::now();
    let mut last_change = start;
    let mut changes = 0;
    let mut last_dirty: Option<Vec<wingmode_core::Rect>> = None;
    let mut same_dirty_streak = 0u32;
    let done = |hit_ceiling, stopped, changes| Settled {
        waited: start.elapsed(),
        changes,
        hit_ceiling,
        stopped,
    };
    if policy.ceiling.is_zero() {
        return Ok(done(false, false, 0));
    }
    loop {
        if stop() {
            return Ok(done(false, true, changes));
        }
        let now = Instant::now();
        let since_start = now - start;
        if since_start >= policy.ceiling {
            return Ok(done(true, false, changes));
        }
        if since_start >= policy.min && now - last_change >= policy.quiet {
            return Ok(done(false, false, changes));
        }
        // Wait for the next frame, but not past the moment the wait could end.
        let until_quiet = (last_change + policy.quiet).saturating_duration_since(now);
        let until_min = policy.min.saturating_sub(since_start);
        let wait = until_quiet
            .max(until_min)
            .min(policy.ceiling - since_start)
            .clamp(Duration::from_millis(1), POLL);
        if let Some(frame) = screen.next_frame(wait)? {
            let area: u64 = if frame.dirty.is_empty() {
                u64::MAX
            } else {
                frame
                    .dirty
                    .iter()
                    .map(|r| r.w.max(0) as u64 * r.h.max(0) as u64)
                    .sum()
            };
            if area > policy.tiny {
                if !frame.dirty.is_empty()
                    && area < SPINNER_MAX_AREA
                    && last_dirty.as_deref() == Some(frame.dirty.as_slice())
                {
                    same_dirty_streak += 1;
                    if same_dirty_streak >= SPINNER_STREAK && since_start >= SPINNER_MIN_WAIT {
                        return Ok(done(false, false, changes));
                    }
                } else {
                    last_dirty = (!frame.dirty.is_empty()).then(|| frame.dirty.clone());
                    same_dirty_streak = 1;
                }
                changes += 1;
                last_change = Instant::now();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use wingmode_core::{Frame, MonitorId, MonitorInfo, Rect};

    /// Changes `area` pixels on each frame until `busy_for` has passed, then goes quiet.
    struct Busy {
        info: MonitorInfo,
        start: Instant,
        busy_for: Duration,
        area: i32,
        every: Duration,
    }

    impl Busy {
        fn new(busy_for: Duration, area: i32) -> Self {
            Self {
                info: MonitorInfo {
                    id: MonitorId(0),
                    name: "fake".into(),
                    bounds: Rect::new(0, 0, 100, 100),
                    scale: 1.0,
                    primary: true,
                },
                start: Instant::now(),
                busy_for,
                area,
                every: Duration::from_millis(16),
            }
        }

        fn frame(&self) -> Frame {
            Frame {
                monitor: self.info.clone(),
                seq: 0,
                captured_at: Instant::now(),
                width: 1,
                height: 1,
                data: Arc::from(vec![0u8; 4]),
                dirty: vec![Rect::new(0, 0, self.area, 1)],
            }
        }
    }

    impl ScreenSource for Busy {
        fn monitor(&self) -> &MonitorInfo {
            &self.info
        }
        fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>> {
            if self.start.elapsed() < self.busy_for {
                std::thread::sleep(self.every.min(timeout));
                Ok(Some(self.frame()))
            } else {
                std::thread::sleep(timeout);
                Ok(None)
            }
        }
        fn latest(&mut self) -> Result<Frame> {
            Ok(self.frame())
        }
    }

    #[test]
    fn a_still_screen_settles_after_the_minimum() {
        let mut s = Busy::new(Duration::ZERO, 10_000);
        let r = settle(&mut s, SettlePolicy::default(), || false).unwrap();
        assert!(r.waited >= Duration::from_millis(100));
        assert!(r.waited < Duration::from_millis(250), "{r:?}");
        assert_eq!(r.changes, 0);
    }

    #[test]
    fn waits_out_an_animation_then_stops_when_quiet() {
        let mut s = Busy::new(Duration::from_millis(300), 10_000);
        let r = settle(&mut s, SettlePolicy::default(), || false).unwrap();
        assert!(r.waited >= Duration::from_millis(370), "{r:?}");
        assert!(r.waited < Duration::from_millis(700), "{r:?}");
        assert!(r.changes > 5);
        assert!(!r.hit_ceiling);
    }

    #[test]
    fn a_caret_does_not_count() {
        let mut s = Busy::new(Duration::from_secs(10), 40);
        let r = settle(&mut s, SettlePolicy::default(), || false).unwrap();
        assert!(r.waited < Duration::from_millis(250), "{r:?}");
        assert_eq!(r.changes, 0);
    }

    #[test]
    fn a_video_hits_the_ceiling() {
        let mut s = Busy::new(Duration::from_secs(10), 10_000);
        let policy = SettlePolicy {
            ceiling: Duration::from_millis(400),
            ..SettlePolicy::default()
        };
        let r = settle(&mut s, policy, || false).unwrap();
        assert!(r.hit_ceiling);
        assert!(r.waited < Duration::from_millis(500), "{r:?}");
    }

    #[test]
    fn stop_ends_the_wait() {
        let mut s = Busy::new(Duration::from_secs(10), 10_000);
        let r = settle(&mut s, SettlePolicy::default(), || true).unwrap();
        assert!(r.stopped);
    }

    #[test]
    fn looping_spinner_settles_before_ceiling() {
        let mut s = Busy::new(Duration::from_secs(10), 2_400);
        let r = settle(&mut s, SettlePolicy::default(), || false).unwrap();
        assert!(!r.hit_ceiling);
        assert!(r.waited >= Duration::from_millis(550), "{r:?}");
        assert!(r.waited < Duration::from_millis(1000), "{r:?}");
    }
}
