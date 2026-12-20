//! GDI `BitBlt` screen capture fallback for environments where DXGI Desktop Duplication is
//! unavailable (RDP sessions, Optimus GPU mismatch, secure desktop, or conflicting duplicators).

use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC, SRCCOPY,
    SelectObject,
};
use wingmode_core::{Error, Frame, MonitorInfo, Rect, Result, ScreenSource};

/// Reuses a single top-down BGRA DIB across captures so fallback stays fast and allocation-light.
pub struct GdiCapture {
    info: MonitorInfo,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: u32,
    h: u32,
    last: Option<Frame>,
    seq: u64,
}

// SAFETY: only accessed from the single capture worker thread via `&mut self`.
unsafe impl Send for GdiCapture {}

impl GdiCapture {
    pub fn for_monitor(info: MonitorInfo) -> Result<Self> {
        let w = info.bounds.w.max(1) as u32;
        let h = info.bounds.h.max(1) as u32;
        // SAFETY: creates a memory DC and a 32-bit top-down DIB owned by `GdiCapture`.
        unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.is_invalid() {
                return Err(Error::Capture("GetDC failed".into()));
            }
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            if mem_dc.is_invalid() {
                let _ = ReleaseDC(None, screen_dc);
                return Err(Error::Capture("CreateCompatibleDC failed".into()));
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap =
                match CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                    Ok(b) => b,
                    Err(e) => {
                        let _ = DeleteDC(mem_dc);
                        let _ = ReleaseDC(None, screen_dc);
                        return Err(Error::Capture(format!("CreateDIBSection: {e}")));
                    }
                };
            let _ = ReleaseDC(None, screen_dc);
            let old = SelectObject(mem_dc, bitmap.into());
            Ok(Self {
                info,
                mem_dc,
                bitmap,
                old,
                bits: bits.cast(),
                w,
                h,
                last: None,
                seq: 0,
            })
        }
    }

    fn grab(&mut self) -> Result<Frame> {
        let bytes = (self.w as usize) * (self.h as usize) * 4;
        // SAFETY: blits the monitor bounds into our identically sized DIB, then copies bytes out.
        unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.is_invalid() {
                return Err(Error::Capture("GetDC failed".into()));
            }
            let res = BitBlt(
                self.mem_dc,
                0,
                0,
                self.w as i32,
                self.h as i32,
                Some(screen_dc),
                self.info.bounds.x,
                self.info.bounds.y,
                SRCCOPY | CAPTUREBLT,
            );
            let _ = ReleaseDC(None, screen_dc);
            res.map_err(|e| Error::Capture(format!("BitBlt: {e}")))?;
            if self.bits.is_null() {
                return Err(Error::Capture("GDI DIB bits pointer is null".into()));
            }
            let data = std::slice::from_raw_parts(self.bits, bytes).to_vec();
            self.seq += 1;
            let frame = Frame {
                monitor: self.info.clone(),
                seq: self.seq,
                captured_at: Instant::now(),
                width: self.w,
                height: self.h,
                data: Arc::from(data),
                dirty: Vec::new(),
            };
            self.last = Some(frame.clone());
            Ok(frame)
        }
    }
}

impl Drop for GdiCapture {
    fn drop(&mut self) {
        // SAFETY: releases GDI resources in reverse creation order.
        unsafe {
            SelectObject(self.mem_dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.mem_dc);
        }
    }
}

impl ScreenSource for GdiCapture {
    fn monitor(&self) -> &MonitorInfo {
        &self.info
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>> {
        if !timeout.is_zero() {
            std::thread::sleep(timeout.min(Duration::from_millis(32)));
        }
        let prev = self.last.as_ref().map(|f| f.data.clone());
        let mut frame = self.grab()?;
        if let Some(p) = prev {
            if p.len() == frame.data.len() && p[..] == frame.data[..] {
                return Ok(None);
            }
            // Approximate a single dirty rect by scanning row diffs so settle() detects quiet cleanly.
            let row_bytes = self.w as usize * 4;
            let mut y0 = None;
            let mut y1 = 0usize;
            for y in 0..self.h as usize {
                let off = y * row_bytes;
                if p[off..off + row_bytes] != frame.data[off..off + row_bytes] {
                    y0.get_or_insert(y);
                    y1 = y + 1;
                }
            }
            if let Some(top) = y0 {
                frame.dirty = vec![Rect::new(0, top as i32, self.w as i32, (y1 - top) as i32)];
            }
        }
        Ok(Some(frame))
    }

    fn latest(&mut self) -> Result<Frame> {
        self.grab()
    }
}
