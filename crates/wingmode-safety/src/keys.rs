//! What a key does: Enter above all, which sends, submits, opens or runs.

use wingmode_core::{Chord, Key, Modifier, RiskClass};

use crate::code;
use crate::commands::{self, Then, Written};
use crate::context::{Context, Element, Kind};
use crate::lists::*;
use crate::press::{agreeing_to, intended, opens, press, quoted};
use crate::risk::Assessment;
use crate::selection::Picked;
use crate::words::{is_plain_answer, norm};

// ---------- Enter ----------

/// What pressing Enter (or typing a newline) does here. `at` is the field a `type` line
/// names; otherwise the element with the keyboard decides.
pub(crate) fn enter_here(ctx: &Context, at: Option<&Element>, w: Written<'_>) -> Assessment {
    let on = at.or(ctx.focused.as_ref());
    if commands::in_terminal(ctx, on) || commands::may_be_terminal(ctx, on, w) {
        return commands::enter_in_terminal(ctx, w);
    }
    let on_button = on.filter(|e| matches!(e.kind(), Kind::Acts | Kind::Picks));
    if ctx.is_run_dialog() {
        return match on_button {
            Some(e) => press(e, ctx),
            None => commands::run_dialog(ctx, w),
        };
    }
    if ctx.app_in(LAUNCHERS) {
        return match on_button {
            Some(e) => press(e, ctx),
            None => commands::launcher(ctx, w),
        };
    }
    let Some(e) = on else {
        return match &ctx.picked {
            Some(p) => opens(p),
            None => enter_blind(ctx),
        };
    };
    if (e.is_field() || e.kind() == Kind::Label)
        && norm(&e.name).starts_with("console prompt")
        && ctx.app_in(BROWSERS)
    {
        return Assessment::of(RiskClass::Run, "Enter runs code in the page");
    }
    if ctx.app_in(FILE_MANAGERS) {
        if e.is_field() {
            let r = commands::address_bar(ctx, e, w);
            if !r.is_safe() {
                return r;
            }
        }
        if e.kind() == Kind::Picks {
            if commands::is_program(e, ctx) {
                return opens(&Picked::Program(quoted(e)));
            }
            if ctx.picked == Some(Picked::Several) {
                return opens(&Picked::Several);
            }
            // The letters go to a file of that name, and Enter opens it.
            if matches!(w.then, Then::Behind(more) if !more.trim().is_empty()) {
                return Assessment::of(
                    RiskClass::Run,
                    "this picks a file by its name and opens it, and it may be a program",
                );
            }
        } else if let (Kind::Label, Some(p)) = (e.kind(), &ctx.picked) {
            return opens(p);
        }
    }
    if !e.is_field() && e.kind() != Kind::Label {
        return press(e, ctx);
    }
    let line = w.line.or(ctx.typed_here.as_deref());
    if code::runs_from_palette(e, line, ctx) {
        let line = line.unwrap_or_default();
        return Assessment::command(line, "this command of the editor runs something");
    }
    let browser = ctx.app_in(BROWSERS);
    if let Some(r) = commands::browser_bar(ctx, e, w) {
        return r;
    }
    let chat = ctx.app_in(MESSENGERS) || (browser && ctx.host_in(CHAT_HOSTS));
    if (chat && e.searches_in_chat()) || (!chat && e.searches()) {
        return Assessment::safe();
    }
    if browser && !e.in_page {
        // The address bar and the rest of the browser's own controls.
        return Assessment::safe();
    }
    if chat {
        return Assessment::of(RiskClass::Send, "Enter sends the message");
    }
    if ctx.app_in(MAIL_APPS) || (browser && ctx.host_in(MAIL_HOSTS)) {
        return Assessment::safe();
    }
    if browser && ctx.host_in(MONEY_HOSTS) {
        return Assessment::of(RiskClass::Pay, "Enter on a bank or payment page");
    }
    if e.is_field() && e.name_has(MESSAGE_STEMS) {
        return Assessment::of(
            RiskClass::Send,
            format!("Enter may send what is in \"{}\"", quoted(e)),
        );
    }
    if browser && e.role == "edit" && !e.is_password && !ctx.host_in(EDITOR_HOSTS) {
        return Assessment::of(RiskClass::Send, "Enter may submit this form");
    }
    if ctx.known() {
        Assessment::safe()
    } else {
        unknown_window()
    }
}

fn unknown_window() -> Assessment {
    Assessment::of(
        RiskClass::Send,
        "Enter in an unknown window may send or submit",
    )
}

/// Enter when nothing says what has the keyboard.
fn enter_blind(ctx: &Context) -> Assessment {
    if !ctx.known() {
        return unknown_window();
    }
    if ctx.app_in(MESSENGERS) || ctx.host_in(CHAT_HOSTS) {
        return Assessment::of(RiskClass::Send, "Enter sends the message");
    }
    if ctx.app_in(BROWSERS) && !ctx.host_in(EDITOR_HOSTS) {
        return Assessment::of(
            RiskClass::Send,
            "Enter may submit something: Wingmode cannot tell which field has the keyboard",
        );
    }
    intended(ctx)
}

// ---------- keys ----------

pub(crate) fn chord(c: &Chord, ctx: &Context) -> Assessment {
    let shift = c.has(Modifier::Shift);
    let ctrl = c.has(Modifier::Ctrl);
    let alt = c.has(Modifier::Alt);
    let win = c.has(Modifier::Win);
    let sends = ctx.app_in(MESSENGERS) || ctx.app_in(MAIL_APPS);
    if commands::in_terminal(ctx, ctx.focused.as_ref()) {
        match c.key {
            Key::Char('v') if ctrl => return commands::paste_in_terminal(),
            Key::Insert if shift => return commands::paste_in_terminal(),
            // To a terminal these are Enter.
            Key::Char('m' | 'j') if ctrl && !shift && !alt => {
                return commands::enter_in_terminal(ctx, Written::default());
            }
            _ => {}
        }
    }
    if let Some(r) = code::runs_at(c, ctx) {
        return r;
    }
    // Ctrl, Alt or Shift with it only choose where the page opens.
    if c.key == Key::Enter
        && let Some(e) = &ctx.focused
        && let Some(r) = commands::browser_bar(ctx, e, Written::default())
    {
        return r;
    }
    match c.key {
        Key::Delete if shift && !ctrl => {
            Assessment::of(RiskClass::Delete, "Shift+Delete skips the Recycle Bin")
        }
        Key::Delete if ctrl && shift => {
            Assessment::of(RiskClass::Delete, "Ctrl+Shift+Delete clears browsing data")
        }
        Key::Delete if ctx.app_in(FILE_MANAGERS) && !in_text(ctx) => {
            Assessment::of(RiskClass::Delete, "Delete removes the selected files")
        }
        Key::Char('d') if ctrl && !shift && !alt && ctx.app_in(FILE_MANAGERS) => {
            Assessment::of(RiskClass::Delete, "Ctrl+D removes the selected files")
        }
        Key::F(8) if matches!(ctx.app.as_str(), "totalcmd.exe" | "totalcmd64.exe") => {
            Assessment::of(RiskClass::Delete, "F8 removes the selected files")
        }
        Key::Delete if !ctx.known() => Assessment::of(
            RiskClass::Delete,
            "Delete in an unknown window may remove files",
        ),
        Key::Enter if ctrl && sends => Assessment::of(RiskClass::Send, "Ctrl+Enter sends"),
        Key::Enter if ctrl && ctx.app_in(BROWSERS) => {
            let own = ctx.focused.as_ref().is_some_and(|e| !e.in_page);
            if own || ctx.host_in(EDITOR_HOSTS) {
                Assessment::safe()
            } else {
                Assessment::of(RiskClass::Send, "Ctrl+Enter sends")
            }
        }
        Key::Enter if shift && !ctrl && !alt && breaks_line(ctx) => Assessment::safe(),
        Key::Enter if ctrl && shift && ctx.takes_commands() => Assessment::of(
            RiskClass::Run,
            "Ctrl+Shift+Enter starts it as administrator",
        ),
        Key::Enter if !alt => enter_here(ctx, None, Written::default()),
        Key::Space if !ctrl && !alt && !win => space(ctx),
        Key::Char('s') if alt && sends => {
            Assessment::of(RiskClass::Send, "Alt+S sends the message")
        }
        Key::Char(k) if !ctrl && !win => letter(k, ctx),
        _ => Assessment::safe(),
    }
}

/// Space presses the button that has the keyboard.
fn space(ctx: &Context) -> Assessment {
    match &ctx.focused {
        Some(e) if !e.is_field() && e.kind() != Kind::Picks => press(e, ctx),
        Some(_) => Assessment::safe(),
        None => intended(ctx),
    }
}

/// "Y" or Alt+Y answers a dialog whose button has the keyboard. On a web page a letter is a
/// shortcut of the page, unless the button asks for an answer.
fn letter(k: char, ctx: &Context) -> Assessment {
    let on_page = |e: &Element| ctx.app_in(BROWSERS) && e.in_page;
    if in_file_menu(ctx) {
        return Assessment::of(
            RiskClass::Run,
            "a letter picks from this menu, and Wingmode cannot tell what",
        );
    }
    match &ctx.focused {
        Some(e)
            if e.kind() == Kind::Acts
                && answers(k)
                && (is_plain_answer(&e.name) || !on_page(e)) =>
        {
            if ctx.is_run_dialog() {
                commands::run_dialog(ctx, Written::default())
            } else {
                agreeing_to(e, ctx)
            }
        }
        _ => Assessment::safe(),
    }
}

/// The menu of a file is open: "D" there may be Delete, and "O" Open.
fn in_file_menu(ctx: &Context) -> bool {
    let on_it = |e: &Element| matches!(e.role.as_str(), "menuitem" | "menu");
    ctx.app_in(FILE_MANAGERS) && (ctx.menu_open || ctx.focused.as_ref().is_some_and(on_it))
}

/// The letters that say yes in the languages Windows comes in.
fn answers(k: char) -> bool {
    matches!(k.to_ascii_lowercase(), 'y' | 't' | 'j' | 's' | 'o')
}

/// Text typed where the keyboard is, when that is a button: to a button letters and spaces are
/// keys.
pub(crate) fn typed_at_button(text: &str, ctx: &Context) -> Assessment {
    let mut r = Assessment::safe();
    let kind = ctx.focused.as_ref().map(Element::kind);
    let presses = matches!(kind, Some(Kind::Acts | Kind::Ticks));
    // A web page may draw a field as a plain box: words in it are words.
    if text.contains(' ') && (presses || text.trim().is_empty()) {
        r = r.max(space(ctx));
    }
    // The one that answers, or any: a menu takes them all.
    let mut letters = text.chars().filter(|c| c.is_alphanumeric());
    let first = letters.clone().next();
    match letters.find(|c| answers(*c)).or(first) {
        Some(k) if presses || in_file_menu(ctx) => r.max(letter(k, ctx)),
        _ => r,
    }
}

/// Text for `field` that leaves it with a Tab and then types a space or Enter, which presses what
/// comes next: often "Send". The pilot runs such a text part by part; this is for one that
/// arrives whole.
pub(crate) fn tabs_onto_a_button(text: &str, field: Option<&Element>, ctx: &Context) -> Assessment {
    let presses = |s: &str| s.starts_with(' ') || s.contains(['\n', '\r']);
    if ctx.writes_tabs(field) || !text.split('\t').skip(1).any(presses) {
        return Assessment::safe();
    }
    Assessment::of(
        RiskClass::Send,
        "a Tab moves on to a control Wingmode did not see, and the key behind it presses it",
    )
}

/// The keyboard is in a text field, such as a file's name while renaming it.
fn in_text(ctx: &Context) -> bool {
    ctx.focused.as_ref().is_some_and(|e| e.role == "edit")
}

/// Whether Shift+Enter is a new line here: in a message, a letter, a document. In a plain
/// field of a form it does what Enter does.
fn breaks_line(ctx: &Context) -> bool {
    let writes = ctx.app_in(MESSENGERS)
        || ctx.app_in(MAIL_APPS)
        || (ctx.app_in(BROWSERS)
            && (ctx.host_in(CHAT_HOSTS) || ctx.host_in(MAIL_HOSTS) || ctx.host_in(EDITOR_HOSTS)));
    match &ctx.focused {
        None => writes,
        Some(e) => match e.kind() {
            Kind::Label => writes,
            Kind::Field => writes || e.role == "document" || e.name_has(MESSAGE_STEMS),
            _ => false,
        },
    }
}
