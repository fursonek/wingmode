//! Windows: DXGI Desktop Duplication (with GDI `BitBlt` fallback), monitors, DPI awareness
//! and OS facts.

mod dxgi;
mod gdi;
mod system;

use std::time::Duration;

use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MONITORINFOEXW, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use wingmode_core::{Frame, MonitorInfo, Rect, Result, ScreenSource};

pub use dxgi::{DxgiCapture, monitors};
pub use gdi::GdiCapture;
pub use system::{
    DpiAwareness, ProcessCost, cpu_name, dpi_awareness, ensure_dpi_awareness, memory_bytes,
    os_description, process_cost,
};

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

/// The device name of the monitor most of the front window is on, or of the primary one. Asked
/// before every screenshot, so it does not list the graphics adapters.
fn front_monitor() -> Option<String> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: read-only queries; `info` is a MONITORINFOEXW and `cbSize` says so.
    unsafe {
        let m = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
        GetMonitorInfoW(m, std::ptr::from_mut(&mut info).cast::<MONITORINFO>())
            .as_bool()
            .then(|| {
                let end = info.szDevice.iter().position(|&c| c == 0).unwrap_or(32);
                String::from_utf16_lossy(&info.szDevice[..end])
            })
    }
}

/// Where the monitor of the window in front is, in physical pixels, and its scale.
pub fn front_area() -> Option<(Rect, f32)> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    let (mut dpi, mut same) = (96u32, 96u32);
    // SAFETY: read-only queries into locals; `cbSize` says what `info` is.
    let known = unsafe {
        let m = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
        GetMonitorInfoW(m, &mut info).as_bool()
    };
    let r = info.rcMonitor;
    known.then(|| {
        (
            Rect::from_ltrb(r.left, r.top, r.right, r.bottom),
            dpi as f32 / 96.0,
        )
    })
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

/// Captures the monitor of the window in front, and moves with it: when a flight brings a
/// window on another monitor forward, the next screenshot shows that monitor. Each frame
/// carries its monitor, so coordinates on it stay right.
pub struct Following {
    source: CaptureSource,
    /// A monitor that could not be captured, so it is not tried again before every frame.
    refused: Option<String>,
}

impl Following {
    pub fn open() -> Result<Self> {
        let front = front_monitor();
        let index = monitors()?
            .iter()
            .position(|m| Some(&m.name) == front.as_ref());
        Ok(Self {
            source: open_best(index)?,
            refused: None,
        })
    }

    /// Switches to the monitor of the window in front, if it moved.
    pub fn follow(&mut self) {
        let Some(front) = front_monitor() else {
            return;
        };
        if front == self.source.monitor().name || Some(&front) == self.refused.as_ref() {
            return;
        }
        let index = monitors()
            .ok()
            .and_then(|l| l.iter().position(|m| m.name == front));
        match index.map(|i| open_best(Some(i))) {
            Some(Ok(source)) => {
                tracing::info!("capture: following the window in front to {front}");
                self.source = source;
                self.refused = None;
            }
            Some(Err(e)) => {
                tracing::warn!("capture: {front} cannot be captured: {e}");
                self.refused = Some(front);
            }
            // It was connected a moment ago, or is on its way out: look again next time.
            None => {}
        }
    }
}

impl ScreenSource for Following {
    fn monitor(&self) -> &MonitorInfo {
        self.source.monitor()
    }
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>> {
        self.source.next_frame(timeout)
    }
    fn latest(&mut self) -> Result<Frame> {
        self.follow();
        self.source.latest()
    }
    fn overview(&mut self) -> Result<Option<Frame>> {
        let list = monitors()?;
        if list.len() < 2 {
            return Ok(None);
        }
        let left = list.iter().map(|m| m.bounds.x).min().unwrap_or(0);
        let top = list.iter().map(|m| m.bounds.y).min().unwrap_or(0);
        let right = list.iter().map(|m| m.bounds.right()).max().unwrap_or(0);
        let bottom = list.iter().map(|m| m.bounds.bottom()).max().unwrap_or(0);
        let desktop = MonitorInfo {
            name: "All monitors".into(),
            bounds: wingmode_core::Rect::from_ltrb(left, top, right, bottom),
            primary: false,
            ..list[0].clone()
        };
        // One GDI copy of the whole virtual desktop: windows kept out of capture stay out.
        let mut gdi = GdiCapture::for_monitor(desktop)?;
        gdi.latest().map(Some)
    }
}
