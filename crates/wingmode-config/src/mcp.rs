//! MCP servers whose tools flights may use, in the shape other programs write them, so a
//! server's own instructions can be pasted as they are.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// One server: a command Wingmode starts, or the address of one that runs elsewhere.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct McpServer {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
    /// Sent with every request to `url`, such as `Authorization`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// Tools that run without asking the person, by their name on the server.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trusted: Vec<String>,
    /// Kept in the settings, but not used.
    #[serde(skip_serializing_if = "std::ops::Not::not", alias = "disabled")]
    pub off: bool,
}

pub type McpServers = BTreeMap<String, McpServer>;

impl McpServer {
    /// What it is, for a list: the command line, or the address.
    pub fn line(&self) -> String {
        if !self.url.is_empty() {
            return self.url.clone();
        }
        let mut s = self.command.clone();
        for a in &self.args {
            s.push(' ');
            if a.is_empty() || a.contains(char::is_whitespace) {
                s.push_str(&format!("\"{a}\""));
            } else {
                s.push_str(a);
            }
        }
        s
    }

    fn check(&self, name: &str) -> Result<(), String> {
        match (self.command.trim().is_empty(), self.url.trim().is_empty()) {
            (true, true) => Err(format!("{name} has neither a command nor an address")),
            (false, false) => Err(format!("{name} has both a command and an address")),
            (true, false)
                if !self.url.starts_with("http://") && !self.url.starts_with("https://") =>
            {
                Err(format!("the address of {name} must start with https://"))
            }
            _ => Ok(()),
        }
    }
}

/// A server's name as it stands before the dot in a `tool` line: letters, digits, `-`, `_`.
pub fn server_name(given: &str) -> String {
    let s: String = given
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '-'
            }
        })
        .take(32)
        .collect();
    let s = s.trim_matches('-');
    if s.is_empty() {
        "tools".into()
    } else {
        s.into()
    }
}

/// Reads what a person pasted: the `mcpServers` JSON most programs share, a part of it, an
/// address, or a plain command line such as `npx -y @modelcontextprotocol/server-memory`.
pub fn read_pasted(text: &str) -> Result<McpServers, String> {
    let text = text.trim().trim_start_matches('\u{feff}');
    if text.is_empty() {
        return Err("Paste a server's JSON, its command or its address.".into());
    }
    if text.starts_with("https://") || text.starts_with("http://") {
        let host = text.split('/').nth(2).unwrap_or_default();
        let name = host
            .split(['.', ':'])
            .find(|p| !matches!(*p, "mcp" | "api" | "www" | ""))
            .unwrap_or(host);
        let server = McpServer {
            url: text.into(),
            ..McpServer::default()
        };
        return Ok([(server_name(name), server)].into());
    }
    if text.starts_with(['{', '"']) {
        return read_json(text);
    }
    let mut words = split_words(text)?.into_iter();
    let command = words.next().unwrap_or_default();
    let args: Vec<String> = words.collect();
    Ok([(
        name_of(&command, &args),
        McpServer {
            command,
            args,
            ..McpServer::default()
        },
    )]
    .into())
}

fn read_json(text: &str) -> Result<McpServers, String> {
    // Instructions often show a part of the file: `"memory": { … }`.
    let whole = if text.starts_with('"') {
        format!("{{{}}}", text.trim_end_matches(','))
    } else {
        text.into()
    };
    let mut v: serde_json::Value =
        serde_json::from_str(&whole).map_err(|e| format!("That JSON cannot be read: {e}"))?;
    for key in ["mcpServers", "mcp_servers", "servers", "mcp"] {
        if let Some(inner) = v.get_mut(key) {
            v = inner.take();
        }
    }
    // One server without a name.
    if v.get("command").is_some_and(|c| c.is_string())
        || v.get("url").is_some_and(|c| c.is_string())
    {
        let s: McpServer = serde_json::from_value(v).map_err(|e| e.to_string())?;
        let name = name_of(&s.command, &s.args);
        s.check(&name)?;
        return Ok([(name, s)].into());
    }
    let all: McpServers = serde_json::from_value(v)
        .map_err(|e| format!("That JSON is not a list of MCP servers: {e}"))?;
    if all.is_empty() {
        return Err("There is no server in that JSON.".into());
    }
    let mut out = McpServers::new();
    for (name, s) in all {
        s.check(&name)?;
        out.insert(server_name(&name), s);
    }
    Ok(out)
}

/// A name for a server that came without one: `npx -y @scope/server-memory` is `memory`.
fn name_of(command: &str, args: &[String]) -> String {
    let stem = |s: &str| {
        let s = s.trim_end_matches(['/', '\\']);
        let s = s.rsplit(['/', '\\']).next().unwrap_or(s);
        let s = s.split('@').find(|p| !p.is_empty()).unwrap_or(s);
        let s = s
            .rsplit_once('.')
            .filter(|(_, ext)| ["exe", "cmd", "js", "mjs", "py", "ts"].contains(ext))
            .map_or(s, |(a, _)| a);
        s.trim_start_matches("server-")
            .trim_start_matches("mcp-server-")
            .trim_start_matches("mcp-")
            .trim_end_matches("-mcp-server")
            .trim_end_matches("-mcp")
            .to_string()
    };
    let runner = stem(command);
    let runs_others = [
        "npx", "uvx", "node", "python", "python3", "uv", "bunx", "deno", "docker",
    ]
    .contains(&runner.as_str());
    let package = args
        .iter()
        .find(|a| !a.starts_with('-') && !["run", "exec", "tool"].contains(&a.as_str()));
    match package {
        Some(p) if runs_others => server_name(&stem(p)),
        _ => server_name(&runner),
    }
}

/// Splits a command line at spaces outside double quotes. Backslashes are plain characters,
/// as in Windows paths.
fn split_words(line: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let (mut quoted, mut any) = (false, false);
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                any = false;
            }
            c => word.push(c),
        }
    }
    if quoted {
        return Err("A quote in that command is not closed.".into());
    }
    if any || !word.is_empty() {
        words.push(word);
    }
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(text: &str) -> (String, McpServer) {
        let mut all = read_pasted(text).unwrap_or_else(|e| panic!("{text}: {e}"));
        assert_eq!(all.len(), 1, "{all:?}");
        all.pop_first().unwrap()
    }

    #[test]
    fn what_people_paste() {
        let (name, s) = one(
            r#"{"mcpServers": {"File System": {"command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "C:\\My Notes"], "env": {"A": "1"}}}}"#,
        );
        assert_eq!(name, "file-system");
        assert_eq!(s.args.len(), 3);
        assert_eq!(s.env["A"], "1");
        assert_eq!(
            s.line(),
            "npx -y @modelcontextprotocol/server-filesystem \"C:\\My Notes\""
        );

        let (name, _) = one(r#""memory": {"command": "npx", "args": []},"#);
        assert_eq!(name, "memory");
        let (name, s) = one(
            r#"{"servers": {"gh": {"type": "http", "url": "https://x.dev/mcp", "headers": {"Authorization": "Bearer t"}}}}"#,
        );
        assert_eq!((name.as_str(), s.url.as_str()), ("gh", "https://x.dev/mcp"));
        assert_eq!(s.headers["Authorization"], "Bearer t");

        let (name, s) = one(r#"npx -y @modelcontextprotocol/server-filesystem@1.2 "C:\My Notes""#);
        assert_eq!(name, "filesystem");
        assert_eq!(s.args[2], r"C:\My Notes");
        assert_eq!(one("uvx mcp-server-git").0, "git");
        assert_eq!(one(r"C:\tools\notes-mcp.exe --stdio").0, "notes");
        assert_eq!(one("https://mcp.linear.app/mcp").0, "linear");
    }

    #[test]
    fn what_makes_no_sense_says_why() {
        for (text, why) in [
            ("", "Paste"),
            ("{", "cannot be read"),
            (r#"{"mcpServers": {}}"#, "no server"),
            (r#"{"mcpServers": {"a": {}}}"#, "neither"),
            (r#"{"a": {"command": "x", "url": "https://y"}}"#, "both"),
            (r#"{"a": {"url": "ftp://y"}}"#, "https://"),
            ("npx \"open", "not closed"),
        ] {
            let e = read_pasted(text).unwrap_err();
            assert!(e.contains(why), "{text}: {e}");
        }
    }
}
