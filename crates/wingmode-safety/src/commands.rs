//! What runs a command. A terminal does. So do the boxes that take a command as well as a name
//! or an address: the Run dialog, Start and other launchers, a file manager's address bar.
//!
//! Those are judged by what is written in them, however it is sent off: Enter, a click on "OK",
//! on a search result or on the "Go to" button. What Wingmode did not see counts as a command.

use wingmode_core::RiskClass;

use crate::code;
use crate::context::{Context, Element, Kind};
use crate::lists::*;
use crate::risk::Assessment;
use crate::words::{mentions, names, norm};

/// Stands for text the gate did not see typed: the caret moved, or the box already held
/// something.
pub(crate) const UNSEEN: char = '\0';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Takes one bare name; anything else is a command.
    RunDialog,
    /// Plain words are looked for.
    Launcher,
    /// Also starts a program by its name alone.
    AddressBar,
}

/// What a box holds when it is sent off.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Written<'a> {
    /// All of the line, as far as it was seen typed.
    pub line: Option<&'a str>,
    pub then: Then<'a>,
}

/// What the action does to the text before it sends it off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Then<'a> {
    /// Nothing: what the box shows is what goes.
    #[default]
    AsItStands,
    /// Types this behind it, or over it when it is selected.
    Behind(&'a str),
    /// Clears the box first.
    Instead,
}

impl Context {
    pub(crate) fn is_run_dialog(&self) -> bool {
        self.app == "explorer.exe" && RUN_DIALOG_TITLES.contains(&norm(&self.title).as_str())
    }

    /// Whether this window has a box that can run what is written in it, so the rules want to
    /// know what that is ([`Context::shows`]).
    pub fn takes_commands(&self) -> bool {
        self.app_in(LAUNCHERS) || self.app_in(FILE_MANAGERS)
    }
}

/// Whether the keyboard is in a terminal: the app itself, or a terminal pane in an editor or on
/// a page.
pub(crate) fn in_terminal(ctx: &Context, e: Option<&Element>) -> bool {
    ctx.is_terminal()
        || code::is_shell(ctx, e)
        || ((ctx.app_in(EDITORS) || ctx.app_in(BROWSERS))
            && e.is_some_and(|e| {
                matches!(e.kind(), Kind::Field | Kind::Label)
                    && norm(&e.name).starts_with("terminal")
            }))
}

/// Whether opening the file called `name` runs code.
pub(crate) fn opens_program(name: &str) -> bool {
    let n = norm(name);
    let n = n.trim_matches('"');
    PROGRAM_FILES.iter().any(|ext| n.ends_with(ext))
}

/// Whether opening `e`, a file in a list, runs code. Explorer hides the ending of most names, so
/// the other cells of the row count too.
pub(crate) fn is_program(e: &Element, ctx: &Context) -> bool {
    opens_program(&e.name)
        || e.value.as_deref().is_some_and(opens_program)
        || mentions(&ctx.around, PROGRAM_TYPES).is_some()
}

/// Whether sending off `text` runs a command rather than opens an app, a folder or a page.
fn runs_command(text: &str, place: Place) -> bool {
    text.split(['\n', '\r']).any(|line| one_line(line, place))
}

fn one_line(text: &str, place: Place) -> bool {
    let text = norm(text);
    let text = if place == Place::RunDialog {
        text
    } else {
        text.replace(UNSEEN, "")
    };
    let text = text.trim_start_matches('>').trim();
    let first = text
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches('"');
    let file = first.rsplit(['\\', '/']).next().unwrap_or(first);
    let stem = file.trim_end_matches(".exe");
    if RISKY_RUN_NAMES.contains(&stem) || RISKY_RUN_NAMES.contains(&file) {
        return true;
    }
    if place == Place::RunDialog {
        let bare = !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'));
        return !bare || (opens_program(text) && !text.ends_with(".exe"));
    }
    let web = |w: &str| w.starts_with("http://") || w.starts_with("https://");
    let program = |w: &str| {
        let w = w.trim_matches('"');
        // `example.com` is a site and `C:\tools\example.com` a program.
        let alone = place == Place::AddressBar && !w.ends_with(".com");
        opens_program(w) && !web(w) && (w.contains('\\') || alone)
    };
    text.contains(['|', '&', '<', '>', '`']) && !web(text)
        || text.starts_with("javascript:")
        || text.split_whitespace().any(program)
        || (text.contains('\\') && opens_program(text))
        || has_flags(text)
}

fn has_flags(text: &str) -> bool {
    text.split_whitespace()
        .skip(1)
        .any(|w| w.starts_with("--") || (w.len() == 2 && w.starts_with(['-', '/'])))
}

/// What sending off the text of a command box does. `must_see`: hold when nobody knows what
/// stands there.
fn send_off(ctx: &Context, w: Written<'_>, place: Place, must_see: bool, why: &str) -> Assessment {
    let typed = w.line.or(ctx.typed_here.as_deref());
    let typed = typed.filter(|t| !t.is_empty());
    let shows = ctx.shows.as_deref().map(str::trim);
    let shows = shows.filter(|s| !s.is_empty());
    let runs = |t: &str| runs_command(t, place);
    let stands = match (shows, w.then) {
        (None, _) | (_, Then::Instead) => false,
        (Some(s), Then::AsItStands) => runs(s),
        // The Run dialog comes up with the last command in it, selected: typing replaces it.
        (Some(s), Then::Behind(_)) if place == Place::RunDialog && runs(s) => false,
        (Some(s), Then::Behind(more)) => runs(s) || runs(&format!("{s}{more}")),
    };
    let whole = typed.filter(|t| !t.contains(UNSEEN));
    // What the box shows before more goes in says nothing about what it will hold then.
    let known = whole.or(shows.filter(|_| w.then == Then::AsItStands));
    let line = known.or(typed).unwrap_or_default();
    if typed.is_some_and(runs) || stands {
        return Assessment::command(line, why);
    }
    if must_see && known.is_none() {
        return Assessment::command(line, "Wingmode did not see all of what would run");
    }
    Assessment::safe()
}

/// Enter in a terminal.
pub(crate) fn enter_in_terminal(ctx: &Context, w: Written<'_>) -> Assessment {
    let line = w.line.or(ctx.typed_here.as_deref()).unwrap_or_default();
    Assessment::command(line, "Enter runs the command in a terminal")
}

/// Pasting into a terminal. A line break in what was copied runs it, and nobody has seen it.
pub(crate) fn paste_in_terminal() -> Assessment {
    Assessment::of(
        RiskClass::Run,
        "what is pasted into a terminal can run at once",
    )
}

/// An editor whose controls cannot be read may have the keyboard in its terminal.
pub(crate) fn may_be_terminal(ctx: &Context, e: Option<&Element>, w: Written<'_>) -> bool {
    ctx.app_in(EDITORS)
        && e.is_none_or(|e| e.role != "edit")
        && w.line
            .or(ctx.typed_here.as_deref())
            .is_some_and(|t| runs_command(t, Place::Launcher))
}

/// Sending off the Run dialog.
pub(crate) fn run_dialog(ctx: &Context, w: Written<'_>) -> Assessment {
    let why = "the Run dialog would run a command";
    send_off(ctx, w, Place::RunDialog, true, why)
}

const BY_START: &str = "Start would run this as a command";

/// Enter in Start's search box, or in another launcher's.
pub(crate) fn launcher(ctx: &Context, w: Written<'_>) -> Assessment {
    send_off(ctx, w, Place::Launcher, true, BY_START)
}

/// A press on a result or a button in Start or another launcher.
pub(crate) fn launcher_item(e: &Element, ctx: &Context) -> Assessment {
    // "cmd /c dir, Run command", "Spotify, App"
    let name = e.name.split(',').next().unwrap_or_default().trim();
    let lone = !name.contains(char::is_whitespace) || has_flags(name);
    if mentions(&e.name, RUN_COMMAND_WORDS).is_some()
        || (lone && runs_command(name, Place::Launcher))
    {
        return Assessment::command(name, BY_START);
    }
    send_off(ctx, Written::default(), Place::Launcher, false, BY_START)
}

const BY_ADDRESS: &str = "the address bar would run a command";

/// Enter in a field of a file manager: the address bar, or a file's name while renaming it.
pub(crate) fn address_bar(ctx: &Context, e: &Element, w: Written<'_>) -> Assessment {
    let must_see = e.name_has(ADDRESS_STEMS) || e.name.trim().is_empty();
    send_off(ctx, w, Place::AddressBar, must_see, BY_ADDRESS)
}

/// Whether `text` is an address that runs a script in the page in front, or hands a command to
/// another program.
fn runs_script(text: &str) -> bool {
    let line: String = norm(text).chars().filter(|c| !c.is_control()).collect();
    let scheme = |line: &str| {
        let scheme = line.split(':').next().unwrap_or_default().trim();
        line.contains(':') && (RUN_SCHEMES.contains(&scheme) || scheme.starts_with("ms-"))
    };
    // Where a part was not seen typed, the start may be missing.
    let parts = || text.split(UNSEEN).map(norm);
    scheme(&line)
        || (text.contains(UNSEEN) && (line.contains("script:") || parts().any(|p| scheme(&p))))
}

/// The question about a script or a command that `e`, a browser's own box, sends off. The box
/// adds an ending it guessed, so what was typed counts as much as what it shows.
pub(crate) fn browser_bar(ctx: &Context, e: &Element, w: Written<'_>) -> Option<Assessment> {
    // Without the page's own element in the tree, the bar looks like a part of the page.
    if !ctx.app_in(BROWSERS) || !e.is_field() || (e.in_page && !e.searches()) {
        return None;
    }
    let typed = w.line.or(ctx.typed_here.as_deref()).unwrap_or_default();
    let shows = match w.then {
        Then::Instead => "",
        _ => e.value.as_deref().unwrap_or_default(),
    };
    let whole = match w.then {
        Then::Behind(more) => format!("{shows}{more}"),
        _ => String::new(),
    };
    let line = [typed, shows, &whole]
        .into_iter()
        .find(|t| runs_script(t))?;
    Some(Assessment::command(line, BY_SCHEME))
}

/// The same for a press: the button beside the address bar, a row it suggests, a bookmark.
pub(crate) fn browser_item(e: &Element, ctx: &Context) -> Option<Assessment> {
    if !ctx.app_in(BROWSERS) || !matches!(e.kind(), Kind::Acts | Kind::Picks) {
        return None;
    }
    // "JavaScript: the good parts" is a title.
    let address = !norm(&e.name).contains(": ");
    let named = Some(e.name.as_str()).filter(|n| address && runs_script(n));
    let typed = ctx.typed_here.as_deref().filter(|t| runs_script(t));
    Some(Assessment::command(typed.or(named)?, BY_SCHEME))
}

const BY_SCHEME: &str = "this address runs a script or starts another program";

/// The button that goes where the address bar says: `Go to "Downloads"`.
pub(crate) fn go_button(e: &Element, ctx: &Context) -> Option<Assessment> {
    let word = names(&e.name, GO_WORDS)?;
    let name = norm(&e.name);
    let said = name.split_once(word).map_or("", |(_, rest)| rest);
    let said = said.trim().trim_matches(['"', '“', '”', '„', '\'']);
    let there = Written {
        line: Some(said).filter(|s| !s.is_empty()),
        then: Then::AsItStands,
    };
    Some(send_off(ctx, there, Place::AddressBar, true, BY_ADDRESS))
}
