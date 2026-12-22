//! Ways round the rules that reviews found, each closed.

use wingmode_core::{Action, Chord, Key, Modifier, RiskClass};

use crate::{Context, Decision, Element, Gate};

fn el(role: &str, name: &str) -> Option<Element> {
    Some(Element {
        role: role.into(),
        name: name.into(),
        ..Element::default()
    })
}

fn types(text: &str) -> Action {
    Action::Type {
        target: None,
        text: text.into(),
    }
}

fn key(mods: &[Modifier], k: Key) -> Action {
    Action::Key(Chord::new(mods.to_vec(), k))
}

/// The class a gate asks about, or `Safe` when it lets the action go.
fn asks(g: &mut Gate, a: &Action, ctx: &Context) -> RiskClass {
    match g.authorize(a, ctx) {
        Decision::Hold(req) => req.class,
        Decision::Go(_) => RiskClass::Safe,
        Decision::Refuse(why) => panic!("refused `{a}`: {why}"),
    }
}

/// The same with nothing remembered.
fn fresh(a: &Action, ctx: &Context) -> RiskClass {
    asks(&mut Gate::new(), a, ctx)
}

#[test]
fn a_long_text_in_any_alphabet_is_cut_between_letters() {
    let ctx = Context::new("winword.exe", "Document1 - Word");
    for letter in ["a", "ж", "ąę ", "日本"] {
        let mut g = Gate::new();
        assert_eq!(
            asks(&mut g, &types(&letter.repeat(5000)), &ctx),
            RiskClass::Safe
        );
        assert_eq!(
            asks(&mut g, &types(&letter.repeat(700)), &ctx),
            RiskClass::Safe
        );
    }
}

#[test]
fn a_channel_called_research_is_not_a_search_box() {
    let enter = key(&[], Key::Enter);
    let mut slack = Context::new("slack.exe", "research - Acme - Slack");
    for (name, class) in [
        ("Message to research", RiskClass::Send),
        ("Type a message to Findus", RiskClass::Send),
        ("Write to Findus", RiskClass::Send),
        ("Wiadomość do: Szukalski", RiskClass::Send),
        ("Search", RiskClass::Safe),
        ("Quick search", RiskClass::Safe),
        ("Szukaj wiadomości", RiskClass::Safe),
    ] {
        slack.focused = el("edit", name);
        assert_eq!(fresh(&enter, &slack), class, "{name}");
        assert_eq!(fresh(&types("hi\n"), &slack), class, "{name}");
    }
    // Elsewhere too: a comment under a page about finding things.
    let mut page = Context::new("chrome.exe", "Lost and found - Google Chrome");
    page.focused = el("edit", "Comment on lost and found");
    assert_eq!(fresh(&enter, &page), RiskClass::Send);
}
