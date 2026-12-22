//! What pressing a control does: by its name, by the words around a plain "OK", or by the
//! waypoint where the tree shows nothing.

use wingmode_core::RiskClass;

use crate::code;
use crate::commands::{self, Written};
use crate::context::{Context, Element, Kind};
use crate::lists::*;
use crate::risk::Assessment;
use crate::selection::Picked;
use crate::words::{is_exactly, mentions, names};

pub(crate) fn quoted(e: &Element) -> String {
    let mut n: String = e.name.chars().take(60).collect();
    if n.len() < e.name.len() {
        n.push('…');
    }
    n
}

/// What a plain "Yes" or "OK" agrees to, read from the words around it.
pub(crate) fn agreeing_to(e: &Element, ctx: &Context) -> Assessment {
    let text = format!("{}\n{}", e.name, ctx.around);
    let checks: [(&[&str], RiskClass, &str); 4] = [
        (DELETE_CONTEXT, RiskClass::Delete, "deletes or overwrites"),
        (PAY_CONTEXT, RiskClass::Pay, "pays"),
        (RUN_CONTEXT, RiskClass::Run, "installs or accepts terms"),
        (SEND_CONTEXT, RiskClass::Send, "sends or publishes"),
    ];
    for (words, class, verb) in checks {
        if let Some(w) = mentions(&text, words) {
            let w = w.trim_end_matches('*');
            return Assessment::of(
                class,
                format!("\"{}\" here {verb} (the text says \"{w}\")", quoted(e)),
            );
        }
    }
    if ctx.host_in(MONEY_HOSTS) {
        return Assessment::of(
            RiskClass::Pay,
            format!("\"{}\" on a bank or payment page", quoted(e)),
        );
    }
    if ctx.around.trim().is_empty() {
        return Assessment::of(
            RiskClass::Run,
            format!("Wingmode cannot read what \"{}\" agrees to here", quoted(e)),
        );
    }
    Assessment::safe()
}

/// What activating `e` does: a click on it, or Enter or Space while it has the keyboard.
pub(crate) fn press(e: &Element, ctx: &Context) -> Assessment {
    if !e.is_field() {
        if ctx.is_run_dialog() {
            return match names(&e.name, RUN_DIALOG_ASIDE) {
                Some(_) => Assessment::safe(),
                None => commands::run_dialog(ctx, Written::default()),
            };
        }
        if ctx.app_in(LAUNCHERS) {
            let r = commands::launcher_item(e, ctx);
            if !r.is_safe() {
                return r;
            }
        }
        if ctx.app_in(FILE_MANAGERS)
            && e.kind() == Kind::Acts
            && let Some(r) = opens_from_menu(e, ctx).or_else(|| commands::go_button(e, ctx))
        {
            return r;
        }
    }
    if let Some(r) = commands::browser_item(e, ctx).or_else(|| code::palette_row(e, ctx)) {
        return r;
    }
    let find: fn(&str, &[&'static str]) -> Option<&'static str> = match e.kind() {
        Kind::Acts => names,
        // A long label is a sentence, not a button.
        Kind::Label if e.name.chars().count() <= 40 => names,
        Kind::Picks => is_exactly,
        Kind::Ticks => {
            return match names(&e.name, AGREE_WORDS) {
                Some(_) => Assessment::of(RiskClass::Run, "ticking this accepts terms"),
                None => Assessment::safe(),
            };
        }
        Kind::Label | Kind::Field => return Assessment::safe(),
    };
    let checks: [(&[&str], RiskClass, &str); 5] = [
        (DELETE_WORDS, RiskClass::Delete, "deletes"),
        (PAY_WORDS, RiskClass::Pay, "pays or buys"),
        (RUN_WORDS, RiskClass::Run, "runs, installs or allows"),
        (AGREE_WORDS, RiskClass::Run, "accepts terms"),
        (SEND_WORDS, RiskClass::Send, "sends"),
    ];
    for (words, class, verb) in checks {
        if let Some(w) = find(&e.name, words) {
            return Assessment::of(class, format!("\"{}\" {verb} (matched \"{w}\")", quoted(e)));
        }
    }
    if ctx.app == "explorer.exe" && find(&e.name, &["format"]).is_some() {
        return Assessment::of(RiskClass::Delete, "formatting erases the drive");
    }
    if ctx.host_in(SOCIAL_HOSTS)
        && e.role != "link"
        && let Some(w) = find(&e.name, REPLY_WORDS)
    {
        return Assessment::of(
            RiskClass::Send,
            format!("\"{}\" publishes here (matched \"{w}\")", quoted(e)),
        );
    }
    if e.kind() != Kind::Picks && names(&e.name, CONFIRM_WORDS).is_some() {
        return agreeing_to(e, ctx);
    }
    Assessment::safe()
}

/// "Open" in the menu of a program, or above the list where it is selected.
fn opens_from_menu(e: &Element, ctx: &Context) -> Option<Assessment> {
    names(&e.name, OPEN_WORDS)?;
    let row = ctx.focused.as_ref().filter(|r| r.kind() == Kind::Picks);
    match &ctx.picked {
        Some(p) => Some(opens(p)),
        None => row
            .filter(|r| commands::is_program(r, ctx))
            .map(|r| opens(&Picked::Program(quoted(r)))),
    }
}

/// Opening what is selected in a file manager.
pub(crate) fn opens(p: &Picked) -> Assessment {
    let why = match p {
        Picked::Program(name) => format!("opening \"{name}\" runs it"),
        Picked::Several => "opening several files runs every program among them".into(),
    };
    Assessment::of(RiskClass::Run, why)
}

/// A click where the tree shows nothing.
pub(crate) fn press_blind(ctx: &Context) -> Assessment {
    if ctx.is_run_dialog() {
        return commands::run_dialog(ctx, Written::default());
    }
    if ctx.app_in(LAUNCHERS) {
        let r = commands::launcher_item(&Element::default(), ctx);
        if !r.is_safe() {
            return r;
        }
    }
    intended(ctx)
}

/// A left click on `e`, or where nothing can be read.
pub(crate) fn click_on(e: Option<&Element>, by_pixel: bool, ctx: &Context) -> Assessment {
    let Some(e) = e else {
        return press_blind(ctx);
    };
    let listed = ctx.app_in(FILE_MANAGERS) && e.kind() != Kind::Acts;
    if ctx.again && listed && commands::is_program(e, ctx) {
        return opens(&Picked::Program(quoted(e)));
    }
    let r = press(e, ctx);
    // A pane or a canvas with no name says nothing about what is drawn there.
    if r.is_safe() && by_pixel && e.kind() == Kind::Label && e.name.trim().is_empty() {
        return press_blind(ctx);
    }
    r
}

/// What the current waypoint says the next blind click or key is for.
pub(crate) fn intended(ctx: &Context) -> Assessment {
    let checks: [(&[&str], RiskClass); 4] = [
        (DELETE_INTENT, RiskClass::Delete),
        (PAY_INTENT, RiskClass::Pay),
        (RUN_INTENT, RiskClass::Run),
        (SEND_INTENT, RiskClass::Send),
    ];
    for (words, class) in checks {
        if names(&ctx.intent, words).is_some() {
            return Assessment::of(
                class,
                format!(
                    "Wingmode cannot read this control, and the step is \"{}\"",
                    ctx.intent.trim()
                ),
            );
        }
    }
    Assessment::safe()
}
