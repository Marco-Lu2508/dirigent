//! Unit tests of the agents file parser, the built-in entries and the preflight check.
#![allow(clippy::expect_used, clippy::unwrap_used, missing_docs)]

use std::ffi::OsString;
use std::path::Path;

use dirigent_server::agents_config::{
    AgentSpec, builtin_specs, configured_specs, load_agents, parse_agents, preflight,
};

const VALID: &str = r#"
[[agent]]
id = "echo"
name = "Echo"
protocol = "acp"
command = "/bin/echo"
args = ["hello"]
env = { MODE = "test" }
description = "Echoes."

[[agent]]
id = "bare"
name = "Bare"
protocol = "acp"
command = "sh"
"#;

#[test]
fn parses_a_valid_file() {
    let specs = parse_agents(VALID).expect("valid file");
    assert_eq!(specs.len(), 2);
    assert_eq!(specs[0].id, "echo");
    assert_eq!(specs[0].args, vec!["hello".to_owned()]);
    assert_eq!(specs[0].env, vec![("MODE".to_owned(), "test".to_owned())]);
    assert_eq!(specs[0].description.as_deref(), Some("Echoes."));
    assert_eq!(specs[1].args, Vec::<String>::new());
    assert!(specs[1].description.is_none());
}

#[test]
fn empty_file_has_no_agents() {
    assert_eq!(parse_agents("").expect("empty is valid").len(), 0);
}

#[test]
fn rejects_invalid_files() {
    let cases = [
        ("not toml [[", "syntax"),
        (
            "[[agent]]\nid = \"x\"\nname = \"X\"\nprotocol = \"acp\"\ncommand = \"c\"\nsurprise = 1\n",
            "unknown key",
        ),
        ("[[agent]]\nid = \"x\"\nname = \"X\"\nprotocol = \"grpc\"\ncommand = \"c\"\n", "protocol"),
        ("[[agent]]\nid = \"bad id!\"\nname = \"X\"\nprotocol = \"acp\"\ncommand = \"c\"\n", "id chars"),
        ("[[agent]]\nid = \"\"\nname = \"X\"\nprotocol = \"acp\"\ncommand = \"c\"\n", "empty id"),
        ("[[agent]]\nid = \"x\"\nname = \" \"\nprotocol = \"acp\"\ncommand = \"c\"\n", "empty name"),
        ("[[agent]]\nid = \"x\"\nname = \"X\"\nprotocol = \"acp\"\ncommand = \"\"\n", "empty command"),
        (
            "[[agent]]\nid = \"x\"\nname = \"X\"\nprotocol = \"acp\"\ncommand = \"c\"\n\
             [[agent]]\nid = \"x\"\nname = \"Y\"\nprotocol = \"acp\"\ncommand = \"d\"\n",
            "duplicate id",
        ),
    ];
    for (text, label) in cases {
        assert!(parse_agents(text).is_err(), "expected an error for: {label}");
    }
}

#[test]
fn missing_file_falls_back_to_builtins() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("agents.toml");
    assert!(load_agents(&path).expect("missing is not an error").is_none());
    let specs = configured_specs(&path, None).expect("fallback");
    assert_eq!(specs, builtin_specs(None));
}

#[test]
fn invalid_file_is_an_error_not_a_fallback() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("agents.toml");
    std::fs::write(&path, "[[agent]\n").expect("write");
    assert!(configured_specs(&path, None).is_err());
}

#[test]
fn builtins_match_the_registry_and_include_the_demo_when_present() {
    let without = builtin_specs(None);
    assert!(without.iter().all(|s| s.id != "demo"));
    let ids: Vec<&str> = without.iter().map(|s| s.id.as_str()).collect();
    for expected in ["claude-code", "codex", "gemini", "opencode", "pi", "hermes", "prime-acp"] {
        assert!(ids.contains(&expected), "missing built-in {expected}");
    }
    let with = builtin_specs(Some(Path::new("/opt/x/dirigent-fake-agent")));
    assert_eq!(with[0].id, "demo");
    assert_eq!(with[0].command, "/opt/x/dirigent-fake-agent");
    let claude: &AgentSpec = without.iter().find(|s| s.id == "claude-code").expect("claude");
    assert_eq!(claude.command, "npx");
    assert_eq!(
        claude.args,
        vec!["-y".to_owned(), "@agentclientprotocol/claude-agent-acp@0.113.0".to_owned()]
    );
}

#[test]
fn preflight_finds_executables_on_path_and_rejects_others() {
    let dir = tempfile::tempdir().expect("tempdir");
    let tool = dir.path().join("my-agent");
    std::fs::write(&tool, "#!/bin/sh\n").expect("write");
    let path_var = OsString::from(dir.path());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(!preflight("my-agent", Some(&path_var)), "non-executable must not pass");
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        assert!(preflight("my-agent", Some(&path_var)));
        assert!(preflight(tool.to_str().expect("utf8"), None), "absolute path to an executable");
    }
    assert!(!preflight("definitely-missing-agent-xyz", Some(&path_var)));
    assert!(!preflight("", Some(&path_var)));
    assert!(!preflight("my-agent", None), "no PATH means nothing resolves");
}

#[test]
fn missing_file_gives_the_native_prime_entry_with_spawn_if_absent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("agents.toml");
    let primes = dirigent_server::agents_config::load_prime_agents(&path).expect("missing is not an error");
    assert_eq!(primes.len(), 1, "one native Prime entry: {primes:?}");
    let native = &primes[0];
    assert_eq!(native.id, "prime");
    assert_eq!(native.name, "Prime Agent (native)");
    assert_eq!(native.command, "prime-agent");
    assert_eq!(native.spawn, dirigent_prime::SpawnPolicy::IfAbsent);
}
