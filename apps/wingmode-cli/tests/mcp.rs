//! Wingmode's own MCP client against Wingmode's own MCP server, over a real pipe. Nothing
//! shows on the screen: listing the tools and refusing a bad call need no desktop.
#![cfg(windows)]

use std::time::Duration;

use wingmode_config::{McpServer, McpServers};
use wingmode_core::Tools;
use wingmode_mcp::client::{State, Toolbox};

#[test]
fn a_flight_can_use_a_server_that_runs_as_a_program() {
    let toolbox = Toolbox::new(|| {}).unwrap();
    let mut servers = McpServers::new();
    servers.insert(
        "wing".into(),
        McpServer {
            command: env!("CARGO_BIN_EXE_wingmode").into(),
            args: vec!["mcp".into(), "serve".into()],
            trusted: vec!["look".into()],
            ..McpServer::default()
        },
    );
    toolbox.set(&servers, true);
    toolbox.settle(Duration::from_secs(30));
    let status = toolbox.status();
    assert_eq!(status[0].state, State::Ready, "{status:?}");
    let tools = toolbox.list();
    let names: Vec<_> = tools.iter().map(|t| (t.name.as_str(), t.trusted)).collect();
    assert_eq!(
        names,
        [
            ("wing.look", true),
            ("wing.act", false),
            ("wing.fly", false)
        ]
    );
    assert!(
        tools[1].args.starts_with("{lines: text ("),
        "{}",
        tools[1].args
    );

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let e = rt.block_on(toolbox.call("wing.act", "{}")).unwrap_err();
    assert_eq!(e.to_string(), "`lines` is missing");
    let e = rt.block_on(toolbox.call("nobody.act", "{}")).unwrap_err();
    assert!(e.to_string().contains("not running"), "{e}");
}

/// The reference server of the MCP project, through `npx` as its instructions say.
#[test]
#[ignore = "downloads a package from npm"]
fn a_flight_can_use_a_server_from_npm() {
    let toolbox = Toolbox::new(|| {}).unwrap();
    let servers =
        wingmode_config::mcp::read_pasted("npx -y @modelcontextprotocol/server-everything")
            .unwrap();
    toolbox.set(&servers, true);
    toolbox.settle(Duration::from_secs(90));
    let status = toolbox.status();
    assert_eq!(status[0].state, State::Ready, "{status:?}");
    for t in &status[0].tools {
        println!("{} {} {}", t.name, t.args, t.about);
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let said = rt
        .block_on(toolbox.call("everything.echo", r#"{"message": "Friday works"}"#))
        .unwrap();
    assert!(said.contains("Friday works"), "{said}");
}
