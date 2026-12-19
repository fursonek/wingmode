//! The handover: low-level mouse and keyboard hooks that notice the person's own input.
//!
//! While a [`Handover`] is alive, a dedicated thread runs `WH_MOUSE_LL` and `WH_KEYBOARD_LL`
//! hooks. Events Wingmode injected carry [`crate::INJECTED_TAG`] and are ignored. The person
//! takes the controls back by pressing Esc twice within [`PANIC_WINDOW`]: the panic button.
//! Moving the mouse, clicking or typing does not stop a flight (the person may glance around
//! or nudge the pointer), but every physical press is still noted for approvals.
//!
//! Low-level hooks are process-global, so only one `Handover` can be active at a time.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT,
    PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_QUIT, WM_RBUTTONDOWN,
    WM_SYSKEYDOWN, WM_XBUTTONDOWN,
};
use wingmode_core::{Error, Result};

use crate::INJECTED_TAG;

/// Two physical Esc presses this close together take the controls.
pub const PANIC_WINDOW: Duration = Duration::from_millis(800);
const VK_ESCAPE: u32 = 0x1B;

/// What the person did to take the controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takeover {
    Mouse,
    Keyboard,
}

static ACTIVE: AtomicBool = AtomicBool::new(false);
static TAKEN: AtomicU32 = AtomicU32::new(0); // 0 none, 1 mouse, 2 keyboard
static TAKEN_AT_US: AtomicU64 = AtomicU64::new(0);
/// When the person last pressed Esc (µs from `EPOCH`, 0 for none).
static LAST_ESC_US: AtomicU64 = AtomicU64::new(0);
static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
/// The newest physical button or key press (µs from `EPOCH`, 0 for none) and its kind.
static LAST_PRESS_US: AtomicU64 = AtomicU64::new(0);
static LAST_PRESS_KEY: AtomicBool = AtomicBool::new(false);
/// The message and flags of the event that took the controls, for diagnostics.
static CAUSE: AtomicU64 = AtomicU64::new(0);

/// `(message, flags, vk_or_0)` of the event that counted as a takeover.
pub fn cause() -> (u32, u32, u32) {
    let v = CAUSE.load(Ordering::SeqCst);
    (
        (v >> 40) as u32,
        ((v >> 20) & 0xFFFFF) as u32,
        (v & 0xFFFFF) as u32,
    )
}

fn note_cause(msg: u32, flags: u32, vk: u32) {
    CAUSE.store(
        (u64::from(msg) << 40) | (u64::from(flags & 0xFFFFF) << 20) | u64::from(vk & 0xFFFFF),
        Ordering::SeqCst,
    );
}

/// Microseconds since the first call, never 0 (0 marks "no anchor").
fn now_us() -> u64 {
    EPOCH.get_or_init(Instant::now).elapsed().as_micros() as u64 + 1
}

fn take(kind: Takeover) {
    let v = match kind {
        Takeover::Mouse => 1,
        Takeover::Keyboard => 2,
    };
    if TAKEN
        .compare_exchange(0, v, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        TAKEN_AT_US.store(now_us(), Ordering::SeqCst);
    }
}

fn note_press(key: bool) {
    LAST_PRESS_KEY.store(key, Ordering::SeqCst);
    LAST_PRESS_US.store(now_us(), Ordering::SeqCst);
}

/// The newest physical button or key press seen by the active hooks.
pub(crate) fn last_press() -> Option<crate::PhysicalPress> {
    let us = LAST_PRESS_US.load(Ordering::SeqCst);
    if us == 0 || !ACTIVE.load(Ordering::SeqCst) {
        return None;
    }
    let at = *EPOCH.get()? + Duration::from_micros(us - 1);
    let kind = if LAST_PRESS_KEY.load(Ordering::SeqCst) {
        crate::PressKind::Key
    } else {
        crate::PressKind::Button
    };
    Some(crate::PhysicalPress::new(at, kind))
}

/// Whether the person has taken the controls since the active handover was armed.
/// `false` when no handover is active.
pub fn taken() -> Option<Takeover> {
    match TAKEN.load(Ordering::SeqCst) {
        1 => Some(Takeover::Mouse),
        2 => Some(Takeover::Keyboard),
        _ => None,
    }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for WH_MOUSE_LL with HC_ACTION, lparam points at an MSLLHOOKSTRUCT.
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        if info.dwExtraInfo != INJECTED_TAG
            && matches!(
                wparam.0 as u32,
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
            )
        {
            // Not a takeover, but a physical press: it can approve a hold.
            note_press(false);
        }
    }
    // SAFETY: passes the event on unchanged, as every hook must.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for WH_KEYBOARD_LL with HC_ACTION, lparam points at a KBDLLHOOKSTRUCT.
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        if down && info.dwExtraInfo != INJECTED_TAG {
            note_press(true);
            if info.vkCode == VK_ESCAPE {
                let t = now_us();
                let last = LAST_ESC_US.swap(t, Ordering::SeqCst);
                if last != 0 && t - last <= PANIC_WINDOW.as_micros() as u64 {
                    note_cause(wparam.0 as u32, info.flags.0, info.vkCode);
                    take(Takeover::Keyboard);
                }
            }
        }
    }
    // SAFETY: passes the event on unchanged.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Watches for the person's own input while alive. Drop it to remove the hooks.
pub struct Handover {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl Handover {
    /// Installs the hooks on their own thread and clears any earlier takeover.
    pub fn start() -> Result<Self> {
        if ACTIVE.swap(true, Ordering::SeqCst) {
            return Err(Error::Input("a handover monitor is already running".into()));
        }
        TAKEN.store(0, Ordering::SeqCst);
        LAST_ESC_US.store(0, Ordering::SeqCst);
        LAST_PRESS_US.store(0, Ordering::SeqCst);
        let _ = now_us();
        let (tx, rx) = mpsc::channel::<std::result::Result<u32, String>>();
        let thread = std::thread::Builder::new()
            .name("wingmode-handover".into())
            .spawn(move || {
                // SAFETY: standard hook installation on this thread, which then pumps
                // messages until WM_QUIT so the hook procedures get called.
                unsafe {
                    let module = GetModuleHandleW(None).ok();
                    let hinst = module.map(|m| m.into());
                    let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), hinst, 0);
                    let keyboard = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), hinst, 0);
                    let (mouse, keyboard) = match (mouse, keyboard) {
                        (Ok(m), Ok(k)) => (m, k),
                        (m, k) => {
                            if let Ok(m) = m {
                                let _ = UnhookWindowsHookEx(m);
                            }
                            if let Ok(k) = k {
                                let _ = UnhookWindowsHookEx(k);
                            }
                            let _ = tx.send(Err("SetWindowsHookExW failed".into()));
                            return;
                        }
                    };
                    let _ = tx.send(Ok(GetCurrentThreadId()));
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    let _ = UnhookWindowsHookEx(mouse);
                    let _ = UnhookWindowsHookEx(keyboard);
                }
            })
            .map_err(|e| Error::Input(format!("handover thread: {e}")))?;
        match rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                thread_id,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                ACTIVE.store(false, Ordering::SeqCst);
                Err(Error::Input(e))
            }
            Err(_) => {
                ACTIVE.store(false, Ordering::SeqCst);
                Err(Error::Input("handover thread ended early".into()))
            }
        }
    }

    pub fn taken(&self) -> Option<Takeover> {
        taken()
    }

    /// Forgets a takeover, e.g. after the person approved a hold with the mouse.
    pub fn reset(&self) {
        TAKEN.store(0, Ordering::SeqCst);
        LAST_ESC_US.store(0, Ordering::SeqCst);
    }
}

impl Drop for Handover {
    fn drop(&mut self) {
        // SAFETY: posts WM_QUIT to the hook thread's own queue.
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        TAKEN.store(0, Ordering::SeqCst);
        ACTIVE.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::SendInputInjector;
    use wingmode_core::{Injector, Motion, Point};

    #[test]
    #[ignore = "moves the real pointer; do not touch the mouse while it runs"]
    fn injected_input_is_not_a_takeover() {
        let h = Handover::start().unwrap();
        assert!(Handover::start().is_err(), "only one monitor at a time");
        let mut inj = SendInputInjector::new();
        let p = crate::win::cursor_pos().unwrap();
        inj.pointer_move(Point::new(p.x + 200, p.y + 100), Motion::Glide { ms: 120 })
            .unwrap();
        inj.pointer_move(p, Motion::Glide { ms: 120 }).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(h.taken(), None);
        drop(h);
        assert!(Handover::start().is_ok());
    }
}
