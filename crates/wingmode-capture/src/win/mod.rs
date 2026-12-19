//! Windows: DXGI Desktop Duplication, monitors, DPI awareness and OS facts.

mod dxgi;
mod system;

pub use dxgi::{DxgiCapture, monitors};
pub use system::{DpiAwareness, dpi_awareness, ensure_dpi_awareness, os_description};
