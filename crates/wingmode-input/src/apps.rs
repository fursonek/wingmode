//! Finding an installed app by the name a person or a model uses for it. Pure matching; the
//! list comes from the platform.

/// An app the system can start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledApp {
    /// The name in the Start menu, in the system's language ("Notatnik").
    pub name: String,
    /// The system's own id (`Microsoft.WindowsNotepad_8wekyb3d8bbwe!App`).
    pub id: String,
}

/// English names people use, and a part of the id of the app they mean. They matter where the
/// Start menu speaks another language.
const ALIASES: &[(&str, &str)] = &[
    ("settings", "immersivecontrolpanel"),
    ("windows settings", "immersivecontrolpanel"),
    ("ustawienia", "immersivecontrolpanel"),
    ("file explorer", "microsoft.windows.explorer"),
    ("explorer", "microsoft.windows.explorer"),
    ("control panel", "microsoft.windows.controlpanel"),
    ("task manager", "taskmgr"),
    ("snipping tool", "screensketch"),
    ("terminal", "windowsterminal"),
    ("notepad", "windowsnotepad"),
    ("calculator", "windowscalculator"),
    ("paint", "microsoft.paint"),
    ("photos", "windows.photos"),
    ("camera", "windowscamera"),
    ("clock", "windowsalarms"),
    ("store", "windowsstore"),
    ("microsoft store", "windowsstore"),
    ("word", "winword"),
    ("powerpoint", "powerpnt"),
    ("vs code", "visualstudiocode"),
    ("vscode", "visualstudiocode"),
    ("edge", "msedge"),
    ("teams", "msteams"),
    ("whatsapp", "whatsappdesktop"),
];

/// Start menu entries that are not the app itself.
const NOT_APPS: &[&str] = &[
    "uninstall",
    "odinstaluj",
    "deinstall",
    "désinstaller",
    "desinstalar",
    "readme",
    "help",
    "documentation",
    "website",
    "release notes",
    "manual",
];

fn norm(s: &str) -> String {
    s.trim()
        .trim_end_matches(".exe")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn words(s: &str) -> Vec<&str> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect()
}

fn compact(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// How well `app` answers to `query`, or `None`.
fn score(query: &str, app: &InstalledApp) -> Option<u32> {
    let name = norm(&app.name);
    let id = app.id.to_lowercase();
    let extra = NOT_APPS
        .iter()
        .any(|w| name.contains(w) && !query.contains(w));
    if extra {
        return None;
    }
    if name == query {
        return Some(100);
    }
    if ALIASES
        .iter()
        .any(|(a, part)| *a == query && id.contains(part))
    {
        return Some(95);
    }
    let (q, n) = (words(query), words(&name));
    if q.is_empty() {
        return None;
    }
    // "Chrome" is "Google Chrome" before it is "Chrome Remote Desktop".
    let vendor_first = n.len() == q.len() + 1 && n.ends_with(&q);
    if vendor_first || id == query {
        return Some(85);
    }
    if n.starts_with(&q) {
        return Some(80);
    }
    if q.iter().all(|w| n.contains(w)) {
        return Some(70);
    }
    // The id often keeps the English name: "...WindowsNotepad...", "...\Chrome.exe".
    let needle = compact(query);
    (needle.len() >= 4 && compact(&id).contains(&needle)).then_some(50)
}

/// The app `query` names: the best match, the shorter name when two match as well.
pub fn best<'a>(query: &str, apps: &'a [InstalledApp]) -> Option<&'a InstalledApp> {
    let query = norm(query);
    apps.iter()
        .filter_map(|a| Some((score(&query, a)?, a)))
        .max_by_key(|(s, a)| (*s, std::cmp::Reverse(a.name.chars().count())))
        .map(|(_, a)| a)
}

/// Whether `s` is a plain web address that may go to the default browser.
pub fn is_web_url(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    let rest = low
        .strip_prefix("https://")
        .or_else(|| low.strip_prefix("http://"));
    rest.is_some_and(|r| r.starts_with(|c: char| c.is_alphanumeric() || c == '['))
        && !s
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '<' | '>' | '`'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn polish_pc() -> Vec<InstalledApp> {
        [
            ("Notatnik", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"),
            ("Notepad++", "{6D809377}\\Notepad++\\notepad++.exe"),
            (
                "Ustawienia",
                "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft",
            ),
            ("Google Chrome", "Chrome"),
            ("Chrome Remote Desktop", "Chrome._crx_abc"),
            ("Uninstall Spotify", "Spotify.Uninstall"),
            ("Spotify", "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"),
            ("Visual Studio Code", "Microsoft.VisualStudioCode"),
            ("Eksplorator plików", "Microsoft.Windows.Explorer"),
        ]
        .into_iter()
        .map(|(n, i)| InstalledApp {
            name: n.into(),
            id: i.into(),
        })
        .collect()
    }

    #[test]
    fn names_in_either_language_find_the_app() {
        let apps = polish_pc();
        let find = |q: &str| best(q, &apps).map(|a| a.name.as_str());
        assert_eq!(find("notatnik"), Some("Notatnik"));
        assert_eq!(find("notepad"), Some("Notatnik"));
        assert_eq!(find("Notepad++"), Some("Notepad++"));
        assert_eq!(find("settings"), Some("Ustawienia"));
        // The vendor comes first in many names.
        assert_eq!(find("chrome"), Some("Google Chrome"));
        assert_eq!(find("Spotify"), Some("Spotify"));
        assert_eq!(find("spotify.exe"), Some("Spotify"));
        assert_eq!(find("VS Code"), Some("Visual Studio Code"));
        assert_eq!(find("file explorer"), Some("Eksplorator plików"));
        assert_eq!(find("Photoshop"), None);
        assert_eq!(find("uninstall spotify"), Some("Uninstall Spotify"));
        assert_eq!(find(""), None);
    }

    #[test]
    fn only_plain_web_addresses_open() {
        assert!(is_web_url("https://example.com/a?b=c"));
        assert!(is_web_url("HTTP://example.com"));
        for no in [
            "example.com",
            "file:///C:/x",
            "https://",
            "https://a b",
            "ms-settings:",
            "https://a\"b",
        ] {
            assert!(!is_web_url(no), "{no}");
        }
    }
}
