//! Screen capture. Every `unsafe` block carries a `// SAFETY:` comment.

#[cfg(windows)]
pub mod win;

#[cfg(windows)]
pub use win::{
    DpiAwareness, DxgiCapture, dpi_awareness, ensure_dpi_awareness, monitors, os_description,
};

#[cfg(not(windows))]
pub fn monitors() -> wingmode_core::Result<Vec<wingmode_core::MonitorInfo>> {
    Err(wingmode_core::Error::Unsupported(
        "screen capture on this OS arrives in M9 and M10",
    ))
}
