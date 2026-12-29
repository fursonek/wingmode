//! The one place the CLI picks OS implementations.

use wingmode_agent::{PhysicalApproval, ReviewRequest};
use wingmode_core::{Injector, ScreenSource};

pub fn init() {
    #[cfg(windows)]
    wingmode_capture::ensure_dpi_awareness();
}

/// The monitor asked for, or the one of the window in front, wherever that goes.
#[cfg(windows)]
pub fn screen(monitor: Option<u32>) -> anyhow::Result<Box<dyn ScreenSource>> {
    let Some(id) = monitor else {
        return Ok(Box::new(wingmode_capture::Following::open()?));
    };
    let n = wingmode_capture::monitors()?.len();
    anyhow::ensure!(
        (id as usize) < n,
        "there is no monitor {id}: `wingmode doctor` lists {n}"
    );
    Ok(Box::new(wingmode_capture::open_best(Some(id as usize))?))
}

/// The mouse and keyboard for a live flight, if no other Wingmode has them.
#[cfg(windows)]
pub use wingmode_input::Controls;

/// The accessibility tree, or none if UI Automation is unavailable.
#[cfg(windows)]
pub fn tree() -> Box<dyn wingmode_core::UiTree> {
    match wingmode_a11y::UiaTree::new() {
        Ok(t) => Box::new(t),
        Err(e) => {
            tracing::warn!("no accessibility tree, using pixels only: {e}");
            Box::new(wingmode_core::NoTree)
        }
    }
}

#[cfg(not(windows))]
pub fn tree() -> Box<dyn wingmode_core::UiTree> {
    Box::new(wingmode_core::NoTree)
}

#[cfg(windows)]
pub fn injector() -> impl Injector {
    wingmode_input::SendInputInjector::new()
}

#[cfg(windows)]
pub fn escape_down() -> bool {
    wingmode_input::escape_down()
}

/// Notices the person taking the controls: the handover hooks, or Esc if they fail.
#[cfg(windows)]
pub struct Watch(Option<wingmode_input::Handover>);

#[cfg(windows)]
impl Watch {
    pub fn start(live: bool) -> Self {
        if !live {
            return Self(None);
        }
        match wingmode_input::Handover::start() {
            Ok(h) => Self(Some(h)),
            Err(e) => {
                tracing::warn!("handover hooks unavailable, watching Esc only: {e}");
                Self(None)
            }
        }
    }

    pub fn taken(&self) -> bool {
        match &self.0 {
            Some(h) => h.taken().is_some(),
            None => escape_down(),
        }
    }

    /// Whether the person used the mouse or the keyboard.
    pub fn touched(&self) -> bool {
        self.0.as_ref().is_some_and(|h| h.touched())
    }

    /// Forgets input that was not a takeover, such as answering a hold.
    pub fn reset(&self) {
        if let Some(h) = &self.0 {
            h.reset();
        }
    }
}

/// The person's approval of `req`, if they pressed a key themselves since it was shown.
#[cfg(windows)]
pub fn approval(req: &ReviewRequest) -> Option<PhysicalApproval> {
    PhysicalApproval::from_press(wingmode_input::physical_press_since(req.shown)?, req)
}

#[cfg(not(windows))]
pub fn screen(_monitor: Option<u32>) -> anyhow::Result<NoScreen> {
    anyhow::bail!("Wingmode runs on Windows for now; macOS is M9 and Linux M10.")
}

#[cfg(not(windows))]
pub fn injector() -> NoScreen {
    NoScreen
}

#[cfg(not(windows))]
pub fn escape_down() -> bool {
    false
}

#[cfg(not(windows))]
pub struct Controls;

#[cfg(not(windows))]
impl Controls {
    pub fn take() -> wingmode_core::Result<Self> {
        Ok(Self)
    }
}

#[cfg(not(windows))]
pub struct Watch;

#[cfg(not(windows))]
impl Watch {
    pub fn start(_live: bool) -> Self {
        Self
    }
    pub fn taken(&self) -> bool {
        false
    }
    pub fn touched(&self) -> bool {
        false
    }
    pub fn reset(&self) {}
}

#[cfg(not(windows))]
pub fn approval(_req: &ReviewRequest) -> Option<PhysicalApproval> {
    None
}

#[cfg(not(windows))]
pub use unsupported::NoScreen;

#[cfg(not(windows))]
mod unsupported {
    use std::time::Duration;
    use wingmode_core::*;

    pub struct NoScreen;
    const E: Error = Error::Unsupported("Wingmode runs on Windows for now");

    impl ScreenSource for NoScreen {
        fn monitor(&self) -> &MonitorInfo {
            unreachable!("NoScreen is never constructed as a screen")
        }
        fn next_frame(&mut self, _: Duration) -> Result<Option<Frame>> {
            Err(E)
        }
        fn latest(&mut self) -> Result<Frame> {
            Err(E)
        }
    }

    impl Injector for NoScreen {
        fn pointer_move(&mut self, _: Point, _: Motion) -> Result<()> {
            Err(E)
        }
        fn button(&mut self, _: MouseButton, _: bool) -> Result<()> {
            Err(E)
        }
        fn click(&mut self, _: MouseButton, _: u8) -> Result<()> {
            Err(E)
        }
        fn scroll(&mut self, _: i32, _: i32) -> Result<()> {
            Err(E)
        }
        fn key(&mut self, _: &Chord) -> Result<()> {
            Err(E)
        }
        fn type_text(&mut self, _: &str) -> Result<()> {
            Err(E)
        }
        fn focus_window(&mut self, _: &str) -> Result<Option<String>> {
            Err(E)
        }
        fn release_all(&mut self) -> Result<()> {
            Ok(())
        }
    }
}
