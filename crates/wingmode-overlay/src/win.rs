//! The overlay window: one layered, click-through, topmost window over a monitor, excluded
//! from screen capture so the model never sees it. It runs on its own thread.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
    HGDIOBJ, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_TOPMOST,
    KillTimer, MSG, PostThreadMessageW, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SetTimer, SetWindowDisplayAffinity, SetWindowPos, ShowWindow,
    TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_APP,
    WM_QUIT, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;
use wingmode_core::{Error, Rect, Result};

use crate::draw::{OrbKind, OverlayState, render, render_orb_phase};

const WM_WAKE: u32 = WM_APP + 1;
const TIMER_BLINK: usize = 1;
const TIMER_HIDE: usize = 2;
/// The dot of "Wingmode has control" blinks at this half-period.
const BLINK: Duration = Duration::from_millis(700);
/// How long "You have control" stays up.
const YOU_FOR: Duration = Duration::from_millis(2500);

enum Cmd {
    Set(OverlayState),
    Monitor { bounds: Rect, scale: f32 },
}

/// Handle to the overlay thread. Dropping it closes the window.
pub struct Overlay {
    tx: Sender<Cmd>,
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl Overlay {
    /// Opens the (hidden) overlay over `bounds`, a monitor in physical pixels.
    pub fn start(bounds: Rect, scale: f32) -> Result<Self> {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let (ready_tx, ready_rx) = mpsc::channel::<std::result::Result<u32, String>>();
        let thread = std::thread::Builder::new()
            .name("wingmode-overlay".into())
            .spawn(move || run(bounds, scale, rx, ready_tx))
            .map_err(|e| Error::Other(format!("overlay thread: {e}")))?;
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                tx,
                thread_id,
                thread: Some(thread),
            }),
            Ok(Err(e)) => Err(Error::Other(e)),
            Err(_) => Err(Error::Other("overlay thread ended early".into())),
        }
    }

    pub fn set(&self, state: OverlayState) {
        self.send(Cmd::Set(state));
    }

    /// Moves the overlay to another monitor.
    pub fn set_monitor(&self, bounds: Rect, scale: f32) {
        self.send(Cmd::Monitor { bounds, scale });
    }

    fn send(&self, cmd: Cmd) {
        if self.tx.send(cmd).is_ok() {
            // SAFETY: wakes the overlay thread's message loop.
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_WAKE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        // SAFETY: asks the overlay thread to leave its message loop.
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: default handling for every message.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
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
/// `RefCell` borrow never re-enter `wndproc` during `ShowWindow`).
pub(crate) fn blit_layered_no_show(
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

pub(crate) fn blit_layered(
    hwnd: HWND,
    surface: &mut Option<Surface>,
    pm: &tiny_skia::Pixmap,
    x: i32,
    y: i32,
    visible: &mut bool,
) {
    if blit_layered_no_show(hwnd, surface, pm, x, y, visible) {
        // SAFETY: shows our own layered window without activating it.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
}

struct Window {
    hwnd: HWND,
    bounds: Rect,
    scale: f32,
    surface: Option<Surface>,
    state: OverlayState,
    dot_on: bool,
    visible: bool,
}

impl Window {
    fn present(&mut self) {
        let (w, h) = (self.bounds.w.max(1) as u32, self.bounds.h.max(1) as u32);
        let Some(pm) = render(&self.state, w, h, self.scale, self.dot_on) else {
            if self.visible {
                // SAFETY: hides our own window.
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
                self.visible = false;
            }
            return;
        };
        let t = Instant::now();
        blit_layered(
            self.hwnd,
            &mut self.surface,
            &pm,
            self.bounds.x,
            self.bounds.y,
            &mut self.visible,
        );
        tracing::trace!(ms = t.elapsed().as_secs_f64() * 1e3, "overlay presented");
    }

    fn apply(&mut self, state: OverlayState) {
        // SAFETY: timers on our own window.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_BLINK);
            let _ = KillTimer(Some(self.hwnd), TIMER_HIDE);
            match &state {
                OverlayState::Agent { .. } => {
                    SetTimer(Some(self.hwnd), TIMER_BLINK, BLINK.as_millis() as u32, None);
                }
                OverlayState::You => {
                    SetTimer(
                        Some(self.hwnd),
                        TIMER_HIDE,
                        YOU_FOR.as_millis() as u32,
                        None,
                    );
                }
                _ => {}
            }
        }
        self.dot_on = true;
        self.state = state;
        self.present();
    }
}

fn run(
    bounds: Rect,
    scale: f32,
    rx: Receiver<Cmd>,
    ready: Sender<std::result::Result<u32, String>>,
) {
    // SAFETY: plain window creation and a message loop on this thread.
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            let _ = ready.send(Err("GetModuleHandleW failed".into()));
            return;
        };
        let class = w!("WingmodeOverlay");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: module.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = match CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!("Wingmode overlay"),
            WS_POPUP,
            bounds.x,
            bounds.y,
            bounds.w,
            bounds.h,
            None,
            None,
            Some(module.into()),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                let _ = ready.send(Err(format!("CreateWindowExW: {e}")));
                return;
            }
        };
        // Keep the overlay out of every screenshot, ours included.
        if let Err(e) = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) {
            tracing::warn!("SetWindowDisplayAffinity: {e}");
        }
        let _ = ready.send(Ok(GetCurrentThreadId()));

        let mut win = Window {
            hwnd,
            bounds,
            scale,
            surface: None,
            state: OverlayState::Hidden,
            dot_on: true,
            visible: false,
        };
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_WAKE {
                while let Ok(cmd) = rx.try_recv() {
                    match cmd {
                        Cmd::Set(s) => win.apply(s),
                        Cmd::Monitor { bounds, scale } => {
                            win.bounds = bounds;
                            win.scale = scale;
                            win.present();
                        }
                    }
                }
                continue;
            }
            if msg.message == WM_TIMER && msg.hwnd == hwnd {
                match msg.wParam.0 {
                    TIMER_BLINK => {
                        win.dot_on = !win.dot_on;
                        win.present();
                    }
                    TIMER_HIDE => win.apply(OverlayState::Hidden),
                    _ => {}
                }
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        drop(win.surface.take());
        let _ = DestroyWindow(hwnd);
    }
}

/// Where and how to display the companion floating rosette (`OrbOverlay`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbPlacement {
    pub kind: OrbKind,
    /// Center X of the rosette in physical screen pixels.
    pub cx: i32,
    /// Center Y of the rosette in physical screen pixels.
    pub cy: i32,
    /// Monitor DPI scale (`pixels_per_point`).
    pub scale: f32,
    pub pulse_on: bool,
    /// When false (reduced motion), keeps the rosette still.
    pub animate: bool,
}

/// Tiny click-through, per-pixel transparent layered window that floats the sculpted rosette
/// directly above an opaque command bar window (zero black backdrop on any Windows GPU).
pub struct OrbOverlay {
    tx: Sender<Option<OrbPlacement>>,
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl OrbOverlay {
    pub fn start() -> Result<Self> {
        let (tx, rx) = mpsc::channel::<Option<OrbPlacement>>();
        let (ready_tx, ready_rx) = mpsc::channel::<std::result::Result<u32, String>>();
        let thread = std::thread::Builder::new()
            .name("wingmode-orb".into())
            .spawn(move || run_orb(rx, ready_tx))
            .map_err(|e| Error::Other(format!("orb thread: {e}")))?;
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                tx,
                thread_id,
                thread: Some(thread),
            }),
            Ok(Err(e)) => Err(Error::Other(e)),
            Err(_) => Err(Error::Other("orb thread ended early".into())),
        }
    }

    pub fn update(&self, placement: Option<OrbPlacement>) {
        if self.tx.send(placement).is_ok() {
            // SAFETY: wakes the orb thread's message loop.
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_WAKE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

impl Drop for OrbOverlay {
    fn drop(&mut self) {
        // SAFETY: asks the orb thread to exit its message loop.
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run_orb(rx: Receiver<Option<OrbPlacement>>, ready: Sender<std::result::Result<u32, String>>) {
    // SAFETY: plain layered window creation and message loop on this thread.
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            let _ = ready.send(Err("GetModuleHandleW failed".into()));
            return;
        };
        let class = w!("WingmodeOrb");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: module.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = match CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!("Wingmode orb"),
            WS_POPUP,
            0,
            0,
            104,
            104,
            None,
            None,
            Some(module.into()),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                let _ = ready.send(Err(format!("CreateWindowExW: {e}")));
                return;
            }
        };
        let show = std::env::var("WINGMODE_SHOW_IN_CAPTURE").is_ok_and(|v| v == "1");
        let _ = SetWindowDisplayAffinity(
            hwnd,
            if show {
                WDA_NONE
            } else {
                WDA_EXCLUDEFROMCAPTURE
            },
        );
        let _ = ready.send(Ok(GetCurrentThreadId()));

        let mut surface: Option<Surface> = None;
        let mut visible = false;
        let mut current: Option<OrbPlacement> = None;
        let mut phase = 0.0f32;
        let mut animating = false;
        const TIMER_SPIN: usize = 7;
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_WAKE {
                let mut latest = None;
                let mut got = false;
                while let Ok(p) = rx.try_recv() {
                    latest = p;
                    got = true;
                }
                if !got {
                    continue;
                }
                let Some(p) = latest else {
                    if animating {
                        let _ = KillTimer(Some(hwnd), TIMER_SPIN);
                        animating = false;
                    }
                    if visible {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                        visible = false;
                    }
                    current = None;
                    continue;
                };
                let want_spin = p.animate;
                let cadence_ms = if matches!(p.kind, OrbKind::Idle | OrbKind::Done) {
                    70
                } else {
                    55
                };
                if want_spin && !animating {
                    SetTimer(Some(hwnd), TIMER_SPIN, cadence_ms, None);
                    animating = true;
                } else if want_spin && animating && current.is_some_and(|c| c.kind != p.kind) {
                    let _ = KillTimer(Some(hwnd), TIMER_SPIN);
                    SetTimer(Some(hwnd), TIMER_SPIN, cadence_ms, None);
                } else if !want_spin && animating {
                    let _ = KillTimer(Some(hwnd), TIMER_SPIN);
                    animating = false;
                }
                current = Some(p);
                let px = (104.0 * p.scale.max(0.5)).round() as u32;
                if let Some(pm) = render_orb_phase(p.kind, px, p.pulse_on, phase) {
                    let half = (px / 2) as i32;
                    blit_layered(
                        hwnd,
                        &mut surface,
                        &pm,
                        p.cx - half,
                        p.cy - half,
                        &mut visible,
                    );
                    // Keep the floating rosette above the opaque command bar in the topmost band.
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
                continue;
            }
            if msg.message == WM_TIMER && msg.hwnd == hwnd && msg.wParam.0 == TIMER_SPIN {
                if let Some(p) = current {
                    let step = if matches!(p.kind, OrbKind::Idle | OrbKind::Done) {
                        0.042
                    } else {
                        0.065
                    };
                    phase = (phase + step) % std::f32::consts::TAU;
                    let px = (104.0 * p.scale.max(0.5)).round() as u32;
                    if let Some(pm) = render_orb_phase(p.kind, px, p.pulse_on, phase) {
                        let half = (px / 2) as i32;
                        blit_layered(
                            hwnd,
                            &mut surface,
                            &pm,
                            p.cx - half,
                            p.cy - half,
                            &mut visible,
                        );
                    }
                }
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        drop(surface.take());
        let _ = DestroyWindow(hwnd);
    }
}
