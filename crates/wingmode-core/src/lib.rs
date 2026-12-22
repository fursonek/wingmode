//! Shared types and traits for Wingmode. No OS code lives here.
#![forbid(unsafe_code)]

pub mod action;
mod deed;
pub mod error;
pub mod frame;
pub mod geometry;
pub mod names;
pub mod traits;
pub mod tree;

pub use action::{Action, Chord, Key, Modifier, MouseButton, RiskClass, ScrollDir, Target, TaskOp};
pub use error::{Error, Result, ServiceError, Trouble};
pub use frame::{Frame, MonitorId, MonitorInfo};
pub use geometry::{Point, Rect};
pub use names::{app_name, app_word};
pub use traits::{
    Foreground, Injector, Motion, PlanReply, PlanRequest, Price, Provider, ScreenSource, ToolInfo,
    Tools, Usage,
};
pub use tree::{NoTree, UiElement, UiSnapshot, UiTree, WindowInfo, hidden_parts, windows_text};

/// Characters that can hide, spoof, or reorder text in terminals, prompts, or UI labels
/// (Unicode bidi controls and invisible format characters; emoji ZWJ `\u{200D}` is kept).
pub fn is_hidden_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{200B}'
            | '\u{200C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// Removes hidden Unicode format and bidi-override characters before rule matching or display.
pub fn strip_format_chars(s: &str) -> String {
    s.chars().filter(|&c| !is_hidden_format_char(c)).collect()
}

/// Makes untrusted text safe to show on a review card or terminal: newlines and tabs become
/// visible glyphs, and control/bidi/hidden format characters become `[U+XXXX]`.
pub fn escape_untrusted_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\n' => out.push('↵'),
            '\t' => out.push('⇥'),
            c if c.is_control() || is_hidden_format_char(c) => {
                use std::fmt::Write;
                let _ = write!(out, "[U+{:04X}]", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_control_and_bidi_chars_and_keeps_zwj() {
        assert_eq!(escape_untrusted_text("a\nb\tc"), "a↵b⇥c");
        assert_eq!(
            escape_untrusted_text("ok\r\x1b[2K\u{202E}bad"),
            "ok[U+000D][U+001B][2K[U+202E]bad"
        );
        assert_eq!(escape_untrusted_text("👩‍💻"), "👩‍💻");
        assert_eq!(strip_format_chars("Se\u{200B}nd\u{202E}!"), "Send!");
    }
}
