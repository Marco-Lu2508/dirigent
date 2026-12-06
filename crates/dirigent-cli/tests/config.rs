//! Configuration and token-file tests (PI15 acceptance tests 1 to 5).
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[path = "../src/config.rs"]
mod config;
#[path = "../src/exit.rs"]
mod exit;
#[path = "../src/token.rs"]
mod token;

use config::{ConfigError, Sources, resolve};
use exit::Exit;
use token::{CliToken, TokenError, read_token_file};

const TOKEN: &str = "test-token-0000";
const URL: &str = "http://127.0.0.1:8080";

fn write_token_file(dir: &Path, name: &str, body: &str, mode: u32) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    path
}

// Test 1: DIRIGENT_TOKEN set, no --token-file: the env token is used and Debug hides it.
#[test]
fn env_token_is_used_and_debug_hides_it() {
    let cfg = resolve(Sources {
        url_flag: Some(URL.to_owned()),
        env_token: Some(CliToken::new(TOKEN.to_owned())),
        ..Sources::default()
    })
    .unwrap();
    assert_eq!(cfg.token.expose(), TOKEN);
    let debug = format!("{cfg:?}");
    assert!(!debug.contains(TOKEN), "Debug leaked the token: {debug}");
    assert!(debug.contains("CliToken(***)"));
}

// Test 2: a token file with mode 0644 is refused; the error names the path, never the token.
#[test]
fn group_or_world_readable_token_file_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_token_file(dir.path(), "token", &format!("{TOKEN}\n"), 0o644);
    let err = read_token_file(&path).unwrap_err();
    assert!(matches!(err, TokenError::Insecure { mode: 0o644, .. }), "got {err:?}");
    let msg = err.to_string();
    assert!(msg.contains(&path.display().to_string()), "message lacks the path: {msg}");
    assert!(!msg.contains(TOKEN), "message leaked the token: {msg}");
}

// Test 3: mode 0600 with "test-token-0000\n" yields the token without the trailing newline.
#[test]
fn owner_only_token_file_drops_trailing_newline() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_token_file(dir.path(), "token", &format!("{TOKEN}\n"), 0o600);
    let token = read_token_file(&path).unwrap();
    assert_eq!(token.expose(), TOKEN);
}

// Test 4: an empty token file fails, both with no bytes and with only a newline.
#[test]
fn empty_token_file_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    for body in ["", "\n"] {
        let path = write_token_file(dir.path(), "token", body, 0o600);
        let err = read_token_file(&path).unwrap_err();
        assert!(matches!(err, TokenError::Empty { .. }), "body {body:?}: got {err:?}");
    }
}

// Test 5: no --url and no DIRIGENT_URL is a usage error (exit 2). The `ask` subcommand itself lands in PI16.
#[test]
fn missing_url_is_usage_error() {
    let err = resolve(Sources { env_token: Some(CliToken::new(TOKEN.to_owned())), ..Sources::default() })
        .unwrap_err();
    assert!(matches!(err, ConfigError::MissingUrl));
    // Every configuration error maps to the usage exit code (2) in main.rs.
    assert_eq!(Exit::Usage as u8, 2);
}

#[test]
fn missing_token_is_usage_error_with_hint() {
    let err = resolve(Sources { url_flag: Some(URL.to_owned()), ..Sources::default() }).unwrap_err();
    assert!(matches!(err, ConfigError::MissingToken));
    assert!(err.to_string().contains("dirigent-server token rotate"));
    assert_eq!(Exit::Usage as u8, 2);
}
