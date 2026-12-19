use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::geometry::Rect;

/// Identifies a monitor for the lifetime of the process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MonitorId(pub u32);

/// A monitor as the OS reports it. Bounds are physical pixels on the virtual desktop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub id: MonitorId,
    pub name: String,
    pub bounds: Rect,
    /// 1.0 at 96 DPI, 1.5 at 144 DPI.
    pub scale: f32,
    pub primary: bool,
}

/// One captured frame of a monitor, tightly packed BGRA8 (`stride == width * 4`).
#[derive(Debug, Clone)]
pub struct Frame {
    pub monitor: MonitorInfo,
    pub seq: u64,
    pub captured_at: Instant,
    pub width: u32,
    pub height: u32,
    pub data: Arc<[u8]>,
    /// Regions that changed since the previous frame, relative to the monitor's top-left.
    /// Empty means "unknown": treat the whole frame as changed.
    pub dirty: Vec<Rect>,
}

impl Frame {
    pub fn stride(&self) -> usize {
        self.width as usize * 4
    }

    /// Fraction of the frame covered by dirty rectangles (overlaps counted twice).
    pub fn dirty_fraction(&self) -> f64 {
        if self.dirty.is_empty() {
            return 1.0;
        }
        let total = self.width as f64 * self.height as f64;
        let dirty: f64 = self.dirty.iter().map(|r| r.area() as f64).sum();
        (dirty / total).min(1.0)
    }
}
