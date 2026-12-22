//! Screen capture. Every `unsafe` block carries a `// SAFETY:` comment.

#[cfg(windows)]
pub mod win;

#[cfg(windows)]
pub use win::{
    CaptureSource, DpiAwareness, DxgiCapture, Following, GdiCapture, cpu_name, dpi_awareness,
    ensure_dpi_awareness, front_area, memory_bytes, monitors, open_best, os_description,
    process_cost,
};

#[cfg(not(windows))]
pub fn monitors() -> wingmode_core::Result<Vec<wingmode_core::MonitorInfo>> {
    Err(wingmode_core::Error::Unsupported(
        "screen capture on this OS arrives in M9 and M10",
    ))
}
