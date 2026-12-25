//! When to draw the next picture: in step with the monitor, and no more often than it is worth.
//!
//! `SetTimer` only knows the system's tick of 15.6 ms. Pictures timed by it come 64 times a
//! second at best and never in step with the screen, which shows as stutter.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, INFINITE, SetWaitableTimer,
    TIMER_ALL_ACCESS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, QS_ALLINPUT,
};
use windows::core::PCWSTR;

/// Up to 144 Hz every refresh gets its picture; a faster monitor gets one for every second or
/// third. Nobody sees the difference, the processor would.
const SHORTEST: Duration = Duration::from_micros(6_900);
/// 60 pictures a second: below this motion stops looking smooth.
const SMOOTH: Duration = Duration::from_micros(16_700);

/// The time between two pictures while something moves. Drawing one takes `cost`: when that is
/// more than half of the time there is, fewer come, down to 60 a second.
pub fn moving(refresh: Duration, cost: Duration) -> Duration {
    let mut n = 1;
    while refresh * n < SHORTEST {
        n += 1;
    }
    while refresh * n < cost * 2 && refresh * (n + 1) <= SMOOTH {
        n += 1;
    }
    refresh * n
}

/// The same at rest, when only the mark breathes: about 60 a second for the small mark, 30 for
/// a card, which costs ten times as much to draw.
pub fn resting(refresh: Duration, cost: Duration) -> Duration {
    let wanted = if cost * 20 > SMOOTH {
        SMOOTH * 2
    } else {
        SMOOTH
    };
    let n = (wanted.as_secs_f64() / refresh.as_secs_f64()).round();
    refresh * (n as u32).max(1)
}

/// How the monitor refreshes: once at `at`, and again after each `every`.
#[derive(Debug, Clone, Copy)]
pub struct Refresh {
    at: Instant,
    pub every: Duration,
}

impl Refresh {
    /// What Windows says, or 60 a second when it does not.
    pub fn read() -> Self {
        Self::ask().unwrap_or_else(|| Self {
            at: Instant::now(),
            every: Duration::from_nanos(16_666_667),
        })
    }

    fn ask() -> Option<Self> {
        let mut t = DWM_TIMING_INFO {
            cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32,
            ..Default::default()
        };
        let (mut freq, mut now) = (0i64, 0i64);
        // SAFETY: fills three locals; the size of the first is set.
        unsafe {
            DwmGetCompositionTimingInfo(HWND::default(), &mut t).ok()?;
            QueryPerformanceFrequency(&mut freq).ok()?;
            QueryPerformanceCounter(&mut now).ok()?;
        }
        let here = Instant::now();
        let (period, blank) = (t.qpcRefreshPeriod, t.qpcVBlank);
        let secs = |ticks: u64| Duration::try_from_secs_f64(ticks as f64 / freq as f64).ok();
        let every = secs(period)?;
        if !(Duration::from_millis(1)..=Duration::from_millis(100)).contains(&every) {
            return None;
        }
        // The last refresh is behind us, or the next one just ahead.
        let away = secs((now as u64).abs_diff(blank))?;
        let at = if now as u64 >= blank {
            here.checked_sub(away)?
        } else {
            here.checked_add(away)?
        };
        Some(Self { at, every })
    }

    /// The refresh closest to `gap` after `last`; when that is over, the next one from `now`.
    pub fn after(&self, last: Instant, gap: Duration, now: Instant) -> Instant {
        let from_now = |t: Instant| match t.checked_duration_since(now) {
            Some(ahead) => ahead.as_secs_f64(),
            None => -now.duration_since(t).as_secs_f64(),
        };
        let (every, first) = (self.every.as_secs_f64(), from_now(self.at));
        let wanted = from_now(last + gap).max(0.0);
        let mut at = first + ((wanted - first) / every).round() * every;
        if at <= 0.0 {
            at += every;
        }
        now + Duration::from_secs_f64(at.max(0.0))
    }
}

/// Waits for a moment or for a message, whichever is first.
pub struct Alarm {
    /// `None` before Windows 10 1803: then the wait keeps to the system's tick.
    timer: Option<HANDLE>,
}

impl Alarm {
    pub fn new() -> Self {
        // SAFETY: an unnamed timer that this struct owns and closes.
        let timer = unsafe {
            CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
        };
        Self {
            timer: timer
                .inspect_err(|e| tracing::debug!("no exact timer: {e}"))
                .ok(),
        }
    }

    /// Returns at `until`, or as soon as this thread has a message. With `None` only a message
    /// ends the wait.
    pub fn wait(&self, until: Option<Instant>) {
        let left = until.map(|t| t.saturating_duration_since(Instant::now()));
        if left == Some(Duration::ZERO) {
            return;
        }
        let ms = left.map_or(INFINITE, |d| d.as_millis().min(60_000) as u32 + 1);
        // SAFETY: our own timer, and a wait for it and for this thread's messages. Negative
        // means "from now on", in steps of 100 ns.
        unsafe {
            if let (Some(timer), Some(left)) = (self.timer, left) {
                let due = -((left.as_nanos() / 100).min(i64::MAX as u128) as i64);
                if SetWaitableTimer(timer, &due, 0, None, None, false).is_ok() {
                    MsgWaitForMultipleObjectsEx(
                        Some(&[timer]),
                        INFINITE,
                        QS_ALLINPUT,
                        MWMO_INPUTAVAILABLE,
                    );
                    return;
                }
            }
            MsgWaitForMultipleObjectsEx(None, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }
}

impl Drop for Alarm {
    fn drop(&mut self) {
        if let Some(t) = self.timer {
            // SAFETY: closes our own timer, once.
            unsafe {
                let _ = CloseHandle(t);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hz(n: f64) -> Duration {
        Duration::from_secs_f64(1.0 / n)
    }

    fn per_second(gap: Duration) -> f64 {
        (1.0 / gap.as_secs_f64()).round()
    }

    const CHEAP: Duration = Duration::from_micros(300);

    #[test]
    fn motion_follows_the_monitor() {
        for (monitor, pictures) in [
            (60.0, 60.0),
            (59.94, 60.0),
            (75.0, 75.0),
            (120.0, 120.0),
            (143.98, 144.0),
            (165.0, 83.0),
            (240.0, 120.0),
            (360.0, 120.0),
        ] {
            assert_eq!(
                per_second(moving(hz(monitor), CHEAP)),
                pictures,
                "{monitor} Hz"
            );
        }
    }

    #[test]
    fn a_slow_computer_draws_fewer_but_stays_smooth() {
        let slow = Duration::from_millis(6);
        assert_eq!(per_second(moving(hz(240.0), slow)), 80.0);
        assert_eq!(per_second(moving(hz(120.0), slow)), 60.0);
        // Too slow for anything: no reason to skip pictures on top of that.
        let hopeless = Duration::from_millis(40);
        assert_eq!(per_second(moving(hz(60.0), hopeless)), 60.0);
        assert_eq!(per_second(moving(hz(240.0), hopeless)), 60.0);
    }

    #[test]
    fn at_rest_a_card_is_drawn_half_as_often_as_the_mark() {
        let card = Duration::from_millis(3);
        for monitor in [60.0, 120.0, 240.0] {
            assert_eq!(per_second(resting(hz(monitor), CHEAP)), 60.0);
            assert_eq!(per_second(resting(hz(monitor), card)), 30.0);
        }
        assert_eq!(per_second(resting(hz(144.0), CHEAP)), 72.0);
        assert_eq!(per_second(resting(hz(30.0), CHEAP)), 30.0);
    }

    #[test]
    fn pictures_keep_step_with_the_refresh() {
        let ms = |n: f64| Duration::from_secs_f64(n / 1000.0);
        let start = Instant::now() + Duration::from_secs(10);
        let r = Refresh {
            at: start,
            every: ms(10.0),
        };
        let close =
            |a: Instant, b: Instant| a.max(b).duration_since(a.min(b)) < Duration::from_micros(2);
        // Drawn a little late: the next one is still due at the refresh.
        let late = start + ms(31.5);
        assert!(close(r.after(late, ms(20.0), late), start + ms(50.0)));
        // Whether Windows named a refresh that is over or one to come makes no difference.
        let before = start - ms(68.5);
        assert!(close(r.after(before, ms(20.0), before), start - ms(50.0)));
        // Drawing took longer than there was: the next refresh, not one that is over.
        let now = start + ms(74.0);
        assert!(close(r.after(late, ms(20.0), now), start + ms(80.0)));
    }

    #[test]
    fn the_alarm_is_on_time() {
        let alarm = Alarm::new();
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(30) {
            alarm.wait(Some(t + Duration::from_millis(30)));
        }
        assert!(t.elapsed() < Duration::from_millis(60), "{:?}", t.elapsed());
        // One that has passed does not wait at all.
        let t = Instant::now();
        alarm.wait(Some(t));
        assert!(t.elapsed() < Duration::from_millis(10));
    }
}
