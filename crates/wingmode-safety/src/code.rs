//! Programs that run code at a key press: editors, notebooks, a language's own shell.

use wingmode_core::{Chord, Key, Modifier, RiskClass};

use crate::commands::UNSEEN;
use crate::context::{Context, Element};
use crate::lists::*;
use crate::risk::Assessment;
use crate::words::{mentions, norm};

/// A notebook, in a browser or an editor: Enter with a modifier runs the cell.
fn is_notebook(ctx: &Context) -> bool {
    let title = norm(&ctx.title);
    ctx.host_in(NOTEBOOK_HOSTS)
        || ((ctx.app_in(BROWSERS) || ctx.app_in(EDITORS))
            && (title.contains("jupyter") || title.contains(".ipynb")))
}

/// Python's own editor. Its windows belong to `pythonw.exe`, as other programs' do.
fn is_idle(ctx: &Context) -> bool {
    let title = norm(&ctx.title);
    ctx.app_in(&["pythonw.exe", "python.exe"])
        && (title.starts_with("idle ") || title.contains(".py"))
}

/// Where Enter runs the line: the shell window of Python's editor, the console of R or MATLAB.
/// Scripts are written in an editor, next to it.
pub(crate) fn is_shell(ctx: &Context, on: Option<&Element>) -> bool {
    let title = norm(&ctx.title);
    let writes = || {
        title.contains("editor")
            || on.is_some_and(|e| e.is_file() || e.name_has(&["editor", "source", "script"]))
    };
    (is_idle(ctx) && title.starts_with("idle ")) || (ctx.app_in(CONSOLES) && !writes())
}

/// Whether `c` is the key called `name`, such as `ctrl+shift+s`, whatever order it names its
/// modifiers in.
fn is_key(c: &Chord, name: &str) -> bool {
    let mut parts: Vec<&str> = name.split('+').collect();
    parts.pop().is_some_and(|k| c.key.to_string() == k)
        && parts.len() == c.mods.len()
        && c.mods
            .iter()
            .all(|m| parts.contains(&m.to_string().as_str()))
}

/// A key that starts what is in the window.
pub(crate) fn runs_at(c: &Chord, ctx: &Context) -> Option<Assessment> {
    let shift = c.has(Modifier::Shift);
    let ctrl = c.has(Modifier::Ctrl);
    let alt = c.has(Modifier::Alt);
    let editor = ctx.app_in(EDITORS);
    let title = norm(&ctx.title);
    let macros = title.contains("visual basic for applications");
    let own = |(app, keys): &(&str, &[&str])| ctx.app == *app && keys.iter().any(|k| is_key(c, k));
    let runs = match c.key {
        // Shift+F5 stops what runs.
        Key::F(5) => !shift && (editor || macros || is_idle(ctx)),
        Key::F(9 | 10) if shift => editor && ctx.app.ends_with("64.exe"),
        // Run all, run what is before, run what is after.
        Key::F(8..=10) => ctrl && is_notebook(ctx),
        Key::Char('b') => ctrl && shift && editor,
        // A script in an editor goes to its shell line by line.
        Key::Enter if shift && editor && title.contains(".py") => true,
        Key::Enter => (shift || ctrl || alt) && is_notebook(ctx),
        _ => false,
    };
    (runs || CODE_KEYS.iter().any(own)).then(|| {
        Assessment::of(
            RiskClass::Run,
            format!("{} runs the code in this window", spoken(c)),
        )
    })
}

/// `Shift+F10`, as a keyboard has it.
fn spoken(c: &Chord) -> String {
    let key = |k: &str| {
        let (first, rest) = k.split_at(k.len().min(1));
        format!("{}{rest}", first.to_uppercase())
    };
    let keys: Vec<String> = c.to_string().split('+').map(key).collect();
    keys.join("+")
}

/// Enter in the command box of an editor: `>Tasks: Run Task`.
pub(crate) fn runs_from_palette(e: &Element, line: Option<&str>, ctx: &Context) -> bool {
    let line = line.unwrap_or_default().trim_start_matches(UNSEEN);
    ctx.app_in(EDITORS)
        && e.is_field()
        && (line.starts_with('>') || e.name_has(&["command"]))
        && mentions(line, PALETTE_WORDS).is_some()
}
