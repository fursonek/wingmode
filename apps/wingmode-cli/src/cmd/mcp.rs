//! `wingmode mcp`: Wingmode for other agents, and other programs' tools for Wingmode.

use std::io::Read;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use clap::Subcommand;
use wingmode_config::mcp::{read_pasted, server_name};
use wingmode_config::{McpServer, Settings};
use wingmode_core::escape_untrusted_text;
use wingmode_mcp::client::{State, Toolbox};

use crate::term::{danger, ice, muted, volt};

/// `npx` may have to download a server first.
const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Subcommand)]
pub enum McpCmd {
    /// Let another agent see and use this PC (it speaks MCP on standard input and output). You
    /// allow it on your screen first, and every risky action waits for your click.
    Serve {
        /// Show the Island on this monitor instead of the one you work on (for testing).
        #[arg(long, hide = true)]
        monitor: Option<u32>,
    },
    /// Show how to give Wingmode to Claude Code, Codex, Cursor, Claude Desktop or VS Code.
    Setup {
        /// claude-code, codex, cursor, claude-desktop or vscode (default: all of them)
        program: Option<String>,
    },
    /// Add a server whose tools flights may use, e.g.
    /// `wingmode mcp add memory -- npx -y @modelcontextprotocol/server-memory`
    Add {
        /// A short name, used in front of its tools
        name: String,
        /// An environment variable for the server (may be repeated)
        #[arg(long, value_name = "NAME=VALUE")]
        env: Vec<String>,
        /// A header for a server on the web, e.g. "Authorization: Bearer ..." (may be repeated)
        #[arg(long, value_name = "NAME: VALUE")]
        header: Vec<String>,
        /// The command that starts it with its arguments, or its https:// address
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        server: Vec<String>,
    },
    /// Add servers from the JSON in their instructions, read from standard input.
    Import,
    /// List the servers you added.
    List,
    /// Start the servers and list their tools.
    Tools {
        /// Only this server
        name: Option<String>,
    },
    /// Let a tool run without asking you each time, e.g. `wingmode mcp trust memory.read_graph`
    /// (`memory.*` for all of a server's tools).
    Trust { tool: String },
    /// Ask before a tool runs again.
    Untrust { tool: String },
    /// Use a server again after `off`.
    On { name: String },
    /// Keep a server, but do not use it.
    Off { name: String },
    /// Forget a server.
    Remove { name: String },
}

pub fn run(cmd: McpCmd) -> anyhow::Result<ExitCode> {
    match cmd {
        McpCmd::Serve { monitor } => return serve(monitor),
        McpCmd::Setup { program } => setup(program.as_deref())?,
        McpCmd::Add {
            name,
            env,
            header,
            server,
        } => add(&name, &env, &header, &server)?,
        McpCmd::Import => import()?,
        McpCmd::List => list(),
        McpCmd::Tools { name } => return tools(name.as_deref()),
        McpCmd::Trust { tool } => trust(&tool, true)?,
        McpCmd::Untrust { tool } => trust(&tool, false)?,
        McpCmd::On { name } => switch(&name, true)?,
        McpCmd::Off { name } => switch(&name, false)?,
        McpCmd::Remove { name } => remove(&name)?,
    }
    Ok(ExitCode::SUCCESS)
}

fn setup(program: Option<&str>) -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    let all = wingmode_mcp::setup::all(&exe.to_string_lossy());
    let ids: Vec<&str> = all.iter().map(|s| s.id).collect();
    if let Some(p) = program {
        ensure!(ids.contains(&p), "use one of {}, not `{p}`", ids.join(", "));
    }
    for s in all.iter().filter(|s| program.is_none_or(|p| p == s.id)) {
        println!("{}  {}", ice(s.name), muted(&s.how));
        println!("{}\n", s.text);
    }
    println!(
        "{}",
        muted("The program asks to come in the first time it looks: the answer is on your screen.")
    );
    Ok(())
}

/// Splits `NAME=VALUE` or `Name: value`.
fn pair(given: &str, at: char) -> anyhow::Result<(String, String)> {
    let (name, value) = given
        .split_once(at)
        .with_context(|| format!("`{given}` has no `{at}`"))?;
    ensure!(!name.trim().is_empty(), "`{given}` has no name");
    Ok((name.trim().into(), value.trim().into()))
}

fn server(env: &[String], header: &[String], words: &[String]) -> anyhow::Result<McpServer> {
    let first = words.first().context("name the command or the address")?;
    let mut s = McpServer {
        env: env
            .iter()
            .map(|e| pair(e, '='))
            .collect::<anyhow::Result<_>>()?,
        headers: header
            .iter()
            .map(|h| pair(h, ':'))
            .collect::<anyhow::Result<_>>()?,
        ..McpServer::default()
    };
    if first.starts_with("https://") || first.starts_with("http://") {
        ensure!(words.len() == 1, "an address takes no arguments");
        ensure!(env.is_empty(), "--env is for servers with a command");
        s.url.clone_from(first);
    } else {
        ensure!(header.is_empty(), "--header is for servers with an address");
        s.command.clone_from(first);
        s.args = words[1..].to_vec();
    }
    Ok(s)
}

fn add(name: &str, env: &[String], header: &[String], words: &[String]) -> anyhow::Result<()> {
    let s = server(env, header, words)?;
    let name = server_name(name);
    let mut settings = Settings::load();
    let line = s.line();
    let before = settings.mcp_servers.insert(name.clone(), s);
    settings.save()?;
    println!(
        "{} {name}  {}",
        volt(if before.is_some() { "CHANGED" } else { "ADDED" }),
        muted(&line)
    );
    println!(
        "{}",
        muted(&format!(
            "`wingmode mcp tools {name}` starts it and lists its tools"
        ))
    );
    Ok(())
}

fn import() -> anyhow::Result<()> {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;
    let read = read_pasted(&text).map_err(anyhow::Error::msg)?;
    let mut settings = Settings::load();
    for (name, s) in read {
        println!("{} {name}  {}", volt("ADDED"), muted(&s.line()));
        settings.mcp_servers.insert(name, s);
    }
    settings.save()?;
    Ok(())
}

fn list() {
    let settings = Settings::load();
    if settings.mcp_servers.is_empty() {
        println!(
            "{}",
            muted("No servers yet. `wingmode mcp add --help` shows how to add one.")
        );
    }
    for (name, s) in &settings.mcp_servers {
        let off = if s.off {
            danger("  off")
        } else {
            String::new()
        };
        println!("{}{off}  {}", ice(name), muted(&s.line()));
        if !s.trusted.is_empty() {
            println!(
                "  {}",
                muted(&format!("runs without asking: {}", s.trusted.join(", ")))
            );
        }
    }
}

fn tools(only: Option<&str>) -> anyhow::Result<ExitCode> {
    let settings = Settings::load();
    let mut servers = settings.mcp_servers;
    if let Some(n) = only {
        ensure!(servers.contains_key(n), "there is no server called `{n}`");
        servers.retain(|name, _| name == n);
    }
    if servers.is_empty() {
        println!("{}", muted("No servers yet."));
        return Ok(ExitCode::SUCCESS);
    }
    let toolbox = Toolbox::new(|| {})?;
    toolbox.set(&servers, settings.local_only);
    toolbox.settle(PATIENCE);
    let mut code = ExitCode::SUCCESS;
    for s in toolbox.status() {
        let state = match &s.state {
            State::Ready => muted(&format!("{} tools", s.tools.len())),
            State::Off => muted("off"),
            State::Starting => danger("still starting"),
            State::Failed(why) => danger(why),
        };
        if matches!(s.state, State::Starting | State::Failed(_)) {
            code = ExitCode::FAILURE;
        }
        println!("{}  {state}", ice(&s.name));
        for t in &s.tools {
            let mark = if t.trusted { volt("●") } else { " ".into() };
            let about = t.about.lines().next().unwrap_or_default();
            println!(
                "  {mark} {:<32} {}",
                t.name,
                muted(&escape_untrusted_text(about))
            );
        }
    }
    println!("{}", muted("● runs without asking"));
    Ok(code)
}

fn trust(tool: &str, on: bool) -> anyhow::Result<()> {
    let (server, name) = tool
        .split_once('.')
        .context("write it as server.tool, as `wingmode mcp tools` lists it")?;
    let mut settings = Settings::load();
    let Some(s) = settings.mcp_servers.get_mut(server) else {
        bail!("there is no server called `{server}`");
    };
    s.trusted.retain(|t| t != name);
    if on {
        s.trusted.push(name.into());
    }
    settings.save()?;
    println!(
        "{} {tool} {}",
        volt("SAVED"),
        if on {
            "runs without asking"
        } else {
            "asks before it runs"
        }
    );
    Ok(())
}

fn switch(name: &str, on: bool) -> anyhow::Result<()> {
    let mut settings = Settings::load();
    let Some(s) = settings.mcp_servers.get_mut(name) else {
        bail!("there is no server called `{name}`");
    };
    s.off = !on;
    settings.save()?;
    println!(
        "{} {name} is {}",
        volt("SAVED"),
        if on { "on" } else { "off" }
    );
    Ok(())
}

fn remove(name: &str) -> anyhow::Result<()> {
    let mut settings = Settings::load();
    ensure!(
        settings.mcp_servers.remove(name).is_some(),
        "there is no server called `{name}`"
    );
    settings.save()?;
    println!("{} {name}", volt("REMOVED"));
    Ok(())
}

#[cfg(windows)]
fn serve(monitor: Option<u32>) -> anyhow::Result<ExitCode> {
    let (jobs, desk) = std::sync::mpsc::channel();
    let deck = std::thread::Builder::new()
        .name("wingmode-deck".into())
        .spawn(move || match crate::deck::Deck::new(monitor) {
            Ok(d) => d.run(desk),
            Err(e) => tracing::error!("the desktop thread did not start: {e:#}"),
        })?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let served = rt.block_on(wingmode_mcp::server::Server::new(jobs).serve_stdio());
    // Reading standard input cannot be interrupted; do not wait for it.
    rt.shutdown_background();
    let _ = deck.join();
    served.map_err(anyhow::Error::msg)?;
    Ok(ExitCode::SUCCESS)
}

#[cfg(not(windows))]
fn serve(_monitor: Option<u32>) -> anyhow::Result<ExitCode> {
    bail!("Wingmode runs on Windows for now; macOS is M9 and Linux M10.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_from_the_command_line() {
        let words = |w: &[&str]| w.iter().map(ToString::to_string).collect::<Vec<_>>();
        let s = server(&words(&["KEY=a=b"]), &[], &words(&["npx", "-y", "x"])).unwrap();
        assert_eq!((s.command.as_str(), s.args.len()), ("npx", 2));
        assert_eq!(s.env["KEY"], "a=b");
        let s = server(
            &[],
            &words(&["Authorization: Bearer t"]),
            &words(&["https://x.dev/mcp"]),
        )
        .unwrap();
        assert_eq!(s.headers["Authorization"], "Bearer t");
        assert!(server(&words(&["KEY"]), &[], &words(&["npx"])).is_err());
        assert!(server(&[], &words(&["A: b"]), &words(&["npx"])).is_err());
        assert!(server(&[], &[], &words(&["https://x.dev", "y"])).is_err());
    }
}
