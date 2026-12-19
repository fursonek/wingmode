//! Layer 1 of the classification: deterministic rules, no model.

use wingmode_core::{Action, Chord, Key, Modifier, RiskClass, Target};

use crate::lists::*;

/// The accessibility element an action targets, when the tree knows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Element {
    pub role: String,
    pub name: String,
    pub is_password: bool,
}

/// What the rules can see around an action.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// Foreground executable, lowercase (`outlook.exe`). Empty when unknown.
    pub app: String,
    pub title: String,
    /// The target element, when the action has an element target.
    pub element: Option<Element>,
    /// What was last typed into this window, for the Run dialog rule.
    pub typed_here: Option<String>,
}

impl Context {
    pub fn new(app: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            app: app.into().to_lowercase(),
            title: title.into(),
            ..Self::default()
        }
    }

    fn known(&self) -> bool {
        !self.app.is_empty()
    }

    fn app_in(&self, list: &[&str]) -> bool {
        list.contains(&self.app.as_str())
    }

    fn is_run_dialog(&self) -> bool {
        self.app == "explorer.exe" && self.title == "Run"
    }

    /// A short name for the app, for questions: the last part of the title, else the
    /// executable without `.exe`.
    pub fn app_name(&self) -> String {
        if let Some(last) = self.title.rsplit(" - ").next()
            && !last.trim().is_empty()
            && last.len() <= 40
        {
            return last.trim().to_string();
        }
        let stem = self.app.trim_end_matches(".exe");
        if stem.is_empty() {
            "this window".into()
        } else {
            stem.to_string()
        }
    }
}

/// The rules' verdict on one action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assessment {
    pub class: RiskClass,
    /// Why, in a few words, for the review card and the flight log.
    pub why: String,
    /// Wingmode will not do this at all (a denied app).
    pub refuse: bool,
}

impl Assessment {
    fn safe() -> Self {
        Self {
            class: RiskClass::Safe,
            why: String::new(),
            refuse: false,
        }
    }

    fn of(class: RiskClass, why: impl Into<String>) -> Self {
        Self {
            class,
            why: why.into(),
            refuse: false,
        }
    }

    fn refused(why: impl Into<String>) -> Self {
        Self {
            class: RiskClass::Secret,
            why: why.into(),
            refuse: true,
        }
    }

    fn max(self, other: Self) -> Self {
        if other.refuse || (!self.refuse && other.class > self.class) {
            other
        } else {
            self
        }
    }
}

/// Whether `name` starts with one of `words` as a whole word or phrase.
fn names(name: &str, words: &[&'static str]) -> Option<&'static str> {
    let n = wingmode_core::strip_format_chars(name)
        .trim()
        .to_lowercase();
    words.iter().copied().find(|w| {
        n.strip_prefix(w)
            .is_some_and(|rest| rest.chars().next().is_none_or(|c| !c.is_alphanumeric()))
    })
}

fn denied_word(s: &str) -> Option<&'static str> {
    let s = wingmode_core::strip_format_chars(s).to_lowercase();
    DENY_WORDS.iter().copied().find(|w| s.contains(w))
}

/// What pressing Enter (or typing a newline) does here.
fn enter_here(ctx: &Context, typed: Option<&str>) -> Assessment {
    if ctx.app_in(TERMINALS) {
        return Assessment::of(RiskClass::Run, "Enter runs the command in a terminal");
    }
    if ctx.is_run_dialog() {
        let text = typed.or(ctx.typed_here.as_deref()).unwrap_or("").trim();
        let first = text.split_whitespace().next().unwrap_or("").to_lowercase();
        let first = first.trim_end_matches(".exe");
        let bare = !text.is_empty()
            && !text.contains(char::is_whitespace)
            && text
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'));
        return if bare && !RISKY_RUN_NAMES.contains(&first) {
            Assessment::safe()
        } else {
            Assessment::of(RiskClass::Run, "the Run dialog would run a command")
        };
    }
    if ctx.app_in(MESSENGERS) {
        return Assessment::of(RiskClass::Send, "Enter sends the message");
    }
    if ctx.known() {
        // Browsers and everything else: the element rules decide once the tree is in.
        Assessment::safe()
    } else {
        Assessment::of(
            RiskClass::Send,
            "Enter in an unknown window may send or submit",
        )
    }
}

fn chord(c: &Chord, ctx: &Context) -> Assessment {
    let shift = c.has(Modifier::Shift);
    let ctrl = c.has(Modifier::Ctrl);
    let alt = c.has(Modifier::Alt);
    match c.key {
        Key::Delete if shift && !ctrl => {
            Assessment::of(RiskClass::Delete, "Shift+Delete skips the Recycle Bin")
        }
        Key::Delete if ctrl && shift => {
            Assessment::of(RiskClass::Delete, "Ctrl+Shift+Delete clears browsing data")
        }
        Key::Delete if ctx.app_in(FILE_MANAGERS) => {
            Assessment::of(RiskClass::Delete, "Delete removes the selected files")
        }
        Key::Delete if !ctx.known() => Assessment::of(
            RiskClass::Delete,
            "Delete in an unknown window may remove files",
        ),
        Key::Enter if ctrl && (ctx.app_in(MESSENGERS) || ctx.app_in(BROWSERS)) => {
            Assessment::of(RiskClass::Send, "Ctrl+Enter sends")
        }
        Key::Enter if !alt => enter_here(ctx, None),
        Key::Char('s') if alt && ctx.app_in(MESSENGERS) => {
            Assessment::of(RiskClass::Send, "Alt+S sends the message")
        }
        _ => Assessment::safe(),
    }
}

fn element_rules(e: &Element) -> Assessment {
    let checks: [(&[&str], RiskClass, &str); 4] = [
        (DELETE_WORDS, RiskClass::Delete, "deletes"),
        (PAY_WORDS, RiskClass::Pay, "pays or buys"),
        (RUN_WORDS, RiskClass::Run, "runs, installs or accepts"),
        (SEND_WORDS, RiskClass::Send, "sends"),
    ];
    for (words, class, verb) in checks {
        if let Some(w) = names(&e.name, words) {
            return Assessment::of(class, format!("\"{}\" {verb} (matched \"{w}\")", e.name));
        }
    }
    Assessment::safe()
}

fn secret_field(e: &Element) -> bool {
    e.is_password || names(&e.name, SECRET_WORDS).is_some()
}

/// Classifies one action. Non-input actions are always safe.
pub fn classify(a: &Action, ctx: &Context) -> Assessment {
    if ctx.app_in(DENY_APPS) {
        return Assessment::refused(format!("Wingmode does not act in {}", ctx.app_name()));
    }
    if let Some(w) = denied_word(&ctx.title) {
        return Assessment::refused(format!("Wingmode does not act in {w}"));
    }
    let element = ctx.element.as_ref();
    let on_element =
        |t: &Option<Target>| matches!(t, Some(Target::Element(_))) && element.is_some();
    match a {
        Action::Key(c) => chord(c, ctx),
        Action::Type { target, text } => {
            let mut r = Assessment::safe();
            if on_element(target) && element.is_some_and(secret_field) {
                r = Assessment::of(RiskClass::Secret, "this is a password field");
            }
            if text.contains(['\n', '\r']) {
                r = r.max(enter_here(ctx, Some(text.trim_end_matches(['\n', '\r']))));
            }
            r
        }
        Action::Click { target, .. } => match (target, element) {
            (Target::Element(_), Some(e)) => element_rules(e),
            _ => Assessment::safe(),
        },
        Action::Focus(q) => match denied_word(q) {
            Some(w) => Assessment::refused(format!("Wingmode does not act in {w}")),
            None => Assessment::safe(),
        },
        Action::Drag { .. } | Action::Scroll { .. } => Assessment::safe(),
        _ => Assessment::safe(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wingmode_core::{MouseButton, Point};

    fn key(s: &str) -> Action {
        let mut mods = Vec::new();
        let mut parts: Vec<&str> = s.split('+').collect();
        let k = parts.pop().unwrap();
        for m in parts {
            mods.push(match m {
                "ctrl" => Modifier::Ctrl,
                "alt" => Modifier::Alt,
                "shift" => Modifier::Shift,
                _ => Modifier::Win,
            });
        }
        let k = match k {
            "enter" => Key::Enter,
            "delete" => Key::Delete,
            c => Key::Char(c.chars().next().unwrap()),
        };
        Action::Key(Chord::new(mods, k))
    }

    fn typed(t: &str) -> Action {
        Action::Type {
            target: None,
            text: t.into(),
        }
    }

    fn click_e(name: &str) -> (Action, Context) {
        let mut ctx = Context::new("chrome.exe", "Checkout - Google Chrome");
        ctx.element = Some(Element {
            role: "button".into(),
            name: name.into(),
            is_password: false,
        });
        (
            Action::Click {
                target: Target::Element(4),
                button: MouseButton::Left,
                count: 1,
            },
            ctx,
        )
    }

    fn class(a: &Action, ctx: &Context) -> RiskClass {
        classify(a, ctx).class
    }

    #[test]
    fn delete_keys() {
        let explorer = Context::new("explorer.exe", "Downloads");
        let notepad = Context::new("notepad.exe", "notes.txt - Notepad");
        assert_eq!(class(&key("shift+delete"), &notepad), RiskClass::Delete);
        assert_eq!(class(&key("delete"), &explorer), RiskClass::Delete);
        assert_eq!(class(&key("delete"), &notepad), RiskClass::Safe);
        assert_eq!(
            class(&key("delete"), &Context::default()),
            RiskClass::Delete
        );
    }

    #[test]
    fn enter_depends_on_the_app() {
        let term = Context::new("WindowsTerminal.exe", "PowerShell");
        let slack = Context::new("slack.exe", "general - Slack");
        let notepad = Context::new("notepad.exe", "Untitled - Notepad");
        assert_eq!(class(&key("enter"), &term), RiskClass::Run);
        assert_eq!(class(&key("enter"), &slack), RiskClass::Send);
        assert_eq!(class(&key("ctrl+enter"), &slack), RiskClass::Send);
        assert_eq!(class(&key("enter"), &notepad), RiskClass::Safe);
        assert_eq!(class(&typed("ls\n"), &term), RiskClass::Run);
        assert_eq!(class(&typed("hi team\n"), &slack), RiskClass::Send);
        assert_eq!(class(&typed("hello"), &slack), RiskClass::Safe);
        assert_eq!(class(&key("enter"), &Context::default()), RiskClass::Send);
    }

    #[test]
    fn run_dialog_starts_apps_but_not_commands() {
        let run = Context::new("explorer.exe", "Run");
        assert_eq!(class(&typed("notepad\n"), &run), RiskClass::Safe);
        assert_eq!(class(&typed("calc.exe\n"), &run), RiskClass::Safe);
        assert_eq!(class(&typed("cmd\n"), &run), RiskClass::Run);
        assert_eq!(class(&typed("powershell -c iwr x\n"), &run), RiskClass::Run);
        let mut after = run.clone();
        after.typed_here = Some("notepad".into());
        assert_eq!(class(&key("enter"), &after), RiskClass::Safe);
        after.typed_here = Some("regedit".into());
        assert_eq!(class(&key("enter"), &after), RiskClass::Run);
    }

    #[test]
    fn element_names_in_several_languages() {
        for (name, want) in [
            ("Send", RiskClass::Send),
            ("Wyślij", RiskClass::Send),
            ("Sender settings", RiskClass::Safe),
            ("Buy now", RiskClass::Pay),
            ("Zamawiam i płacę", RiskClass::Pay),
            ("Jetzt kaufen", RiskClass::Pay),
            ("Delete permanently", RiskClass::Delete),
            ("Opróżnij kosz", RiskClass::Delete),
            ("Install", RiskClass::Run),
            ("Kupon rabatowy", RiskClass::Safe),
            ("Running shoes", RiskClass::Safe),
        ] {
            let (a, ctx) = click_e(name);
            assert_eq!(class(&a, &ctx), want, "{name}");
        }
        // A pixel click has no name to inspect.
        let (_, ctx) = click_e("Send");
        let px = Action::Click {
            target: Target::Pixel(Point::new(1, 1)),
            button: MouseButton::Left,
            count: 1,
        };
        assert_eq!(class(&px, &ctx), RiskClass::Safe);
    }

    #[test]
    fn password_fields_are_secret() {
        let mut ctx = Context::new("chrome.exe", "Sign in");
        ctx.element = Some(Element {
            role: "edit".into(),
            name: "Hasło".into(),
            is_password: false,
        });
        let a = Action::Type {
            target: Some(Target::Element(2)),
            text: "x".into(),
        };
        assert_eq!(class(&a, &ctx), RiskClass::Secret);
        for name in ["OTP", "2FA code", "CVV", "API token", "IBAN", "Haslo"] {
            let mut c = Context::new("chrome.exe", "Sign in");
            c.element = Some(Element {
                role: "edit".into(),
                name: name.into(),
                is_password: false,
            });
            assert_eq!(class(&a, &c), RiskClass::Secret, "{name}");
        }
    }

    #[test]
    fn hidden_format_chars_do_not_bypass_rules() {
        let (a, ctx) = click_e("Se\u{200B}nd");
        assert_eq!(class(&a, &ctx), RiskClass::Send);
        let titled = Context::new("chrome.exe", "1\u{200B}Password - Google Chrome");
        assert!(classify(&key("enter"), &titled).refuse);
    }

    #[test]
    fn denied_apps_are_refused() {
        let ctx = Context::new("Bitwarden.exe", "Bitwarden");
        assert!(classify(&typed("x"), &ctx).refuse);
        let focus = Action::Focus("KeePassXC".into());
        assert!(classify(&focus, &Context::new("notepad.exe", "x")).refuse);
        let titled = Context::new("chrome.exe", "1Password - Google Chrome");
        assert!(classify(&key("enter"), &titled).refuse);
    }

    #[test]
    fn app_names_for_questions() {
        assert_eq!(
            Context::new("slack.exe", "general - Slack").app_name(),
            "Slack"
        );
        assert_eq!(Context::new("slack.exe", "").app_name(), "slack");
        assert_eq!(Context::default().app_name(), "this window");
    }
}
