//! The handover: low-level mouse and keyboard hooks that notice the person's own input.
//!
//! While a [`Handover`] is alive, a dedicated thread runs `WH_MOUSE_LL` and `WH_KEYBOARD_LL`
//! hooks. Events Wingmode injected carry [`crate::INJECTED_TAG`] and are ignored. The person
//! takes the controls back by pressing Esc twice within [`PANIC_WINDOW`]: the panic button.
//! Moving the mouse, clicking, scrolling or typing pauses a flight: that is a touch, and the
//! flight goes on only after the person said so. Every physical press is noted for approvals.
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
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED,
    LLMHF_INJECTED, LLMHF_LOWER_IL_INJECTED, MSG, MSLLHOOKSTRUCT, PostThreadMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL,
    WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN,
};
use wingmode_core::{Error, Result};

use crate::INJECTED_TAG;

/// Two physical Esc presses this close together take the controls.
pub const PANIC_WINDOW: Duration = Duration::from_millis(800);
const VK_ESCAPE: u32 = 0x1B;
/// The pointer has to move this far, in pixels within [`MOVE_WINDOW`], to be a touch: a mouse
/// on a shaking desk reports a pixel now and then.
const MOVE_MIN: u32 = 12;
const MOVE_WINDOW: Duration = Duration::from_millis(500);
/// After the person started a flight or answered a card, their hand is still on its way from
/// the mouse or the keys. Esc twice works in this time too.
const HANDS_OFF: Duration = Duration::from_secs(1);

/// What the person did to take the controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takeover {
    Mouse,
    Keyboard,
}

/// Keyboard low-level hook flag for events injected from a lower-integrity process.
const LLKHF_LOWER_IL_INJECTED: u32 = 0x02;

/// True for mouse events injected by Wingmode or by any other process.
fn is_injected_mouse(flags: u32, extra_info: usize) -> bool {
    extra_info == INJECTED_TAG || (flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED)) != 0
}

/// True for keyboard events injected by Wingmode or by any other process.
fn is_injected_key(flags: u32, extra_info: usize) -> bool {
    extra_info == INJECTED_TAG || (flags & (LLKHF_INJECTED.0 | LLKHF_LOWER_IL_INJECTED)) != 0
}

static ACTIVE: AtomicBool = AtomicBool::new(false);
static TAKEN: AtomicU32 = AtomicU32::new(0); // 0 none, 1 mouse, 2 keyboard
static TAKEN_AT_US: AtomicU64 = AtomicU64::new(0);
/// When the person last pressed Esc (µs from `EPOCH`, 0 for none).
static LAST_ESC_US: AtomicU64 = AtomicU64::new(0);
/// Tracks whether Esc is currently held so key autorepeat cannot fake a double-Esc.
static ESC_DOWN: AtomicBool = AtomicBool::new(false);
static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
/// The newest physical button or key press packed as `(us << 1) | key_bit` (0 for none).
static LAST_PRESS: AtomicU64 = AtomicU64::new(0);
/// The person used the mouse or the keyboard.
static TOUCHED: AtomicBool = AtomicBool::new(false);
/// Until when that does not count (µs from `EPOCH`).
static HANDS_OFF_UNTIL_US: AtomicU64 = AtomicU64::new(0);
/// How far the pointer came since `MOVING_SINCE_US`.
static MOVED: AtomicU32 = AtomicU32::new(0);
static MOVING_SINCE_US: AtomicU64 = AtomicU64::new(0);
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

fn touch() {
    if now_us() >= HANDS_OFF_UNTIL_US.load(Ordering::SeqCst) {
        TOUCHED.store(true, Ordering::SeqCst);
    }
}

/// Adds a movement of `by` pixels at `now`. True once it is far enough to be meant.
fn moved(now: u64, by: u32) -> bool {
    if now.saturating_sub(MOVING_SINCE_US.load(Ordering::SeqCst)) > MOVE_WINDOW.as_micros() as u64 {
        MOVING_SINCE_US.store(now, Ordering::SeqCst);
        MOVED.store(0, Ordering::SeqCst);
    }
    MOVED.fetch_add(by, Ordering::SeqCst).saturating_add(by) >= MOVE_MIN
}

/// Forgets a touch, and ignores the next ones for `quiet`.
fn untouch(quiet: Duration) {
    HANDS_OFF_UNTIL_US.store(now_us() + quiet.as_micros() as u64, Ordering::SeqCst);
    MOVED.store(0, Ordering::SeqCst);
    TOUCHED.store(false, Ordering::SeqCst);
}

/// Whether the person used the mouse or the keyboard, or took the controls, so that whatever
/// Wingmode is in the middle of has to end now.
pub(crate) fn interrupted() -> bool {
    TOUCHED.load(Ordering::SeqCst) || taken().is_some()
}

fn note_press(key: bool) {
    let packed = (now_us() << 1) | u64::from(key);
    LAST_PRESS.store(packed, Ordering::SeqCst);
}

/// The newest physical button or key press seen by the active hooks.
pub(crate) fn last_press() -> Option<crate::PhysicalPress> {
    let packed = LAST_PRESS.load(Ordering::SeqCst);
    let us = packed >> 1;
    if us == 0 || !ACTIVE.load(Ordering::SeqCst) {
        return None;
    }
    let at = *EPOCH.get()? + Duration::from_micros(us - 1);
    let kind = if packed & 1 == 1 {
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
        if !is_injected_mouse(info.flags, info.dwExtraInfo) {
            match wparam.0 as u32 {
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
                    // A physical press can also approve a hold.
                    note_press(false);
                    touch();
                }
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL => touch(),
                WM_MOUSEMOVE => {
                    // The hook runs before the pointer moves, so it is still where it was.
                    let by = super::cursor_pos().map_or(0, |p| {
                        info.pt
                            .x
                            .abs_diff(p.x)
                            .saturating_add(info.pt.y.abs_diff(p.y))
                    });
                    if moved(now_us(), by) {
                        touch();
                    }
                }
                _ => {}
            }
        }
    }
    // SAFETY: passes the event on unchanged, as every hook must.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for WH_KEYBOARD_LL with HC_ACTION, lparam points at a KBDLLHOOKSTRUCT.
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let msg = wparam.0 as u32;
        let down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
        let up = matches!(msg, WM_KEYUP | WM_SYSKEYUP);
        // Stopping is always safe, so the panic Esc ignores only Wingmode's own keys: remote
        // desktops (Parsec, RDP-like tools), remappers and on-screen keyboards inject too.
        // Approving a hold still needs a truly physical press.
        let ours = info.dwExtraInfo == INJECTED_TAG;
        let physical = !is_injected_key(info.flags.0, info.dwExtraInfo);
        if !ours {
            if up && info.vkCode == VK_ESCAPE {
                ESC_DOWN.store(false, Ordering::SeqCst);
            } else if down {
                if physical {
                    note_press(true);
                    touch();
                }
                if info.vkCode == VK_ESCAPE && !ESC_DOWN.swap(true, Ordering::SeqCst) {
                    let t = now_us();
                    let last = LAST_ESC_US.swap(t, Ordering::SeqCst);
                    if last != 0 && t - last <= PANIC_WINDOW.as_micros() as u64 {
                        note_cause(msg, info.flags.0, info.vkCode);
                        take(Takeover::Keyboard);
                    }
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
        ESC_DOWN.store(false, Ordering::SeqCst);
        LAST_PRESS.store(0, Ordering::SeqCst);
        untouch(HANDS_OFF);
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
                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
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

    /// Whether the person used the mouse or the keyboard since the last [`reset`](Self::reset).
    pub fn touched(&self) -> bool {
        TOUCHED.load(Ordering::SeqCst)
    }

    /// Forgets a touch from a time when Wingmode was not doing anything.
    pub fn forget_touch(&self) {
        untouch(Duration::ZERO);
    }

    /// Forgets a takeover and a touch, e.g. after the person approved a hold with the mouse.
    pub fn reset(&self) {
        untouch(HANDS_OFF);
        TAKEN.store(0, Ordering::SeqCst);
        LAST_ESC_US.store(0, Ordering::SeqCst);
        ESC_DOWN.store(false, Ordering::SeqCst);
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
        TOUCHED.store(false, Ordering::SeqCst);
        ACTIVE.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::SendInputInjector;
    use wingmode_core::{Injector, Motion, Point};

    #[test]
    fn injected_flags_reject_third_party_synthetic_input() {
        assert!(!is_injected_mouse(0, 0));
        assert!(is_injected_mouse(0, INJECTED_TAG));
        assert!(is_injected_mouse(LLMHF_INJECTED, 0));
        assert!(is_injected_mouse(LLMHF_LOWER_IL_INJECTED, 0));

        assert!(!is_injected_key(0, 0));
        assert!(is_injected_key(0, INJECTED_TAG));
        assert!(is_injected_key(LLKHF_INJECTED.0, 0));
        assert!(is_injected_key(LLKHF_LOWER_IL_INJECTED, 0));
    }

    /// One test, because the state is shared by the whole process.
    #[test]
    fn a_touch_is_meant_and_waits_for_the_hands_to_leave() {
        let window = MOVE_WINDOW.as_micros() as u64;
        // A pixel now and then is the desk.
        assert!((1..20).all(|i| !moved(i * window * 2, 1)));
        let t = window * 100;
        assert!(!moved(t, MOVE_MIN / 2));
        assert!(moved(t + 1000, MOVE_MIN / 2));

        untouch(Duration::from_secs(60));
        touch();
        assert!(!interrupted(), "the hand is still leaving");
        untouch(Duration::ZERO);
        touch();
        assert!(interrupted());
        untouch(Duration::ZERO);
        assert!(!interrupted());
    }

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
        assert!(!h.touched());
        drop(h);
        assert!(Handover::start().is_ok());
    }
}
