//! Programs that run code at a key press: editors, notebooks, a language's own shell.

use wingmode_core::{Chord, Key, Modifier, RiskClass};

use crate::commands::{Then, UNSEEN, Written};
use crate::context::{Context, Element};
use crate::lists::*;
use crate::risk::Assessment;
use crate::words::{mentions, names, norm};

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

/// Whether `line`, a command of an editor, is known to run nothing. The box finds a command by a
/// few of its letters, so what is not known may be any.
fn is_plain_command(line: &str) -> bool {
    names(line, PALETTE_PLAIN).is_some() && mentions(line, PALETTE_WORDS).is_none()
}

/// Whether `e` is the box of an editor that finds files and commands, showing its commands.
fn lists_commands(e: &Element, typed: &str) -> bool {
    let marked = |t: &str| t.trim_start_matches(UNSEEN).trim_start().starts_with('>');
    // The text being edited may start with the same sign.
    let edits = e.is_file() || e.role == "document" || e.name_has(&["not accessible"]);
    e.is_field()
        && !edits
        && (marked(typed) || e.value.as_deref().is_some_and(marked) || e.name_has(&["command"]))
}

/// Enter in the box of an editor: `>Tasks: Run Task` among its commands, `task build` among its
/// files.
pub(crate) fn palette(e: &Element, w: Written<'_>, ctx: &Context) -> Option<Assessment> {
    if !ctx.app_in(EDITORS) || !e.is_field() {
        return None;
    }
    let typed = w.line.or(ctx.typed_here.as_deref()).unwrap_or_default();
    let shows = e.value.as_deref().unwrap_or_default().trim();
    let line = match w.then {
        Then::AsItStands if !shows.is_empty() => shows.to_string(),
        Then::Behind(more) if !shows.is_empty() => format!("{shows}{more}"),
        _ => typed.to_string(),
    };
    if lists_commands(e, typed) {
        let plain = !line.contains(UNSEEN) && is_plain_command(&line);
        return (!plain).then(|| Assessment::command(&line, BY_COMMAND));
    }
    let runs = !e.is_file() && e.role != "document" && names(&line, &["task", "debug"]).is_some();
    runs.then(|| Assessment::command(&line, "this starts a task of the project"))
}

/// A command in the list under that box: a click on it, or Enter when the editor says that the
/// row has the keyboard rather than the box.
pub(crate) fn palette_row(e: &Element, ctx: &Context) -> Option<Assessment> {
    if !ctx.app_in(EDITORS) || e.role != "listitem" {
        return None;
    }
    let typed = ctx.typed_here.as_deref().unwrap_or_default();
    let open = match &ctx.focused {
        Some(f) if f.is_field() => lists_commands(f, typed),
        // A key brought the box up, with files in it or with commands.
        _ => {
            typed.trim_start_matches(UNSEEN).starts_with('>')
                || (typed.starts_with(UNSEEN) && !e.is_file())
        }
    };
    (open && !is_plain_command(&e.name)).then(|| Assessment::command(&e.name, BY_COMMAND))
}

const BY_COMMAND: &str = "this command of the editor may run something";
