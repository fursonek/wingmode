//! Screen capture. Every `unsafe` block carries a `// SAFETY:` comment.

#[cfg(windows)]
pub mod win;

#[cfg(windows)]
pub use win::{
    CaptureSource, DpiAwareness, DxgiCapture, GdiCapture, dpi_awareness, ensure_dpi_awareness,
    foreground_monitor_index, monitors, open_best, os_description,
};

#[cfg(not(windows))]
pub fn monitors() -> wingmode_core::Result<Vec<wingmode_core::MonitorInfo>> {
    Err(wingmode_core::Error::Unsupported(
        "screen capture on this OS arrives in M9 and M10",
    ))
}
