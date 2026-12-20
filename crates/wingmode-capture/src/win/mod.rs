//! Windows: DXGI Desktop Duplication (with GDI `BitBlt` fallback), monitors, DPI awareness
//! and OS facts.

mod dxgi;
mod gdi;
mod system;

use std::time::Duration;

use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect};
use wingmode_core::{Frame, MonitorInfo, Result, ScreenSource};

pub use dxgi::{DxgiCapture, monitors};
pub use gdi::GdiCapture;
pub use system::{DpiAwareness, dpi_awareness, ensure_dpi_awareness, os_description};

/// Either DXGI Desktop Duplication (preferred, fast) or GDI `BitBlt` fallback.
pub enum CaptureSource {
    Dxgi(Box<DxgiCapture>),
    Gdi(Box<GdiCapture>),
}

impl ScreenSource for CaptureSource {
    fn monitor(&self) -> &MonitorInfo {
        match self {
            Self::Dxgi(d) => d.monitor(),
            Self::Gdi(g) => g.monitor(),
        }
    }
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>> {
        match self {
            Self::Dxgi(d) => d.next_frame(timeout),
            Self::Gdi(g) => g.next_frame(timeout),
        }
    }
    fn latest(&mut self) -> Result<Frame> {
        match self {
            Self::Dxgi(d) => d.latest(),
            Self::Gdi(g) => g.latest(),
        }
    }
}

/// Picks the monitor containing the current foreground window (falling back to primary).
pub fn foreground_monitor_index() -> Option<usize> {
    let list = monitors().ok()?;
    if list.is_empty() {
        return None;
    }
    // SAFETY: read-only window bounds query.
    let center = unsafe {
        let hwnd = GetForegroundWindow();
        let mut r = RECT::default();
        (!hwnd.0.is_null() && GetWindowRect(hwnd, &mut r).is_ok())
            .then_some(((r.left + r.right) / 2, (r.top + r.bottom) / 2))
    };
    if let Some((cx, cy)) = center
        && let Some(idx) = list.iter().position(|m| {
            cx >= m.bounds.x
                && cx < m.bounds.x + m.bounds.w
                && cy >= m.bounds.y
                && cy < m.bounds.y + m.bounds.h
        })
    {
        return Some(idx);
    }
    list.iter().position(|m| m.primary).or(Some(0))
}

/// Opens the best available capture source for monitor `index`, falling back from DXGI to GDI.
pub fn open_best(index: Option<usize>) -> Result<CaptureSource> {
    let list = monitors()?;
    let idx = index
        .filter(|&i| i < list.len())
        .or_else(|| list.iter().position(|m| m.primary))
        .unwrap_or(0);
    let info = list
        .get(idx)
        .cloned()
        .ok_or_else(|| wingmode_core::Error::Capture("no monitors found".into()))?;
    match DxgiCapture::monitor(info.id) {
        Ok(dxgi) => Ok(CaptureSource::Dxgi(Box::new(dxgi))),
        Err(e) => {
            tracing::warn!("DXGI unavailable on monitor {idx}, falling back to GDI BitBlt: {e}");
            Ok(CaptureSource::Gdi(Box::new(GdiCapture::for_monitor(info)?)))
        }
    }
}
