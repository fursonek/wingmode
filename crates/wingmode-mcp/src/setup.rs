//! How to give Wingmode to other agents: what to run or paste, for each of them.

/// One program and how it learns about Wingmode.
pub struct Setup {
    pub id: &'static str,
    pub name: &'static str,
    /// What to do with `text`.
    pub how: String,
    pub text: String,
}

/// Ways in for the programs most people use, with `exe` as the path of `wingmode`.
pub fn all(exe: &str) -> Vec<Setup> {
    let quoted = serde_json::Value::from(exe).to_string();
    let entry = format!(r#"{{ "command": {quoted}, "args": ["mcp", "serve"] }}"#);
    let servers = |key: &str| format!("{{\n  \"{key}\": {{\n    \"wingmode\": {entry}\n  }}\n}}");
    let paste = |file: &str| format!("Add to {file}:");
    vec![
        Setup {
            id: "claude-code",
            name: "Claude Code",
            how: "Run in a terminal:".into(),
            text: format!("claude mcp add --scope user wingmode -- \"{exe}\" mcp serve"),
        },
        Setup {
            id: "codex",
            name: "Codex",
            how: "Run in a terminal:".into(),
            text: format!("codex mcp add wingmode -- \"{exe}\" mcp serve"),
        },
        Setup {
            id: "cursor",
            name: "Cursor",
            how: paste("~/.cursor/mcp.json"),
            text: servers("mcpServers"),
        },
        Setup {
            id: "claude-desktop",
            name: "Claude Desktop",
            how: paste("claude_desktop_config.json (Settings, Developer, Edit config)"),
            text: servers("mcpServers"),
        },
        Setup {
            id: "vscode",
            name: "VS Code",
            how: paste(".vscode/mcp.json"),
            text: servers("servers"),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What we tell people to paste can be read back, by the reader we use ourselves.
    #[test]
    fn the_json_is_valid() {
        for s in all(r"C:\Program Files\Wingmode\wingmode.exe") {
            if s.text.starts_with('{') {
                let read = wingmode_config::mcp::read_pasted(&s.text).unwrap();
                assert_eq!(
                    read["wingmode"].command,
                    r"C:\Program Files\Wingmode\wingmode.exe"
                );
                assert_eq!(read["wingmode"].args, ["mcp", "serve"]);
            } else {
                assert!(s.text.ends_with("wingmode.exe\" mcp serve"), "{}", s.text);
            }
        }
    }
}
