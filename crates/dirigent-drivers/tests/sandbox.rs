#![allow(clippy::unwrap_used, clippy::expect_used)]
//! CAT-10 acceptance tests. Everything runs against an in-memory engine; no test reaches a Docker or Podman daemon.

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dirigent_drivers::sandbox::{
    Clock, ContainerSpec, ContainerState, Endpoint, Engine, Listed, Mounts, SandboxConfig, SandboxError,
    SandboxManager, build_spec, validate_endpoint, validate_mount,
};
use futures::future::BoxFuture;

/// A clock the test moves by hand. Clones share the same time, so the test keeps a handle after the manager owns one.
#[derive(Clone)]
struct FakeClock(Arc<Mutex<Instant>>);

impl FakeClock {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }
    fn advance(&self, by: Duration) {
        let mut t = self.0.lock().unwrap();
        *t += by;
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        *self.0.lock().unwrap()
    }
}

#[derive(Default)]
struct State {
    /// Containers: (listing, spec used to create it).
    containers: Vec<(Listed, Option<ContainerSpec>)>,
    /// Every engine call, in order, as `op name`.
    calls: Vec<String>,
    /// Makes the next create fail with this stderr.
    fail_create: Option<String>,
}

/// In-memory engine: records calls and keeps containers in a table. Clones share the same state.
#[derive(Default, Clone)]
struct FakeEngine(Arc<Mutex<State>>);

impl FakeEngine {
    fn calls(&self) -> Vec<String> {
        self.0.lock().unwrap().calls.clone()
    }
    fn count(&self, op: &str) -> usize {
        self.calls().iter().filter(|c| c.starts_with(op)).count()
    }
    fn set_state(&self, name: &str, state: ContainerState) {
        let mut s = self.0.lock().unwrap();
        if let Some((l, _)) = s.containers.iter_mut().find(|(l, _)| l.name == name) {
            l.state = state;
        }
    }
    fn names(&self) -> Vec<String> {
        self.0.lock().unwrap().containers.iter().map(|(l, _)| l.name.clone()).collect()
    }
    fn last_spec(&self) -> Option<ContainerSpec> {
        self.0.lock().unwrap().containers.last().and_then(|(_, s)| s.clone())
    }
}

impl Engine for FakeEngine {
    fn list(&self, instance: &str) -> BoxFuture<'_, Result<Vec<Listed>, SandboxError>> {
        let instance = instance.to_owned();
        Box::pin(async move {
            let mut s = self.0.lock().unwrap();
            s.calls.push("list".to_owned());
            Ok(s.containers
                .iter()
                .map(|(l, _)| l.clone())
                .filter(|l| l.workspace.starts_with('/') && l.name.contains(&instance))
                .collect())
        })
    }

    fn create(&self, spec: ContainerSpec) -> BoxFuture<'_, Result<(), SandboxError>> {
        Box::pin(async move {
            let mut s = self.0.lock().unwrap();
            s.calls.push(format!("create {}", spec.name));
            if let Some(stderr) = s.fail_create.take() {
                return Err(SandboxError::Create { stderr });
            }
            let workspace = spec.labels.get("dirigent.workspace").cloned().unwrap_or_default();
            let listed = Listed { name: spec.name.clone(), workspace, state: ContainerState::Created };
            s.containers.push((listed, Some(spec)));
            Ok(())
        })
    }

    fn start(&self, name: &str) -> BoxFuture<'_, Result<(), SandboxError>> {
        let name = name.to_owned();
        Box::pin(async move {
            let mut s = self.0.lock().unwrap();
            s.calls.push(format!("start {name}"));
            if let Some((l, _)) = s.containers.iter_mut().find(|(l, _)| l.name == name) {
                l.state = ContainerState::Running;
            }
            Ok(())
        })
    }

    fn stop(&self, name: &str) -> BoxFuture<'_, Result<(), SandboxError>> {
        let name = name.to_owned();
        Box::pin(async move {
            let mut s = self.0.lock().unwrap();
            s.calls.push(format!("stop {name}"));
            if let Some((l, _)) = s.containers.iter_mut().find(|(l, _)| l.name == name) {
                l.state = ContainerState::Exited;
            }
            Ok(())
        })
    }

    fn remove(&self, name: &str) -> BoxFuture<'_, Result<(), SandboxError>> {
        let name = name.to_owned();
        Box::pin(async move {
            let mut s = self.0.lock().unwrap();
            s.calls.push(format!("remove {name}"));
            s.containers.retain(|(l, _)| l.name != name);
            Ok(())
        })
    }
}

fn cfg() -> SandboxConfig {
    SandboxConfig::new("unix:///run/user/1000/podman/podman.sock", "dirigent-agent:1")
}

/// A fresh temp workspace and a data directory that is not inside it.
fn dirs() -> (tempfile::TempDir, PathBuf, tempfile::TempDir) {
    let ws = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let ws_path = ws.path().canonicalize().unwrap();
    (ws, ws_path, data)
}

fn manager(engine: &FakeEngine, clock: &FakeClock, data: &Path) -> SandboxManager<FakeEngine, FakeClock> {
    SandboxManager::new(cfg(), "inst1", data.to_path_buf(), engine.clone(), clock.clone()).unwrap()
}

// Test 1: endpoints.
#[test]
fn endpoints_accept_podman_tcp_and_ssh_and_refuse_host_sockets() {
    let ok = |ep: &str| SandboxConfig::new(ep, "img");
    assert!(matches!(
        validate_endpoint(&ok("unix:///run/user/1000/podman/podman.sock")),
        Ok(Endpoint::Unix(_))
    ));
    assert!(matches!(
        validate_endpoint(&{
            let mut c = ok("tcp://127.0.0.1:2375");
            c.allow_plain_tcp = true;
            c
        }),
        Ok(Endpoint::Tcp { .. })
    ));
    assert!(matches!(validate_endpoint(&ok("ssh://u@h")), Ok(Endpoint::Ssh(_))));

    for refused in ["unix:///var/run/docker.sock", "unix:///run/docker.sock", "unix:///tmp/x/docker.sock"] {
        assert!(validate_endpoint(&ok(refused)).is_err(), "{refused} must be refused");
    }
    assert!(validate_endpoint(&ok("tcp://evil:2375")).is_err(), "plain tcp without TLS must be refused");
    assert!(validate_endpoint(&ok("http://x")).is_err());
}

#[test]
fn endpoint_symlink_to_host_socket_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("engine.sock");
    symlink("/var/run/docker.sock", &link).unwrap();
    let cfg = SandboxConfig::new(format!("unix://{}", link.display()), "img");
    assert!(validate_endpoint(&cfg).is_err());
    let mut allowed = cfg;
    allowed.allow_host_socket_override = true;
    assert!(validate_endpoint(&allowed).is_ok(), "explicit override accepts it");
}

// Test 2: mounts.
#[test]
fn mounts_refuse_system_paths_data_dir_and_socket_holders() {
    let (_ws, ws_path, data) = dirs();
    let data_path = data.path().canonicalize().unwrap();
    for bad in ["/", "/proc", "/sys", "/dev", "/etc", "/run", "/var/run"] {
        assert!(validate_mount(Path::new(bad), &data_path).is_err(), "{bad} must be refused");
    }
    assert!(validate_mount(&data_path, &data_path).is_err(), "data dir refused");
    let parent = data_path.parent().unwrap().to_path_buf();
    assert!(validate_mount(&parent, &data_path).is_err(), "parent of data dir refused");

    let _listener = UnixListener::bind(ws_path.join("agent.sock")).unwrap();
    assert!(validate_mount(&ws_path, &data_path).is_err(), "directory holding a unix socket refused");

    let etc_link = ws_path.join("etc-link");
    symlink("/etc", &etc_link).unwrap();
    assert!(validate_mount(&etc_link, &data_path).is_err(), "symlink to /etc refused");
}

#[test]
fn mounts_accept_a_plain_workspace() {
    let (_ws, ws_path, data) = dirs();
    fs::write(ws_path.join("file.txt"), "x").unwrap();
    assert!(validate_mount(&ws_path, &data.path().canonicalize().unwrap()).is_ok());
}

// Test 3: container spec golden.
#[test]
fn spec_has_the_hardened_shape() {
    let (_ws, ws_path, _data) = dirs();
    let mut c = cfg();
    c.podman = true;
    let mounts = Mounts { workspace: ws_path.clone(), install_roots: vec![PathBuf::from("/opt/agents/x")] };
    let spec = build_spec(&c, "dirigent-inst1-abc", "inst1", &mounts).unwrap();
    let ws = ws_path.display().to_string();
    assert!(spec.init);
    assert_eq!(spec.cap_drop, vec!["ALL".to_owned()]);
    assert_eq!(spec.security_opt, vec!["no-new-privileges".to_owned()]);
    assert!(spec.read_only);
    assert_eq!(spec.tmpfs, vec!["/tmp".to_owned()]);
    assert_eq!(spec.network, "bridge");
    assert!(!spec.privileged);
    assert_eq!(spec.userns.as_deref(), Some("keep-id"));
    assert_eq!(spec.workdir, ws);
    assert_eq!(spec.binds, vec![format!("{ws}:{ws}:rw"), "/opt/agents/x:/opt/agents/x:ro".to_owned()]);
    assert!(spec.binds.iter().all(|b| !b.contains("docker.sock")));
    assert_eq!(spec.labels.get("dirigent.instance").map(String::as_str), Some("inst1"));
    assert_eq!(spec.memory_bytes, c.memory_bytes);
    assert_eq!(spec.pids_limit, c.pids_limit);
}

#[test]
fn spec_refuses_host_network() {
    let (_ws, ws_path, _data) = dirs();
    let mut c = cfg();
    c.network = "host".to_owned();
    let mounts = Mounts { workspace: ws_path, install_roots: vec![] };
    assert!(build_spec(&c, "n", "inst1", &mounts).is_err());
}

// Test 5: ensure creates once per workspace.
#[tokio::test]
async fn ensure_creates_once_per_workspace() {
    let (_ws, ws_path, data) = dirs();
    let (engine, clock) = (FakeEngine::default(), FakeClock::new());
    let m = manager(&engine, &clock, data.path());
    let n1 = m.ensure(&ws_path, &[]).await.unwrap();
    let n2 = m.ensure(&ws_path, &[]).await.unwrap();
    assert_eq!(n1, n2);
    assert_eq!(engine.count("create"), 1, "second ensure must not create again");
    assert_eq!(engine.count("start"), 1);

    let (_ws2, ws2, _d2) = dirs();
    let n3 = m.ensure(&ws2, &[]).await.unwrap();
    assert_ne!(n1, n3, "another workspace gets another container");
    assert_eq!(engine.count("create"), 2);
}

// Test 6: exited container recreated once; failing create reports stderr.
#[tokio::test]
async fn exited_container_is_recreated_and_create_errors_surface() {
    let (_ws, ws_path, data) = dirs();
    let (engine, clock) = (FakeEngine::default(), FakeClock::new());
    let m = manager(&engine, &clock, data.path());
    let name = m.ensure(&ws_path, &[]).await.unwrap();
    engine.set_state(&name, ContainerState::Exited);
    m.ensure(&ws_path, &[]).await.unwrap();
    assert_eq!(engine.count("create"), 2, "exited container is recreated");
    assert_eq!(engine.names().len(), 1);

    let (_ws3, ws3, _d3) = dirs();
    engine.0.lock().unwrap().fail_create = Some("no such image".to_owned());
    let err = m.ensure(&ws3, &[]).await.unwrap_err();
    assert_eq!(err, SandboxError::Create { stderr: "no such image".to_owned() });
}

// Test 7: idle reaping with an injected clock; busy containers spared; sweep only this instance.
#[tokio::test]
async fn reap_idle_respects_busy_and_clock_and_sweep_is_instance_scoped() {
    let (_ws, ws_path, data) = dirs();
    let (engine, clock) = (FakeEngine::default(), FakeClock::new());
    let m = manager(&engine, &clock, data.path());
    m.ensure(&ws_path, &[]).await.unwrap();
    m.set_busy(&ws_path, true).unwrap();
    clock.advance(Duration::from_hours(1));
    assert!(m.reap_idle().await.unwrap().is_empty(), "busy container is spared");
    m.set_busy(&ws_path, false).unwrap();
    clock.advance(Duration::from_mins(10));
    assert!(m.reap_idle().await.unwrap().is_empty(), "idle for less than idle_minutes");
    clock.advance(Duration::from_mins(25));
    assert_eq!(m.reap_idle().await.unwrap().len(), 1, "idle past idle_minutes is reaped");
    assert_eq!(engine.names(), Vec::<String>::new());
    assert!(engine.calls().iter().any(|c| c.starts_with("stop ")));

    // Sweep: a container of another instance is left alone.
    engine.0.lock().unwrap().containers.push((
        Listed {
            name: "dirigent-other-deadbeef".into(),
            workspace: "/nowhere".into(),
            state: ContainerState::Running,
        },
        None,
    ));
    let (_ws4, ws4, _d4) = dirs();
    m.ensure(&ws4, &[]).await.unwrap();
    let live: HashSet<PathBuf> = HashSet::new();
    let swept = m.sweep_orphans(&live).await.unwrap();
    assert_eq!(swept.len(), 1, "only this instance's container is swept");
    assert!(engine.names().iter().any(|n| n == "dirigent-other-deadbeef"));
}

// Test 8: check reports the mount rule with a fix text.
#[test]
fn check_passes_for_workspace_and_fails_with_fix_for_refused_path() {
    let (_ws, ws_path, data) = dirs();
    let (engine, clock) = (FakeEngine::default(), FakeClock::new());
    let m = manager(&engine, &clock, data.path());
    let ok = m.check(&ws_path);
    assert!(ok.iter().all(|i| i.ok));
    let bad = m.check(Path::new("/etc"));
    assert!(bad.iter().any(|i| !i.ok && i.fix.is_some()));
}

// Test 4: the spec the manager hands to the engine carries the workspace mount and never a socket.
#[tokio::test]
async fn ensure_passes_hardened_spec_to_engine() {
    let (_ws, ws_path, data) = dirs();
    let (engine, clock) = (FakeEngine::default(), FakeClock::new());
    let m = manager(&engine, &clock, data.path());
    m.ensure(&ws_path, &[]).await.unwrap();
    let spec = engine.last_spec().expect("create received a spec");
    assert!(!spec.privileged && spec.read_only);
    assert!(spec.binds.iter().all(|b| !b.contains("sock")));
}
