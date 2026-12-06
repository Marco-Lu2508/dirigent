//! Acceptance tests 1 to 4 and 6 of TERM2 for the environment scrubber, plus the denylist breaks.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use dirigent_redact::{REDACTED, SecretSet, redact_text};
use dirigent_term::env::{is_denied_key, scrubbed_env};

fn pair(key: &str, value: &str) -> (String, String) {
    (key.to_owned(), value.to_owned())
}

fn keys(env: &[(String, String)]) -> Vec<&str> {
    env.iter().map(|(key, _)| key.as_str()).collect()
}

fn value_of<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
    env.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// Test 1: allowlisted and terminal keys only; `FOO` is not allowlisted, the denylisted keys are dropped.
#[test]
fn host_env_is_reduced_to_allowlist_and_terminal_keys() {
    let host = vec![
        pair("PATH", "/bin"),
        pair("HOME", "/h"),
        pair("GITHUB_TOKEN", "ghp_xxxxxxxxxxxx"),
        pair("MY_PASSWORD", "hunter22"),
        pair("FOO", "1"),
    ];
    let mut secrets = SecretSet::new();
    let env = scrubbed_env(&host, &[], &mut secrets);
    assert_eq!(
        env,
        vec![
            pair("PATH", "/bin"),
            pair("HOME", "/h"),
            pair("TERM", "xterm-256color"),
            pair("COLORTERM", "truecolor"),
        ]
    );
}

/// Test 2: `OPENAI_API_KEY` and `ANTHROPIC_MODEL` are both denylisted, so neither reaches the child.
#[test]
fn extra_provider_keys_are_dropped() {
    let host = vec![pair("PATH", "/bin")];
    let extra = vec![pair("OPENAI_API_KEY", "sk-abcdefghijkl"), pair("ANTHROPIC_MODEL", "x")];
    let mut secrets = SecretSet::new();
    let env = scrubbed_env(&host, &extra, &mut secrets);
    assert_eq!(
        env,
        vec![pair("PATH", "/bin"), pair("TERM", "xterm-256color"), pair("COLORTERM", "truecolor"),]
    );
    assert!(value_of(&env, "OPENAI_API_KEY").is_none());
    assert!(value_of(&env, "ANTHROPIC_MODEL").is_none());
    assert_eq!(secrets.len(), 1, "only the denylisted value is registered");
}

/// Test 7 support: a key whose only denylist reason is `KEY` is dropped. Test 2 alone cannot
/// detect removing `KEY` from the denylist, because `OPENAI_API_KEY` is still caught by its
/// `OPENAI_` prefix; this test is the one that fails in that break.
#[test]
fn key_only_match_is_dropped() {
    let mut secrets = SecretSet::new();
    let env = scrubbed_env(&[], &[pair("SIGNING_KEY", "abcdefgh1234")], &mut secrets);
    assert!(value_of(&env, "SIGNING_KEY").is_none());
    assert_eq!(secrets.len(), 1);
}

/// Test 3: `PATH` unset in the host gives the fallback PATH.
#[test]
fn missing_path_uses_fallback() {
    let mut secrets = SecretSet::new();
    let env = scrubbed_env(&[pair("HOME", "/h")], &[], &mut secrets);
    assert_eq!(
        env,
        vec![
            pair("PATH", "/usr/local/bin:/usr/bin:/bin"),
            pair("HOME", "/h"),
            pair("TERM", "xterm-256color"),
            pair("COLORTERM", "truecolor"),
        ]
    );
    assert_eq!(keys(&env), vec!["PATH", "HOME", "TERM", "COLORTERM"]);
}

/// Test 4: dropped values are registered, so a log line echoing them is redacted.
#[test]
fn dropped_values_are_redacted_from_output() {
    let host = vec![pair("MY_PASSWORD", "hunter22")];
    let mut secrets = SecretSet::new();
    let _ = scrubbed_env(&host, &[], &mut secrets);
    let line = "debug: password is hunter22 in the log";
    let out = redact_text(line, &secrets);
    assert_eq!(out, format!("debug: password is {REDACTED} in the log"));
}

/// Test 6-env: `is_denied_key` covers every denylist family.
#[test]
fn denylist_families_are_all_denied() {
    for key in [
        "GITHUB_TOKEN",
        "x_secret_y",
        "db_PASSWORD",
        "SIGNING_KEY",
        "CREDENTIAL_FILE",
        "MY_API_HOST",
        "OPENAI_ORG",
        "ANTHROPIC_MODEL",
        "AWS_REGION",
        "GITHUB_REF",
    ] {
        assert!(is_denied_key(key), "{key} should be denied");
    }
    for key in ["PATH", "HOME", "LANG", "FOO", "TERM"] {
        assert!(!is_denied_key(key), "{key} should be allowed");
    }
}
