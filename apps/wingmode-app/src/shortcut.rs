//! The keys that call Wingmode from anywhere, such as `ctrl+space`: read from the settings,
//! recorded in the Settings window, and shown to the person.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
};
use wingmode_config::settings::DEFAULT_SHORTCUT;

/// A key with the modifiers held while it is pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keys {
    ctrl: bool,
    alt: bool,
    shift: bool,
    win: bool,
    /// The Windows virtual key code.
    pub vk: u16,
}

/// Keys that have a name rather than a letter: the word in the settings, the label, the code.
const NAMED: [(&str, &str, u16); 12] = [
    ("space", "Space", 0x20),
    ("insert", "Insert", 0x2D),
    ("home", "Home", 0x24),
    ("end", "End", 0x23),
    ("pageup", "Page Up", 0x21),
    ("pagedown", "Page Down", 0x22),
    ("left", "Left", 0x25),
    ("up", "Up", 0x26),
    ("right", "Right", 0x27),
    ("down", "Down", 0x28),
    ("pause", "Pause", 0x13),
    ("backquote", "`", 0xC0),
];
const VK_F1: u16 = 0x70;

fn key_code(word: &str) -> Option<u16> {
    if let Some((_, _, vk)) = NAMED.iter().find(|(w, ..)| *w == word) {
        return Some(*vk);
    }
    if let Some(n) = word.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
        return (1..=24).contains(&n).then(|| VK_F1 + n - 1);
    }
    match word.as_bytes() {
        [c] if c.is_ascii_alphanumeric() => Some(u16::from(c.to_ascii_uppercase())),
        _ => None,
    }
}

impl Keys {
    /// Reads `ctrl+shift+space`. `None` when it makes no sense, or when it would take a key
    /// people type with (a letter without Ctrl, Alt or Win).
    pub fn parse(text: &str) -> Option<Self> {
        let mut k = Self {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            vk: 0,
        };
        for word in text.split('+').map(|w| w.trim().to_ascii_lowercase()) {
            match word.as_str() {
                "ctrl" | "control" => k.ctrl = true,
                "alt" => k.alt = true,
                "shift" => k.shift = true,
                "win" | "super" => k.win = true,
                w if k.vk == 0 => k.vk = key_code(w)?,
                _ => return None,
            }
        }
        let alone_is_fine = (VK_F1..VK_F1 + 24).contains(&k.vk) || k.vk == 0x13 || k.vk == 0x2D;
        (k.vk != 0 && (k.ctrl || k.alt || k.win || alone_is_fine)).then_some(k)
    }

    /// The keys from the settings, or Ctrl+Space when they cannot be read.
    pub fn from_settings(text: &str) -> Self {
        Self::parse(text)
            .or_else(|| Self::parse(DEFAULT_SHORTCUT))
            .unwrap_or(Self {
                ctrl: true,
                alt: false,
                shift: false,
                win: false,
                vk: 0x20,
            })
    }

    /// What the person pressed in the Settings window, if it can be a shortcut.
    pub fn from_press(key: egui::Key, mods: egui::Modifiers) -> Option<Self> {
        let word = match key {
            egui::Key::ArrowLeft => "left".into(),
            egui::Key::ArrowRight => "right".into(),
            egui::Key::ArrowUp => "up".into(),
            egui::Key::ArrowDown => "down".into(),
            egui::Key::Backtick => "backquote".into(),
            k => k.name().to_ascii_lowercase().replace(' ', ""),
        };
        let mut text = String::new();
        for (held, name) in [
            (mods.ctrl, "ctrl+"),
            (mods.alt, "alt+"),
            (mods.shift, "shift+"),
        ] {
            if held {
                text.push_str(name);
            }
        }
        Self::parse(&(text + &word))
    }

    fn name(self) -> (String, String) {
        if let Some((word, label, _)) = NAMED.iter().find(|(.., vk)| *vk == self.vk) {
            return ((*word).into(), (*label).into());
        }
        let name = if (VK_F1..VK_F1 + 24).contains(&self.vk) {
            format!("F{}", self.vk - VK_F1 + 1)
        } else {
            char::from(self.vk as u8).to_string()
        };
        (name.to_ascii_lowercase(), name)
    }

    fn join(self, key: &str, words: [&str; 4]) -> String {
        [self.ctrl, self.alt, self.shift, self.win]
            .iter()
            .zip(words)
            .filter_map(|(held, w)| held.then_some(w))
            .chain([key])
            .collect::<Vec<_>>()
            .join("+")
    }

    /// For the person: `Ctrl+Space`.
    pub fn label(self) -> String {
        self.join(&self.name().1, ["Ctrl", "Alt", "Shift", "Win"])
    }

    /// For the settings file: `ctrl+space`.
    pub fn setting(self) -> String {
        self.join(&self.name().0, ["ctrl", "alt", "shift", "win"])
    }

    pub fn modifiers(self) -> HOT_KEY_MODIFIERS {
        let mut m = MOD_NOREPEAT;
        for (held, bit) in [
            (self.ctrl, MOD_CONTROL),
            (self.alt, MOD_ALT),
            (self.shift, MOD_SHIFT),
            (self.win, MOD_WIN),
        ] {
            if held {
                m |= bit;
            }
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_shortcuts() {
        for (text, label) in [
            ("ctrl+space", "Ctrl+Space"),
            ("ctrl+shift+a", "Ctrl+Shift+A"),
            ("win+alt+7", "Alt+Win+7"),
            ("f8", "F8"),
            ("pause", "Pause"),
        ] {
            let k = Keys::parse(text).unwrap();
            assert_eq!(k.label(), label);
            assert_eq!(Keys::parse(&k.setting()), Some(k));
        }
        assert_eq!(Keys::parse("Ctrl + Space"), Keys::parse("ctrl+space"));
    }

    #[test]
    fn keys_people_type_with_are_not_shortcuts() {
        for bad in [
            "a",
            "shift+a",
            "space",
            "ctrl",
            "",
            "ctrl+a+b",
            "ctrl+nope",
            "f25",
            "left",
        ] {
            assert_eq!(Keys::parse(bad), None, "{bad}");
        }
        assert_eq!(Keys::from_settings("nonsense").label(), "Ctrl+Space");
    }

    #[test]
    fn a_press_becomes_a_shortcut() {
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        assert_eq!(
            Keys::from_press(egui::Key::Space, ctrl).unwrap().setting(),
            "ctrl+space"
        );
        assert_eq!(
            Keys::from_press(egui::Key::PageUp, ctrl).unwrap().setting(),
            "ctrl+pageup"
        );
        assert_eq!(
            Keys::from_press(egui::Key::F9, egui::Modifiers::NONE)
                .unwrap()
                .setting(),
            "f9"
        );
        assert_eq!(Keys::from_press(egui::Key::A, egui::Modifiers::NONE), None);
    }
}
