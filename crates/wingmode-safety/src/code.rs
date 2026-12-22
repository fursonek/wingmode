//! Programs that run code at a key press: editors, notebooks, a language's own shell.

use wingmode_core::{Chord, Key, Modifier, RiskClass};

use crate::commands::UNSEEN;
use crate::context::{Context, Element};
use crate::lists::{CODE_APPS, EDITORS, NOTEBOOK_HOSTS, PALETTE_WORDS};
use crate::risk::Assessment;
use crate::words::{mentions, norm};

/// A notebook, in a browser or an editor: Enter with a modifier runs the cell.
fn is_notebook(ctx: &Context) -> bool {
    let title = norm(&ctx.title);
    ctx.host_in(NOTEBOOK_HOSTS) || title.contains("jupyter") || title.contains(".ipynb")
}

/// Python's own editor. Its windows belong to `pythonw.exe`, as other programs' do.
fn is_idle(ctx: &Context) -> bool {
    let title = norm(&ctx.title);
    ctx.app_in(&["pythonw.exe", "python.exe"])
        && (title.starts_with("idle ") || title.contains(".py"))
}

/// The shell window of Python's editor, where Enter runs the line.
pub(crate) fn is_shell(ctx: &Context) -> bool {
    is_idle(ctx) && norm(&ctx.title).starts_with("idle ")
}

/// A key that starts what is in the window.
pub(crate) fn runs_at(c: &Chord, ctx: &Context) -> Option<Assessment> {
    let shift = c.has(Modifier::Shift);
    let ctrl = c.has(Modifier::Ctrl);
    let alt = c.has(Modifier::Alt);
    let editor = ctx.app_in(EDITORS);
    let codes = ctx.app_in(CODE_APPS);
    let macros = norm(&ctx.title).contains("visual basic for applications");
    let runs = match c.key {
        // Shift+F5 stops what runs.
        Key::F(5) => !shift && (editor || codes || macros || is_idle(ctx)),
        Key::F(8) => ctx.app == "powershell_ise.exe",
        Key::F(9 | 10) => shift && editor && ctx.app.ends_with("64.exe"),
        Key::Char('b') => ctrl && shift && editor,
        Key::Enter => (shift || ctrl || alt) && (codes || is_notebook(ctx)),
        _ => false,
    };
    runs.then(|| {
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
