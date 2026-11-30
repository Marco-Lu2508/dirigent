//! Tests that agent processes never inherit `DIRIGENT_*` variables (P0-T12).
//!
//! The inherited environment is passed in synthetically, so the test process's own environment is never mutated
//! (setting environment variables is `unsafe` in Rust 2024, and the workspace forbids unsafe code).

use std::ffi::OsString;
use std::path::Path;

use super::{build_agent_command, spawn_agent_with};
use crate::config::AgentCommand;

/// Builds a `(key, value)` pair as an `OsString` tuple, the shape of `std::env::vars_os()`.
fn pair(key: &str, value: &str) -> (OsString, OsString) {
    (OsString::from(key), OsString::from(value))
}

/// Runs `sh -c` with the given inherited environment and returns its stdout.
async fn run_with_inherited(
    inherited: Vec<(OsString, OsString)>,
    agent_env: Vec<(String, String)>,
) -> String {
    let command = AgentCommand {
        program: "sh".to_owned(),
        args: vec![
            "-c".to_owned(),
            r#"printf "%s|%s|%s" "${DIRIGENT_P0T12_TEST_SECRET-unset}" "${PATH:+path}" "${DIRIGENT_EXPLICIT-unset}""#
                .to_owned(),
        ],
        env: agent_env,
        env_remove_prefixes: Vec::new(),
    };
    let child = spawn_agent_with(&command, Path::new("."), inherited).expect("sh must spawn");
    let output = child.wait_with_output().await.expect("sh must finish");
    assert!(output.status.success(), "sh exited with {}", output.status);
    String::from_utf8(output.stdout).expect("stdout is UTF-8")
}

#[tokio::test]
async fn agent_does_not_inherit_dirigent_variables_but_gets_explicit_ones() {
    // The synthetic environment carries a Dirigent secret and a Dirigent setting, plus PATH (kept).
    let inherited = vec![
        pair("PATH", "/usr/bin:/bin"),
        pair("DIRIGENT_TOKEN", "pairing-secret"),
        pair("DIRIGENT_P0T12_TEST_SECRET", "must-not-leak"),
    ];
    // The operator explicitly passes a DIRIGENT_* value through the agent config.
    let agent_env = vec![("DIRIGENT_EXPLICIT".to_owned(), "yes".to_owned())];

    let stdout = run_with_inherited(inherited, agent_env).await;

    assert_eq!(stdout, "unset|path|yes");
}

#[test]
fn filter_removes_only_dirigent_prefixed_keys() {
    let command = AgentCommand {
        program: "sh".to_owned(),
        args: Vec::new(),
        env: Vec::new(),
        env_remove_prefixes: Vec::new(),
    };
    let inherited = vec![
        pair("PATH", "/usr/bin"),
        pair("HOME", "/home/agent"),
        pair("ANTHROPIC_API_KEY", "provider-key"),
        pair("DIRIGENT_TOKEN", "pairing-secret"),
        // Prefix match is case-sensitive: a lowercase name is not a Dirigent variable.
        pair("dirigent_lower", "kept"),
    ];

    let process = build_agent_command(&command, Path::new("."), inherited);
    let removed: Vec<String> = process
        .as_std()
        .get_envs()
        .filter(|(_, value)| value.is_none())
        .map(|(key, _)| key.to_string_lossy().into_owned())
        .collect();

    assert_eq!(removed, vec!["DIRIGENT_TOKEN".to_owned()]);
}

/// HM-H4: names with a prefix from `env_remove_prefixes` are removed from what the agent inherits (Hermes:
/// `HERMES_`), what the configuration passes explicitly stays set, and other names are untouched.
#[test]
fn listed_prefixes_are_removed_from_the_inherited_environment() {
    let command = AgentCommand {
        program: "sh".to_owned(),
        args: Vec::new(),
        env: vec![("HERMES_TOKEN".to_owned(), "explicit".to_owned())],
        env_remove_prefixes: vec!["HERMES_".to_owned()],
    };
    let inherited = vec![
        pair("PATH", "/usr/bin:/bin"),
        pair("HERMES_HOME", "/somewhere"),
        pair("HERMES_TOKEN", "inherited"),
        pair("HERMESX", "kept"),
        pair("KEEP", "kept"),
    ];
    let process = build_agent_command(&command, Path::new("."), inherited);
    let envs: std::collections::BTreeMap<String, Option<String>> = process
        .as_std()
        .get_envs()
        .map(|(key, value)| {
            (key.to_string_lossy().into_owned(), value.map(|v| v.to_string_lossy().into_owned()))
        })
        .collect();
    // `None` is "removed"; a name that is not listed at all is inherited unchanged.
    assert_eq!(envs.get("HERMES_HOME"), Some(&None));
    assert_eq!(envs.get("HERMES_TOKEN"), Some(&Some("explicit".to_owned())));
    for kept in ["PATH", "HERMESX", "KEEP"] {
        assert!(!envs.contains_key(kept), "{kept} must stay inherited");
    }
}
