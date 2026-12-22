//! Mouse and keyboard injection. OS code lives in `win/`; `coords` is pure and portable.

pub mod apps;
pub mod coords;

#[cfg(windows)]
pub mod win;

#[cfg(windows)]
pub use win::hooks::{Handover, Takeover};
#[cfg(windows)]
pub use win::{Controls, SendInputInjector, cursor_pos, escape_down, foreground, virtual_desktop};

/// What kind of physical input a [`PhysicalPress`] was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressKind {
    Button,
    Key,
}

/// Proof that the person pressed a mouse button or a key themselves: input Wingmode injected
/// carries [`INJECTED_TAG`] and never produces one. Only the handover hooks construct it, so a
/// hold can be approved by a person and never by the planner or by injected input.
#[derive(Debug, Clone, Copy)]
pub struct PhysicalPress {
    at: std::time::Instant,
    kind: PressKind,
}

impl PhysicalPress {
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn new(at: std::time::Instant, kind: PressKind) -> Self {
        Self { at, kind }
    }

    pub fn at(&self) -> std::time::Instant {
        self.at
    }

    pub fn kind(&self) -> PressKind {
        self.kind
    }

    /// A press nobody made, for tests. The feature is for dev-dependencies only: no binary
    /// Wingmode ships enables it.
    #[cfg(feature = "unchecked-approval")]
    pub fn simulated() -> Self {
        Self::new(std::time::Instant::now(), PressKind::Key)
    }
}

/// How long ago the press behind an answer may be. A yes that some other program clicked must
/// not pass because the person typed something else a while earlier.
#[cfg(windows)]
const JUST_NOW: std::time::Duration = std::time::Duration::from_secs(3);

/// The newest physical press at or after `since` and made just now, while a [`Handover`] is
/// active: the press that answers a hold.
#[cfg(windows)]
pub fn physical_press_since(since: std::time::Instant) -> Option<PhysicalPress> {
    win::hooks::last_press().filter(|p| p.at() >= since && p.at().elapsed() <= JUST_NOW)
}

/// Without the hooks there is no proof of a physical press.
#[cfg(not(windows))]
pub fn physical_press_since(_since: std::time::Instant) -> Option<PhysicalPress> {
    None
}

/// Marks events Wingmode injected (`dwExtraInfo` on Windows), so the physical-input monitor
/// can tell them from the person's. ASCII "WMOD".
pub const INJECTED_TAG: usize = 0x574D_4F44;
