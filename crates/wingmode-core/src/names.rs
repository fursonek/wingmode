//! Apps by the names people use for them.

/// `chrome.exe` as a word: `Chrome`.
pub fn app_word(exe: &str) -> String {
    let bare = exe.strip_suffix(".exe").unwrap_or(exe);
    let mut c = bare.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// The app as people call it, also when its file is called something else.
pub fn app_name(exe: &str) -> String {
    let known = match exe.to_lowercase().as_str() {
        "olk.exe" | "outlook.exe" => "Outlook",
        "msedge.exe" => "Edge",
        "winword.exe" => "Word",
        "powerpnt.exe" => "PowerPoint",
        "code.exe" => "VS Code",
        "explorer.exe" => "File Explorer",
        "windowsterminal.exe" => "Terminal",
        "ms-teams.exe" => "Teams",
        "applicationframehost.exe" => "Windows app",
        _ => return app_word(exe),
    };
    known.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_go_by_their_names() {
        assert_eq!(app_name("olk.exe"), "Outlook");
        assert_eq!(app_name("Code.exe"), "VS Code");
        assert_eq!(app_name("spotify.exe"), "Spotify");
        assert_eq!(app_word("olk.exe"), "Olk");
        assert_eq!(app_word("żubr.exe"), "Żubr");
        assert_eq!(app_word(""), "");
    }
}
