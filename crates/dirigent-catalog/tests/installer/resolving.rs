//! Method choice, system fallback and secrets in the resolved launch.

use std::collections::BTreeMap;
use std::path::Path;

use dirigent_catalog::{NoSecrets, ResolveError, Resolver, SecretResolver};
use dirigent_types::catalog::{AgentState, LaunchOrigin, SourcePreference};
use dirigent_types::ids::AgentId;
use serde_json::json;

use crate::lifecycle::state;
use crate::support::spec;

fn fake_program(dir: &Path, name: &str, version_line: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\necho '{version_line}'\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_system_install_is_the_fallback_unless_the_preference_says_managed() {
    let tmp = tempfile::tempdir().unwrap();
    fake_program(&tmp.path().join("bin"), "fakeagent", "fakeagent 3.4.5");
    let search = tmp.path().join("bin").into_os_string();
    let resolver = Resolver::new().with_search_path(search);
    let spec = spec("sys", Vec::new(), &json!({ "args": ["--acp"] }), Some(json!({ "cmd": "fakeagent" })));
    let launch = resolver.resolve(&spec, &state(), None, &NoSecrets).expect("system fallback");
    assert_eq!(launch.origin, LaunchOrigin::System);
    assert_eq!(launch.version.as_deref(), Some("fakeagent 3.4.5"));
    assert!(launch.command.program.ends_with("bin/fakeagent"));
    assert_eq!(launch.command.args, ["--acp"]);

    let managed_only = AgentState { source_preference: SourcePreference::Managed, ..state() };
    let err = resolver.resolve(&spec, &managed_only, None, &NoSecrets).unwrap_err();
    assert!(matches!(err, ResolveError::NotInstalled(ref id) if id.as_str() == "sys"), "{err}");

    let missing = Resolver::new().with_search_path(tmp.path().join("empty").into_os_string());
    assert!(matches!(missing.resolve(&spec, &state(), None, &NoSecrets), Err(ResolveError::NotInstalled(_))));
}

struct Secrets;

impl SecretResolver for Secrets {
    fn get(&self, agent: &AgentId, name: &str) -> Option<String> {
        (agent.as_str() == "cmd" && name == "API_KEY").then(|| "s3cr3t-value".to_owned())
    }
}

#[test]
fn a_secret_reaches_the_env_but_never_the_debug_output() {
    let launch = json!({ "program": "run-agent", "args": ["--x"], "env": { "A": "spec", "API_KEY": "from-spec", "KEEP": "1" } });
    let spec = spec("cmd", Vec::new(), &launch, None);
    let state = AgentState {
        env: BTreeMap::from([("A".to_owned(), "state".to_owned())]),
        secret_names: vec!["API_KEY".to_owned()],
        ..state()
    };
    let resolved = Resolver::new().resolve(&spec, &state, None, &Secrets).expect("command launch");
    assert_eq!(resolved.origin, LaunchOrigin::Command);
    let env: BTreeMap<_, _> = resolved.command.env.iter().cloned().collect();
    assert_eq!(env["API_KEY"], "s3cr3t-value", "secrets beat the entry's value");
    assert_eq!(env["A"], "state", "state beats the entry");
    assert_eq!(env["KEEP"], "1");
    let text = format!("{resolved:?}");
    assert!(!text.contains("s3cr3t-value") && !text.contains("from-spec"), "{text}");
    assert!(text.contains("API_KEY"), "names are shown: {text}");
}

struct AuthSecrets;

impl SecretResolver for AuthSecrets {
    fn get(&self, _agent: &AgentId, name: &str) -> Option<String> {
        (name == "STORED_KEY").then(|| "stored-value".to_owned())
    }
}

/// The allowlist: `auth.env` is the gate. A marker secret (and every other server variable) stays out
/// of the agent's environment and is listed for removal from inheritance; listed names arrive — from
/// the secret store or plainly from the process environment (the synthetic base env here).
#[test]
fn only_listed_auth_env_reaches_the_agent() {
    let base: BTreeMap<String, String> = [
        ("PATH", "/usr/bin:/bin"),
        ("HOME", "/home/operator"),
        ("TMPDIR", "/tmp"),
        ("LANG", "C.UTF-8"),
        ("MARKER_SECRET", "marker-value"),
        ("OPENAI_API_KEY", "another-agents-key"),
        ("ALLOWED_KEY", "plain-value"),
        ("DIRIGENT_TOKEN", "pairing-secret"),
        ("NODE_OPTIONS", "--require /tmp/evil.js"),
    ]
    .iter()
    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
    .collect();
    let launch = json!({ "program": "run-agent", "args": [], "env": { "DIRIGENT_TOKEN": "from-entry", "NODE_OPTIONS": "--x" } });
    let mut spec = spec("cmd", Vec::new(), &launch, None);
    spec.auth.env = vec!["ALLOWED_KEY".to_owned(), "STORED_KEY".to_owned()];
    let resolver = Resolver::new().with_base_env(base);
    let launch = resolver.resolve(&spec, &state(), None, &AuthSecrets).expect("command launch");
    let env: BTreeMap<_, _> = launch.command.env.iter().cloned().collect();
    assert_eq!(env["ALLOWED_KEY"], "plain-value", "listed: plain process value arrives");
    assert_eq!(env["STORED_KEY"], "stored-value", "listed: secret-store value arrives");
    assert_eq!(env["PATH"], "/usr/bin:/bin");
    assert_eq!(env["HOME"], "/home/operator");
    for banned in ["MARKER_SECRET", "OPENAI_API_KEY", "DIRIGENT_TOKEN", "NODE_OPTIONS"] {
        assert!(!env.contains_key(banned), "{banned} must not reach the agent: {env:?}");
    }
    for value in env.values() {
        assert!(
            !value.contains("marker-value")
                && !value.contains("another-agents-key")
                && !value.contains("pairing-secret"),
            "no unlisted secret value in the agent env: {env:?}"
        );
    }
    for stripped in ["MARKER_SECRET", "OPENAI_API_KEY", "DIRIGENT_"] {
        assert!(
            launch
                .command
                .env_remove_prefixes
                .iter()
                .any(|p| stripped.starts_with(p.as_str()) || p.as_str() == stripped),
            "{stripped} must be stripped from inheritance: {:?}",
            launch.command.env_remove_prefixes
        );
    }
}
