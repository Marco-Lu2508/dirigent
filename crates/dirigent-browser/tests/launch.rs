//! Acceptance tests of the Chromium launcher and profile isolation (P4 PB4). A shell script stands in for Chromium;
//! the real-browser test runs only when `DIRIGENT_REQUIRE_CHROMIUM` is set or a Chromium is on `PATH`.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: a failed setup step should panic with its message

use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::time::Duration;

use dirigent_browser::cdp::CdpClient;
use dirigent_browser::error::BrowserError;
use dirigent_browser::launch::{BrowserConfig, launch};
use serde_json::json;

/// Environment variable that makes the helper test act as the child process in test 4.
const HELPER_DIR: &str = "PB4_HELPER_DIR";
/// How long the tests wait for the fake child to be killed.
const SETTLE: Duration = Duration::from_millis(100);

/// A fake Chromium: a script that records its arguments and environment, prints the `DevTools` line and sleeps.
fn fake_chromium(dir: &Path) -> PathBuf {
    let args_file = dir.join("args.txt");
    let env_file = dir.join("env.txt");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n/usr/bin/env > '{}'\n\
         echo 'DevTools listening on ws://127.0.0.1:9/devtools/browser/fake' >&2\nexec sleep 30\n",
        args_file.display(),
        env_file.display()
    );
    let path = dir.join("fake-chromium");
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn config(dir: &Path, chromium: PathBuf) -> BrowserConfig {
    BrowserConfig {
        chromium,
        home: dir.join("home"),
        resolved_hosts: vec![("example.com".to_owned(), IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)))],
    }
}

fn fresh_home(dir: &Path) {
    fs::create_dir_all(dir.join("home")).unwrap();
}

/// Test 1: names with `..` or spaces are refused with `Launch`.
#[tokio::test]
async fn rejects_bad_profile_names() {
    let tmp = tempfile::tempdir().unwrap();
    fresh_home(tmp.path());
    let cfg = config(tmp.path(), fake_chromium(tmp.path()));
    for name in ["../x", "Team A", ""] {
        let err = launch(&cfg, name).await.err().expect("bad name must be refused");
        assert!(matches!(err, BrowserError::Launch(_)), "{name:?} gave {err:?}");
    }
}

/// Test 2: a symlink at `<home>/browser/p` is refused.
#[tokio::test]
async fn rejects_symlinked_profile_dir() {
    let tmp = tempfile::tempdir().unwrap();
    fresh_home(tmp.path());
    let target = tmp.path().join("elsewhere");
    fs::create_dir_all(&target).unwrap();
    fs::create_dir_all(tmp.path().join("home/browser")).unwrap();
    symlink(&target, tmp.path().join("home/browser/p")).unwrap();
    let cfg = config(tmp.path(), fake_chromium(tmp.path()));
    let err = launch(&cfg, "p").await.err().expect("symlinked profile must be refused");
    assert!(matches!(err, BrowserError::Launch(_)), "got {err:?}");
    assert!(!target.join("data").exists(), "nothing may be created through the symlink");
}

/// Test 3: the fake prints the `DevTools` line; `launch` returns its URL and passes the profile data dir.
#[tokio::test]
async fn returns_ws_url_and_profile_data_dir() {
    let tmp = tempfile::tempdir().unwrap();
    fresh_home(tmp.path());
    let cfg = config(tmp.path(), fake_chromium(tmp.path()));
    let launched = launch(&cfg, "p").await.expect("fake Chromium must start");
    assert_eq!(launched.ws_url(), "ws://127.0.0.1:9/devtools/browser/fake");
    let args = fs::read_to_string(tmp.path().join("args.txt")).unwrap();
    let want = format!("--user-data-dir={}", tmp.path().join("home/browser/p/data").display());
    assert!(args.lines().any(|l| l == want), "args were {args}");
    for flag in ["--headless=new", "--remote-debugging-port=0", "--disable-extensions", "--no-first-run"] {
        assert!(args.lines().any(|l| l == flag), "missing {flag} in {args}");
    }
    assert!(args.lines().any(|l| l.starts_with("--host-resolver-rules=MAP example.com 93.184.216.34")));
    drop(launched);
    std::thread::sleep(SETTLE);
}

/// Test 5: a missing executable is `ChromiumMissing`.
#[tokio::test]
async fn missing_binary_is_chromium_missing() {
    let tmp = tempfile::tempdir().unwrap();
    fresh_home(tmp.path());
    let cfg = config(tmp.path(), tmp.path().join("no-such-chromium"));
    let err = launch(&cfg, "p").await.err().expect("missing binary must fail");
    assert!(matches!(err, BrowserError::ChromiumMissing), "got {err:?}");
}

/// Tests 4 and 7: the parent environment carries a `DIRIGENT_` key; the child must not see it. The test re-runs its own
/// binary as the parent (`launch_helper`), because setting environment variables in-process needs `unsafe`.
#[test]
fn child_environment_has_no_dirigent_keys() {
    let tmp = tempfile::tempdir().unwrap();
    fresh_home(tmp.path());
    fake_chromium(tmp.path());
    let status = StdCommand::new(std::env::current_exe().unwrap())
        .args(["--exact", "launch_helper", "--nocapture", "--test-threads=1"])
        .env(HELPER_DIR, tmp.path())
        .env("DIRIGENT_SECRET_PROBE", "must-not-reach-child")
        .status()
        .unwrap();
    assert!(status.success(), "helper run failed");
    let env = fs::read_to_string(tmp.path().join("env.txt")).unwrap();
    assert!(!env.lines().any(|l| l.starts_with("DIRIGENT_")), "child saw DIRIGENT_ keys:\n{env}");
    assert!(!env.contains("must-not-reach-child"), "child saw the probe value");
    assert!(env.lines().any(|l| l.starts_with("PATH=")), "PATH must be passed through");
}

/// Helper for [`child_environment_has_no_dirigent_keys`]: a no-op unless the parent set [`HELPER_DIR`].
#[tokio::test]
async fn launch_helper() {
    let Some(dir) = std::env::var_os(HELPER_DIR) else { return };
    let dir = PathBuf::from(dir);
    let cfg = config(&dir, dir.join("fake-chromium"));
    let launched = launch(&cfg, "p").await.expect("helper launch must start");
    drop(launched);
}

/// Test 6: with a real Chromium, `Browser.getVersion` answers with a `Chrome/` product string.
#[tokio::test]
async fn real_chromium_reports_chrome_version() {
    let require = std::env::var_os("DIRIGENT_REQUIRE_CHROMIUM").is_some();
    let Some(chromium) = find_chromium() else {
        assert!(!require, "Chromium is absent but DIRIGENT_REQUIRE_CHROMIUM is set");
        eprintln!("skipped: no Chromium on PATH and DIRIGENT_REQUIRE_CHROMIUM is unset");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    fresh_home(tmp.path());
    let cfg = config(tmp.path(), chromium);
    let launched = launch(&cfg, "real").await.expect("real Chromium must start");
    let client = CdpClient::connect(launched.ws_url()).await.expect("DevTools connect");
    let reply = client.send("Browser.getVersion", json!({}), None).await.expect("getVersion");
    let product = reply["product"].as_str().unwrap_or_default();
    assert!(product.starts_with("Chrome/"), "product was {product:?}");
}

/// First Chromium-like executable on `PATH`, if any.
fn find_chromium() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    ["chromium", "chromium-browser", "google-chrome"]
        .iter()
        .flat_map(|name| std::env::split_paths(&path).map(move |dir| dir.join(name)))
        .find(|candidate| candidate.is_file())
}
