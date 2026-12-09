//! Acceptance tests for the catalog core (CAT-2): embedded data, validation rules, platform keys, lookups.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use dirigent_catalog::{Catalog, PlatformKey, Rules, parse_jsonl, validate_spec};
use dirigent_types::catalog::{AgentSpec, ChecksumBy, InstallSpec, LintLevel};
use dirigent_types::ids::AgentId;

const BUILTIN_JSONL: &str = include_str!("../data/builtin.jsonl");

const ORDER: [&str; 23] = [
    "claude-code",
    "codex",
    "opencode",
    "gemini-cli",
    "openclaw",
    "cline",
    "hermes",
    "codebuddy",
    "kimi-code",
    "pi",
    "grok",
    "cursor",
    "deepseek",
    "qoder",
    "antigravity",
    "kiro",
    "zcode",
    "trae",
    "command-code",
    "minimax-code",
    "oh-my-pi",
    "prime-agent",
    "primecortex",
];

/// The raw JSON object of one built-in, so a test can break one field and re-parse it.
fn raw(id: &str) -> serde_json::Value {
    for line in BUILTIN_JSONL.lines() {
        let value: serde_json::Value = serde_json::from_str(line).expect("valid line");
        if value["id"] == id {
            return value;
        }
    }
    panic!("no built-in {id}");
}

fn spec_from(value: serde_json::Value) -> AgentSpec {
    serde_json::from_value(value).expect("spec parses")
}

fn errors(spec: &AgentSpec) -> Vec<(String, String)> {
    validate_spec(spec, &Rules::default())
        .into_iter()
        .filter(|issue| issue.level == LintLevel::Error)
        .map(|issue| (issue.path, issue.message))
        .collect()
}

/// Asserts that the spec, after `edit`, has an error whose path contains `path_part`.
fn breaks(id: &str, edit: impl FnOnce(&mut serde_json::Value), path_part: &str) {
    let mut value = raw(id);
    edit(&mut value);
    let found = errors(&spec_from(value));
    assert!(
        found.iter().any(|(path, _)| path.contains(path_part)),
        "expected an error at {path_part}, got {found:?}"
    );
}

// 1. Embedded data parses: 23 agents in AGT-02 order, 2 runtimes.
#[test]
fn embedded_data_has_23_agents_in_order_and_2_runtimes() {
    let catalog = Catalog::builtin();
    let ids: Vec<&str> = catalog.agents().iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ORDER);
    let (_, runtimes) = parse_jsonl(BUILTIN_JSONL).expect("parses");
    assert_eq!(runtimes.len(), 2);
}

// 2. Every built-in validates without errors.
#[test]
fn every_builtin_validates_clean() {
    for agent in Catalog::builtin().agents() {
        assert!(errors(agent).is_empty(), "{} has errors: {:?}", agent.id, errors(agent));
    }
}

// 3. At least 15 negative cases, one assertion each.
#[test]
fn negative_http_url_is_refused() {
    breaks(
        "claude-code",
        |v| v["install"][0]["targets"]["linux-x86_64"]["url"] = "http://example.com/a.tar.gz".into(),
        "url",
    );
}

#[test]
fn negative_sha256_of_63_chars_is_refused() {
    breaks(
        "claude-code",
        |v| v["install"][0]["targets"]["linux-x86_64"]["sha256"] = "a".repeat(63).into(),
        "sha256",
    );
}

#[test]
fn negative_uppercase_hex_is_refused() {
    breaks(
        "claude-code",
        |v| v["install"][0]["targets"]["linux-x86_64"]["sha256"] = "A".repeat(64).into(),
        "sha256",
    );
}

#[test]
fn negative_cmd_with_dotdot_is_refused() {
    breaks("claude-code", |v| v["install"][0]["targets"]["linux-x86_64"]["cmd"] = "../bin/x".into(), "cmd");
}

#[test]
fn negative_absolute_cmd_is_refused() {
    breaks("claude-code", |v| v["install"][0]["targets"]["linux-x86_64"]["cmd"] = "/usr/bin/x".into(), "cmd");
}

#[test]
fn negative_caret_npm_version_is_refused() {
    breaks("codex", |v| v["install"][0]["version"] = "^1.2.3".into(), "version");
}

#[test]
fn negative_latest_npm_version_is_refused() {
    breaks("codex", |v| v["install"][0]["version"] = "latest".into(), "version");
}

#[test]
fn negative_github_npm_spec_is_refused() {
    breaks("codex", |v| v["install"][0]["version"] = "github:x/y".into(), "version");
}

#[test]
fn negative_lowercase_env_name_is_refused() {
    breaks("gemini-cli", |v| v["launch"]["env"]["lower_name"] = "x".into(), "launch.env");
}

#[test]
fn negative_duplicate_id_is_refused() {
    let spec = spec_from(raw("codex"));
    let rules = Rules { reserved_ids: vec!["codex".into()], ..Rules::default() };
    let found = validate_spec(&spec, &rules);
    assert!(found.iter().any(|i| i.path == "id" && i.level == LintLevel::Error));
}

#[test]
fn negative_id_equal_to_alias_is_refused() {
    breaks("opencode", |v| v["aliases"] = serde_json::json!(["opencode"]), "aliases");
}

#[test]
fn negative_bad_platform_key_is_refused() {
    breaks(
        "claude-code",
        |v| {
            let target = v["install"][0]["targets"]["linux-x86_64"].clone();
            v["install"][0]["targets"]["linux"] = target;
        },
        "targets.linux",
    );
}

#[test]
fn negative_script_naming_foreign_package_is_refused() {
    breaks("openclaw", |v| v["install"][0]["scripts"] = serde_json::json!(["some-other-package"]), "scripts");
}

#[test]
fn negative_unpinned_script_without_confirm_is_refused() {
    breaks("trae", |v| v["install"][0]["confirm"] = serde_json::Value::Null, "confirm");
}

#[test]
fn negative_integrity_without_sha512_is_refused() {
    breaks("codex", |v| v["install"][0]["integrity"] = "sha256-AAAA".into(), "integrity");
}

// 4. Platform keys.
#[test]
fn platform_keys_accept_the_eight_registry_keys_and_reject_bare_and_unknown() {
    for key in [
        "linux-x86_64",
        "linux-aarch64",
        "linux-x86_64-musl",
        "linux-aarch64-musl",
        "darwin-x86_64",
        "darwin-aarch64",
        "windows-x86_64",
        "windows-aarch64",
    ] {
        assert!(PlatformKey::parse(key).is_some(), "{key} must parse");
    }
    assert!(PlatformKey::parse("linux").is_none());
    assert!(PlatformKey::parse("freebsd-x86_64").is_none());
}

#[test]
fn host_returns_an_accepted_key() {
    let host = PlatformKey::host().expect("this host has a catalog key");
    assert_eq!(PlatformKey::parse(host.as_str()), Some(host));
}

// 5. Lookups by registry id and alias.
#[test]
fn lookup_by_alias_and_registry_id() {
    let catalog = Catalog::builtin();
    assert_eq!(catalog.by_registry_id("opencode-v2").map(|a| a.id.as_str()), Some("opencode"));
    assert_eq!(catalog.by_registry_id("claude-acp").map(|a| a.id.as_str()), Some("claude-code"));
    assert!(catalog.by_registry_id("no-such-agent").is_none());
}

// 6. Checksums and integrity.
#[test]
fn every_binary_target_has_sha256_and_cursor_is_maintainer_checked() {
    for agent in Catalog::builtin().agents() {
        for install in &agent.install {
            if let InstallSpec::Binary(binary) = install {
                for (key, target) in &binary.targets {
                    assert!(target.sha256.is_some(), "{} {key} has no sha256", agent.id);
                }
            }
        }
    }
    let cursor = Catalog::builtin().get(&AgentId::from("cursor")).expect("cursor");
    let InstallSpec::Binary(binary) = &cursor.install[0] else { panic!("cursor is a binary") };
    assert_eq!(binary.checksum_by, ChecksumBy::Maintainer);
}

#[test]
fn every_npm_entry_has_integrity() {
    for agent in Catalog::builtin().agents() {
        for install in &agent.install {
            if let InstallSpec::Npm(npm) = install {
                assert!(npm.integrity.is_some(), "{} has no integrity", agent.id);
            }
        }
    }
}

// 7. Serialise then parse is the identity for every built-in.
#[test]
fn serialise_then_parse_is_identity_for_every_builtin() {
    for agent in Catalog::builtin().agents() {
        let text = serde_json::to_string(agent).expect("serialises");
        let back: AgentSpec = serde_json::from_str(&text).expect("parses");
        assert_eq!(&back, agent, "{} changed in a round trip", agent.id);
    }
}

// Hermes keeps only its system method (ADR 0001).
#[test]
fn hermes_has_no_managed_install() {
    let hermes = Catalog::builtin().get(&AgentId::from("hermes")).expect("hermes");
    assert_eq!(hermes.install, Vec::new());
    assert!(hermes.system.is_some());
}

// Two lines that claim the same id make the whole file refused.
#[test]
fn parsing_refuses_two_entries_with_the_same_id() {
    let codex = BUILTIN_JSONL.lines().find(|l| l.contains("\"id\":\"codex\"")).expect("codex line");
    let text = format!("{codex}\n{codex}\n");
    let err = parse_jsonl(&text).expect_err("duplicate id must be refused");
    assert!(matches!(err, dirigent_catalog::SpecError::Collision { ref name } if name == "codex"));
}
