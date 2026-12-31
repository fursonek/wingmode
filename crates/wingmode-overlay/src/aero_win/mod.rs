//! The Island's window: a per-pixel transparent Win32 layered window on its own thread.
//!
//! `UpdateLayeredWindow` (`ULW_ALPHA`) gives true transparency and click-through on empty
//! pixels. This thread owns everything that moves: springs for the island's size, fades
//! between states, words arriving, captions lighting up, the progress ring, the tap when an
//! action lands. The app only says what to show ([`AeroState`]) and hears what was pressed
//! ([`AeroEvent`]).

mod messages;

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW,
    HWND_TOPMOST, MSG, PM_REMOVE, PeekMessageW, PostThreadMessageW, RegisterClassW, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, WM_APP, WM_QUIT, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;
use wingmode_core::{Error, Result};

use crate::island::notch::{self, Tuck};
use crate::island::typing::{Edit, text_at};
use crate::island::{
    HitTarget, IslandHit, IslandSnapshot, IslandView, Motion, REST_BREATH, render_island,
};
use crate::layered::{Surface, exclude_from_capture, present};
use crate::pace::{self, Alarm, Refresh};

const WM_WAKE: u32 = WM_APP + 10;
/// With reduced motion nothing breathes: this often is enough to follow the pointer,
const STILL: Duration = Duration::from_millis(50);
/// ... and the picture is only drawn again to be sure it is right.
const STILL_PICTURE: Duration = Duration::from_secs(1);
/// The resting mark breathes this many times, then holds still: nothing to draw, no work.
const BREATHS: f64 = 3.0;
/// ... and the island looks up only this often. The pointer reaching it wakes it at once.
const ASLEEP: Duration = Duration::from_secs(2);
/// Hovering a working island this long opens its steps (the agent's own cursor only passes).
const STEPS_DWELL: Duration = Duration::from_millis(350);
/// Leaving the island this briefly does not count as leaving.
const HOVER_GRACE: Duration = Duration::from_millis(160);

#[derive(Debug, Clone)]
pub enum AeroEvent {
    Click(IslandHit),
    /// The mark was pressed (talk) and released.
    TalkDown,
    TalkUp,
    /// A change to the line being typed.
    Edit(Edit),
    /// Copy what is selected; with `true`, take it away too.
    Copy(bool),
    Submit,
    Escape,
    HistoryUp,
    HistoryDown,
    ToggleMic,
    FocusChanged(bool),
    /// The pointer is over the island (with a short grace when leaving).
    HoverState(bool),
}

#[derive(Debug, Clone, PartialEq)]
pub struct AeroState {
    pub view: IslandView,
    /// Physical screen X of the island's centre.
    pub anchor_x: i32,
    /// Physical screen Y of the island's top edge.
    pub top_y: i32,
    /// Physical screen Y of the monitor's top edge.
    pub monitor_top: i32,
    /// DPI scale (`pixels_per_point`).
    pub scale: f32,
    /// Tuck the Island into a notch at the top until the pointer comes near.
    pub notch: bool,
    /// False with reduced motion: no springs, no breathing, no sweeps.
    pub animate: bool,
    /// Let every click through (a live flight is driving the mouse).
    pub passthrough: bool,
}

enum Cmd {
    Show(Box<AeroState>),
    Hide,
    Focus,
}

/// Handle to the Island's window thread.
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
            .name("wingmode-island".into())
            .spawn(move || run(rx, ev_tx, notify, ready_tx))
            .map_err(|e| Error::Other(format!("island thread: {e}")))?;
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                tx,
                events: ev_rx,
                thread_id,
                thread: Some(thread),
            }),
            Ok(Err(e)) => Err(Error::Other(e)),
            Err(_) => Err(Error::Other("island thread ended early".into())),
        }
    }

    pub fn show(&self, state: AeroState) {
        self.send(Cmd::Show(Box::new(state)));
    }

    pub fn hide(&self) {
        self.send(Cmd::Hide);
    }

    /// Take the keyboard (typing).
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
        // SAFETY: asks the island thread to leave its message loop.
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Side effects collected while `INNER` is borrowed, run after the borrow ends: synchronous
/// Win32 messages (`WM_SETFOCUS`, …) can then never re-enter a borrowed `RefCell`.
#[derive(Default)]
struct Post {
    events: Vec<AeroEvent>,
    show_noactivate: bool,
    hide: bool,
    bump_topmost: bool,
    focus: bool,
    capture: Option<bool>,
}

impl Post {
    fn is_empty(&self) -> bool {
        self.events.is_empty()
            && !self.show_noactivate
            && !self.hide
            && !self.bump_topmost
            && !self.focus
            && self.capture.is_none()
    }
}

fn run_post(
    hwnd: HWND,
    ev_tx: &Sender<AeroEvent>,
    notify: &Arc<dyn Fn() + Send + Sync>,
    post: Post,
) {
    // SAFETY: all of these act on our own window, outside any RefCell borrow.
    unsafe {
        if post.hide {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        if post.show_noactivate {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        if post.bump_topmost {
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
        if post.focus {
            let _ = SetForegroundWindow(hwnd);
        }
        match post.capture {
            Some(true) => {
                SetCapture(hwnd);
            }
            Some(false) => {
                let _ = ReleaseCapture();
            }
            None => {}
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
    hovered: Option<IslandHit>,
    tracking_leave: bool,
    focused: bool,
    hover: bool,
    hover_until: Option<Instant>,
    talk_down: bool,
    /// The button went down in the text: moving selects.
    selecting: bool,
    passthrough: bool,
    /// Something moves: pictures come as fast as the monitor shows them.
    moving: bool,
    /// When to look again; never while hidden.
    due: Option<Instant>,
    /// When it last looked.
    looked_at: Instant,
    /// What drawing a picture takes, evened out.
    cost: Duration,
    /// The last time something moved.
    rested_at: Instant,
    /// How long the pointer has rested on the island.
    hover_since: Option<Instant>,
    motion: Motion,
    started: Instant,
    last_render: Instant,
    tuck: Tuck,
    last_tuck: Instant,
}

thread_local! {
    static INNER: RefCell<Option<Inner>> = const { RefCell::new(None) };
}

impl Inner {
    fn channel(&self) -> (Sender<AeroEvent>, Arc<dyn Fn() + Send + Sync>) {
        (self.ev_tx.clone(), Arc::clone(&self.notify))
    }

    fn hit_at(&self, lx: f32, ly: f32) -> Option<IslandHit> {
        // Small controls win over the island's body; the body is the last resort.
        let mut body = None;
        for h in self.hits.iter().rev() {
            if h.contains(lx, ly) {
                if h.id == IslandHit::Body {
                    body = Some(h.id);
                } else {
                    return Some(h.id);
                }
            }
        }
        body
    }

    /// The place in the typed text at `x` of the window, in pixels.
    fn text_at(&self, x: f32) -> Option<usize> {
        let st = self.state.as_ref()?;
        let body = self.hits.iter().find(|h| h.id == IslandHit::Body)?;
        text_at(&st.view, x / st.scale.max(0.5) - body.rect.0)
    }

    /// Seconds since the island appeared.
    fn clock(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    /// At rest long enough, and between two breaths, where a still picture looks right.
    fn asleep(&self) -> bool {
        let resting = self
            .state
            .as_ref()
            .is_some_and(|s| s.view == IslandView::Idle);
        if !resting || self.moving || self.hover {
            return false;
        }
        let drawn = self.last_render.duration_since(self.started).as_secs_f64();
        let since = self.rested_at.duration_since(self.started).as_secs_f64();
        let breath = |t: f64| (t / f64::from(REST_BREATH)).floor();
        breath(drawn) - breath(since) >= BREATHS + 1.0
    }

    fn expanded(&self) -> bool {
        matches!(
            self.state.as_ref().map(|s| &s.view),
            Some(IslandView::Fly { .. })
        ) && self.hover_since.is_some_and(|t| t.elapsed() >= STEPS_DWELL)
    }

    /// Pointer position against the island: hover, hovered control, the steps dwell.
    fn update_hover(&mut self, post: &mut Post) -> bool {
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
        let over_body = self
            .hits
            .iter()
            .any(|h| h.id == IslandHit::Body && h.contains(lx, ly));
        let approaching = st.notch && notch::near(pt.x, pt.y, st.anchor_x, st.monitor_top, s);
        let over = over_body || approaching;
        let hit = if over_body { self.hit_at(lx, ly) } else { None };
        let mut changed = hit != self.hovered;
        self.hovered = hit;
        let now = Instant::now();
        if over {
            self.hover_until = Some(now + HOVER_GRACE);
            if self.hover_since.is_none() {
                self.hover_since = Some(now);
            }
        } else if self.hover_until.is_none_or(|t| now >= t) {
            self.hover_since = None;
        }
        let hover = over || self.hover_until.is_some_and(|t| now < t);
        if hover != self.hover {
            self.hover = hover;
            post.events.push(AeroEvent::HoverState(hover));
            changed = true;
        }
        if self.expanded() != self.motion.shows_steps() {
            let view = st.view.clone();
            let e = self.expanded();
            self.motion.observe(self.clock(), Some(&view), &view, e);
            changed = true;
        }
        changed
    }

    fn set_passthrough(&mut self, on: bool) {
        if on == self.passthrough {
            return;
        }
        self.passthrough = on;
        // SAFETY: flips one extended style bit on our own window.
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let bit = WS_EX_TRANSPARENT.0 as isize;
            let next = if on { ex | bit } else { ex & !bit };
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, next);
        }
    }

    fn render_now(&mut self, bump_topmost: bool, post: &mut Post) -> bool {
        let Some(st) = self.state.clone() else {
            if self.visible {
                self.visible = false;
                post.hide = true;
            }
            return false;
        };
        let began = Instant::now();
        let expanded = self.expanded();
        let dt = self.last_tuck.elapsed().as_secs_f32().clamp(0.0, 0.05);
        self.last_tuck = Instant::now();
        let tuck_to = notch::tuck_target(st.notch, &st.view, self.hover, self.focused);
        self.tuck.step(tuck_to, dt, st.animate);
        let moving = self
            .motion
            .tick(self.clock(), &st.view, expanded, st.animate)
            || !self.tuck.settled(tuck_to);
        let anim = self.motion.anim(&st.view, expanded);
        let snap = IslandSnapshot {
            view: &st.view,
            ghost: self.motion.ghost_alpha(),
            anim: &anim,
            scale: st.scale,
            time: self.clock() as f32,
            hovered: self.hovered,
            animate: st.animate,
        };
        let Some(frame) = render_island(&snap) else {
            return moving;
        };
        let s = st.scale.max(0.5);
        let x = st.anchor_x - (frame.center_x_l * s).round() as i32;
        let from_top = ((st.top_y - st.monitor_top) as f32 / s).max(0.0);
        let y = st.top_y
            - (frame.top_l * s).round() as i32
            - notch::lift(self.tuck.x, from_top, anim.h, s);
        self.win_x = x;
        self.win_y = y;
        self.hits = frame.hits;
        self.last_render = Instant::now();
        if moving {
            self.rested_at = self.last_render;
        }
        let was_hidden = !self.visible;
        if present(
            self.hwnd,
            &mut self.surface,
            &frame.pixmap,
            x,
            y,
            &mut self.visible,
        ) {
            post.show_noactivate = true;
        }
        self.cost = (self.cost * 7 + began.elapsed()) / 8;
        tracing::trace!(moving, cost = ?self.cost, "picture");
        if bump_topmost || was_hidden {
            post.bump_topmost = true;
        }
        moving
    }

    /// Sets the time of the next look.
    fn pace(&mut self, moving: bool) {
        self.moving = moving;
        let animate = self.state.as_ref().is_some_and(|s| s.animate);
        self.due = Some(if moving || animate {
            let refresh = Refresh::read();
            let gap = if moving {
                pace::moving(refresh.every, self.cost)
            } else {
                pace::resting(refresh.every, self.cost)
            };
            refresh.after(self.looked_at, gap, Instant::now())
        } else {
            self.looked_at + STILL
        });
    }

    /// Something changed: look at once, unless the next picture is about to come anyway.
    fn hurry(&mut self) {
        if !self.moving {
            self.moving = true;
            self.due = Some(Instant::now());
        }
    }

    /// Draws and sets the time of the next look.
    fn draw(&mut self, bump_topmost: bool, post: &mut Post) {
        self.looked_at = Instant::now();
        let moving = self.render_now(bump_topmost, post);
        self.pace(moving);
    }

    /// The time has come to look: where the pointer is, and what has moved.
    fn look(&mut self, post: &mut Post) {
        self.looked_at = Instant::now();
        let Some(animate) = self.state.as_ref().map(|s| s.animate) else {
            self.due = None;
            return;
        };
        let changed = self.update_hover(post);
        let tucked = self.state.as_ref().is_some_and(|s| s.notch);
        if self.asleep() && !changed && !tucked {
            self.due = Some(self.looked_at + ASLEEP);
        } else if !animate && !self.moving && !changed && self.last_render.elapsed() < STILL_PICTURE
        {
            self.pace(false);
        } else {
            self.draw(false, post);
        }
    }
}

/// Runs `f` on the borrowed state, then its side effects after the borrow ends.
fn with_inner(hwnd: HWND, f: impl FnOnce(&mut Inner, &mut Post)) {
    let out = INNER.with(|cell| {
        let Ok(mut b) = cell.try_borrow_mut() else {
            return None;
        };
        let inner = b.as_mut()?;
        let mut post = Post::default();
        f(inner, &mut post);
        (!post.is_empty()).then(|| (inner.channel(), post))
    });
    if let Some(((ev_tx, notify), post)) = out {
        run_post(hwnd, &ev_tx, &notify, post);
    }
}

fn send_event(ev: AeroEvent) {
    let ch = INNER.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|b| Some(b.as_ref()?.channel()))
    });
    if let Some((ev_tx, notify)) = ch {
        let _ = ev_tx.send(ev);
        (notify)();
    }
}

fn run(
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
        let class = w!("WingmodeIsland");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(messages::wndproc),
            hInstance: module.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = match CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class,
            w!("Wingmode"),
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
        exclude_from_capture(hwnd);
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
                tracking_leave: false,
                focused: false,
                hover: false,
                hover_until: None,
                talk_down: false,
                selecting: false,
                passthrough: false,
                moving: false,
                due: None,
                looked_at: Instant::now(),
                cost: Duration::ZERO,
                hover_since: None,
                motion: Motion::default(),
                started: Instant::now(),
                rested_at: Instant::now(),
                last_render: Instant::now(),
                tuck: Tuck::default(),
                last_tuck: Instant::now(),
            });
        });
        let _ = ready.send(Ok(GetCurrentThreadId()));

        let alarm = Alarm::new();
        let mut msg = MSG::default();
        'run: loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                match msg.message {
                    WM_QUIT => break 'run,
                    WM_WAKE => hear(hwnd, &rx),
                    _ => {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
            let due = INNER.with(|cell| cell.borrow().as_ref().and_then(|inner| inner.due));
            if due.is_some_and(|at| at <= Instant::now()) {
                with_inner(hwnd, Inner::look);
            } else {
                alarm.wait(due);
            }
        }
        INNER.with(|cell| {
            drop(cell.borrow_mut().take());
        });
        let _ = DestroyWindow(hwnd);
    }
}

/// What the app asked for since the last time: only the newest state counts.
fn hear(hwnd: HWND, rx: &Receiver<Cmd>) {
    let mut last = None;
    let mut focus = false;
    while let Ok(c) = rx.try_recv() {
        match c {
            Cmd::Focus => focus = true,
            other => last = Some(other),
        }
    }
    with_inner(hwnd, |inner, post| {
        match last {
            Some(Cmd::Hide) => {
                inner.state = None;
                inner.hovered = None;
                inner.motion = Motion::default();
                inner.tuck = Tuck::default();
                inner.last_tuck = Instant::now();
                inner.started = Instant::now();
                inner.rested_at = inner.started;
                inner.hover_since = None;
                inner.moving = false;
                inner.due = None;
                inner.set_passthrough(false);
                if inner.visible {
                    inner.visible = false;
                    post.hide = true;
                }
            }
            Some(Cmd::Show(st)) if inner.state.as_ref() != Some(&*st) || !inner.visible => {
                let prev = inner.state.as_ref().map(|s| s.view.clone());
                let bump = prev
                    .as_ref()
                    .is_none_or(|p| std::mem::discriminant(p) != std::mem::discriminant(&st.view));
                inner.set_passthrough(st.passthrough);
                let expanded = matches!(st.view, IslandView::Fly { .. })
                    && inner
                        .hover_since
                        .is_some_and(|t| t.elapsed() >= STEPS_DWELL);
                let now = inner.clock();
                inner.motion.observe(now, prev.as_ref(), &st.view, expanded);
                inner.state = Some(*st);
                // While it moves, the next picture is a few milliseconds away and shows this
                // too: one more in between would only break the rhythm.
                if bump || !inner.visible || !inner.moving {
                    inner.draw(bump, post);
                }
            }
            _ => {}
        }
        if focus && inner.state.is_some() {
            inner.focused = true;
            inner.draw(true, post);
            post.focus = true;
        }
    });
}
