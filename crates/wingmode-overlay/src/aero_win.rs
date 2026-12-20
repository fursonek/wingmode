//! Interactive per-pixel transparent Win32 layered window for the 1:1 Aero Liquid floating UI.
//!
//! Runs on its own thread with `UpdateLayeredWindow` (`ULW_ALPHA`): zero black backdrop, true
//! stadium pills, detached `22px` glass cards with real transparent gaps, native click-through
//! on `alpha == 0` pixels, smooth hover-to-reveal idle drawer, and full keyboard/mouse support.

use std::cell::RefCell;
use std::f32::consts::TAU;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_BACK, VK_CONTROL, VK_DOWN,
    VK_ESCAPE, VK_M, VK_RETURN, VK_UP, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDC_IBEAM, KillTimer, LoadCursorW, MSG, PostThreadMessageW,
    RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowDisplayAffinity, SetWindowPos, ShowWindow,
    TranslateMessage, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_APP, WM_CHAR, WM_KEYDOWN, WM_KILLFOCUS,
    WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_QUIT, WM_SETCURSOR, WM_SETFOCUS, WM_TIMER, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::w;
use wingmode_core::{Error, Result};

use crate::aero::{AeroHit, AeroSnapshot, AeroView, HitTarget, render_aero};
use crate::win::{Surface, blit_layered_no_show};

const WM_WAKE: u32 = WM_APP + 10;
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_ANIM: usize = 42;
const IDLE_HIDE_GRACE: Duration = Duration::from_millis(300);

#[derive(Debug, Clone)]
pub enum AeroEvent {
    Click(AeroHit),
    Char(char),
    Backspace,
    Submit,
    Escape,
    HistoryUp,
    HistoryDown,
    ToggleMic,
    Paste(String),
    FocusChanged(bool),
    /// Hover-reveal drawer opened or collapsed automatically.
    HoverState(bool),
}

#[derive(Debug, Clone, PartialEq)]
pub struct AeroState {
    pub view: AeroView,
    /// Physical screen X of the rosette center.
    pub anchor_x: i32,
    /// Physical screen Y of the rosette center.
    pub orb_cy: i32,
    /// DPI scale (`pixels_per_point`).
    pub scale: f32,
    /// When false (reduced motion), disables breathing/spin animation.
    pub animate: bool,
    /// Keep the idle Ask drawer forced open (Ctrl+Space, typing, or demo).
    pub pinned: bool,
    /// Optional demo/forced reveal override (`None` = natural hover-driven reveal).
    pub force_reveal: Option<f32>,
}

enum Cmd {
    Show(Box<AeroState>),
    Hide,
    Focus,
}

/// Handle to the dedicated interactive Aero Liquid layered window thread.
pub struct AeroSurface {
    tx: Sender<Cmd>,
    events: Receiver<AeroEvent>,
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl AeroSurface {
    pub fn start(on_event: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let (ev_tx, ev_rx) = mpsc::channel::<AeroEvent>();
        let (ready_tx, ready_rx) = mpsc::channel::<std::result::Result<u32, String>>();
        let notify = Arc::new(on_event);
        let thread = std::thread::Builder::new()
            .name("wingmode-aero".into())
            .spawn(move || run_aero(rx, ev_tx, notify, ready_tx))
            .map_err(|e| Error::Other(format!("aero thread: {e}")))?;
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                tx,
                events: ev_rx,
                thread_id,
                thread: Some(thread),
            }),
            Ok(Err(e)) => Err(Error::Other(e)),
            Err(_) => Err(Error::Other("aero thread ended early".into())),
        }
    }

    pub fn show(&self, state: AeroState) {
        self.send(Cmd::Show(Box::new(state)));
    }

    pub fn hide(&self) {
        self.send(Cmd::Hide);
    }

    pub fn focus(&self) {
        self.send(Cmd::Focus);
    }

    pub fn try_recv(&self) -> Option<AeroEvent> {
        self.events.try_recv().ok()
    }

    fn send(&self, cmd: Cmd) {
        if self.tx.send(cmd).is_ok() {
            // SAFETY: wakes our own window thread.
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_WAKE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

impl Drop for AeroSurface {
    fn drop(&mut self) {
        // SAFETY: asks the aero thread to exit its message loop.
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Side effects collected while holding `INNER`, executed strictly after releasing the borrow
/// so synchronous Win32 messages (`WM_SETFOCUS`, `WM_KILLFOCUS`, etc.) can never re-enter
/// a borrowed `RefCell` and panic.
#[derive(Default)]
struct Post {
    events: Vec<AeroEvent>,
    show_noactivate: bool,
    hide: bool,
    bump_topmost: bool,
    focus: bool,
}

impl Post {
    fn is_empty(&self) -> bool {
        self.events.is_empty()
            && !self.show_noactivate
            && !self.hide
            && !self.bump_topmost
            && !self.focus
    }
}

fn run_post(
    hwnd: HWND,
    ev_tx: &Sender<AeroEvent>,
    notify: &Arc<dyn Fn() + Send + Sync>,
    post: Post,
) {
    if post.hide {
        // SAFETY: hides our own window without holding INNER's RefCell borrow.
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
    if post.show_noactivate {
        // SAFETY: shows our own layered window without activating it.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
    if post.bump_topmost {
        // SAFETY: keep our floating Aero Liquid window above regular topmost windows.
        unsafe {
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
    }
    if post.focus {
        // SAFETY: focus our window when the person clicked it or pressed the global shortcut.
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
    }
    if !post.events.is_empty() {
        for ev in post.events {
            let _ = ev_tx.send(ev);
        }
        (notify)();
    }
}

struct Inner {
    hwnd: HWND,
    ev_tx: Sender<AeroEvent>,
    notify: Arc<dyn Fn() + Send + Sync>,
    surface: Option<Surface>,
    visible: bool,
    state: Option<AeroState>,
    hits: Vec<HitTarget>,
    win_x: i32,
    win_y: i32,
    hovered: Option<AeroHit>,
    orb_hovered: bool,
    tracking_leave: bool,
    focused: bool,
    reveal: f32,
    hover_until: Option<Instant>,
    last_hover_sent: bool,
    phase: f32,
    started: Instant,
    last_tick: Instant,
    last_render: Instant,
}

thread_local! {
    static INNER: RefCell<Option<Inner>> = const { RefCell::new(None) };
}

impl Inner {
    fn channel(&self) -> (Sender<AeroEvent>, Arc<dyn Fn() + Send + Sync>) {
        (self.ev_tx.clone(), Arc::clone(&self.notify))
    }

    fn hit_at(&self, lx: f32, ly: f32) -> (Option<AeroHit>, bool) {
        let mut orb = false;
        // Prefer smaller interactive controls over the orb/pill background.
        let mut best: Option<AeroHit> = None;
        for h in &self.hits {
            if h.contains(lx, ly) {
                if h.id == AeroHit::Orb {
                    orb = true;
                } else {
                    best = Some(h.id);
                    break;
                }
            }
        }
        (best.or(orb.then_some(AeroHit::Orb)), orb)
    }

    fn update_hover_from_cursor(&mut self, post: &mut Post) -> bool {
        let Some(st) = &self.state else {
            return false;
        };
        let mut pt = POINT::default();
        // SAFETY: read-only cursor query.
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return false;
        }
        let s = st.scale.max(0.5);
        let lx = (pt.x - self.win_x) as f32 / s;
        let ly = (pt.y - self.win_y) as f32 / s;
        let (hit, orb) = self.hit_at(lx, ly);

        let mut changed = false;
        if hit != self.hovered || orb != self.orb_hovered {
            self.hovered = hit;
            self.orb_hovered = orb;
            changed = true;
        }

        if let AeroView::Idle { .. } = &st.view {
            let in_drawer_zone = self.reveal > 0.1
                && (pt.x - st.anchor_x).abs() <= (206.0 * s) as i32
                && pt.y >= st.orb_cy - (28.0 * s) as i32
                && pt.y <= st.orb_cy + (68.0 * s) as i32;
            let in_orb_zone = {
                let dx = (pt.x - st.anchor_x) as f32;
                let dy = (pt.y - st.orb_cy) as f32;
                dx * dx + dy * dy <= (34.0 * s).powi(2)
            };
            let inside = in_orb_zone || in_drawer_zone;
            if inside {
                self.hover_until = Some(Instant::now() + IDLE_HIDE_GRACE);
            }
            let want_open = st.pinned
                || st.force_reveal.is_some()
                || self.focused
                || inside
                || self.hover_until.is_some_and(|t| Instant::now() < t);
            if want_open != self.last_hover_sent {
                self.last_hover_sent = want_open;
                post.events.push(AeroEvent::HoverState(want_open));
            }
            let target = if let Some(f) = st.force_reveal {
                f.clamp(0.0, 1.0)
            } else if want_open {
                1.0
            } else {
                0.0
            };
            let dt = self.last_tick.elapsed().as_secs_f32().clamp(0.0, 0.08);
            let next = if !st.animate {
                target
            } else {
                let speed = if target > self.reveal { 6.5 } else { 5.2 };
                if (target - self.reveal).abs() < 0.01 {
                    target
                } else {
                    self.reveal + (target - self.reveal) * (speed * dt).min(1.0)
                }
            };
            if (next - self.reveal).abs() > 0.002 {
                self.reveal = next;
                changed = true;
            }
        }
        changed
    }

    fn render_now(&mut self, bump_topmost: bool, post: &mut Post) {
        let Some(st) = self.state.clone() else {
            if self.visible {
                self.visible = false;
                post.hide = true;
            }
            return;
        };
        let mut view = st.view.clone();
        if let AeroView::Idle {
            reveal,
            focused,
            caret_on,
            ..
        } = &mut view
        {
            *reveal = st.force_reveal.unwrap_or(self.reveal);
            *focused = self.focused || *focused;
            *caret_on =
                *focused && ((self.started.elapsed().as_secs_f32() * 2.0) as u32).is_multiple_of(2);
        }
        let time_secs = self.started.elapsed().as_secs_f32();
        let snap = AeroSnapshot {
            view,
            phase: self.phase,
            time_secs,
            scale: st.scale,
            hovered: self.hovered,
            orb_hovered: self.orb_hovered,
        };
        let Some(frame) = render_aero(&snap) else {
            return;
        };
        let s = st.scale.max(0.5);
        let x = st.anchor_x - (frame.anchor_x_l * s).round() as i32;
        let y = st.orb_cy - (frame.orb_cy_l * s).round() as i32;
        self.win_x = x;
        self.win_y = y;
        self.hits = frame.hits;
        self.last_render = Instant::now();
        let was_hidden = !self.visible;
        if blit_layered_no_show(
            self.hwnd,
            &mut self.surface,
            &frame.pixmap,
            x,
            y,
            &mut self.visible,
        ) {
            post.show_noactivate = true;
        }
        if bump_topmost || was_hidden {
            post.bump_topmost = true;
        }
    }
}

fn ctrl_down() -> bool {
    // SAFETY: read-only key state query.
    unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 }
}

/// Reads plain UTF-16 text from the Windows clipboard (`CF_UNICODETEXT = 13`), sanitizing
/// line breaks/control characters for the single-line Aero command input.
fn read_clipboard_text(hwnd: HWND) -> Option<String> {
    const CF_UNICODETEXT: u32 = 13;
    const MAX_CHARS: usize = 2000;
    // SAFETY: standard OpenClipboard/GlobalLock/GlobalUnlock/CloseClipboard lifecycle on our hwnd.
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return None;
        }
        let out = (|| {
            let h = GetClipboardData(CF_UNICODETEXT).ok()?;
            let mem = windows::Win32::Foundation::HGLOBAL(h.0);
            let byte_len = GlobalSize(mem);
            if byte_len < 2 {
                return None;
            }
            let ptr = GlobalLock(mem) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let max_u16 = (byte_len / 2).min(MAX_CHARS + 1);
            let slice = std::slice::from_raw_parts(ptr, max_u16);
            let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
            let raw = String::from_utf16_lossy(&slice[..end]);
            let _ = GlobalUnlock(mem);
            let cleaned: String = raw
                .chars()
                .map(|c| {
                    if matches!(c, '\r' | '\n' | '\t') {
                        ' '
                    } else {
                        c
                    }
                })
                .filter(|c| !c.is_control() && !wingmode_core::is_hidden_format_char(*c))
                .take(MAX_CHARS)
                .collect();
            let trimmed = cleaned.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        })();
        let _ = CloseClipboard();
        out
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_SETCURSOR => {
            let cursor_id = INNER.with(|cell| {
                let Ok(b) = cell.try_borrow() else {
                    return None;
                };
                match b.as_ref().and_then(|s| s.hovered) {
                    Some(AeroHit::Input) => Some(IDC_IBEAM),
                    Some(AeroHit::Orb) => {
                        if matches!(
                            b.as_ref().and_then(|s| s.state.as_ref()).map(|st| &st.view),
                            Some(AeroView::Idle { .. })
                        ) {
                            Some(IDC_HAND)
                        } else {
                            None
                        }
                    }
                    Some(_) => Some(IDC_HAND),
                    None => Some(IDC_ARROW),
                }
            });
            if let Some(id) = cursor_id {
                // SAFETY: standard system cursor.
                unsafe {
                    if let Ok(cur) = LoadCursorW(None, id) {
                        SetCursor(Some(cur));
                        return LRESULT(1);
                    }
                }
            }
        }
        WM_MOUSEMOVE => {
            let out = INNER.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else {
                    return None;
                };
                let inner = b.as_mut()?;
                let mut post = Post::default();
                if !inner.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: requests WM_MOUSELEAVE on our own window.
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    inner.tracking_leave = true;
                }
                let prev_hover = (inner.hovered, inner.orb_hovered);
                let changed = inner.update_hover_from_cursor(&mut post);
                let hover_target_changed = (inner.hovered, inner.orb_hovered) != prev_hover;
                if hover_target_changed
                    || (changed && inner.last_render.elapsed() >= Duration::from_millis(30))
                {
                    inner.render_now(false, &mut post);
                }
                (!post.is_empty()).then(|| (inner.channel(), post))
            });
            if let Some(((ev_tx, notify), post)) = out {
                run_post(hwnd, &ev_tx, &notify, post);
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            let out = INNER.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else {
                    return None;
                };
                let inner = b.as_mut()?;
                let mut post = Post::default();
                inner.tracking_leave = false;
                if inner.update_hover_from_cursor(&mut post) {
                    inner.render_now(false, &mut post);
                }
                (!post.is_empty()).then(|| (inner.channel(), post))
            });
            if let Some(((ev_tx, notify), post)) = out {
                run_post(hwnd, &ev_tx, &notify, post);
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let x = (lp.0 & 0xFFFF) as i16 as f32;
            let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
            let out = INNER.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else {
                    return None;
                };
                let inner = b.as_mut()?;
                let s = inner.state.as_ref().map_or(1.0, |st| st.scale.max(0.5));
                let (hit, _) = inner.hit_at(x / s, y / s);
                let h = hit?;
                let mut post = Post::default();
                if matches!(h, AeroHit::Input | AeroHit::Orb) {
                    inner.focused = true;
                    inner.render_now(true, &mut post);
                    post.focus = true;
                }
                post.events.push(AeroEvent::Click(h));
                Some((inner.channel(), post))
            });
            if let Some(((ev_tx, notify), post)) = out {
                run_post(hwnd, &ev_tx, &notify, post);
            }
            return LRESULT(0);
        }
        WM_SETFOCUS => {
            let out = INNER.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else {
                    return None;
                };
                let inner = b.as_mut()?;
                let mut post = Post::default();
                inner.focused = true;
                post.events.push(AeroEvent::FocusChanged(true));
                inner.render_now(false, &mut post);
                Some((inner.channel(), post))
            });
            if let Some(((ev_tx, notify), post)) = out {
                run_post(hwnd, &ev_tx, &notify, post);
            }
            return LRESULT(0);
        }
        WM_KILLFOCUS => {
            let out = INNER.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else {
                    return None;
                };
                let inner = b.as_mut()?;
                let mut post = Post::default();
                inner.focused = false;
                post.events.push(AeroEvent::FocusChanged(false));
                inner.render_now(false, &mut post);
                Some((inner.channel(), post))
            });
            if let Some(((ev_tx, notify), post)) = out {
                run_post(hwnd, &ev_tx, &notify, post);
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let vk = wp.0 as u16;
            let ctrl = ctrl_down();
            let ev = if vk == VK_ESCAPE.0 {
                Some(AeroEvent::Escape)
            } else if vk == VK_RETURN.0 {
                Some(AeroEvent::Submit)
            } else if vk == VK_BACK.0 {
                Some(AeroEvent::Backspace)
            } else if vk == VK_UP.0 {
                Some(AeroEvent::HistoryUp)
            } else if vk == VK_DOWN.0 {
                Some(AeroEvent::HistoryDown)
            } else if ctrl && vk == VK_M.0 {
                Some(AeroEvent::ToggleMic)
            } else if ctrl && vk == VK_V.0 {
                read_clipboard_text(hwnd).map(AeroEvent::Paste)
            } else {
                None
            };
            if let Some(e) = ev {
                let ch = INNER.with(|cell| {
                    cell.try_borrow()
                        .ok()
                        .and_then(|b| Some(b.as_ref()?.channel()))
                });
                if let Some((ev_tx, notify)) = ch {
                    let _ = ev_tx.send(e);
                    (notify)();
                }
                return LRESULT(0);
            }
        }
        WM_CHAR => {
            let code = wp.0 as u32;
            if let Some(ch) = char::from_u32(code)
                && !ch.is_control()
                && !ctrl_down()
            {
                let chan = INNER.with(|cell| {
                    cell.try_borrow()
                        .ok()
                        .and_then(|b| Some(b.as_ref()?.channel()))
                });
                if let Some((ev_tx, notify)) = chan {
                    let _ = ev_tx.send(AeroEvent::Char(ch));
                    (notify)();
                }
                return LRESULT(0);
            }
        }
        _ => {}
    }
    // SAFETY: default window proc for unhandled messages.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn run_aero(
    rx: Receiver<Cmd>,
    ev_tx: Sender<AeroEvent>,
    notify: Arc<dyn Fn() + Send + Sync>,
    ready: Sender<std::result::Result<u32, String>>,
) {
    // SAFETY: creates one layered popup window and runs its message loop on this thread.
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            let _ = ready.send(Err("GetModuleHandleW failed".into()));
            return;
        };
        let class = w!("WingmodeAero");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: module.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = match CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class,
            w!("Wingmode Aero"),
            WS_POPUP,
            0,
            0,
            120,
            120,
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
        INNER.with(|cell| {
            *cell.borrow_mut() = Some(Inner {
                hwnd,
                ev_tx,
                notify,
                surface: None,
                visible: false,
                state: None,
                hits: Vec::new(),
                win_x: 0,
                win_y: 0,
                hovered: None,
                orb_hovered: false,
                tracking_leave: false,
                focused: false,
                reveal: 0.0,
                hover_until: None,
                last_hover_sent: false,
                phase: 0.0,
                started: Instant::now(),
                last_tick: Instant::now(),
                last_render: Instant::now(),
            });
        });
        SetTimer(Some(hwnd), TIMER_ANIM, 33, None);
        let _ = ready.send(Ok(GetCurrentThreadId()));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_WAKE {
                let mut last_cmd = None;
                let mut focus_req = false;
                while let Ok(c) = rx.try_recv() {
                    match c {
                        Cmd::Focus => focus_req = true,
                        other => last_cmd = Some(other),
                    }
                }
                let out = INNER.with(|cell| {
                    let Ok(mut b) = cell.try_borrow_mut() else {
                        return None;
                    };
                    let inner = b.as_mut()?;
                    let mut post = Post::default();
                    if let Some(cmd) = last_cmd {
                        match cmd {
                            Cmd::Hide => {
                                inner.state = None;
                                inner.hovered = None;
                                inner.orb_hovered = false;
                                if inner.visible {
                                    inner.visible = false;
                                    post.hide = true;
                                }
                            }
                            Cmd::Show(st) => {
                                let unchanged = inner.state.as_ref() == Some(st.as_ref())
                                    && inner.visible
                                    && !focus_req;
                                if let Some(f) = st.force_reveal {
                                    inner.reveal = f.clamp(0.0, 1.0);
                                } else if st.pinned {
                                    inner.reveal = 1.0;
                                }
                                let prev_variant = inner
                                    .state
                                    .as_ref()
                                    .map(|s| std::mem::discriminant(&s.view));
                                let bump = prev_variant != Some(std::mem::discriminant(&st.view));
                                inner.state = Some(*st);
                                if !unchanged || bump {
                                    inner.render_now(bump, &mut post);
                                }
                            }
                            Cmd::Focus => {}
                        }
                    }
                    if focus_req && inner.state.is_some() {
                        inner.reveal = 1.0;
                        inner.focused = true;
                        inner.render_now(true, &mut post);
                        post.focus = true;
                    }
                    (!post.is_empty()).then(|| (inner.channel(), post))
                });
                if let Some(((ev_tx, notify), post)) = out {
                    run_post(hwnd, &ev_tx, &notify, post);
                }
                continue;
            }
            if msg.message == WM_TIMER && msg.hwnd == hwnd && msg.wParam.0 == TIMER_ANIM {
                let out = INNER.with(|cell| {
                    let Ok(mut b) = cell.try_borrow_mut() else {
                        return None;
                    };
                    let inner = b.as_mut()?;
                    inner.state.as_ref()?;
                    let mut post = Post::default();
                    let animate = inner.state.as_ref().is_some_and(|s| s.animate);
                    let is_idle_calm = matches!(
                        inner.state.as_ref().map(|s| &s.view),
                        Some(AeroView::Idle { .. } | AeroView::Done { .. })
                    ) && inner.reveal <= 0.005
                        && !inner.focused
                        && inner.hovered.is_none();
                    let hover_changed = inner.update_hover_from_cursor(&mut post);
                    let dt = inner.last_tick.elapsed().as_secs_f32().clamp(0.0, 0.1);
                    inner.last_tick = Instant::now();
                    if animate {
                        let speed = if is_idle_calm { 0.9 } else { 1.65 };
                        inner.phase = (inner.phase + speed * dt) % TAU;
                    }
                    // Pace calm idle orb breathing gently (~16 fps) while keeping active states silky (~30 fps).
                    let min_interval = if is_idle_calm {
                        Duration::from_millis(60)
                    } else {
                        Duration::from_millis(30)
                    };
                    if hover_changed
                        || ((animate || inner.focused)
                            && inner.last_render.elapsed() >= min_interval)
                    {
                        inner.render_now(false, &mut post);
                    }
                    (!post.is_empty()).then(|| (inner.channel(), post))
                });
                if let Some(((ev_tx, notify), post)) = out {
                    run_post(hwnd, &ev_tx, &notify, post);
                }
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = KillTimer(Some(hwnd), TIMER_ANIM);
        INNER.with(|cell| {
            drop(cell.borrow_mut().take());
        });
        let _ = DestroyWindow(hwnd);
    }
}
