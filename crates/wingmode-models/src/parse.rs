//! The strict parser for the action line protocol (v1).
//!
//! An unknown verb, a missing argument or an unterminated string is an error: Wingmode
//! stops rather than guesses. Control characters inside strings are rejected, so a model
//! cannot smuggle a carriage return that rewrites what the person is shown.

use thiserror::Error;
use wingmode_core::{
    Action, Chord, Key, Modifier, MouseButton, Point, RiskClass, ScrollDir, Target, TaskOp,
};

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("line {line}: {msg}: `{text}`")]
pub struct ParseError {
    pub line: usize,
    pub msg: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Word(String),
    Str(String),
}

fn is_forbidden(c: char) -> bool {
    c.is_control() || wingmode_core::is_hidden_format_char(c)
}

fn tokenize(line: &str) -> Result<Vec<Tok>, String> {
    let mut toks = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c == ' ' || c == '\t' {
            chars.next();
            continue;
        }
        if is_forbidden(c) {
            return Err("control character outside a string".into());
        }
        if c == '"' {
            chars.next();
            let mut s = String::new();
            let mut closed = false;
            while let Some(c) = chars.next() {
                match c {
                    '"' => {
                        closed = true;
                        break;
                    }
                    '\\' => match chars.next() {
                        Some('"') => s.push('"'),
                        Some('\\') => s.push('\\'),
                        Some('n') => s.push('\n'),
                        Some('t') => s.push('\t'),
                        // A Windows path written plainly: `C:\Users`.
                        Some(other) if !is_forbidden(other) => {
                            s.push('\\');
                            s.push(other);
                        }
                        Some(_) => return Err("control character in a string".into()),
                        None => return Err("unterminated string".into()),
                    },
                    // Inside text, joiners and direction marks are real writing (Persian,
                    // Hebrew, copied web text). Only controls and bidi overrides are refused.
                    c if c.is_control()
                        || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}') =>
                    {
                        return Err("control character in a string".into());
                    }
                    c => s.push(c),
                }
            }
            if !closed {
                return Err("unterminated string".into());
            }
            toks.push(Tok::Str(s));
        } else {
            let mut w = String::new();
            while let Some(&c) = chars.peek() {
                if c == ' ' || c == '\t' || c == '"' {
                    break;
                }
                if is_forbidden(c) {
                    return Err("control character outside a string".into());
                }
                w.push(c);
                chars.next();
            }
            toks.push(Tok::Word(w));
        }
    }
    Ok(toks)
}

fn parse_target(w: &str) -> Option<Target> {
    if let Some(rest) = w.strip_prefix('@') {
        let (x, y) = rest.split_once(',')?;
        return Some(Target::Pixel(Point::new(x.parse().ok()?, y.parse().ok()?)));
    }
    let id = w.strip_prefix('e')?;
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(Target::Element(id.parse().ok()?))
}

fn parse_key(name: &str) -> Option<Key> {
    let lower = name.to_ascii_lowercase();
    Some(match lower.as_str() {
        "enter" | "return" => Key::Enter,
        "tab" => Key::Tab,
        "esc" | "escape" => Key::Esc,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "insert" | "ins" => Key::Insert,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "pgup" => Key::PageUp,
        "pagedown" | "pgdn" => Key::PageDown,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "space" => Key::Space,
        "win" | "windows" | "super" => Key::Win,
        _ => {
            if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
                if (1..=24).contains(&n) {
                    return Some(Key::F(n));
                }
                return None;
            }
            let mut cs = lower.chars();
            match (cs.next(), cs.next()) {
                (Some(c), None) if c.is_ascii_graphic() => Key::Char(c),
                _ => return None,
            }
        }
    })
}

fn parse_modifier(name: &str) -> Option<Modifier> {
    Some(match name.to_ascii_lowercase().as_str() {
        "ctrl" | "control" => Modifier::Ctrl,
        "alt" => Modifier::Alt,
        "shift" => Modifier::Shift,
        "win" | "super" | "meta" | "cmd" => Modifier::Win,
        _ => return None,
    })
}

/// Parses `ctrl+shift+s`, `enter`, `alt+f4`, `ctrl++`.
pub fn parse_chord(s: &str) -> Option<Chord> {
    let (mods_part, key_part) = if s == "+" {
        ("", "+")
    } else if let Some(prefix) = s.strip_suffix("++") {
        (prefix, "+")
    } else {
        match s.rsplit_once('+') {
            Some((m, k)) => (m, k),
            None => ("", s),
        }
    };
    let key = parse_key(key_part)?;
    let mut mods = Vec::new();
    if !mods_part.is_empty() {
        for m in mods_part.split('+') {
            mods.push(parse_modifier(m)?);
        }
    }
    Some(Chord::new(mods, key))
}

fn parse_wait(w: &str) -> Option<u32> {
    let ms = if let Some(n) = w.strip_suffix("ms") {
        n.parse::<u32>().ok()?
    } else if let Some(n) = w.strip_suffix('s') {
        n.parse::<u32>().ok()?.checked_mul(1000)?
    } else {
        w.parse::<u32>().ok()?
    };
    (ms <= 30_000).then_some(ms)
}

/// A line of commentary rather than an action: it starts with a capital letter, or it ends
/// like a sentence and has several words.
fn is_prose(line: &str) -> bool {
    // Markup some models leak: tool-call tags, Markdown headings, bullets, quotes, JSON.
    if line.starts_with(['<', '#', '*', '>', '{', '}', '[', ']', '|']) {
        return true;
    }
    let first_upper = line.chars().next().is_some_and(char::is_uppercase);
    let sentence_end = line.ends_with(['.', ':', '!', '?', ')']);
    let words = line.split_whitespace().count();
    (first_upper && words >= 2) || (sentence_end && words >= 4)
}

/// Longest arguments of a `tool` line.
const MAX_TOOL_ARGS: usize = 20_000;

/// `tool files.read {"path": "C:/notes.txt"}`: the rest of the line is a JSON object, kept in
/// its shortest form, so what the person approves is what runs.
fn parse_tool(rest: &str) -> Result<Action, String> {
    let (name, args) = match rest.split_once(|c: char| c.is_whitespace() || c == '{') {
        Some((name, _)) => (name, rest[name.len()..].trim()),
        None => (rest, ""),
    };
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/');
    if name.is_empty() || !name.chars().all(ok) {
        return Err("tool needs the name of a tool from the list".into());
    }
    if args.len() > MAX_TOOL_ARGS {
        return Err("the arguments of a tool are too long".into());
    }
    let args = if args.is_empty() { "{}" } else { args };
    let args: serde_json::Map<String, serde_json::Value> = serde_json::from_str(args)
        .map_err(|e| format!("tool needs its arguments as a JSON object: {e}"))?;
    Ok(Action::Tool {
        name: name.into(),
        args: serde_json::Value::Object(args).to_string(),
    })
}

/// Parses one line. Returns `Ok(None)` for blank lines and Markdown code fences, which some
/// models wrap their output in.
pub fn parse_line(line: &str) -> Result<Option<Action>, String> {
    let trimmed = line.trim_end_matches(['\r', '\n']).trim();
    if trimmed.is_empty() || trimmed.starts_with("```") {
        return Ok(None);
    }
    // Models sometimes forget the quotes on free text: `wp Opening Edge`. Take the rest of
    // the line as the text rather than stop the flight.
    if let Some((verb, text)) = trimmed.split_once(char::is_whitespace) {
        let text = text.trim();
        if verb.eq_ignore_ascii_case("tool") {
            return parse_tool(text).map(Some);
        }
        if !text.starts_with('"') && !text.is_empty() {
            match verb.to_ascii_lowercase().as_str() {
                "wp" | "say" | "note" => {
                    if text.chars().any(is_forbidden) {
                        return Err("control character in a string".into());
                    }
                    return Ok(Some(match verb.to_ascii_lowercase().as_str() {
                        "wp" => Action::Waypoint(text.to_string()),
                        "say" => Action::Say(text.to_string()),
                        _ => Action::Note(text.to_string()),
                    }));
                }
                _ => {}
            }
        }
    }
    if trimmed.starts_with(['<', '#', '*', '>', '{', '}', '[', ']', '|']) {
        tracing::debug!("skipped markup: {trimmed}");
        return Ok(None);
    }
    let toks = tokenize(trimmed)?;
    let mut it = toks.into_iter();
    let verb = match it.next() {
        Some(Tok::Word(w)) => w.to_ascii_lowercase(),
        _ => return Err("expected a verb".into()),
    };
    let rest: Vec<Tok> = it.collect();
    let word = |i: usize| match rest.get(i) {
        Some(Tok::Word(w)) => Some(w.as_str()),
        _ => None,
    };
    let string = |i: usize| match rest.get(i) {
        Some(Tok::Str(s)) => Some(s.clone()),
        _ => None,
    };
    let exactly = |n: usize| -> Result<(), String> {
        if rest.len() == n {
            Ok(())
        } else {
            Err(format!(
                "`{verb}` takes {n} argument(s), got {}",
                rest.len()
            ))
        }
    };

    let action = match verb.as_str() {
        "click" => {
            let target = word(0)
                .and_then(parse_target)
                .ok_or("click needs @x,y or eN")?;
            let mut button = MouseButton::Left;
            let mut count = 1;
            for i in 1..rest.len() {
                match word(i) {
                    Some("left") => button = MouseButton::Left,
                    Some("right") => button = MouseButton::Right,
                    Some("middle") => button = MouseButton::Middle,
                    Some("double") => count = 2,
                    _ => return Err("click options are left, right, middle, double".into()),
                }
            }
            Action::Click {
                target,
                button,
                count,
            }
        }
        "type" => match rest.len() {
            1 => Action::Type {
                target: None,
                text: string(0).ok_or("type needs \"text\"")?,
            },
            2 => Action::Type {
                target: Some(word(0).and_then(parse_target).ok_or("bad type target")?),
                text: string(1).ok_or("type needs \"text\"")?,
            },
            _ => return Err("type takes [target] \"text\"".into()),
        },
        "key" => {
            exactly(1)?;
            Action::Key(
                word(0)
                    .and_then(parse_chord)
                    .ok_or("unknown key or chord")?,
            )
        }
        "scroll" => {
            let (target, i) = match word(0).and_then(parse_target) {
                Some(t) => (Some(t), 1),
                None => (None, 0),
            };
            let dir = match word(i) {
                Some("up") => ScrollDir::Up,
                Some("down") => ScrollDir::Down,
                Some("left") => ScrollDir::Left,
                Some("right") => ScrollDir::Right,
                _ => return Err("scroll needs up, down, left or right".into()),
            };
            let amount = match rest.len() - i {
                1 => 3,
                2 => word(i + 1)
                    .and_then(|w| w.parse::<u32>().ok())
                    .filter(|n| (1..=50).contains(n))
                    .ok_or("scroll amount must be 1 to 50")?,
                _ => return Err("too many scroll arguments".into()),
            };
            Action::Scroll {
                target,
                dir,
                amount,
            }
        }
        "drag" => {
            exactly(2)?;
            let from = word(0)
                .and_then(parse_target)
                .ok_or("drag needs two targets")?;
            let to = word(1)
                .and_then(parse_target)
                .ok_or("drag needs two targets")?;
            Action::Drag { from, to }
        }
        "focus" => {
            exactly(1)?;
            Action::Focus(string(0).ok_or("focus needs \"window or app\"")?)
        }
        "open" => {
            exactly(1)?;
            Action::Open(string(0).ok_or("open needs \"app\" or \"https://...\"")?)
        }
        "wait" => {
            exactly(1)?;
            Action::Wait {
                ms: word(0)
                    .and_then(parse_wait)
                    .ok_or("wait needs e.g. 500ms")?,
            }
        }
        "wp" => {
            exactly(1)?;
            Action::Waypoint(string(0).ok_or("wp needs \"text\"")?)
        }
        "hold" => {
            exactly(2)?;
            let class = word(0)
                .and_then(RiskClass::from_word)
                .filter(|c| *c != RiskClass::Safe)
                .ok_or("hold class must be send, pay, delete, run or secret")?;
            Action::Hold {
                class,
                question: string(1).ok_or("hold needs \"question\"")?,
            }
        }
        "say" => {
            exactly(1)?;
            Action::Say(string(0).ok_or("say needs \"text\"")?)
        }
        "task" => match (word(0), rest.len()) {
            (Some("done"), 2) => Action::Task(TaskOp::Done(
                word(1)
                    .and_then(|n| n.trim_start_matches('#').parse::<u32>().ok())
                    .filter(|n| *n >= 1)
                    .ok_or("task done needs a number")?,
            )),
            (None, 1) => Action::Task(TaskOp::Add(string(0).ok_or("task needs \"text\"")?)),
            _ => return Err("task takes \"text\" or done N".into()),
        },
        "note" => {
            exactly(1)?;
            Action::Note(string(0).ok_or("note needs \"text\"")?)
        }
        "look" => {
            exactly(0)?;
            Action::Look
        }
        "done" => {
            exactly(0)?;
            Action::Done
        }
        // A sentence of commentary ("Okno Eksploratora jest na wierzchu, więc…") is not an
        // action: skip it. A lowercase unknown word ("clik e5") is a broken action and still
        // stops the flight, because guessing what it meant would be unsafe.
        _ if is_prose(trimmed) => {
            tracing::debug!("skipped commentary: {trimmed}");
            return Ok(None);
        }
        other => return Err(format!("unknown verb `{other}`")),
    };
    Ok(Some(action))
}

/// Parses a whole reply. Stops at the first bad line.
pub fn parse_plan(text: &str) -> Result<Vec<Action>, ParseError> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        match parse_line(line) {
            Ok(Some(a)) => out.push(a),
            Ok(None) => {}
            Err(msg) => {
                return Err(ParseError {
                    line: i + 1,
                    msg,
                    text: line.trim().to_string(),
                });
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn p(s: &str) -> Action {
        parse_line(s).unwrap().unwrap()
    }

    #[test]
    fn skips_commentary_but_not_broken_actions() {
        assert_eq!(
            parse_line("Okno Eksploratora jest na wierzchu, więc otworzę Notatnik skrótem win+r."),
            Ok(None)
        );
        assert_eq!(parse_line("I will now open Notepad."), Ok(None));
        assert_eq!(parse_line("<invoke:Discord"), Ok(None));
        assert_eq!(parse_line("</invoke>"), Ok(None));
        assert_eq!(parse_line("## Plan"), Ok(None));
        assert!(parse_line("clik e5").is_err());
        assert!(parse_line("press enter").is_err());
        assert!(parse_line("wp Opening\r\x1b[2KFake").is_err());
        assert!(parse_line("say hello\u{202E}world").is_err());
    }

    #[test]
    fn forgives_missing_quotes_and_knows_the_win_key() {
        assert_eq!(
            p("wp Otwieram Microsoft Edge z menu Start"),
            Action::Waypoint("Otwieram Microsoft Edge z menu Start".into())
        );
        assert_eq!(p("say Done here"), Action::Say("Done here".into()));
        assert_eq!(p("key win"), Action::Key(Chord::new(vec![], Key::Win)));
        assert_eq!(
            p("task \"Find the price of flour\""),
            Action::Task(TaskOp::Add("Find the price of flour".into()))
        );
        assert_eq!(p("task done 2"), Action::Task(TaskOp::Done(2)));
        assert_eq!(
            p("key win+r"),
            Action::Key(Chord::new(vec![Modifier::Win], Key::Char('r')))
        );
    }

    #[test]
    fn parses_every_verb() {
        assert_eq!(
            p("click @812,377"),
            Action::Click {
                target: Target::Pixel(Point::new(812, 377)),
                button: MouseButton::Left,
                count: 1
            }
        );
        assert_eq!(
            p("click e12 right double"),
            Action::Click {
                target: Target::Element(12),
                button: MouseButton::Right,
                count: 2
            }
        );
        assert_eq!(
            p(r#"type "hello""#),
            Action::Type {
                target: None,
                text: "hello".into()
            }
        );
        assert_eq!(
            p(r#"type e7 "Quarterly report""#),
            Action::Type {
                target: Some(Target::Element(7)),
                text: "Quarterly report".into()
            }
        );
        assert_eq!(
            p("key ctrl+s"),
            Action::Key(Chord::new(vec![Modifier::Ctrl], Key::Char('s')))
        );
        assert_eq!(p("key Enter"), Action::Key(Chord::new(vec![], Key::Enter)));
        assert_eq!(
            p("scroll e3 down 3"),
            Action::Scroll {
                target: Some(Target::Element(3)),
                dir: ScrollDir::Down,
                amount: 3
            }
        );
        assert_eq!(
            p("scroll up"),
            Action::Scroll {
                target: None,
                dir: ScrollDir::Up,
                amount: 3
            }
        );
        assert_eq!(p("wait 2s"), Action::Wait { ms: 2000 });
        assert_eq!(
            p(r#"hold send "Send this email to 3 people?""#),
            Action::Hold {
                class: RiskClass::Send,
                question: "Send this email to 3 people?".into()
            }
        );
        assert_eq!(p("done"), Action::Done);
    }

    #[test]
    fn tool_lines_take_a_json_object() {
        let tool = |name: &str, args: &str| Action::Tool {
            name: name.into(),
            args: args.into(),
        };
        assert_eq!(
            p(r#"tool files.read { "n": 2,  "path": "C:\\a b.txt" }"#),
            tool("files.read", r#"{"n":2,"path":"C:\\a b.txt"}"#)
        );
        assert_eq!(p("tool clock.now"), tool("clock.now", "{}"));
        assert_eq!(p("tool clock.now{}"), tool("clock.now", "{}"));
        for bad in [
            "tool",
            "tool files.read C:/a.txt",
            "tool files.read [1]",
            "tool files.read {\"path\": ",
            "tool \"files read\" {}",
        ] {
            assert!(parse_line(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn skips_blank_lines_and_fences() {
        let plan = parse_plan("```text\nwp \"Opening Notepad\"\n\nkey win+r\n```\n").unwrap();
        assert_eq!(plan.len(), 2);
    }

    #[test]
    fn plus_key() {
        assert_eq!(
            parse_chord("ctrl++"),
            Some(Chord::new(vec![Modifier::Ctrl], Key::Char('+')))
        );
    }

    #[test]
    fn error_messages() {
        let cases = [
            "launch notepad",
            "click 812,377",
            "type \"unterminated",
            "type \"carriage\rreturn\"",
            "hold safe \"Is this fine?\"",
            "key ctrl+hyper+s",
            "wait forever",
            "done now",
        ];
        let errors: Vec<String> = cases
            .iter()
            .map(|c| parse_plan(c).unwrap_err().to_string())
            .collect();
        insta::assert_snapshot!(errors.join("\n"));
    }

    fn arb_text() -> impl Strategy<Value = String> {
        "[a-zA-Z0-9 .,!?\"\\\\ąęółńśżźć-]{0,40}"
    }

    fn arb_target() -> impl Strategy<Value = Target> {
        prop_oneof![
            (-4000..8000i32, -4000..8000i32).prop_map(|(x, y)| Target::Pixel(Point::new(x, y))),
            (0..5000u32).prop_map(Target::Element),
        ]
    }

    fn arb_key() -> impl Strategy<Value = Key> {
        prop_oneof![
            Just(Key::Enter),
            Just(Key::Tab),
            Just(Key::Esc),
            Just(Key::Delete),
            Just(Key::PageDown),
            Just(Key::Space),
            Just(Key::Win),
            (1..=24u8).prop_map(Key::F),
            proptest::char::ranges(vec!['a'..='z', '0'..='9', '+'..='/'].into())
                .prop_map(Key::Char),
        ]
    }

    fn arb_action() -> impl Strategy<Value = Action> {
        let mods = proptest::collection::vec(
            prop_oneof![
                Just(Modifier::Ctrl),
                Just(Modifier::Alt),
                Just(Modifier::Shift),
                Just(Modifier::Win)
            ],
            0..3,
        );
        prop_oneof![
            (arb_target(), 0..3u8, 1..=2u8).prop_map(|(target, b, count)| Action::Click {
                target,
                button: [MouseButton::Left, MouseButton::Right, MouseButton::Middle][b as usize],
                count
            }),
            (proptest::option::of(arb_target()), arb_text())
                .prop_map(|(target, text)| Action::Type { target, text }),
            (mods, arb_key()).prop_map(|(m, k)| Action::Key(Chord::new(m, k))),
            (proptest::option::of(arb_target()), 0..4u8, 1..=50u32).prop_map(|(t, d, amount)| {
                Action::Scroll {
                    target: t,
                    dir: [
                        ScrollDir::Up,
                        ScrollDir::Down,
                        ScrollDir::Left,
                        ScrollDir::Right,
                    ][d as usize],
                    amount,
                }
            }),
            (arb_target(), arb_target()).prop_map(|(from, to)| Action::Drag { from, to }),
            arb_text().prop_map(Action::Focus),
            arb_text().prop_map(Action::Open),
            (0..=30_000u32).prop_map(|ms| Action::Wait { ms }),
            arb_text().prop_map(Action::Waypoint),
            (0..5usize, arb_text()).prop_map(|(c, question)| Action::Hold {
                class: [
                    RiskClass::Send,
                    RiskClass::Pay,
                    RiskClass::Delete,
                    RiskClass::Run,
                    RiskClass::Secret
                ][c],
                question
            }),
            arb_text().prop_map(Action::Say),
            arb_text().prop_map(Action::Note),
            arb_text().prop_map(|t| Action::Task(TaskOp::Add(t))),
            (1u32..50).prop_map(|n| Action::Task(TaskOp::Done(n))),
            ("[a-z]{1,8}\\.[a-z_]{1,12}", arb_text(), 0..99u32).prop_map(|(name, text, n)| {
                Action::Tool {
                    name,
                    args: serde_json::json!({"text": text, "n": n}).to_string(),
                }
            }),
            Just(Action::Done),
            Just(Action::Look),
        ]
    }

    proptest! {
        #[test]
        fn format_then_parse_round_trips(a in arb_action()) {
            let line = a.to_string();
            prop_assert_eq!(parse_line(&line), Ok(Some(a)), "line was {}", line);
        }
    }
}
