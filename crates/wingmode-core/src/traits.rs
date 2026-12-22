//! The seams between the pilot and the platform. `wingmode-agent` is written against these
//! traits only, so it builds and tests on any OS with fakes.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::action::{Chord, MouseButton};
use crate::error::Result;
use crate::frame::{Frame, MonitorInfo};
use crate::geometry::Point;

/// A source of frames for one monitor.
pub trait ScreenSource {
    fn monitor(&self) -> &MonitorInfo;

    /// Waits up to `timeout` for the screen to change. `Ok(None)` means nothing changed.
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>>;

    /// The newest frame: a fresh one if the screen changed, otherwise the last one seen.
    fn latest(&mut self) -> Result<Frame>;

    /// Every monitor in one frame, laid out as on the desktop, when there is more than one.
    fn overview(&mut self) -> Result<Option<Frame>> {
        Ok(None)
    }
}

impl<S: ScreenSource + ?Sized> ScreenSource for Box<S> {
    fn monitor(&self) -> &MonitorInfo {
        (**self).monitor()
    }
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>> {
        (**self).next_frame(timeout)
    }
    fn latest(&mut self) -> Result<Frame> {
        (**self).latest()
    }
    fn overview(&mut self) -> Result<Option<Frame>> {
        (**self).overview()
    }
}

/// How the pointer travels to its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Instant,
    /// Glide over `ms` milliseconds so the person can follow it.
    Glide {
        ms: u32,
    },
}

/// The window that has the keyboard, for the safety rules.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Foreground {
    /// Executable file name, lowercase, such as `outlook.exe`.
    pub app: String,
    pub title: String,
    /// The app runs as administrator and Wingmode does not, so the system drops its input.
    pub elevated: bool,
    /// A console window, whatever program runs in it: Enter there runs a line.
    pub console: bool,
    /// The platform's own number for the window.
    #[serde(skip)]
    pub handle: isize,
}

/// Mouse and keyboard injection. Coordinates are physical pixels on the virtual desktop.
pub trait Injector {
    fn pointer_move(&mut self, to: Point, motion: Motion) -> Result<()>;
    fn button(&mut self, button: MouseButton, down: bool) -> Result<()>;
    fn click(&mut self, button: MouseButton, count: u8) -> Result<()>;
    /// Wheel notches; positive `dy` scrolls up, positive `dx` scrolls right.
    fn scroll(&mut self, dx: i32, dy: i32) -> Result<()>;
    fn key(&mut self, chord: &Chord) -> Result<()>;
    fn type_text(&mut self, text: &str) -> Result<()>;
    /// Brings forward the first visible top-level window whose title contains `query`
    /// (case-insensitive). Returns the matched title, or `None` if nothing matched.
    fn focus_window(&mut self, query: &str) -> Result<Option<String>>;
    /// Puts a long text in at once, through the clipboard, and gives the person's own
    /// clipboard back. `Ok(false)` when it did not happen and the text must be typed.
    fn paste_text(&mut self, _text: &str) -> Result<bool> {
        Ok(false)
    }
    /// Starts the installed app that `what` names, or opens an `https://` address in the
    /// default browser. Returns the app's own name or the address, or `None` if no installed
    /// app matches.
    fn open(&mut self, _what: &str) -> Result<Option<String>> {
        Ok(None)
    }
    /// Releases every key and button Wingmode is holding. Always allowed.
    fn release_all(&mut self) -> Result<()>;
    /// The window that would receive the next key press, if the platform can tell.
    fn foreground(&mut self) -> Option<Foreground> {
        None
    }
}

/// A tool of another program that a flight may call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolInfo {
    /// `server.tool`, as it stands in a `tool` line.
    pub name: String,
    pub about: String,
    /// The arguments it takes: `{query: text, limit?: number}`.
    pub args: String,
    /// The person lets this tool run without asking.
    pub trusted: bool,
}

/// The tools of other programs (MCP servers) a flight may use instead of the screen.
pub trait Tools: std::fmt::Debug + Send + Sync {
    fn list(&self) -> Vec<ToolInfo>;

    /// Calls `name` with a JSON object. An error is what the tool or its program said.
    fn call<'a>(
        &'a self,
        name: &'a str,
        args: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<String>> + Send + 'a>>;
}

/// What the planner is asked.
#[derive(Debug, Clone, Default)]
pub struct PlanRequest {
    pub system: String,
    pub user: String,
    /// One JPEG image, if this step needs pixels.
    pub image_jpeg: Option<Vec<u8>>,
    pub max_tokens: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// All input tokens, cached ones included.
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// The part of `input_tokens` read from the provider's prompt cache.
    #[serde(default)]
    pub cached_input_tokens: u64,
}

impl Usage {
    /// Adds another reply's tokens to these.
    pub fn add(&mut self, other: Usage) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cached_input_tokens += other.cached_input_tokens;
    }
}

/// What a model charges, in US dollars per million tokens.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Price {
    pub input: f64,
    /// Input read from the provider's prompt cache.
    pub cached_input: f64,
    pub output: f64,
}

impl Price {
    /// The cost of `usage` in US dollars.
    pub fn cost(&self, usage: Usage) -> f64 {
        let fresh = usage.input_tokens.saturating_sub(usage.cached_input_tokens);
        (fresh as f64 * self.input
            + usage.cached_input_tokens as f64 * self.cached_input
            + usage.output_tokens as f64 * self.output)
            / 1e6
    }
}

#[derive(Debug, Clone, Default)]
pub struct PlanReply {
    pub text: String,
    pub usage: Usage,
}

/// A model that turns a request into action lines.
pub trait Provider {
    /// The model points in thousandths of the picture (0-1000 across and down) whatever the
    /// picture's size, as Gemini, Qwen and GLM are trained to. `false`: in the picture's pixels.
    fn points_in_thousandths(&self) -> bool {
        false
    }

    /// Opens the connection ahead of the first question, so its handshake overlaps with looking
    /// at the screen. Costs nothing and may fail silently.
    fn warm(&self) -> impl Future<Output = ()> + Send + 'static
    where
        Self: Sized,
    {
        std::future::ready(())
    }

    fn plan(&self, req: &PlanRequest) -> impl Future<Output = Result<PlanReply>> + Send;

    /// Like [`plan`](Self::plan), but hands each finished line of the reply to `on_line` as soon
    /// as it arrives, so the first action can run while the model is still writing the rest.
    /// The default waits for the whole reply, then hands over its lines.
    fn plan_streaming(
        &self,
        req: &PlanRequest,
        on_line: &(dyn Fn(&str) + Sync),
    ) -> impl Future<Output = Result<PlanReply>> + Send
    where
        Self: Sync,
    {
        async move {
            let reply = self.plan(req).await?;
            for line in reply.text.lines() {
                on_line(line);
            }
            Ok(reply)
        }
    }
}
