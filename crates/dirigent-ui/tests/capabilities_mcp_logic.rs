//! Dir8 acceptance tests: the pure logic of the MCP servers section, run natively. The logic module is included
//! by path, as `assistants_view.rs` does. The Leptos view is wasm32-only and not executed here.
#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/capabilities/mcp_logic.rs"]
mod logic;

use dirigent_types::{McpServer, McpTransport, SecretRef};
use logic::{
    McpAddResponse, McpDraft, McpDraftError, McpPreviewView, McpServerView, agent_choices, confirm_path,
    delete_confirm_body, editing_warning, is_pending, new_server_body, parse_args, parse_env_refs,
    preview_lines, server_path, status_label,
};
use std::collections::BTreeMap;

fn stdio_draft() -> McpDraft {
    McpDraft {
        agent: "hermes".to_owned(),
        name: "fs-tools".to_owned(),
        http: false,
        command: "/usr/bin/fs-mcp".to_owned(),
        args_text: "--serve\n  --root /srv/data \n\n".to_owned(),
        cwd: String::new(),
        url: String::new(),
        env_refs_text: "API_KEY=secret://fs-key\nEMPTY_LINE_ABOVE=secret://x\n".to_owned(),
    }
}

#[test]
fn a_stdio_body_carries_only_stdio_fields_and_parsed_lines() {
    let body = new_server_body(&stdio_draft()).expect("valid draft");
    assert_eq!(body["agent"], "hermes");
    assert_eq!(body["name"], "fs-tools");
    assert_eq!(body["transport"], "stdio");
    assert_eq!(body["command"], "/usr/bin/fs-mcp");
    assert_eq!(body["args"], serde_json::json!(["--serve", "--root /srv/data"]));
    assert!(body.get("cwd").is_none(), "a blank cwd is omitted, not sent empty");
    assert!(body.get("url").is_none());
    assert_eq!(
        body["env_refs"],
        serde_json::json!({ "API_KEY": "secret://fs-key", "EMPTY_LINE_ABOVE": "secret://x" })
    );
}

#[test]
fn an_http_body_carries_only_the_url_and_a_cwd_when_given() {
    let mut draft = stdio_draft();
    draft.http = true;
    draft.url = "https://example.invalid/mcp".to_owned();
    let body = new_server_body(&draft).expect("valid draft");
    assert_eq!(body["transport"], "http");
    assert_eq!(body["url"], "https://example.invalid/mcp");
    assert!(body.get("command").is_none());
    assert!(body.get("args").is_none());
}

#[test]
fn drafts_are_refused_with_the_servers_own_rules() {
    let mut draft = stdio_draft();
    draft.agent = "  ".to_owned();
    assert_eq!(new_server_body(&draft), Err(McpDraftError::AgentMissing));

    let mut draft = stdio_draft();
    draft.name = "Bad_Name".to_owned();
    assert_eq!(new_server_body(&draft), Err(McpDraftError::NameInvalid));

    let mut draft = stdio_draft();
    draft.command = "relative/fs-mcp".to_owned();
    assert_eq!(new_server_body(&draft), Err(McpDraftError::CommandRelative));

    let mut draft = stdio_draft();
    draft.http = true;
    assert_eq!(new_server_body(&draft), Err(McpDraftError::UrlMissing));
}

#[test]
fn a_plain_secret_value_is_refused_by_variable_name_only() {
    let err = parse_env_refs("API_KEY=hunter2").expect_err("a plain value is not a reference");
    // The message names the variable, and the value never appears in it.
    let message = match &err {
        McpDraftError::EnvRefInvalid(_) => err.message(),
        other => panic!("expected EnvRefInvalid, got {other:?}"),
    };
    let _ = err;
    assert!(message.contains("API_KEY"));
    assert!(!message.contains("hunter2"), "the typed value must not be echoed: {message}");

    assert_eq!(
        parse_env_refs("NOEQUALS").expect_err("no equals sign"),
        McpDraftError::EnvLine("NOEQUALS".to_owned())
    );
    assert_eq!(
        parse_env_refs("1BAD=secret://x").expect_err("bad variable name"),
        McpDraftError::EnvKeyInvalid("1BAD".to_owned())
    );
}

#[test]
fn env_refs_parse_in_sorted_order_and_args_trim_blank_lines() {
    let refs = parse_env_refs("B=secret://second\nA=secret://first").expect("valid refs");
    let keys: Vec<&String> = refs.keys().collect();
    assert_eq!(keys, vec!["A", "B"]);
    assert_eq!(parse_args(" a \n\nb\n"), vec!["a".to_owned(), "b".to_owned()]);
}

fn preview() -> McpPreviewView {
    McpPreviewView {
        argv: vec!["/usr/bin/fs-mcp".to_owned(), "--serve".to_owned()],
        cwd: Some("/srv/data".to_owned()),
        env_keys: vec!["API_KEY".to_owned()],
        transport: "stdio".to_owned(),
        url: None,
    }
}

#[test]
fn preview_lines_show_the_command_and_secret_names_only() {
    let lines = preview_lines(&preview());
    assert_eq!(lines[0], "Transport: stdio");
    assert_eq!(lines[1], "$ /usr/bin/fs-mcp --serve");
    assert!(lines.iter().any(|line| line == "Working directory: /srv/data"));
    assert!(lines.iter().any(|line| line.contains("API_KEY")));
}

#[test]
fn a_draft_round_trips_from_a_stored_entry_for_editing() {
    let mut env_refs = BTreeMap::new();
    env_refs.insert("API_KEY".to_owned(), SecretRef("secret://fs-key".to_owned()));
    let view = McpServerView {
        id: "mcp-1".to_owned(),
        agent: "hermes".to_owned(),
        status: "pending".to_owned(),
        preview: preview(),
        server: McpServer {
            name: "fs-tools".to_owned(),
            transport: McpTransport::Stdio {
                command: "/usr/bin/fs-mcp".to_owned(),
                args: vec!["--serve".to_owned()],
                cwd: None,
            },
            env_refs,
        },
    };
    let draft = McpDraft::from_entry(&view);
    assert_eq!(draft.agent, "hermes");
    assert_eq!(draft.name, "fs-tools");
    assert!(!draft.http);
    assert_eq!(draft.args_text, "--serve");
    assert_eq!(draft.env_refs_text, "API_KEY=secret://fs-key");
    // The rebuilt body matches the stored entry's shape.
    let body = new_server_body(&draft).expect("round-tripped draft is valid");
    assert_eq!(body["env_refs"], serde_json::json!({ "API_KEY": "secret://fs-key" }));
}

#[test]
fn the_pending_view_reuses_the_add_response_for_discard() {
    let added = McpAddResponse { id: "mcp-9".to_owned(), status: "pending".to_owned(), preview: preview() };
    let view = McpDraft::pending_view(&added, &stdio_draft());
    assert_eq!(view.id, "mcp-9");
    assert_eq!(view.status, "pending");
    assert_eq!(view.server.name, "fs-tools");
    assert!(is_pending(&view.status));
}

#[test]
fn status_and_dialog_texts_stay_honest_about_pending() {
    assert_eq!(status_label("pending"), "Pending — confirm to start");
    assert_eq!(status_label("confirmed"), "Confirmed");
    assert!(delete_confirm_body("pending").contains("Nothing has been written"));
    assert!(delete_confirm_body("confirmed").contains("stops the server"));
    assert!(editing_warning("confirmed").expect("warning").contains("must be confirmed again"));
    assert!(editing_warning("pending").expect("warning").contains("replaces the pending entry"));
    assert_eq!(editing_warning("other"), None);
}

#[test]
fn agent_choices_put_available_first_and_mark_the_rest() {
    let choices = agent_choices([
        ("off", "Off Agent", false),
        ("on", "On Agent", true),
        ("also-off", "Also Off", false),
    ]);
    assert_eq!(
        choices,
        vec![
            ("on".to_owned(), "On Agent".to_owned()),
            ("off".to_owned(), "Off Agent (unavailable)".to_owned()),
            ("also-off".to_owned(), "Also Off (unavailable)".to_owned()),
        ]
    );
}

#[test]
fn route_paths_fill_the_id() {
    assert_eq!(server_path("mcp-42"), "/api/v1/mcp/servers/mcp-42");
    assert_eq!(confirm_path("mcp-42"), "/api/v1/mcp/servers/mcp-42/confirm");
}
