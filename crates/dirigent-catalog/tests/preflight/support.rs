//! Shared rig of the preflight tests: a temporary data directory, system-install fixtures and a scripted probe.
//! No network, no real agent binaries: every program is a shell script written by the test.
#![allow(dead_code)]

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use dirigent_acp::{AcpError, AgentCommand, ProbeOptions, ProbeReport};
use dirigent_catalog::{
    Catalog, DownloadPolicy, Downloader, InstallEnv, Installer, Mirror, PlatformKey, Preflight, ProbeRunner,
    Resolver, RuntimeMode, Runtimes,
};
use dirigent_types::catalog::{AgentSpec, AgentState, AgentStatus, AuthMethodView, CheckItem, CheckStatus};
use futures::future::BoxFuture;
use serde_json::{Value, json};

/// This host's platform key, or `None` on a platform the catalog does not know.
pub fn host() -> Option<String> {
    PlatformKey::host().map(|p| p.as_str().to_owned())
}

/// Writes `body` to `path` as an executable shell script.
pub fn write_exec(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("parent dir");
    }
    std::fs::write(path, body).expect("write script");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}

pub fn state() -> AgentState {
    serde_json::from_value(json!({ "enabled": true })).expect("state")
}

/// An entry with the given fields over a minimal valid base. `extra` keys replace the base keys.
pub fn spec(id: &str, extra: &Value) -> AgentSpec {
    let mut value = json!({
        "id": id, "name": id, "protocol": "acp", "source": "builtin",
        "links": { "docs": "https://example.invalid/docs" }, "trust": "community",
        "launch": { "args": [] }
    });
    if let (Some(base), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
        for (k, v) in extra {
            base.insert(k.clone(), v.clone());
        }
    }
    serde_json::from_value(value).expect("spec parses")
}

/// A binary install method for this host only, with no checksum: the entry is runnable here and never downloaded.
pub fn host_binary() -> Value {
    let key = host().expect("known host");
    json!([{ "method": "binary", "version": "1.0.0", "targets": { key: {
        "url": "https://example.invalid/agent.tar.gz", "format": "tar.gz", "cmd": "agent" } } }])
}

/// The data directory, the search path and the managers the checks use. `bin` is the first search-path entry.
pub struct Rig {
    pub _tmp: tempfile::TempDir,
    pub bin: PathBuf,
    pub path: OsString,
    pub installer: Arc<Installer>,
    pub resolver: Arc<Resolver>,
    pub runtimes: Arc<Runtimes>,
}

/// A rig whose search path holds only `bin/` (plus `extra` directories).
pub fn rig(extra: &[PathBuf]) -> Rig {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().to_path_buf();
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    let mut dirs = vec![bin.clone()];
    dirs.extend(extra.iter().cloned());
    let path = std::env::join_paths(dirs).expect("join paths");
    let catalog = Arc::new(Catalog::from_jsonl("").expect("empty catalog"));
    let policy = DownloadPolicy::default();
    let mirror = Mirror { rewrites: Vec::new(), allow_http: false };
    let downloader = Arc::new(Downloader::new(root.join("cache"), policy, mirror, Vec::new()));
    let runtimes = Arc::new(
        Runtimes::new(root.join("runtimes"), catalog, downloader, RuntimeMode::System)
            .with_system_path(path.clone()),
    );
    let env = InstallEnv {
        data_dir: root.join("data"),
        registry: "http://127.0.0.1:9".to_owned(),
        runtimes: runtimes.clone(),
        npm_program: None,
        home: None,
    };
    let resolver = Arc::new(Resolver::new().with_search_path(path.clone()));
    let installer = Arc::new(Installer::new(env, resolver.clone(), Vec::new()));
    Rig { _tmp: tmp, bin, path, installer, resolver, runtimes }
}

/// A preflight over `rig` that searches the rig's `PATH` for system programs and hints.
pub fn preflight(rig: &Rig, probe: Arc<dyn ProbeRunner>) -> Preflight {
    Preflight::new(rig.installer.clone(), rig.resolver.clone(), rig.runtimes.clone(), probe)
        .with_search_path(rig.path.clone())
}

/// An entry that is a user-managed install: a program `cmd` in `rig.bin` that the test writes with `body`.
pub fn system_agent(rig: &Rig, id: &str, cmd: &str, body: &str) -> AgentSpec {
    write_exec(&rig.bin.join(cmd), body);
    spec(id, &json!({ "system": { "cmd": cmd } }))
}

/// A probe that returns one scripted answer, then fails if asked again.
pub struct Scripted(pub Mutex<Option<Result<ProbeReport, AcpError>>>);

impl Scripted {
    pub fn answer(result: Result<ProbeReport, AcpError>) -> Arc<Self> {
        Arc::new(Self(Mutex::new(Some(result))))
    }
}

impl ProbeRunner for Scripted {
    fn probe(
        &self,
        _cmd: AgentCommand,
        _cwd: PathBuf,
        _opts: ProbeOptions,
    ) -> BoxFuture<'_, Result<ProbeReport, AcpError>> {
        let answer = self
            .0
            .lock()
            .expect("lock")
            .take()
            .unwrap_or_else(|| Err(AcpError::Protocol("no script".into())));
        Box::pin(async move { answer })
    }
}

/// A report of an agent that announced `methods` and reported `auth_required`.
pub fn report(auth_required: bool, methods: Vec<AuthMethodView>) -> ProbeReport {
    ProbeReport {
        agent_name: Some("agent".into()),
        agent_version: Some("1.0.0".into()),
        auth_methods: methods,
        can_logout: false,
        controls: None,
        auth_required,
        stderr_tail: String::new(),
    }
}

pub fn method(id: &str, terminal: bool) -> AuthMethodView {
    AuthMethodView { id: id.into(), name: id.into(), description: None, terminal }
}

/// The check with this id, if the status has one.
pub fn check<'a>(status: &'a AgentStatus, id: &str) -> Option<&'a CheckItem> {
    status.checks.iter().find(|c| c.id == id)
}

/// Every failing check of the status.
pub fn failures(status: &AgentStatus) -> Vec<&CheckItem> {
    status.checks.iter().filter(|c| c.status == CheckStatus::Fail).collect()
}
