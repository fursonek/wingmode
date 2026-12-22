//! Putting a long text in at once: borrow the clipboard, paste, give the clipboard back.

use std::time::Duration;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
};
use windows::core::{PCWSTR, w};

const CF_UNICODETEXT: u32 = 13;
/// Clipboards larger than this are left alone, and the text is typed instead.
const MAX_SAVED: usize = 64 << 20;
/// How long the app gets to read the clipboard before it is given back. Giving it back too
/// early would paste the person's own clipboard.
const READ_TIME: Duration = Duration::from_millis(350);

/// What was on the clipboard: each format and its bytes.
type Saved = Vec<(u32, Vec<u8>)>;

/// Formats whose handle is not a block of memory (bitmaps, metafiles, palettes, private GDI
/// objects). Windows makes the bitmap ones again from the DIB copied next to them.
fn is_handle_format(f: u32) -> bool {
    matches!(f, 2 | 3 | 9 | 14 | 0x80..=0x8E | 0x300..=0x3FF)
}

/// The clipboard, open. Closed on drop.
struct Open;

impl Open {
    fn new(owner: HWND) -> Option<Self> {
        // Another app may be reading it this very moment.
        for _ in 0..8 {
            // SAFETY: `owner` is our own live window.
            if unsafe { OpenClipboard(Some(owner)) }.is_ok() {
                return Some(Self);
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        None
    }

    fn read_all(&self) -> Option<Saved> {
        let mut saved = Saved::new();
        let mut total = 0;
        let mut format = 0;
        loop {
            // SAFETY: the clipboard is open; data handles stay owned by it, and each is copied
            // while locked.
            unsafe {
                format = EnumClipboardFormats(format);
                if format == 0 {
                    return Some(saved);
                }
                if is_handle_format(format) {
                    continue;
                }
                let Ok(h) = GetClipboardData(format) else {
                    continue;
                };
                let h = HGLOBAL(h.0);
                let len = GlobalSize(h);
                total += len;
                if total > MAX_SAVED {
                    return None;
                }
                let p = GlobalLock(h) as *const u8;
                if p.is_null() {
                    continue;
                }
                saved.push((format, std::slice::from_raw_parts(p, len).to_vec()));
                let _ = GlobalUnlock(h);
            }
        }
    }

    fn put(&self, format: u32, bytes: &[u8]) -> bool {
        // SAFETY: the clipboard is open and ours. The block is filled while locked, and the
        // clipboard owns it once SetClipboardData succeeds; otherwise it is freed.
        unsafe {
            let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) else {
                return false;
            };
            let p = GlobalLock(h) as *mut u8;
            if p.is_null() {
                let _ = GlobalFree(Some(h));
                return false;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            let _ = GlobalUnlock(h);
            if SetClipboardData(format, Some(HANDLE(h.0))).is_err() {
                let _ = GlobalFree(Some(h));
                return false;
            }
        }
        true
    }

    /// Replaces everything with `items`, marked so clipboard history and cloud sync skip it.
    fn replace(&self, items: &[(u32, Vec<u8>)]) -> bool {
        // SAFETY: the clipboard is open.
        if unsafe { EmptyClipboard() }.is_err() {
            return false;
        }
        let ok = items.iter().all(|(f, b)| self.put(*f, b));
        for name in [
            w!("ExcludeClipboardContentFromMonitorProcessing"),
            w!("CanIncludeInClipboardHistory"),
            w!("CanUploadToCloudClipboard"),
        ] {
            // SAFETY: registers a format by a static name.
            let f = unsafe { RegisterClipboardFormatW(name) };
            if f != 0 {
                self.put(f, &0u32.to_ne_bytes());
            }
        }
        ok
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: opened by this value.
        let _ = unsafe { CloseClipboard() };
    }
}

/// A text on the clipboard, ready for Ctrl+V, with the person's own clipboard kept aside.
pub(super) struct Paste {
    owner: HWND,
    saved: Saved,
    sequence: u32,
}

impl Paste {
    /// `None` when the clipboard is busy or holds too much to give back: type instead.
    pub fn prepare(text: &str) -> Option<Self> {
        // SetClipboardData needs an owner window; a message-only one is never seen.
        // SAFETY: creates a window of a system class with no parameters.
        let owner = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .ok()?;
        let mut paste = Self {
            owner,
            saved: Saved::new(),
            sequence: 0,
        };
        let open = Open::new(owner)?;
        paste.saved = open.read_all()?;
        let utf16: Vec<u8> = text
            .replace("\r\n", "\n")
            .replace('\n', "\r\n")
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_ne_bytes)
            .collect();
        if !open.replace(&[(CF_UNICODETEXT, utf16)]) {
            open.replace(&paste.saved);
            return None;
        }
        drop(open);
        // SAFETY: no preconditions.
        paste.sequence = unsafe { GetClipboardSequenceNumber() };
        Some(paste)
    }

    /// Waits for the app to read the text, then gives the clipboard back, unless someone
    /// copied something new meanwhile.
    pub fn finish(self) {
        std::thread::sleep(READ_TIME);
        // SAFETY: no preconditions.
        if unsafe { GetClipboardSequenceNumber() } != self.sequence {
            return;
        }
        if let Some(open) = Open::new(self.owner)
            && !open.replace(&self.saved)
        {
            tracing::warn!("could not put everything back on the clipboard");
        }
    }
}

impl Drop for Paste {
    fn drop(&mut self) {
        // SAFETY: created by `prepare` on this thread.
        let _ = unsafe { DestroyWindow(self.owner) };
    }
}
