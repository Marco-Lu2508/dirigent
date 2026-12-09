//! CAT-12 acceptance tests: preflight levels 0 to 3 against shell-script programs and a scripted probe. No network,
//! no real agent binaries, nothing outside temporary directories.
#![allow(clippy::expect_used, clippy::unwrap_used)]
#![cfg(unix)]

#[path = "preflight/support.rs"]
mod support;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use dirigent_acp::{AcpError, AgentCommand, ProbeOptions, ProbeReport};
use dirigent_catalog::layout::RECORD_FILE;
use dirigent_catalog::{Catalog, ProbeRunner};
use dirigent_types::catalog::{
    AgentSpec, AgentStatus, AuthState, Availability, CheckStatus, Fix, LoginKind, PreflightLevel,
};
use dirigent_types::ids::AgentId;
use futures::future::BoxFuture;
use serde_json::json;
use support::*;

/// Counts the probes it is asked for; answers nothing useful.
#[derive(Default)]
struct Counting(AtomicUsize);

impl ProbeRunner for Counting {
    fn probe(
        &self,
        _: AgentCommand,
        _: PathBuf,
        _: ProbeOptions,
    ) -> BoxFuture<'_, Result<ProbeReport, AcpError>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Err(AcpError::Closed) })
    }
}

/// A command entry whose program is a script the test writes into the rig's `bin/`.
fn command_agent(rig: &Rig, id: &str, body: &str) -> AgentSpec {
    let program = rig.bin.join(format!("{id}-prog"));
    write_exec(&program, body);
    spec(id, &json!({ "launch": { "program": program.to_string_lossy(), "args": [] } }))
}

/// Plants a managed install of `s` at `version` as if the installer had made it, and makes it active.
fn plant_managed(rig: &Rig, s: &AgentSpec, method: &str, version: &str) {
    let platform = host().expect("known host");
    let layout = rig.installer.layout();
    let dir = layout.install_dir(&s.id, version, &platform);
    std::fs::create_dir_all(&dir).unwrap();
    let record = json!({
        "agent_id": s.id.as_str(), "version": version, "platform": platform, "method": method,
        "program": "fake.js", "spec_digest": "digest", "checksum": "none", "size_bytes": 0, "installed_at_ms": 0
    });
    std::fs::write(dir.join(RECORD_FILE), record.to_string()).unwrap();
    std::fs::create_dir_all(layout.agent_dir(&s.id)).unwrap();
    let active = json!({ "version": version, "platform": platform });
    std::fs::write(layout.active_file(&s.id), active.to_string()).unwrap();
}

fn npm_agent(id: &str) -> AgentSpec {
    spec(
        id,
        &json!({ "install": [{ "method": "npm", "package": "fake", "version": "1.0.0",
        "integrity": "sha512-fake", "bin": "fake", "node": ">=22" }] }),
    )
}

/// The one failing check of a status, asserting there is exactly one.
fn only_failure(status: &AgentStatus) -> &dirigent_types::catalog::CheckItem {
    let failing = failures(status);
    assert_eq!(failing.len(), 1, "expected one failing check, got {:?}", status.checks);
    failing[0]
}

// Test 1: each level 0 failure mode gives exactly one failing check, with its id and fix.

#[tokio::test]
async fn not_installed_fails_install() {
    let rig = rig(&[]);
    let pf = preflight(&rig, Arc::new(Counting::default()));
    let s = spec("fake-agent", &json!({ "install": host_binary() }));
    let status = pf.run(&s, &state(), PreflightLevel::Local).await;
    assert_eq!(status.availability, Availability::NeedsInstall);
    let f = only_failure(&status);
    assert_eq!((f.id.as_str(), f.fix.clone()), ("installed", Some(Fix::Install)));
}

#[tokio::test]
async fn missing_runtime_fails_install_runtime() {
    let rig = rig(&[]);
    let s = npm_agent("npm-agent");
    plant_managed(&rig, &s, "npm", "1.0.0");
    let pf = preflight(&rig, Arc::new(Counting::default()));
    let status = pf.run(&s, &state(), PreflightLevel::Local).await;
    assert_eq!(status.availability, Availability::NeedsRuntime);
    let f = only_failure(&status);
    assert_eq!(f.id, "runtime");
    assert_eq!(f.fix, Some(Fix::InstallRuntime { runtime: "node".into() }));
}

#[tokio::test]
async fn unsupported_platform_fails_platform() {
    let rig = rig(&[]);
    let s = spec(
        "elsewhere",
        &json!({ "install": [{ "method": "binary", "version": "1.0.0", "targets": {
        "no-such-platform": { "url": "https://example.invalid/a.tar.gz", "format": "tar.gz", "cmd": "a" } } }] }),
    );
    let pf = preflight(&rig, Arc::new(Counting::default()));
    let status = pf.run(&s, &state(), PreflightLevel::Local).await;
    assert_eq!(status.availability, Availability::Unsupported);
    assert_eq!(only_failure(&status).id, "platform");
}

#[tokio::test]
async fn missing_native_program_fails_open_url() {
    let rig = rig(&[]);
    let s = command_agent(&rig, "needs-native", "#!/bin/sh\nexit 0\n");
    let s = spec(
        "needs-native",
        &json!({
        "launch": s.launch,
        "quirks": { "requires_native": { "cmd": "no-such-native-helper-xyz", "label": "Native helper",
            "url": "https://example.invalid/native" } } }),
    );
    let pf = preflight(&rig, Arc::new(Counting::default()));
    let status = pf.run(&s, &state(), PreflightLevel::Local).await;
    let f = only_failure(&status);
    assert_eq!(f.id, "native");
    assert_eq!(f.fix, Some(Fix::OpenUrl { url: "https://example.invalid/native".into() }));
}

#[tokio::test]
async fn non_executable_command_fails_exec() {
    let rig = rig(&[]);
    let program = rig.bin.join("not-exec");
    std::fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
    let s = spec("not-exec", &json!({ "launch": { "program": program.to_string_lossy(), "args": [] } }));
    let pf = preflight(&rig, Arc::new(Counting::default()));
    let status = pf.run(&s, &state(), PreflightLevel::Local).await;
    assert_eq!(status.availability, Availability::Broken);
    assert_eq!(only_failure(&status).id, "exec");
}

#[tokio::test]
async fn low_disk_fails_disk() {
    let rig = rig(&[]);
    let s = command_agent(&rig, "low-disk", "#!/bin/sh\nexit 0\n");
    let pf = preflight(&rig, Arc::new(Counting::default())).with_disk_space(|_| Some(1024));
    let status = pf.run(&s, &state(), PreflightLevel::Local).await;
    assert_eq!(status.availability, Availability::Broken);
    assert_eq!(only_failure(&status).id, "disk");
}

// Test 2: a version line is read at level 1; a hanging program warns after the timeout.

#[tokio::test]
async fn level_one_reads_the_version() {
    let rig = rig(&[]);
    let s = command_agent(&rig, "versioned", "#!/bin/sh\necho 'agent 9.8.7'\n");
    let pf = preflight(&rig, Arc::new(Counting::default()));
    let status = pf.run(&s, &state(), PreflightLevel::Probe).await;
    assert_eq!(status.installed_version.as_deref(), Some("agent 9.8.7"));
    assert_eq!(check(&status, "exec").map(|c| c.status), Some(CheckStatus::Pass));
}

#[tokio::test]
async fn level_one_hanging_version_warns() {
    let rig = rig(&[]);
    let s = command_agent(&rig, "hangs", "#!/bin/sh\nsleep 30\n");
    let pf = preflight(&rig, Arc::new(Counting::default())).with_version_timeout(Duration::from_millis(200));
    let started = Instant::now();
    let status = pf.run(&s, &state(), PreflightLevel::Probe).await;
    assert!(started.elapsed() < Duration::from_secs(10), "the timeout must bound the wait");
    assert_eq!(check(&status, "exec").map(|c| c.status), Some(CheckStatus::Warn));
    assert_eq!(status.installed_version, None);
}

// Test 3: a scripted probe. Success is Ready; an error carries its stderr tail into a Broken check.

#[tokio::test]
async fn level_two_success_is_ready() {
    let rig = rig(&[]);
    let s = command_agent(&rig, "shakes-hands", "#!/bin/sh\nexit 0\n");
    let pf = preflight(&rig, Scripted::answer(Ok(report(false, vec![]))));
    let status = pf.run(&s, &state(), PreflightLevel::Handshake).await;
    assert_eq!(status.availability, Availability::Ready);
    assert_eq!(check(&status, "handshake").map(|c| c.status), Some(CheckStatus::Pass));
}

#[tokio::test]
async fn level_two_error_is_broken_with_stderr_tail() {
    let rig = rig(&[]);
    let s = command_agent(&rig, "crashes", "#!/bin/sh\nexit 0\n");
    let err = AcpError::Initialize("process exited: boom on line 7 of stderr tail".into());
    let pf = preflight(&rig, Scripted::answer(Err(err)));
    let status = pf.run(&s, &state(), PreflightLevel::Handshake).await;
    assert_eq!(status.availability, Availability::Broken);
    let check = check(&status, "handshake").expect("handshake check");
    assert_eq!(check.status, CheckStatus::Fail);
    assert!(check.message.contains("boom on line 7"), "message lost the stderr tail: {}", check.message);
}

// Test 4: level 3 sign-in. Announced methods come first; with nothing announced or declared, docs is the only option.

#[tokio::test]
async fn level_three_auth_order_announced_then_env_then_docs() {
    let rig = rig(&[]);
    let s = command_agent(&rig, "signs-in", "#!/bin/sh\nexit 0\n");
    let s = spec("signs-in", &json!({ "launch": s.launch, "auth": { "env": ["ANTHROPIC_API_KEY"] } }));
    let methods = vec![method("oauth", false), method("terminal-login", true)];
    let pf = preflight(&rig, Scripted::answer(Ok(report(true, methods))));
    let status = pf.run(&s, &state(), PreflightLevel::Session).await;
    assert_eq!(status.auth, AuthState::Unauthenticated);
    let ids: Vec<&str> = status.login.iter().map(|o| o.id.as_str()).collect();
    assert_eq!(ids, ["oauth", "terminal-login", "env:ANTHROPIC_API_KEY", "docs"]);
    assert!(matches!(status.login[1].kind, LoginKind::AcpTerminal));
}

#[tokio::test]
async fn level_three_nothing_declared_lists_docs_only() {
    let rig = rig(&[]);
    let s = command_agent(&rig, "bare", "#!/bin/sh\nexit 0\n");
    let pf = preflight(&rig, Scripted::answer(Ok(report(false, vec![]))));
    let status = pf.run(&s, &state(), PreflightLevel::Session).await;
    assert_eq!(status.login.len(), 1);
    assert!(
        matches!(&status.login[0].kind, LoginKind::Docs { url } if url == "https://example.invalid/docs")
    );
}

// Test 5: a tui flow is listed with tui = true.

#[tokio::test]
async fn tui_flow_is_listed_with_tui_true() {
    let rig = rig(&[]);
    let s = command_agent(&rig, "tui-agent", "#!/bin/sh\nexit 0\n");
    let s = spec(
        "tui-agent",
        &json!({ "launch": s.launch, "auth": { "terminal": [{
        "id": "tui-login", "label": "Sign in", "args": [], "replace_launch_args": false, "tui": true }] } }),
    );
    let pf = preflight(&rig, Arc::new(Counting::default()));
    let status = pf.run(&s, &state(), PreflightLevel::Local).await;
    let option = status.login.iter().find(|o| o.id == "tui-login").expect("tui option");
    assert!(option.tui);
    assert!(matches!(option.kind, LoginKind::Terminal));
}

// Test 6: claude-code with `claude` on PATH but no adapter explains the difference.

#[tokio::test]
async fn claude_cli_without_adapter_is_explained() {
    let rig = rig(&[]);
    write_exec(&rig.bin.join("claude"), "#!/bin/sh\necho 'claude 2.0'\n");
    let claude = Catalog::builtin().get(&AgentId::from("claude-code")).expect("built-in").clone();
    let pf = preflight(&rig, Arc::new(Counting::default()));
    let status = pf.run(&claude, &state(), PreflightLevel::Local).await;
    let installed = check(&status, "installed").expect("installed check");
    assert_eq!(installed.status, CheckStatus::Fail);
    assert!(installed.message.contains("ACP adapter"), "no explanation: {}", installed.message);
}

// Test 7: level 0 for the 23 built-ins finishes under 250 ms and starts no process.

#[tokio::test]
async fn level_zero_builtins_are_fast_and_start_nothing() {
    let rig = rig(&[]);
    let probe = Arc::new(Counting::default());
    let pf = preflight(&rig, probe.clone());
    let agents = Catalog::builtin().agents().to_vec();
    assert_eq!(agents.len(), 23);
    let started = Instant::now();
    for s in &agents {
        let _ = pf.run(s, &state(), PreflightLevel::Local).await;
    }
    assert!(started.elapsed() < Duration::from_millis(250), "took {:?}", started.elapsed());
    assert_eq!(probe.0.load(Ordering::SeqCst), 0);
}

// Test 8: an unmet node range gives NeedsRuntime and names the range.

#[tokio::test]
async fn unmet_node_range_names_the_range() {
    let rig = rig(&[]);
    write_exec(&rig.bin.join("node"), "#!/bin/sh\necho v20.1.0\n");
    let s = npm_agent("old-node");
    plant_managed(&rig, &s, "npm", "1.0.0");
    let pf = preflight(&rig, Arc::new(Counting::default()));
    let status = pf.run(&s, &state(), PreflightLevel::Local).await;
    assert_eq!(status.availability, Availability::NeedsRuntime);
    let f = only_failure(&status);
    assert!(f.message.contains(">=22"), "range missing from: {}", f.message);
}

// Test 9 is the broken-implementation check for test 3: swallowing the probe error must fail the test above.
