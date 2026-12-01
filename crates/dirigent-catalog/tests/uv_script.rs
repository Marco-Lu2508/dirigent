//! CAT-6 acceptance tests: the uv installer against a fake uv shipped in a fixture runtime archive, and the script
//! installer against scripts served from 127.0.0.1. No network, no real package installs.
//! Tests unwrap and expect freely: a failed unwrap is the test failure report.
#![allow(clippy::expect_used, clippy::unwrap_used)]
#![cfg(unix)]

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dirigent_catalog::testkit::{Entry, FakeUv, FixtureServer, Route, build_tar_gz};
use dirigent_catalog::{
    Catalog, DownloadPolicy, Downloader, InstallEnv, InstallError, Mirror, PlatformKey, Progress,
    RuntimeMode, Runtimes, ScriptOpts, install_script, install_uv,
};
use dirigent_types::catalog::{ScriptSpec, UvSpec};
use dirigent_types::ids::AgentId;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn noop(_: Progress) {}

fn sha256_hex(data: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(data).iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// A data directory, an install env over it, and the fixture server that serves runtimes and scripts.
struct Rig {
    _tmp: tempfile::TempDir,
    data: PathBuf,
    env: InstallEnv,
    server: FixtureServer,
}

/// Serves `routes` and builds an env whose catalog pins uv to the archive at `/uv.tar.gz` (when given).
async fn rig(uv: Option<&FakeUv>, mut routes: Vec<(String, Route)>) -> Rig {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    let mut archive = Vec::new();
    if let Some(uv) = uv {
        archive = build_tar_gz(&[
            Entry::Dir { name: "uv-x".to_owned() },
            Entry::File { name: "uv-x/uv".to_owned(), data: uv.script().into_bytes(), mode: 0o755 },
        ]);
        routes.push(("/uv.tar.gz".to_owned(), Route::Body(archive.clone())));
    }
    let server = FixtureServer::start(routes).await.expect("fixture server");
    let line = if uv.is_some() {
        let key = PlatformKey::host().expect("host key").as_str().to_owned();
        let mut targets = BTreeMap::new();
        targets.insert(
            key,
            json!({ "url": format!("{}/uv.tar.gz", server.base()), "sha256": sha256_hex(&archive),
                    "format": "tar.gz", "cmd": "uv-x/uv", "bin_dir": "uv-x" }),
        );
        json!({ "kind": "runtime", "id": "uv", "version": "0.13.10", "targets": targets }).to_string()
    } else {
        String::new()
    };
    let catalog = Arc::new(Catalog::from_jsonl(&line).expect("catalog"));
    let policy = DownloadPolicy { allow_insecure_loopback: true, ..DownloadPolicy::default() };
    let mirror = Mirror { rewrites: Vec::new(), allow_http: true };
    let downloader = Arc::new(Downloader::new(data.join("cache"), policy, mirror, Vec::new()));
    let runtimes = Arc::new(Runtimes::new(data.join("runtimes"), catalog, downloader, RuntimeMode::Managed));
    let env = InstallEnv {
        data_dir: data.clone(),
        registry: "http://127.0.0.1:9".to_owned(),
        runtimes,
        npm_program: None,
        home: Some(data.join("uvhome")),
    };
    Rig { _tmp: tmp, data, env, server }
}

fn fake_uv(rig_dir: &Path, bins: &[&str]) -> FakeUv {
    FakeUv {
        bins: bins.iter().map(|b| (*b).to_owned()).collect(),
        version: "0.13.10".into(),
        fail_with: None,
        log: rig_dir.join("uv.log"),
    }
}

fn uv_spec() -> UvSpec {
    UvSpec {
        package: "fake-agent".into(),
        version: "1.2.3".into(),
        python: None,
        cmd: None,
        allow_build: false,
    }
}

fn log_lines(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).expect("log line is JSON"))
        .collect()
}

async fn uv_rig(bins: &[&str]) -> (Rig, PathBuf) {
    let scratch = tempfile::tempdir().expect("scratch").keep();
    let uv = fake_uv(&scratch, bins);
    (rig(Some(&uv), Vec::new()).await, scratch.join("uv.log"))
}

#[tokio::test]
async fn uv_argv_and_env_follow_the_design() {
    let (rig, log) = uv_rig(&["fake-acp"]).await;
    let dest = rig.data.join("agents/a/install");
    install_uv(&rig.env, &uv_spec(), &dest, &noop).await.expect("install");
    let run = &log_lines(&log)[0];
    let want = ["tool", "install", "--no-config", "--no-build", "fake-agent==1.2.3"];
    assert_eq!(run["argv"], json!(want));
    let env = &run["env"];
    assert_eq!(env["UV_TOOL_DIR"], dest.join("uv/tools").to_str().unwrap());
    assert_eq!(env["UV_TOOL_BIN_DIR"], dest.join("uv/bin").to_str().unwrap());
    assert_eq!(env["UV_CACHE_DIR"], rig.data.join("cache/uv").to_str().unwrap());
    assert_eq!(env["UV_PYTHON_INSTALL_DIR"], rig.data.join("runtimes/python").to_str().unwrap());
    assert_eq!(env["HOME"], rig.data.join("uvhome").to_str().unwrap());

    let mut spec = uv_spec();
    spec.python = Some(">=3.11".into());
    spec.allow_build = true;
    install_uv(&rig.env, &spec, &dest, &noop).await.expect("install with python");
    let argv = &log_lines(&log)[1]["argv"];
    assert_eq!(*argv, json!(["tool", "install", "--no-config", "fake-agent==1.2.3", "--python", ">=3.11"]));
}

#[tokio::test]
async fn uv_program_resolution_and_version_parsing() {
    let (rig, _) = uv_rig(&["fake-acp"]).await;
    let dest = rig.data.join("one");
    let done = install_uv(&rig.env, &uv_spec(), &dest, &noop).await.expect("one executable");
    assert_eq!(done.program, dest.join("uv/bin/fake-acp"));
    assert_eq!(done.version, "1.2.3");
    let mut spec = uv_spec();
    spec.version = "fake-agent@1.2.3".into();
    assert_eq!(install_uv(&rig.env, &spec, &dest, &noop).await.unwrap().version, "1.2.3");
    spec.version = "fake-agent==1.2.3".into();
    assert_eq!(install_uv(&rig.env, &spec, &dest, &noop).await.unwrap().version, "1.2.3");

    let (rig, _) = uv_rig(&["a-cli", "b-cli"]).await;
    let dest = rig.data.join("many");
    let err = install_uv(&rig.env, &uv_spec(), &dest, &noop).await.expect_err("ambiguous");
    assert!(
        matches!(&err, InstallError::AmbiguousCommand { candidates, .. } if candidates == &["a-cli", "b-cli"])
    );
    let mut spec = uv_spec();
    spec.cmd = Some("b-cli".into());
    let done = install_uv(&rig.env, &spec, &dest, &noop).await.expect("cmd picks one");
    assert_eq!(done.program, dest.join("uv/bin/b-cli"));
    spec.cmd = Some("c-cli".into());
    let err = install_uv(&rig.env, &spec, &dest, &noop).await.expect_err("cmd missing");
    assert!(matches!(err, InstallError::BinMissing { .. }));

    let (rig, _) = uv_rig(&[]).await;
    let err = install_uv(&rig.env, &uv_spec(), &rig.data.join("none"), &noop).await.expect_err("none");
    assert!(matches!(err, InstallError::BinMissing { .. }), "{err:?}");
}

#[tokio::test]
async fn uv_runtime_comes_from_the_fixture_archive() {
    let (rig, _) = uv_rig(&["fake-acp"]).await;
    install_uv(&rig.env, &uv_spec(), &rig.data.join("x"), &noop).await.expect("install");
    assert_eq!(rig.server.hits("/uv.tar.gz"), 1);
    let platform = PlatformKey::host().unwrap();
    assert!(rig.data.join("runtimes/uv/0.13.10").join(platform.as_str()).join("uv-x/uv").is_file());
    install_uv(&rig.env, &uv_spec(), &rig.data.join("y"), &noop).await.expect("second install");
    assert_eq!(rig.server.hits("/uv.tar.gz"), 1, "the managed runtime is reused");
}

#[tokio::test]
async fn uv_failure_reports_stderr() {
    let scratch = tempfile::tempdir().unwrap().keep();
    let mut uv = fake_uv(&scratch, &["x"]);
    uv.fail_with = Some("no matching distribution".into());
    let rig = rig(Some(&uv), Vec::new()).await;
    let err = install_uv(&rig.env, &uv_spec(), &rig.data.join("f"), &noop).await.expect_err("fails");
    assert!(matches!(&err, InstallError::Uv { stderr, .. } if stderr.contains("no matching distribution")));
}

const OK_SCRIPT: &str = "echo installing\nmkdir -p \"$HOME/bin\"\nprintf '#!/bin/sh\\necho fake 1.0\\n' > \"$HOME/bin/tool\"\nchmod 755 \"$HOME/bin/tool\"\necho marker > \"$PWD/marker\"\n";

fn script_spec(rig: &Rig, body: &str, pin: bool) -> ScriptSpec {
    ScriptSpec {
        url: format!("{}/install.sh", rig.server.base()),
        sha256: pin.then(|| sha256_hex(body.as_bytes())),
        shell: "sh".into(),
        args: Vec::new(),
        bin: "bin/tool".into(),
        update_args: None,
        confirm: Some("This runs the vendor's installer.".into()),
    }
}

async fn script_rig(body: &str) -> Rig {
    rig(None, vec![("/install.sh".to_owned(), Route::Body(body.as_bytes().to_vec()))]).await
}

fn opts() -> ScriptOpts {
    ScriptOpts { timeout: Duration::from_secs(30), ..ScriptOpts::default() }
}

#[tokio::test]
async fn wrong_pinned_sha256_is_refused_before_the_script_runs() {
    let rig = script_rig(OK_SCRIPT).await;
    let mut spec = script_spec(&rig, OK_SCRIPT, true);
    spec.sha256 = Some(sha256_hex(b"something else"));
    let dest = rig.data.join("stage");
    let err =
        install_script(&rig.env, &spec, &AgentId::new("a"), &dest, opts(), &noop).await.expect_err("refused");
    assert!(matches!(err, InstallError::Fetch(_)), "{err:?}");
    assert!(!dest.join("marker").exists(), "the script must not have run");
}

#[tokio::test]
async fn unpinned_script_needs_confirmation_or_acceptance() {
    let rig = script_rig(OK_SCRIPT).await;
    let spec = script_spec(&rig, OK_SCRIPT, false);
    let (agent, dest) = (AgentId::new("a"), rig.data.join("stage"));
    let err = install_script(&rig.env, &spec, &agent, &dest, opts(), &noop).await.expect_err("needs confirm");
    assert!(
        matches!(&err, InstallError::ConfirmationRequired { text } if text == "This runs the vendor's installer.")
    );
    let wrong = ScriptOpts { confirm: Some("yes".into()), ..opts() };
    let err = install_script(&rig.env, &spec, &agent, &dest, wrong, &noop).await.expect_err("wrong text");
    assert!(matches!(err, InstallError::ConfirmationRequired { .. }));
    assert!(!dest.join("marker").exists());
    assert_eq!(rig.server.hits("/install.sh"), 0, "nothing is fetched before the user confirms");

    let confirmed = ScriptOpts { confirm: spec.confirm.clone(), ..opts() };
    let done = install_script(&rig.env, &spec, &agent, &dest, confirmed, &noop).await.expect("runs");
    assert!(dest.join("marker").exists());
    assert_eq!(done.sha256, sha256_hex(OK_SCRIPT.as_bytes()));
    assert!(!done.verified);

    let accepted = ScriptOpts { accept_unverified: true, ..opts() };
    let done = install_script(&rig.env, &spec, &agent, &dest, accepted, &noop).await.expect("accepted");
    assert_eq!(done.sha256, sha256_hex(OK_SCRIPT.as_bytes()));
    let pinned = script_spec(&rig, OK_SCRIPT, true);
    let done = install_script(&rig.env, &pinned, &agent, &dest, opts(), &noop).await.expect("pinned");
    assert!(done.verified);
}

const ENV_SCRIPT: &str = "env > \"$PWD/env.txt\"\nmkdir -p \"$HOME/bin\"\nprintf '#!/bin/sh\\necho v\\n' > \"$HOME/bin/tool\"\nchmod 755 \"$HOME/bin/tool\"\n";
const INNER: &str = "DIRIGENT_CAT6_INNER";

#[tokio::test]
async fn script_environment_is_built_from_scratch() {
    if std::env::var_os(INNER).is_none() {
        // Setting variables in this process would need unsafe code: run this test again in a child that has them.
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "script_environment_is_built_from_scratch", "--nocapture"])
            .env(INNER, "1")
            .env("DIRIGENT_CAT6_SECRET", "hunter2")
            .env("HTTPS_PROXY", "http://127.0.0.1:9")
            .status()
            .expect("child test runs");
        assert!(status.success(), "the inner run failed");
        return;
    }
    let rig = script_rig(ENV_SCRIPT).await;
    let spec = script_spec(&rig, ENV_SCRIPT, true);
    let dest = rig.data.join("stage");
    install_script(&rig.env, &spec, &AgentId::new("agent-1"), &dest, opts(), &noop).await.expect("runs");
    let dump = std::fs::read_to_string(dest.join("env.txt")).unwrap();
    let vars: BTreeMap<&str, &str> = dump.lines().filter_map(|l| l.split_once('=')).collect();
    assert!(!dump.contains("hunter2"), "a parent secret leaked into the script");
    assert!(!vars.contains_key("DIRIGENT_CAT6_SECRET"));
    assert_eq!(vars["HOME"], rig.data.join("agents/agent-1/home").to_str().unwrap());
    assert_eq!(vars["HTTPS_PROXY"], "http://127.0.0.1:9");
    assert!(vars["PATH"].contains("/usr/bin"));
}

#[tokio::test]
async fn timeout_kills_the_script_and_its_child() {
    let body = "sleep 30 &\necho $! > \"$PWD/child.pid\"\nsleep 30\n";
    let rig = script_rig(body).await;
    let spec = script_spec(&rig, body, true);
    let dest = rig.data.join("stage");
    let short = ScriptOpts { timeout: Duration::from_millis(300), ..opts() };
    let started = Instant::now();
    let err =
        install_script(&rig.env, &spec, &AgentId::new("a"), &dest, short, &noop).await.expect_err("timeout");
    assert!(matches!(err, InstallError::Timeout { .. }), "{err:?}");
    assert!(started.elapsed() < Duration::from_secs(10));
    let pid: u32 = std::fs::read_to_string(dest.join("child.pid")).unwrap().trim().parse().unwrap();
    let mut gone = false;
    for _ in 0..50 {
        // A killed child is a zombie until its parent is reaped, so also accept state Z.
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        if stat.is_empty() || stat.rsplit(')').next().is_some_and(|s| s.trim_start().starts_with('Z')) {
            gone = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(gone, "the script's child {pid} is still running");
}

#[tokio::test]
async fn success_needs_the_bin_and_output_reaches_progress() {
    let rig = script_rig(OK_SCRIPT).await;
    let spec = script_spec(&rig, OK_SCRIPT, true);
    let dest = rig.data.join("stage");
    let last = Cell::new(0u64);
    let saw_output = Cell::new(false);
    let record = |p: Progress| {
        if p.total.is_none() && p.downloaded >= "installing\n".len() as u64 {
            saw_output.set(true);
        }
        last.set(p.downloaded);
    };
    let done =
        install_script(&rig.env, &spec, &AgentId::new("a"), &dest, opts(), &record).await.expect("runs");
    assert!(saw_output.get(), "the script's output line must reach the progress callback");
    assert_eq!(done.bin, rig.data.join("agents/a/home/bin/tool"));
    assert_eq!(done.version.as_deref(), Some("fake 1.0"));

    let no_bin = "echo nothing installed\n";
    let rig = script_rig(no_bin).await;
    let spec = script_spec(&rig, no_bin, true);
    let err = install_script(&rig.env, &spec, &AgentId::new("a"), &rig.data.join("s"), opts(), &noop).await;
    assert!(matches!(err, Err(InstallError::BinMissing { .. })), "{err:?}");
    let failing = "echo boom\nexit 3\n";
    let rig = script_rig(failing).await;
    let spec = script_spec(&rig, failing, true);
    let err = install_script(&rig.env, &spec, &AgentId::new("a"), &rig.data.join("s"), opts(), &noop).await;
    assert!(
        matches!(&err, Err(InstallError::Script { code: Some(3), tail }) if tail.contains("boom")),
        "{err:?}"
    );
}
