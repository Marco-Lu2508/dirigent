//! Acceptance tests 3 and 10 of P1-PRT4: the client starts a daemon that outlives it, and the daemon's environment
//! is clean. The fake binary does not take Prime's `--daemon-socket` flag, so a small shell wrapper stands in for
//! `prime-agent`: it records its environment, runs the fake and links the requested socket path to the fake's.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use dirigent_prime::{ClientError, Endpoint, PrimeClient, SpawnPolicy};

const WRAPPER: &str = r#"#!/bin/sh
# usage: wrapper --mode daemon --daemon-socket <path>
SOCK="$4"
env > "$WRAPPER_DIR/env.txt"
echo started >> "$WRAPPER_DIR/starts.txt"
"$FAKE_BIN" > "$WRAPPER_DIR/fake.out" &
echo $! > "$WRAPPER_DIR/fake.pid"
while [ ! -s "$WRAPPER_DIR/fake.out" ]; do sleep 0.02; done
ln -s "$(cat "$WRAPPER_DIR/fake.out")" "$SOCK"
wait
"#;

fn endpoint(dir: &Path) -> Endpoint {
    let binary = dir.join("prime-agent");
    std::fs::write(&binary, WRAPPER).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut endpoint = Endpoint::new(dir.join("run").join("daemon.sock"), binary);
    std::fs::create_dir_all(endpoint.socket.parent().unwrap()).unwrap();
    endpoint.spawn = SpawnPolicy::IfAbsent;
    endpoint.agent_dir = Some(dir.join("agent"));
    endpoint.log_file = Some(dir.join("daemon.log"));
    endpoint.env = vec![
        ("WRAPPER_DIR".into(), dir.display().to_string()),
        ("FAKE_BIN".into(), env!("CARGO_BIN_EXE_dirigent-fake-prime").into()),
        ("KEEP_ME".into(), "yes".into()),
        ("DIRIGENT_TOKEN".into(), "secret".into()),
        ("PRIME_AGENT_INTERNAL_X".into(), "internal".into()),
    ];
    endpoint
}

fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

fn stop(dir: &Path) {
    let pid = std::fs::read_to_string(dir.join("fake.pid")).unwrap_or_default();
    let _ = std::process::Command::new("kill").arg(pid.trim()).status();
}

/// 3. `IfAbsent` starts the daemon, a second connect reuses it, and it outlives the client.
#[tokio::test]
async fn spawn_if_absent_reuses_and_outlives_the_client() {
    let dir = tempfile::tempdir().unwrap();
    let first = PrimeClient::connect(endpoint(dir.path()), "one".into()).await.unwrap();
    let second = PrimeClient::connect(endpoint(dir.path()), "two".into()).await.unwrap();
    assert_eq!(first.hello().protocol.version, 7);
    assert_eq!(second.hello().protocol.version, 7);
    let starts = std::fs::read_to_string(dir.path().join("starts.txt")).unwrap();
    assert_eq!(starts.lines().count(), 1, "the second connect must not start another daemon");
    let pid: u32 = std::fs::read_to_string(dir.path().join("fake.pid")).unwrap().trim().parse().unwrap();
    drop((first, second));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(alive(pid), "the daemon must outlive the client");
    stop(dir.path());
}

/// 10. The spawned daemon sees no `DIRIGENT_*` and no `PRIME_AGENT_INTERNAL_*`, only the allowed variables.
#[tokio::test]
async fn spawned_daemon_environment_is_clean() {
    let dir = tempfile::tempdir().unwrap();
    let client = PrimeClient::connect(endpoint(dir.path()), "c".into()).await.unwrap();
    drop(client);
    let env = std::fs::read_to_string(dir.path().join("env.txt")).unwrap();
    assert!(env.lines().any(|l| l == "KEEP_ME=yes"), "{env}");
    assert!(env.lines().any(|l| l.starts_with("PRIME_AGENT_CODING_AGENT_DIR=")), "{env}");
    assert!(!env.contains("DIRIGENT_"), "{env}");
    assert!(!env.contains("PRIME_AGENT_INTERNAL_"), "{env}");
    stop(dir.path());
}

/// A missing binary is `NotInstalled`; `Never` does not spawn.
#[tokio::test]
async fn missing_binary_and_never_policy() {
    let dir = tempfile::tempdir().unwrap();
    let mut ep = Endpoint::new(dir.path().join("none.sock"), dir.path().join("missing"));
    ep.spawn = SpawnPolicy::IfAbsent;
    let error = PrimeClient::connect(ep.clone(), "c".into()).await.err().expect("must fail");
    assert_eq!(error, ClientError::NotInstalled(dir.path().join("missing")));
    ep.spawn = SpawnPolicy::Never;
    let started = Instant::now();
    let error = PrimeClient::connect(ep, "c".into()).await.err().expect("must fail");
    assert!(matches!(error, ClientError::Unreachable(_)));
    assert!(started.elapsed() < Duration::from_secs(2));
}
