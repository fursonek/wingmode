//! Windows glue: the window's place, look and focus, handing focus back to the app the person
//! was in, and the global shortcut.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CLOAK, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_KEYUP, RegisterHotKey, SendInput, UnregisterHotKey, VK_ESCAPE,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, EVENT_SYSTEM_FOREGROUND, GA_ROOT, GetAncestor, GetClassNameW,
    GetForegroundWindow, GetMessageW, GetSystemMetrics, GetWindowRect, GetWindowThreadProcessId,
    HC_ACTION, HWND_TOPMOST, IsIconic, IsWindow, KBDLLHOOKSTRUCT, MB_ICONERROR, MB_ICONINFORMATION,
    MSG, MessageBoxW, PostThreadMessageW, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_RESTORE, SW_SHOW,
    SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SetForegroundWindow, SetWindowDisplayAffinity, SetWindowPos, SetWindowsHookExW, ShowWindow,
    UnhookWindowsHookEx, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WH_KEYBOARD_LL, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_APP, WM_HOTKEY, WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN,
};

use windows::core::{BOOL, HSTRING, w};
use wingmode_core::Rect;

use crate::shortcut::Keys;

/// A window handle that can cross threads (HWNDs are plain numbers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Hwnd(pub isize);

impl Hwnd {
    pub(crate) fn raw(self) -> HWND {
        HWND(self.0 as *mut _)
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

/// A cloaked window counts as shown, but the desktop leaves it out: time to paint it before
/// anyone sees it.
pub fn cloak(h: Hwnd, on: bool) {
    let on = BOOL::from(on);
    // SAFETY: an attribute on our own window; the pointer outlives the call.
    unsafe {
        let _ = DwmSetWindowAttribute(
            h.raw(),
            DWMWA_CLOAK,
            (&raw const on).cast(),
            std::mem::size_of_val(&on) as u32,
        );
    }
}

/// Opens a web page in the person's browser. Anything that is not one stays shut.
pub fn open_url(url: &str) {
    if !url.starts_with("https://") {
        return;
    }
    // SAFETY: the strings live for the call.
    let r = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    // By its documentation: 32 and below are errors.
    if r.0 as isize <= 32 {
        tracing::warn!("the browser did not open");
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

/// Shows `h` and makes it the foreground window. Windows only lets the process that received
/// the last input do that, so a tagged tap of an unassigned key (ignored by the handover) comes
/// first. Not Alt: Alt would put the app the person is in into menu mode.
pub fn bring_to_front(h: Hwnd) {
    // SAFETY: our own window.
    unsafe {
        let show = if IsIconic(h.raw()).as_bool() {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        let _ = ShowWindow(h.raw(), show);
        if GetForegroundWindow() != h.raw() {
            allow_focus();
            let _ = SetForegroundWindow(h.raw());
        }
    }
}

/// Lets this process take the foreground next (the Island, to type in it): a tagged tap of an
/// unassigned key makes it the process that received the last input.
pub fn allow_focus() {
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
    // SAFETY: SendInput reads the two local events.
    unsafe {
        SendInput(
            &[key(false), key(true)],
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}

/// A monitor: its bounds in physical pixels, and how many of them make a logical one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    pub area: Rect,
    pub scale: f32,
}

/// The primary monitor, as it is now: resolutions and scales change while Wingmode runs.
pub fn primary() -> Screen {
    let (mut dpi, mut same) = (96, 96);
    // SAFETY: read-only queries into two locals.
    let (w, h) = unsafe {
        let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
        (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN))
    };
    Screen {
        area: Rect::new(0, 0, w, h),
        scale: dpi as f32 / 96.0,
    }
}

/// Puts the window in the middle of `area`, `w`×`h` physical pixels.
pub fn place(h: Hwnd, area: Rect, (width, height): (i32, i32)) {
    // SAFETY: moves our own window.
    unsafe {
        let _ = SetWindowPos(
            h.raw(),
            None,
            area.x + (area.w - width) / 2,
            area.y + (area.h - height) / 2,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Gives the window another size, in physical pixels; its middle stays where it is.
pub fn resize(h: Hwnd, (width, height): (i32, i32)) {
    let mut r = RECT::default();
    // SAFETY: reads and moves our own window.
    unsafe {
        if GetWindowRect(h.raw(), &mut r).is_err() {
            return;
        }
        let (w, tall) = (r.right - r.left, r.bottom - r.top);
        if (w, tall) != (width, height) {
            place(h, Rect::new(r.left, r.top, w, tall), (width, height));
        }
    }
}

/// Keeps the window over all others: a demo opens without focus and would end up below them.
pub fn keep_on_top(h: Hwnd) {
    // SAFETY: our own window.
    unsafe {
        let _ = SetWindowPos(
            h.raw(),
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// A plain Windows message, for when Wingmode has nothing of its own to say it with.
pub fn alert(text: &str) {
    // SAFETY: the strings live for the call.
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("Wingmode"), MB_ICONERROR);
    }
}

/// The same without the alarm: an answer to `--help`.
pub fn tell(text: &str) {
    // SAFETY: the strings live for the call.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("Wingmode"),
            MB_ICONINFORMATION,
        );
    }
}

/// Shared with the shortcut thread. "The shortcut" is Ctrl+Space unless the person picked
/// other keys.
pub struct Shortcut {
    /// The keys in use, or wanted when another app owns them.
    keys: Mutex<Keys>,
    /// Keys to try instead, for the shortcut thread.
    wanted: Mutex<Option<Keys>>,
    /// The shortcut thread's id, once it listens.
    thread: AtomicU32,
    /// Whether the shortcut could be registered (another app may own the keys).
    pub registered: AtomicBool,
    /// Set after every try to register.
    pub tried: AtomicBool,
    /// The window the person was last in, to hand focus back.
    previous: AtomicIsize,
    /// A flight is under way: the tray's menu can stop it.
    pub flying: AtomicBool,
    /// The shortcut went down.
    pub talk: AtomicBool,
    /// …and its key came back up, after `held_ms`.
    pub released: AtomicBool,
    pub held_ms: AtomicU32,
}

/// Asks the shortcut thread to switch to the wanted keys.
const WM_REKEY: u32 = WM_APP + 9;

impl Shortcut {
    pub fn new(keys: Keys) -> Self {
        Self {
            keys: Mutex::new(keys),
            wanted: Mutex::new(None),
            thread: AtomicU32::new(0),
            registered: AtomicBool::new(false),
            tried: AtomicBool::new(false),
            previous: AtomicIsize::new(0),
            flying: AtomicBool::new(false),
            talk: AtomicBool::new(false),
            released: AtomicBool::new(false),
            held_ms: AtomicU32::new(0),
        }
    }

    pub fn keys(&self) -> Keys {
        *self.keys.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The keys as the person reads them: `Ctrl+Space`.
    pub fn label(&self) -> String {
        self.keys().label()
    }

    /// Notes which window the person is in, unless it is one of Wingmode's own.
    pub fn remember_front(&self) {
        // SAFETY: read-only queries; a window that is gone has process 0.
        let (front, process) = unsafe {
            let front = GetForegroundWindow();
            let mut process = 0;
            GetWindowThreadProcessId(front, Some(&mut process));
            (front, process)
        };
        if process != 0 && process != std::process::id() {
            self.previous.store(front.0 as isize, Ordering::SeqCst);
        }
    }

    /// Hands focus back to the window the person was in.
    pub fn give_back_focus(&self) {
        let h = HWND(self.previous.load(Ordering::SeqCst) as *mut _);
        // SAFETY: `IsWindow` guards against a window that closed meanwhile.
        unsafe {
            if IsWindow(Some(h)).as_bool() {
                let _ = SetForegroundWindow(h);
            }
        }
    }

    /// Switches to `keys`. The thread sets `tried` once it knows whether they are free; when
    /// they are not, the old ones stay.
    pub fn switch_to(&self, keys: Keys) {
        self.tried.store(false, Ordering::SeqCst);
        let thread = self.thread.load(Ordering::SeqCst);
        if thread == 0 {
            // Nobody listens yet (a demo): only the label changes.
            *self.keys.lock().unwrap_or_else(|e| e.into_inner()) = keys;
            self.registered.store(true, Ordering::SeqCst);
            self.tried.store(true, Ordering::SeqCst);
            return;
        }
        *self.wanted.lock().unwrap_or_else(|e| e.into_inner()) = Some(keys);
        // SAFETY: posts a plain message to a thread of ours.
        unsafe {
            let _ = PostThreadMessageW(thread, WM_REKEY, WPARAM(0), LPARAM(0));
        }
    }
}

/// Shared with `on_foreground`, which Windows calls on the shortcut thread.
static FOREGROUND: OnceLock<Arc<Shortcut>> = OnceLock::new();

/// Another app's window came to the front: remember it as the window to hand focus back to.
unsafe extern "system" fn on_foreground(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    const OBJID_WINDOW: i32 = 0;
    if object != OBJID_WINDOW || hwnd.0.is_null() {
        return;
    }
    let Some(shared) = FOREGROUND.get() else {
        return;
    };
    // SAFETY: read-only queries on the window Windows just named.
    unsafe {
        let top = GetAncestor(hwnd, GA_ROOT);
        let top = if top.0.is_null() { hwnd } else { top };
        let mut class = [0u16; 64];
        let n = GetClassNameW(top, &mut class).max(0) as usize;
        let class = String::from_utf16_lossy(&class[..n]);
        // The taskbar, the desktop and Alt+Tab are on the way to a window, not one.
        if matches!(
            class.as_str(),
            "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Progman"
                | "WorkerW"
                | "XamlExplorerHostIslandWindow"
                | "ForegroundStaging"
                | "MultitaskingViewFrame"
        ) {
            return;
        }
        shared.previous.store(top.0 as isize, Ordering::SeqCst);
    }
}

const HOTKEY_ID: i32 = 0x574D;

/// Registers `keys` for the calling thread.
fn register(keys: Keys) -> bool {
    // SAFETY: the hotkey belongs to this thread, which pumps its messages.
    unsafe { RegisterHotKey(None, HOTKEY_ID, keys.modifiers(), u32::from(keys.vk)).is_ok() }
}

/// Listens for the shortcut on its own thread.
pub fn spawn_shortcut(shared: Arc<Shortcut>, repaint: impl Fn() + Send + 'static) {
    std::thread::Builder::new()
        .name("wingmode-shortcut".into())
        .spawn(move || {
            shared.thread.store(
                // SAFETY: no arguments, no failure.
                unsafe { windows::Win32::System::Threading::GetCurrentThreadId() },
                Ordering::SeqCst,
            );
            let free = register(shared.keys());
            if !free {
                tracing::warn!("{} is taken by another app", shared.label());
            }
            shared.registered.store(free, Ordering::SeqCst);
            shared.tried.store(true, Ordering::SeqCst);
            repaint();
            // Keep `previous` on the last window the person used (clicked, alt-tabbed to), not
            // only the one in front at the last press: a flight starts from it.
            let _ = FOREGROUND.set(shared.clone());
            // SAFETY: the hook and the messages belong to this thread; `on_foreground` only
            // reads.
            unsafe {
                let hook = SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    None,
                    Some(on_foreground),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                );
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    match msg.message {
                        WM_REKEY => rekey(&shared),
                        WM_HOTKEY if msg.wParam == WPARAM(HOTKEY_ID as usize) => {
                            pressed(&shared, &repaint);
                        }
                        _ => continue,
                    }
                    repaint();
                }
                if !hook.is_invalid() {
                    let _ = UnhookWinEvent(hook);
                }
                let _ = UnregisterHotKey(None, HOTKEY_ID);
            }
        })
        .ok();
}

/// Changes the registered keys, or keeps the old ones when the new ones are taken.
fn rekey(shared: &Shortcut) {
    let Some(new) = shared
        .wanted
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    else {
        return;
    };
    // SAFETY: this thread's own hotkey; not registered is fine.
    unsafe {
        let _ = UnregisterHotKey(None, HOTKEY_ID);
    }
    let free = register(new);
    if free {
        *shared.keys.lock().unwrap_or_else(|e| e.into_inner()) = new;
    } else {
        register(shared.keys());
    }
    shared.registered.store(free, Ordering::SeqCst);
    shared.tried.store(true, Ordering::SeqCst);
}

/// The shortcut went down: talk, and watch the key. A tap talks hands-free, holding it is push
/// to talk.
fn pressed(shared: &Shortcut, repaint: &impl Fn()) {
    shared.remember_front();
    shared.released.store(false, Ordering::SeqCst);
    shared.talk.store(true, Ordering::SeqCst);
    repaint();
    let down = Instant::now();
    let vk = i32::from(shared.keys().vk);
    // SAFETY: reads the state of one key.
    while (unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000) != 0
        && down.elapsed() < Duration::from_secs(120)
    {
        std::thread::sleep(Duration::from_millis(12));
    }
    let ms = down.elapsed().as_millis().min(u32::MAX as u128) as u32;
    shared.held_ms.store(ms, Ordering::SeqCst);
    shared.released.store(true, Ordering::SeqCst);
}

/// Esc went down while an [`EscapeWatch`] was there.
static ESCAPED: AtomicBool = AtomicBool::new(false);

/// Takes Esc from every app while it lives. The Island listens without the keyboard, so Esc
/// would go to the app the person is in. A hook, because Windows does not give out Ctrl+Esc as
/// a shortcut, and Ctrl is down during push to talk.
pub struct EscapeWatch {
    thread: u32,
}

impl EscapeWatch {
    /// `None` if Windows refuses the hook.
    pub fn start(repaint: impl Fn() + Send + 'static) -> Option<Self> {
        ESCAPED.store(false, Ordering::SeqCst);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("wingmode-escape".into())
            // SAFETY: the hook and the messages belong to this thread.
            .spawn(move || unsafe {
                let module = GetModuleHandleW(None).ok().map(|m| m.into());
                let hook = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), module, 0) {
                    Ok(h) => h,
                    Err(e) => {
                        tracing::warn!("Esc cannot cancel listening: {e}");
                        return;
                    }
                };
                let thread = windows::Win32::System::Threading::GetCurrentThreadId();
                let _ = tx.send(thread);
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    if msg.message == WM_ESCAPED {
                        repaint();
                    }
                }
                let _ = UnhookWindowsHookEx(hook);
            })
            .ok()?;
        rx.recv().ok().map(|thread| Self { thread })
    }

    /// Whether Esc was pressed since the last time this was asked.
    pub fn pressed(&self) -> bool {
        ESCAPED.swap(false, Ordering::SeqCst)
    }
}

impl Drop for EscapeWatch {
    fn drop(&mut self) {
        // SAFETY: posts a plain message to a thread of ours.
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

const WM_ESCAPED: u32 = WM_APP + 10;

/// Esc from the person, not one that a flight pressed.
fn is_their_escape(key: &KBDLLHOOKSTRUCT) -> bool {
    key.vkCode == u32::from(VK_ESCAPE.0) && key.dwExtraInfo != wingmode_input::INJECTED_TAG
}

unsafe extern "system" fn on_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: Windows passes a KBDLLHOOKSTRUCT when `code` is HC_ACTION; the hook runs on the
    // thread that installed it, so the message comes back to its own loop.
    unsafe {
        if code == HC_ACTION as i32 && is_their_escape(&*(lparam.0 as *const KBDLLHOOKSTRUCT)) {
            if matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN) {
                ESCAPED.store(true, Ordering::SeqCst);
                let me = windows::Win32::System::Threading::GetCurrentThreadId();
                let _ = PostThreadMessageW(me, WM_ESCAPED, WPARAM(0), LPARAM(0));
            }
            return LRESULT(1);
        }
        CallNextHookEx(None, code, wparam, lparam)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_lets_the_watch_start_again_and_again() {
        for _ in 0..3 {
            let watch = EscapeWatch::start(|| {}).expect("the hook was refused");
            assert!(!watch.pressed());
        }
    }

    #[test]
    fn only_the_persons_escape_is_taken() {
        let key = |vk: u16, extra| KBDLLHOOKSTRUCT {
            vkCode: u32::from(vk),
            dwExtraInfo: extra,
            ..Default::default()
        };
        assert!(is_their_escape(&key(VK_ESCAPE.0, 0)));
        assert!(!is_their_escape(&key(
            VK_ESCAPE.0,
            wingmode_input::INJECTED_TAG
        )));
        assert!(!is_their_escape(&key(u16::from(b'A'), 0)));
    }
}
