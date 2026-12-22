//! Tier 0: requests simple enough to need no model. A small grammar (English and Polish)
//! plus a fuzzy match against element names in the current snapshot. Whatever it returns still
//! goes through the safety gate, and the pilot uses it only when every action is `Safe`.

use wingmode_core::{Action, Chord, Key, Modifier, MouseButton, ScrollDir, Target, UiSnapshot};

fn chord(mods: &[Modifier], key: Key) -> Action {
    Action::Key(Chord::new(mods.to_vec(), key))
}

/// Lowercase, single spaces, no trailing punctuation.
fn normalise(s: &str) -> String {
    s.trim()
        .trim_end_matches(['.', '!', '?'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn strip_any<'a>(s: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    prefixes
        .iter()
        .find_map(|p| s.strip_prefix(p).and_then(|r| r.strip_prefix(' ')))
        .map(str::trim)
        .filter(|r| !r.is_empty())
}

fn scroll(s: &str) -> Option<Action> {
    let rest = strip_any(s, &["scroll", "przewiń", "przewin"])?;
    let mut words = rest.split_whitespace();
    let dir = match words.next()? {
        "down" | "dół" | "dol" | "w" if !rest.contains("gór") && !rest.contains("gor") => {
            ScrollDir::Down
        }
        "up" => ScrollDir::Up,
        "left" | "lewo" => ScrollDir::Left,
        "right" | "prawo" => ScrollDir::Right,
        _ if rest.contains("gór") || rest.contains("gor") => ScrollDir::Up,
        _ if rest.contains("dół") || rest.contains("dol") => ScrollDir::Down,
        _ => return None,
    };
    let amount = rest
        .split_whitespace()
        .find_map(|w| w.parse::<u32>().ok())
        .unwrap_or(5)
        .clamp(1, 50);
    Some(Action::Scroll {
        target: None,
        dir,
        amount,
    })
}

/// Fixed phrases that map to one shortcut.
fn shortcut(s: &str) -> Option<Action> {
    use Modifier::*;
    let a = match s {
        "page down" | "next page" => chord(&[], Key::PageDown),
        "page up" | "previous page" => chord(&[], Key::PageUp),
        "go to the top" | "scroll to the top" | "na górę" | "na gore" => {
            chord(&[Ctrl], Key::Home)
        }
        "go to the bottom" | "scroll to the bottom" | "na dół" | "na dol" => {
            chord(&[Ctrl], Key::End)
        }
        "close this tab" | "close tab" | "close the tab" | "zamknij kartę" | "zamknij karte" => {
            chord(&[Ctrl], Key::Char('w'))
        }
        "new tab" | "open a new tab" | "nowa karta" => chord(&[Ctrl], Key::Char('t')),
        "reopen the tab" | "reopen closed tab" => chord(&[Ctrl, Shift], Key::Char('t')),
        "go back" | "back" | "wstecz" | "cofnij stronę" => chord(&[Alt], Key::Left),
        "go forward" | "forward" | "dalej" => chord(&[Alt], Key::Right),
        "refresh" | "reload" | "odśwież" | "odswiez" => chord(&[], Key::F(5)),
        "copy" | "copy that" | "kopiuj" | "skopiuj" => chord(&[Ctrl], Key::Char('c')),
        "paste" | "paste it" | "wklej" => chord(&[Ctrl], Key::Char('v')),
        "cut" | "wytnij" => chord(&[Ctrl], Key::Char('x')),
        "undo" | "cofnij" => chord(&[Ctrl], Key::Char('z')),
        "redo" | "ponów" | "ponow" => chord(&[Ctrl], Key::Char('y')),
        "select all" | "zaznacz wszystko" => chord(&[Ctrl], Key::Char('a')),
        "save" | "save it" | "save this" | "zapisz" => chord(&[Ctrl], Key::Char('s')),
        "find" | "search this page" | "znajdź" | "znajdz" => chord(&[Ctrl], Key::Char('f')),
        "zoom in" | "powiększ" | "powieksz" => chord(&[Ctrl], Key::Char('=')),
        "zoom out" | "pomniejsz" => chord(&[Ctrl], Key::Char('-')),
        "next tab" | "następna karta" | "nastepna karta" => chord(&[Ctrl], Key::Tab),
        "previous tab" | "poprzednia karta" => chord(&[Ctrl, Shift], Key::Tab),
        "escape" | "press escape" | "cancel that" => chord(&[], Key::Esc),
        _ => return None,
    };
    Some(a)
}

fn typed(s: &str, original: &str) -> Option<Action> {
    // Keep the person's own casing for the text.
    // "write" and "napisz" mostly mean a message to someone ("napisz do Feza na Discordzie"):
    // those need the planner. They type here only with the text in quotes.
    let (rest, quotes_only) = match strip_any(s, &["type", "wpisz"]) {
        Some(r) => (r, false),
        None => (strip_any(s, &["write", "napisz"])?, true),
    };
    // One word of the original goes with the verb; the rest is the text, spaces and all.
    let (_, text) = original.trim().split_once(char::is_whitespace)?;
    let text = text.trim();
    let quoted = text.strip_prefix('"').and_then(|t| t.strip_suffix('"'));
    let text = match quoted {
        Some(t) => t,
        // Unquoted text that names a person, an app or a place is a task, not text to type.
        None if quotes_only || names_a_target(rest) => return None,
        None => text,
    };
    (!text.is_empty()).then(|| Action::Type {
        target: None,
        text: text.to_string(),
    })
}

/// `text` reads like "to Anna in Slack" or "do Feza na Discordzie": where or to whom, not
/// what to type.
fn names_a_target(text: &str) -> bool {
    const WORDS: &[&str] = &[
        "to", "into", "in", "on", "at", "for", "do", "na", "w", "we", "dla", "przez",
    ];
    text.split_whitespace()
        .any(|w| WORDS.contains(&w.trim_matches(|c: char| !c.is_alphanumeric())))
}

/// "open Spotify", "otwórz allegro.pl": starting an app or a website by name. If no installed
/// app has that name, the planner takes over.
fn open(s: &str, original: &str) -> Option<Action> {
    let rest = strip_any(
        s,
        &[
            "open up",
            "open",
            "launch",
            "start",
            "go to",
            "otwórz",
            "otworz",
            "uruchom",
            "włącz",
            "wlacz",
            "odpal",
            "wejdź na",
            "wejdz na",
            "öffne",
            "starte",
            "abre",
            "ouvre",
        ],
    )?;
    let rest = rest.trim_start_matches("the ").trim_end_matches(" app");
    // In a browser or a document these mean something in it, not an app.
    const NOT_APPS: &[&str] = &[
        "tab",
        "file",
        "folder",
        "menu",
        "link",
        "page",
        "settings",
        "it",
        "this",
        "that",
        "new",
        "window",
        "document",
        "search",
        "karta",
        "kartę",
        "karte",
        "plik",
        "folder",
        "stronę",
        "strone",
        "ustawienia",
        "to",
        "nowa",
        "nową",
        "nowe",
        "okno",
        "dokument",
        "first",
        "last",
        "and",
        "then",
        "i",
        "oraz",
        "potem",
        "my",
        "moje",
        "mój",
        "email",
        "mail",
        "poczta",
        "pocztę",
        "muzykę",
        "music",
        "timer",
        "download",
    ];
    let words: Vec<&str> = rest.split_whitespace().collect();
    if words.is_empty()
        || words.len() > 3
        || rest.contains([',', '"', ';', '\\', ':'])
        || names_a_target(rest)
        || words.iter().any(|w| NOT_APPS.contains(w))
    {
        return None;
    }
    if let [one] = words.as_slice()
        && is_site(one)
    {
        return Some(Action::Open(format!("https://{one}")));
    }
    if rest.contains(['/', '.']) {
        return None;
    }
    // Keep the person's own casing for the name.
    let o = original.trim();
    let at = o.len().checked_sub(rest.len())?;
    let name = o
        .get(at..)
        .filter(|n| n.to_lowercase() == rest)
        .unwrap_or(rest);
    Some(Action::Open(name.to_string()))
}

/// `allegro.pl`, `docs.rust-lang.org/book`: a host with a letters-only ending.
fn is_site(w: &str) -> bool {
    let host = w.split('/').next().unwrap_or_default();
    let Some((name, tld)) = host.rsplit_once('.') else {
        return false;
    };
    !name.is_empty()
        && (2..=12).contains(&tld.len())
        && tld.bytes().all(|b| b.is_ascii_lowercase())
        && !matches!(
            tld,
            "exe" | "txt" | "pdf" | "doc" | "docx" | "xlsx" | "png" | "jpg" | "zip"
        )
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '.'))
}

/// How well `query` names `name`, from 0 to 1.
fn score(query: &str, name: &str) -> f32 {
    let name = normalise(name);
    if name.is_empty() {
        return 0.0;
    }
    if name == query {
        return 1.0;
    }
    let starts = name
        .strip_prefix(query)
        .is_some_and(|r| r.starts_with(|c: char| !c.is_alphanumeric()));
    if starts {
        return 0.9;
    }
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).collect();
    let qwords: Vec<&str> = query.split_whitespace().collect();
    if qwords.iter().all(|q| words.contains(q)) {
        return 0.8;
    }
    // Small typos in longer names: "save az" for "save as".
    if strsim(query, &name) >= 0.85 {
        0.76
    } else {
        0.0
    }
}

/// Normalised Levenshtein similarity.
fn strsim(a: &str, b: &str) -> f32 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != cb);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    1.0 - prev[b.len()] as f32 / a.len().max(b.len()) as f32
}

fn click(s: &str, snap: &UiSnapshot) -> Option<Action> {
    let (rest, double) = match strip_any(s, &["double click", "double-click", "kliknij dwukrotnie"])
    {
        Some(r) => (r, true),
        None => (
            strip_any(
                s,
                &[
                    "click on",
                    "click",
                    "press the",
                    "press",
                    "kliknij w",
                    "kliknij",
                    "naciśnij",
                    "nacisnij",
                ],
            )?,
            false,
        ),
    };
    let rest = rest
        .trim_start_matches("the ")
        .trim_end_matches(" button")
        .trim_end_matches(" przycisk")
        .trim_matches('"');
    let mut best: Vec<(f32, u32)> = snap
        .elements
        .iter()
        .filter(|e| e.enabled && e.actionable())
        .map(|e| (score(rest, &e.name), e.id))
        .filter(|(sc, _)| *sc >= 0.75)
        .collect();
    best.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (top, id) = *best.first()?;
    // Ambiguous ("click OK" with two OKs): let the planner decide.
    if best.get(1).is_some_and(|(second, _)| top - second < 0.05) {
        return None;
    }
    Some(Action::Click {
        target: Target::Element(id),
        button: MouseButton::Left,
        count: if double { 2 } else { 1 },
    })
}

/// The actions for `request`, if it is a reflex.
pub fn reflex(request: &str, snap: &UiSnapshot) -> Option<Vec<Action>> {
    let s = normalise(request);
    if s.is_empty() || s.len() > 80 {
        return None;
    }
    if let Some(a) = shortcut(&s).or_else(|| scroll(&s)) {
        return Some(vec![a]);
    }
    if let Some(a) = open(&s, request.trim().trim_end_matches(['.', '!', '?'])) {
        return Some(vec![a]);
    }
    if let Some(a) = typed(&s, request.trim().trim_end_matches(['.', '!', '?'])) {
        return Some(vec![a]);
    }
    click(&s, snap).map(|a| vec![a])
}

#[cfg(test)]
mod tests {
    use super::*;
    use wingmode_core::{Rect, UiElement};

    fn snap(names: &[(&str, &str)]) -> UiSnapshot {
        UiSnapshot {
            elements: names
                .iter()
                .enumerate()
                .map(|(i, (role, name))| UiElement {
                    id: i as u32 + 1,
                    role: (*role).into(),
                    name: (*name).into(),
                    bounds: Rect::new(0, 0, 10, 10),
                    enabled: true,
                    ..UiElement::default()
                })
                .collect(),
            ..UiSnapshot::default()
        }
    }

    fn one(req: &str, s: &UiSnapshot) -> Option<String> {
        reflex(req, s).map(|v| {
            v.iter()
                .map(|a| a.to_string())
                .collect::<Vec<_>>()
                .join("; ")
        })
    }

    #[test]
    fn grammar() {
        let s = UiSnapshot::default();
        assert_eq!(one("scroll down", &s).as_deref(), Some("scroll down 5"));
        assert_eq!(one("Scroll up 3.", &s).as_deref(), Some("scroll up 3"));
        assert_eq!(one("przewiń w dół", &s).as_deref(), Some("scroll down 5"));
        assert_eq!(one("przewiń w górę", &s).as_deref(), Some("scroll up 5"));
        assert_eq!(one("close this tab", &s).as_deref(), Some("key ctrl+w"));
        assert_eq!(one("Zamknij kartę", &s).as_deref(), Some("key ctrl+w"));
        assert_eq!(one("go back", &s).as_deref(), Some("key alt+left"));
        assert_eq!(one("undo", &s).as_deref(), Some("key ctrl+z"));
        assert_eq!(
            one("type Hello World", &s).as_deref(),
            Some("type \"Hello World\"")
        );
        assert_eq!(
            one("wpisz \"Cześć\"", &s).as_deref(),
            Some("type \"Cześć\"")
        );
        // Spaces inside stay, and letters of two bytes are no trouble.
        assert_eq!(
            one("wpisz  Żółć  i miód", &s).as_deref(),
            Some("type \"Żółć  i miód\"")
        );
        assert_eq!(one("open my email and reply to Anna", &s), None);
        // A message to someone is a task for the planner, not text to type here.
        assert_eq!(
            one("Napisz do Feza na Discordzie, że za minutkę dzwonię.", &s),
            None
        );
        assert_eq!(one("write to Anna in Slack that I'm late", &s), None);
        assert_eq!(one("napisz cześć", &s), None);
        assert_eq!(
            one("napisz \"cześć\"", &s).as_deref(),
            Some("type \"cześć\"")
        );
        assert_eq!(one("type hello in the search box", &s), None);
        assert_eq!(one("", &s), None);
    }

    #[test]
    fn opening_apps_and_sites() {
        let s = UiSnapshot::default();
        for (say, want) in [
            ("open Spotify", "open \"Spotify\""),
            ("Otwórz Notatnik.", "open \"Notatnik\""),
            (
                "launch the Visual Studio Code app",
                "open \"visual studio code\"",
            ),
            ("open allegro.pl", "open \"https://allegro.pl\""),
            ("go to docs.rs/tokio", "open \"https://docs.rs/tokio\""),
        ] {
            assert_eq!(one(say, &s).as_deref(), Some(want), "{say}");
        }
        for planner in [
            "open the settings",
            "open a new tab in Chrome",
            "open Spotify and play jazz",
            "otwórz plik raport.pdf",
            "open report.pdf",
            "open my email",
            "open C:\\x.bat",
            "start",
        ] {
            assert_eq!(one(planner, &s), None, "{planner}");
        }
    }

    #[test]
    fn clicks_match_element_names() {
        let s = snap(&[
            ("button", "Save"),
            ("button", "Save as"),
            ("menuitem", "File"),
            ("button", "OK"),
            ("button", "OK"),
            ("text", "Settings"),
        ]);
        assert_eq!(one("click Save", &s).as_deref(), Some("click e1"));
        assert_eq!(one("click the file menu", &s), None);
        assert_eq!(one("click file", &s).as_deref(), Some("click e3"));
        assert_eq!(one("kliknij File", &s).as_deref(), Some("click e3"));
        assert_eq!(
            one("double click File", &s).as_deref(),
            Some("click e3 double")
        );
        // Two OKs: ambiguous. Static text: not actionable.
        assert_eq!(one("click OK", &s), None);
        assert_eq!(one("click Settings", &s), None);
        assert_eq!(one("click Save az", &s).as_deref(), Some("click e2"));
        assert_eq!(one("click Delete everything", &s), None);
    }
}
