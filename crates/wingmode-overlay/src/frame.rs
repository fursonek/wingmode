//! The frame round the screen while Wingmode has the controls: a bracket in each corner, on
//! one click-through, topmost window that screen capture leaves out. It runs on its own thread.

use tiny_skia::{Color, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};
use wingmode_theme::{Rgb, night};

#[cfg(windows)]
pub use self::window::Overlay;

/// Slender volt lines with a dark halo, so they show on a bright wallpaper too.
fn brackets(w: u32, h: u32, scale: f32) -> Option<Pixmap> {
    let s = scale.max(0.5);
    let mut pm = Pixmap::new(w.max(1), h.max(1))?;
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let (inset, arm) = (10.0 * s, 26.0 * s);
    let corners = [
        (inset, inset, 1.0, 1.0),
        (w - inset, inset, -1.0, 1.0),
        (inset, h - inset, 1.0, -1.0),
        (w - inset, h - inset, -1.0, -1.0),
    ];
    let halo = (night::SURFACE_100, 0.38, 4.2, LineCap::Round);
    let line = (night::VOLT, 0.94, 2.0, LineCap::Square);
    for (Rgb(r, g, b), alpha, width, line_cap) in [halo, line] {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(r, g, b, (alpha * 255.0) as u8));
        let stroke = Stroke {
            width: width * s,
            line_cap,
            ..Stroke::default()
        };
        for (x, y, dx, dy) in corners {
            let mut pb = PathBuilder::new();
            pb.move_to(x + arm * dx, y);
            pb.line_to(x, y);
            pb.line_to(x, y + arm * dy);
            if let Some(path) = pb.finish() {
                pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        }
    }
    Some(pm)
}

#[cfg(windows)]
mod window {
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::thread::JoinHandle;

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, MSG,
        PostThreadMessageW, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow,
        TranslateMessage, WM_APP, WM_QUIT, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };
    use windows::core::w;
    use wingmode_core::{Error, Rect, Result};

    use super::brackets;
    use crate::layered::{Surface, exclude_from_capture, present};

    const WM_WAKE: u32 = WM_APP + 1;

    enum Cmd {
        Show(bool),
        Monitor { bounds: Rect, scale: f32 },
    }

    /// Handle to the frame's thread. Dropping it closes the window.
    pub struct Overlay {
        tx: Sender<Cmd>,
        thread_id: u32,
        thread: Option<JoinHandle<()>>,
    }

    impl Overlay {
        /// Gets the frame ready, hidden, for `bounds`: a monitor in physical pixels.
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

        /// The frame is up while Wingmode has the controls.
        pub fn show(&self, flying: bool) {
            self.send(Cmd::Show(flying));
        }

        /// Moves the frame to another monitor.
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

    struct Window {
        hwnd: HWND,
        bounds: Rect,
        scale: f32,
        flying: bool,
        visible: bool,
    }

    impl Window {
        fn update(&mut self) {
            if !self.flying {
                if std::mem::take(&mut self.visible) {
                    // SAFETY: hides our own window.
                    unsafe {
                        let _ = ShowWindow(self.hwnd, SW_HIDE);
                    }
                }
                return;
            }
            let (w, h) = (self.bounds.w.max(1) as u32, self.bounds.h.max(1) as u32);
            let Some(pm) = brackets(w, h, self.scale) else {
                return;
            };
            // A picture of the whole screen: let go of it once Windows has its copy.
            let mut surface: Option<Surface> = None;
            let at = (self.bounds.x, self.bounds.y);
            if present(self.hwnd, &mut surface, &pm, at.0, at.1, &mut self.visible) {
                // SAFETY: shows our own window without activating it.
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                }
            }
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
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: module.into(),
                lpszClassName: class,
                ..Default::default()
            });
            let hwnd = match CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE,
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
            exclude_from_capture(hwnd);
            let _ = ready.send(Ok(GetCurrentThreadId()));

            let mut win = Window {
                hwnd,
                bounds,
                scale,
                flying: false,
                visible: false,
            };
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                if msg.message == WM_WAKE {
                    let before = (win.flying, win.bounds, win.scale);
                    while let Ok(cmd) = rx.try_recv() {
                        match cmd {
                            Cmd::Show(flying) => win.flying = flying,
                            Cmd::Monitor { bounds, scale } => {
                                (win.bounds, win.scale) = (bounds, scale);
                            }
                        }
                    }
                    if before != (win.flying, win.bounds, win.scale) {
                        win.update();
                    }
                    continue;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let _ = DestroyWindow(hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::brackets;

    #[test]
    fn a_bracket_in_every_corner_and_the_desktop_between() {
        let pm = brackets(800, 600, 1.0).unwrap();
        let px = |x: u32, y: u32| pm.pixel(x, y).unwrap();
        for (x, y) in [(30, 10), (770, 10), (30, 590), (770, 590)] {
            let c = px(x, y);
            assert!(c.green() > 200 && c.alpha() > 220, "at {x},{y}: {c:?}");
        }
        for (x, y) in [(400, 300), (400, 10), (10, 300), (400, 67)] {
            assert_eq!(px(x, y).alpha(), 0, "at {x},{y}");
        }
    }
}
