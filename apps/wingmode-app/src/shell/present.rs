//! Puts a painted frame into the window.

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, GetDC, ReleaseDC, SetDIBitsToDevice,
};

use super::paint::Canvas;
use crate::win::Hwnd;

pub fn show(hwnd: Hwnd, canvas: &Canvas) {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: canvas.width as i32,
            // Negative: the first row is the top one.
            biHeight: -(canvas.height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: `pixels` holds width × height 32-bit pixels, as the header says; the device
    // context is ours for the length of the call.
    unsafe {
        let dc = GetDC(Some(hwnd.raw()));
        if dc.is_invalid() {
            return;
        }
        SetDIBitsToDevice(
            dc,
            0,
            0,
            canvas.width as u32,
            canvas.height as u32,
            0,
            0,
            0,
            canvas.height as u32,
            canvas.pixels.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(Some(hwnd.raw()), dc);
    }
}
