//! Windows with per-pixel transparency: a picture handed to `UpdateLayeredWindow`.

use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
    HGDIOBJ, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowDisplayAffinity, ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
};

/// Keeps `hwnd` out of every screenshot, ours included: the model never sees Wingmode itself.
/// `WINGMODE_SHOW_IN_CAPTURE=1` turns this off for pictures of Wingmode.
pub(crate) fn exclude_from_capture(hwnd: HWND) {
    let show = std::env::var("WINGMODE_SHOW_IN_CAPTURE").is_ok_and(|v| v == "1");
    let how = if show {
        WDA_NONE
    } else {
        WDA_EXCLUDEFROMCAPTURE
    };
    // SAFETY: an attribute of a window this thread owns.
    if let Err(e) = unsafe { SetWindowDisplayAffinity(hwnd, how) } {
        tracing::warn!("SetWindowDisplayAffinity: {e}");
    }
}

/// A 32-bit top-down DIB selected into a memory DC, reused while the size stays the same.
pub(crate) struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: u32,
    h: u32,
}

impl Surface {
    fn new(w: u32, h: u32) -> Option<Self> {
        // SAFETY: creates a memory DC and a DIB section owned by this struct.
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return None;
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
            let Ok(bitmap) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(dc);
                return None;
            };
            let old = SelectObject(dc, bitmap.into());
            Some(Self {
                dc,
                bitmap,
                old,
                bits: bits.cast(),
                w,
                h,
            })
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: undoes `new` in reverse order.
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Copies `pm` into `surface` and commits it via `UpdateLayeredWindow`.
/// Returns `true` if the window is still hidden and the caller should call
/// `ShowWindow(hwnd, SW_SHOWNOACTIVATE)` (kept separate so callers holding a
/// `RefCell` borrow never re-enter the window procedure during `ShowWindow`).
pub(crate) fn present(
    hwnd: HWND,
    surface: &mut Option<Surface>,
    pm: &tiny_skia::Pixmap,
    x: i32,
    y: i32,
    visible: &mut bool,
) -> bool {
    let (w, h) = (pm.width(), pm.height());
    if surface.as_ref().is_none_or(|s| s.w != w || s.h != h) {
        *surface = Surface::new(w, h);
    }
    let Some(s) = surface.as_ref() else {
        return false;
    };
    // SAFETY: the DIB holds w*h*4 bytes; tiny-skia's premultiplied RGBA becomes the
    // premultiplied BGRA that UpdateLayeredWindow expects.
    unsafe {
        let dst = std::slice::from_raw_parts_mut(s.bits, (w * h * 4) as usize);
        for (d, src) in dst
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(pm.data().as_chunks::<4>().0)
        {
            d[0] = src[2];
            d[1] = src[1];
            d[2] = src[0];
            d[3] = src[3];
        }
        let pos = POINT { x, y };
        let size = SIZE {
            cx: w as i32,
            cy: h as i32,
        };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        if let Err(e) = UpdateLayeredWindow(
            hwnd,
            None,
            Some(&pos),
            Some(&size),
            Some(s.dc),
            Some(&src_pt),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        ) {
            tracing::warn!("UpdateLayeredWindow: {e}");
        }
        if !*visible {
            *visible = true;
            return true;
        }
    }
    false
}
