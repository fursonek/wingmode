//! The app's window and the loop that drives it: winit for the window, egui for what is in it,
//! [`paint`] for the pixels.
//!
//! Most of the time the window is hidden and the Island is all there is. Then only
//! [`App::logic`] runs, when something asks for it: no layout, no pixels.

mod paint;
mod present;

use std::time::{Duration, Instant};

use egui::{Color32, Event, RawInput, ViewportCommand, ViewportEvent, ViewportId, ViewportInfo};
use egui_winit::accesskit_winit;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::error::{EventLoopError, OsError};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{Icon, Window, WindowAttributes, WindowId};

use crate::win::{self, Hwnd};

/// Frames come no faster than the monitor shows them; this is for when it does not say.
const REFRESH: f32 = 60.0;
/// While hidden there is nothing to see: enough for answers to feel immediate.
const HIDDEN: Duration = Duration::from_millis(8);
/// More than a glyph atlas needs, and a quarter of the memory egui would take by itself.
const TEXTURE_SIDE: usize = 2048;

pub trait App {
    /// What the app does between frames: before each one, and alone while the window is hidden.
    fn logic(&mut self, ctx: &egui::Context);
    fn ui(&mut self, ui: &mut egui::Ui);
    /// Behind everything [`App::ui`] draws.
    fn background(&self) -> Color32;
    fn on_exit(&mut self);
}

/// What the app gets to start with. The window is hidden: the app shows it when it wants to.
pub struct Start<'a> {
    pub ctx: &'a egui::Context,
    pub hwnd: Hwnd,
}

pub struct Options {
    pub title: &'static str,
    /// Logical pixels.
    pub size: [f32; 2],
    /// A square RGBA picture.
    pub icon: (Vec<u8>, u32),
}

/// Why the event loop woke up, other than the window.
enum Wake {
    Repaint(Instant),
    Reader(accesskit_winit::Event),
}

impl From<accesskit_winit::Event> for Wake {
    fn from(e: accesskit_winit::Event) -> Self {
        Self::Reader(e)
    }
}

/// Runs the app until it quits.
pub fn run<A: App>(
    options: Options,
    start: impl FnOnce(&Start) -> A,
) -> Result<(), EventLoopError> {
    let events = EventLoop::<Wake>::with_user_event().build()?;
    let ctx = egui::Context::default();
    let proxy = events.create_proxy();
    ctx.set_request_repaint_callback({
        let proxy = proxy.clone();
        move |r| {
            if let Some(at) = Instant::now().checked_add(r.delay) {
                let _ = proxy.send_event(Wake::Repaint(at));
            }
        }
    });
    let mut shell = Shell {
        ctx,
        proxy,
        begin: Some((options, start)),
        running: None,
    };
    events.run_app(&mut shell)
}

struct Shell<A, F> {
    ctx: egui::Context,
    proxy: EventLoopProxy<Wake>,
    begin: Option<(Options, F)>,
    running: Option<Running<A>>,
}

struct Running<A> {
    ctx: egui::Context,
    app: A,
    window: Window,
    hwnd: Hwnd,
    input: egui_winit::State,
    info: ViewportInfo,
    painter: paint::Painter,
    started: Instant,
    /// When the next frame is due, and when the last one began.
    next: Option<Instant>,
    last: Instant,
    /// Shown but not painted yet: kept invisible, so nobody sees what it showed last time.
    cloaked: bool,
    left: bool,
}

impl<A: App, F: FnOnce(&Start) -> A> Shell<A, F> {
    fn begin(
        &self,
        events: &ActiveEventLoop,
        options: Options,
        start: F,
    ) -> Result<Running<A>, OsError> {
        let icon = Icon::from_rgba(options.icon.0, options.icon.1, options.icon.1).ok();
        let window = events.create_window(
            WindowAttributes::default()
                .with_title(options.title)
                .with_inner_size(LogicalSize::new(options.size[0], options.size[1]))
                .with_resizable(false)
                .with_decorations(false)
                .with_window_icon(icon.clone())
                .with_taskbar_icon(icon)
                .with_class_name("Wingmode")
                .with_drag_and_drop(false)
                .with_visible(false),
        )?;
        let scale = window.scale_factor() as f32;
        let mut input = egui_winit::State::new(
            self.ctx.clone(),
            ViewportId::ROOT,
            &window,
            Some(scale),
            None,
            Some(TEXTURE_SIDE),
        );
        input.init_accesskit(events, &window, self.proxy.clone());
        let hwnd = win::hwnd_of(&window);
        win::cloak(hwnd, true);
        let app = start(&Start {
            ctx: &self.ctx,
            hwnd,
        });
        let now = Instant::now();
        Ok(Running {
            ctx: self.ctx.clone(),
            app,
            window,
            hwnd,
            input,
            info: ViewportInfo::default(),
            painter: paint::Painter::default(),
            started: now,
            next: Some(now),
            last: now.checked_sub(Duration::from_secs(1)).unwrap_or(now),
            cloaked: true,
            left: false,
        })
    }
}

impl<A: App, F: FnOnce(&Start) -> A> ApplicationHandler<Wake> for Shell<A, F> {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        let Some((options, start)) = self.begin.take() else {
            return;
        };
        match self.begin(events, options, start) {
            Ok(r) => self.running = Some(r),
            Err(e) => {
                tracing::error!("creating the window: {e}");
                events.exit();
            }
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let Some(r) = &mut self.running {
            r.on_event(events, &event);
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, wake: Wake) {
        let Some(r) = &mut self.running else { return };
        match wake {
            Wake::Repaint(at) => r.schedule(at),
            Wake::Reader(e) => r.on_reader(e.window_event),
        }
        r.run_due(events);
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        if let Some(r) = &mut self.running {
            r.run_due(events);
            events.set_control_flow(r.next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(r) = &mut self.running {
            r.leave();
        }
    }
}

impl<A: App> Running<A> {
    fn visible(&self) -> bool {
        self.window.is_visible() != Some(false) && self.window.is_minimized() != Some(true)
    }

    /// Asks for a frame at `at`, or as soon after it as the monitor shows one.
    fn schedule(&mut self, at: Instant) {
        let gap = if self.visible() {
            let hz = self.info.monitor_refresh_rate.unwrap_or(REFRESH);
            Duration::from_secs_f32(1.0 / hz.clamp(30.0, 240.0))
        } else {
            HIDDEN
        };
        let at = at.max(self.last + gap);
        self.next = Some(self.next.map_or(at, |n| n.min(at)));
    }

    fn run_due(&mut self, events: &ActiveEventLoop) {
        if self.next.is_some_and(|at| at <= Instant::now()) {
            self.tick(events);
        }
    }

    fn on_event(&mut self, events: &ActiveEventLoop, event: &WindowEvent) {
        match event {
            WindowEvent::RedrawRequested => self.tick(events),
            WindowEvent::CloseRequested => {
                self.info.events.push(ViewportEvent::Close);
                self.tick(events);
            }
            // At once: until then the window shows a stretch of nothing.
            WindowEvent::Resized(_) if self.visible() => {
                let _ = self.input.on_window_event(&self.window, event);
                self.tick(events);
            }
            _ => {
                if self.input.on_window_event(&self.window, event).repaint {
                    self.schedule(Instant::now());
                }
                self.run_due(events);
            }
        }
    }

    /// A screen reader came, asked for something, or left.
    fn on_reader(&mut self, event: accesskit_winit::WindowEvent) {
        match event {
            accesskit_winit::WindowEvent::InitialTreeRequested => self.ctx.enable_accesskit(),
            accesskit_winit::WindowEvent::ActionRequested(r) => {
                self.input.on_accesskit_action_request(r);
            }
            accesskit_winit::WindowEvent::AccessibilityDeactivated => {
                self.ctx.disable_accesskit();
            }
        }
        self.schedule(Instant::now());
    }

    fn tick(&mut self, events: &ActiveEventLoop) {
        if self.left {
            return;
        }
        self.last = Instant::now();
        self.next = None;
        egui_winit::update_viewport_info(&mut self.info, &self.ctx, &self.window, false);
        let commands = if self.visible() {
            self.frame(events)
        } else {
            self.think(events)
        };
        let closing = self.info.close_requested();
        self.info.events.clear();
        if closing && !commands.contains(&ViewportCommand::CancelClose) {
            self.leave();
            events.exit();
            return;
        }
        egui_winit::process_viewport_commands(
            &self.ctx,
            &mut self.info,
            commands,
            &self.window,
            &mut Vec::new(),
        );
        if !self.info.events.is_empty() || (self.cloaked && self.visible()) {
            self.schedule(self.last);
        }
    }

    /// Hidden: the app's logic alone.
    fn think(&mut self, events: &ActiveEventLoop) -> Vec<ViewportCommand> {
        if !self.cloaked {
            self.cloaked = true;
            win::cloak(self.hwnd, true);
        }
        // Keys and clicks meant for what was on screen would come back with the next frame.
        let held = self.input.egui_input_mut();
        held.events.retain(|e| {
            matches!(
                e,
                Event::Key { pressed: false, .. } | Event::PointerGone | Event::WindowFocused(_)
            )
        });
        let mut input = RawInput {
            focused: held.focused,
            ..Default::default()
        };
        input.viewports = [(ViewportId::ROOT, self.info.clone())]
            .into_iter()
            .collect();
        // Only a frame moves egui's clock and scale, and the app goes by both.
        let time = self.started.elapsed().as_secs_f64();
        let scale = egui_winit::pixels_per_point(&self.ctx, &self.window);
        self.ctx.input_mut(|i| {
            i.time = time;
            i.pixels_per_point = scale;
        });
        let app = &mut self.app;
        let mut out = self.ctx.run_logic(&input, |ctx| app.logic(ctx));
        self.apply(events, out.platform_output);
        out.viewport_commands
            .remove(&ViewportId::ROOT)
            .unwrap_or_default()
    }

    /// Shown: logic, layout, pixels.
    fn frame(&mut self, events: &ActiveEventLoop) -> Vec<ViewportCommand> {
        let mut input = self.input.take_egui_input(&self.window);
        input.time = Some(self.started.elapsed().as_secs_f64());
        input.viewports = [(ViewportId::ROOT, self.info.clone())]
            .into_iter()
            .collect();
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(input, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        self.apply(events, out.platform_output);
        self.painter.update(out.textures_delta);
        let shapes = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        // The layout may have resized the window: what it drew is for the size it began with,
        // and the frame for the new one follows at once.
        let size = self.window.inner_size();
        if size.width > 0 && size.height > 0 && self.visible() {
            self.painter.paint(
                [size.width as usize, size.height as usize],
                self.app.background(),
                &shapes,
                out.pixels_per_point,
            );
            present::show(self.hwnd, &self.painter.canvas);
            if self.cloaked {
                self.cloaked = false;
                win::cloak(self.hwnd, false);
            }
        }
        out.viewport_output
            .remove(&ViewportId::ROOT)
            .map(|v| v.commands)
            .unwrap_or_default()
    }

    /// The clipboard, the cursor, links, the input method and the screen reader's tree.
    fn apply(&mut self, events: &ActiveEventLoop, mut out: egui::PlatformOutput) {
        out.commands.retain(|c| match c {
            egui::OutputCommand::OpenUrl(u) => {
                win::open_url(&u.url);
                false
            }
            _ => true,
        });
        self.input
            .handle_platform_output_with_event_loop(&self.window, events, out);
    }

    fn leave(&mut self) {
        if !std::mem::replace(&mut self.left, true) {
            self.app.on_exit();
        }
    }
}
