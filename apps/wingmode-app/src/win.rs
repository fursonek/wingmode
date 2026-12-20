//! Windows glue for the app window: show and hide without stealing focus, hand focus back to
//! the app the person was in, keep the window out of screenshots, and the global shortcut.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmExtendFrameIntoClientArea, DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, MOD_CONTROL,
    MOD_NOREPEAT, RegisterHotKey, SendInput, UnregisterHotKey, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetMessageW, GetSystemMetrics, GetWindowRect, IsWindow,
    IsWindowVisible, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowDisplayAffinity,
    SetWindowPos, ShowWindow, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_HOTKEY,
};

/// A window handle that can cross threads (HWNDs are plain numbers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Hwnd(pub isize);

impl Hwnd {
    fn raw(self) -> HWND {
        HWND(self.0 as *mut _)
    }

    pub fn is_null(self) -> bool {
        self.0 == 0
    }
}

pub fn hwnd_of(h: &impl HasWindowHandle) -> Hwnd {
    match h.window_handle().map(|w| w.as_raw()) {
        Ok(RawWindowHandle::Win32(w)) => Hwnd(w.hwnd.get()),
        _ => Hwnd(0),
    }
}

/// Keeps the window out of screen capture, so the model never sees Wingmode itself.
/// `WINGMODE_SHOW_IN_CAPTURE=1` turns this off for screenshots of the app.
pub fn exclude_from_capture(h: Hwnd) {
    let show = std::env::var("WINGMODE_SHOW_IN_CAPTURE").is_ok_and(|v| v == "1");
    // SAFETY: sets an attribute on our own window.
    unsafe {
        let _ = SetWindowDisplayAffinity(
            h.raw(),
            if show {
                WDA_NONE
            } else {
                WDA_EXCLUDEFROMCAPTURE
            },
        );
    }
}

/// Native Windows 11 look for the frameless window: rounded corners and the DWM shadow.
pub fn style_window(h: Hwnd, border: [u8; 3]) {
    // SAFETY: attributes on our own window; the pointers outlive the calls.
    unsafe {
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            h.raw(),
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const round).cast(),
            std::mem::size_of_val(&round) as u32,
        );
        // A one-pixel frame extension is what gives a borderless window its shadow.
        let m = MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: 1,
            cyBottomHeight: 0,
        };
        let _ = DwmExtendFrameIntoClientArea(h.raw(), &m);
    }
    set_border(h, border);
}

/// The colour of the one-pixel DWM border (Windows 11).
pub fn set_border(h: Hwnd, [r, g, b]: [u8; 3]) {
    let c = COLORREF(u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16));
    // SAFETY: as above.
    unsafe {
        let _ = DwmSetWindowAttribute(
            h.raw(),
            DWMWA_BORDER_COLOR,
            (&raw const c).cast(),
            std::mem::size_of_val(&c) as u32,
        );
    }
}

/// Returns the current cursor position in physical screen pixels.
pub fn cursor_pos() -> Option<(i32, i32)> {
    let mut pt = POINT::default();
    // SAFETY: read-only cursor query.
    unsafe { GetCursorPos(&mut pt).ok().map(|()| (pt.x, pt.y)) }
}

/// Returns `(left, top, right, bottom)` in physical screen pixels, using DWM extended bounds.
pub fn window_rect(h: Hwnd) -> Option<(i32, i32, i32, i32)> {
    let mut r = RECT::default();
    // SAFETY: read-only bounds query on our own window.
    unsafe {
        if DwmGetWindowAttribute(
            h.raw(),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut r).cast(),
            std::mem::size_of_val(&r) as u32,
        )
        .is_ok()
            || GetWindowRect(h.raw(), &mut r).is_ok()
        {
            Some((r.left, r.top, r.right, r.bottom))
        } else {
            None
        }
    }
}

pub fn is_visible(h: Hwnd) -> bool {
    // SAFETY: read-only query.
    unsafe { IsWindowVisible(h.raw()).as_bool() }
}

pub fn hide(h: Hwnd) {
    // SAFETY: hides our own window.
    unsafe {
        let _ = ShowWindow(h.raw(), SW_HIDE);
    }
}

/// Shows the window without taking focus from the app the person is in.
pub fn show_quietly(h: Hwnd) {
    // SAFETY: shows our own window.
    unsafe {
        let _ = ShowWindow(h.raw(), SW_SHOWNOACTIVATE);
    }
}

pub fn foreground() -> Hwnd {
    // SAFETY: read-only query.
    Hwnd(unsafe { GetForegroundWindow() }.0 as isize)
}

/// Shows `h` and makes it the foreground window. Windows only lets the process that received
/// the last input do that, so a tagged tap of an unassigned key (ignored by the handover) comes
/// first. Not Alt: Alt would put the app the person is in into menu mode.
pub fn bring_to_front(h: Hwnd) {
    let key = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: wingmode_input::win::VK_UNASSIGNED,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                dwExtraInfo: wingmode_input::INJECTED_TAG,
                ..Default::default()
            },
        },
    };
    // SAFETY: our own window; SendInput reads the two local events.
    unsafe {
        let _ = ShowWindow(h.raw(), SW_SHOW);
        if GetForegroundWindow() != h.raw() {
            SendInput(
                &[key(false), key(true)],
                std::mem::size_of::<INPUT>() as i32,
            );
            let _ = SetForegroundWindow(h.raw());
        }
    }
}

/// Gives focus back to `h`, if it still exists.
pub fn restore_focus(h: Hwnd) {
    if h.is_null() {
        return;
    }
    // SAFETY: `IsWindow` guards against a window that closed meanwhile.
    unsafe {
        if IsWindow(Some(h.raw())).as_bool() {
            let _ = SetForegroundWindow(h.raw());
        }
    }
}

/// Puts the window centred horizontally at the top of `area`, `margin` pixels down: where the
/// bar lives, out of the way of what the person is looking at.
pub fn place_top(h: Hwnd, area: wingmode_core::Rect, margin: i32) {
    // SAFETY: queries and moves our own window.
    unsafe {
        let mut r = RECT::default();
        if GetWindowRect(h.raw(), &mut r).is_err() {
            return;
        }
        let w = r.right - r.left;
        let _ = SetWindowPos(
            h.raw(),
            None,
            area.x + (area.w - w) / 2,
            area.y + margin,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Resizes `h` in physical pixels while keeping its horizontal center and top edge anchored.
pub fn resize_centered(h: Hwnd, phys_w: i32, phys_h: i32) {
    // SAFETY: reads and resizes our own window atomically with a single SetWindowPos.
    unsafe {
        let mut r = RECT::default();
        if GetWindowRect(h.raw(), &mut r).is_err() {
            return;
        }
        let cx = r.left + (r.right - r.left) / 2;
        let x = cx - phys_w / 2;
        let _ = SetWindowPos(
            h.raw(),
            None,
            x,
            r.top,
            phys_w,
            phys_h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Windows' "Animation effects" switch (Settings, Accessibility, Visual effects).
pub fn animations_enabled() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    let mut on = windows::core::BOOL(1);
    // SAFETY: reads one BOOL into a local.
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut on as *mut windows::core::BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    on.as_bool()
}

/// The primary monitor's bounds.
pub fn primary_area() -> wingmode_core::Rect {
    // SAFETY: read-only queries.
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    wingmode_core::Rect::new(0, 0, w, h)
}

/// Shared with the shortcut thread.
#[derive(Default)]
pub struct Shortcut {
    /// Set when Ctrl+Space opened the window; the UI then focuses the command field.
    pub opened: AtomicBool,
    /// Whether the shortcut could be registered (another app may own Ctrl+Space).
    pub registered: AtomicBool,
    /// The window the person was in before Ctrl+Space, to hand focus back.
    pub previous: AtomicIsize,
    /// While a flight runs the shortcut only shows the window.
    pub flying: AtomicBool,
}

/// Registers Ctrl+Space on its own thread: it shows the window over whatever is on screen, or
/// hides it again and hands focus back.
pub fn spawn_shortcut(window: Hwnd, shared: Arc<Shortcut>, repaint: impl Fn() + Send + 'static) {
    std::thread::Builder::new()
        .name("wingmode-shortcut".into())
        .spawn(move || {
            const ID: i32 = 0x574D;
            // SAFETY: the hotkey belongs to this thread, which pumps its messages.
            unsafe {
                if RegisterHotKey(None, ID, MOD_CONTROL | MOD_NOREPEAT, VK_SPACE.0 as u32).is_err()
                {
                    tracing::warn!("Ctrl+Space is taken by another app");
                    return;
                }
                shared.registered.store(true, Ordering::SeqCst);
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    if msg.message != WM_HOTKEY || msg.wParam != WPARAM(ID as usize) {
                        continue;
                    }
                    let visible = is_visible(window);
                    let front = foreground() == window;
                    if visible && front && !shared.flying.load(Ordering::SeqCst) {
                        hide(window);
                        restore_focus(Hwnd(shared.previous.load(Ordering::SeqCst)));
                    } else {
                        let prev = foreground();
                        if prev != window && !prev.is_null() {
                            shared.previous.store(prev.0, Ordering::SeqCst);
                        }
                        bring_to_front(window);
                        shared.opened.store(true, Ordering::SeqCst);
                    }
                    repaint();
                }
                let _ = UnregisterHotKey(None, ID);
                let _ = LPARAM(0);
            }
        })
        .ok();
}
