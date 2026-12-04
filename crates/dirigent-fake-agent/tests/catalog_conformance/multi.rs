//! A fixture for several catalog entries at once: one server, one set of programs, and any number of
//! environments (data directories) that install from it. The CLI tests use it to run `agents` commands over the
//! whole catalog, with the fixture server up and then down.
#![allow(dead_code, clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, missing_docs)]

use std::fmt::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dirigent_acp::AcpProbe;
use dirigent_catalog::testkit::{FixtureServer, Route};
use dirigent_catalog::{
    Catalog, DownloadPolicy, Downloader, InstallEnv, Installer, Mirror, NoSecrets, Preflight, Resolver,
    RuntimeMode, Runtimes,
};
use dirigent_server::cli::agents::AgentsEnv;
use dirigent_types::{AgentSpec, AgentState};
use serde_json::json;

use crate::support::{
    FAKE_INTEGRITY, FIXTURE_ORIGIN, NODE_VERSION, UNUSED_NPM, builtin_value, host_key, launcher_text,
    native_and_system_programs, node_archive, npm_identity, patch_install, sha256_hex,
};

/// Specs patched to fixtures, the routes that serve them and the programs they launch.
pub struct Fixture {
    pub _tmp: tempfile::TempDir,
    pub root: PathBuf,
    pub bin_dir: PathBuf,
    pub specs: Vec<AgentSpec>,
    routes: Vec<(String, Route)>,
    node: Vec<u8>,
}

/// Builds the fixture for `ids`; every id in `corrupt` pins a wrong sha256 for its downloads.
pub fn fixture(ids: &[&str], corrupt: &[&str]) -> Fixture {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().to_path_buf();
    let bin_dir = root.join("bin");
    std::fs::create_dir_all(&bin_dir).expect("bin dir");
    let fake = PathBuf::from(env!("CARGO_BIN_EXE_dirigent-fake-agent"));
    let scenario = root.join("scenario.json");
    std::fs::write(&scenario, crate::support::scenario_text(false, &root.join("signed-in")))
        .expect("scenario");
    let launcher = root.join("launcher.sh");
    std::fs::write(&launcher, launcher_text(&fake, &scenario)).expect("launcher");
    let node = node_archive(UNUSED_NPM);
    let mut routes: Vec<(String, Route)> =
        vec![("/runtime/node.tar.gz".to_owned(), Route::Body(node.clone()))];
    let mut specs = Vec::new();
    for id in ids {
        for name in native_and_system_programs(id) {
            let path = bin_dir.join(name);
            std::fs::write(&path, launcher_text(&fake, &scenario)).expect("native program");
            set_mode(&path);
        }
        let mut value = builtin_value(id);
        patch_install(&mut value, id, &launcher, &mut routes, corrupt.contains(id));
        specs.push(serde_json::from_value(value).expect("patched spec parses"));
    }
    let fixture = Fixture { _tmp: tmp, root, bin_dir, specs, routes, node };
    write_npm(&fixture, &launcher);
    fixture
}

fn set_mode(path: &Path) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("mode");
}

/// One fake npm for every npm entry: it creates the lock entry and the bin of each known package that the
/// project's `package.json` asks for.
fn write_npm(fixture: &Fixture, launcher: &Path) {
    let dir = fixture.root.join("fake-npm");
    std::fs::create_dir_all(&dir).expect("npm dir");
    let mut body = String::from("#!/bin/sh\nif [ \"$1\" = install ]; then\n  sep=''\n");
    body.push_str("  mkdir -p node_modules/.bin\n  printf '%s' '{\"lockfileVersion\":3,\"packages\":{' > package-lock.json\n");
    for spec in &fixture.specs {
        let (pkg, ver, bin) = npm_identity(spec);
        if pkg.is_empty() {
            continue;
        }
        let _ = write!(
            body,
            "  if grep -qF '\"{pkg}\":' package.json; then\n    mkdir -p 'node_modules/{pkg}'\n    cp '{l}' 'node_modules/.bin/{bin}'\n    chmod 755 'node_modules/.bin/{bin}'\n    printf '%s' \"$sep\" >> package-lock.json\n    printf '%s' '\"node_modules/{pkg}\":{{\"version\":\"{ver}\",\"integrity\":\"{FAKE_INTEGRITY}\"}}' >> package-lock.json\n    sep=,\n  fi\n",
            l = launcher.display()
        );
    }
    body.push_str("  printf '%s' '}}' >> package-lock.json\nfi\nexit 0\n");
    let npm = dir.join("npm");
    std::fs::write(&npm, body).expect("npm script");
    set_mode(&npm);
}

impl Fixture {
    /// Starts the fixture server serving every artifact.
    pub async fn serve(&self) -> FixtureServer {
        FixtureServer::start(self.routes.clone()).await.expect("fixture server")
    }

    /// An environment over a fresh data directory `name`. Downloads go to `mirror` (a server base URL, which may
    /// be dead) and `seeds` are read before the network.
    pub fn env(&self, name: &str, mirror: &str, seeds: Vec<PathBuf>) -> (AgentsEnv, PathBuf) {
        let data = self.root.join(name);
        let home = self.root.join("home");
        std::fs::create_dir_all(&data).expect("data dir");
        let node_line = json!({ "kind": "runtime", "id": "node", "version": NODE_VERSION, "targets": {
            host_key(): { "url": format!("{FIXTURE_ORIGIN}/runtime/node.tar.gz"), "sha256": sha256_hex(&self.node),
                "format": "tar.gz", "cmd": "node-v24/bin/node", "bin_dir": "node-v24/bin" } } });
        let runtime_catalog = Arc::new(Catalog::from_jsonl(&node_line.to_string()).expect("runtime catalog"));
        let policy = DownloadPolicy { allow_insecure_loopback: true, ..DownloadPolicy::default() };
        let mirror =
            Mirror { rewrites: vec![(FIXTURE_ORIGIN.to_owned(), mirror.to_owned())], allow_http: true };
        let downloader = Arc::new(Downloader::new(data.join("cache"), policy, mirror, seeds.clone()));
        let runtimes = Arc::new(Runtimes::new(
            data.join("runtimes"),
            runtime_catalog.clone(),
            downloader.clone(),
            RuntimeMode::Managed,
        ));
        let env = InstallEnv {
            data_dir: data.clone(),
            registry: "http://127.0.0.1:9".to_owned(),
            runtimes: runtimes.clone(),
            npm_program: Some(self.root.join("fake-npm").join("npm")),
            home: Some(home.clone()),
        };
        let resolver =
            Arc::new(Resolver::new().with_home(home).with_search_path(self.bin_dir.clone().into_os_string()));
        let installer = Arc::new(Installer::new(env, resolver.clone(), seeds));
        let preflight = Arc::new(
            Preflight::new(installer.clone(), resolver.clone(), runtimes, Arc::new(AcpProbe))
                .with_search_path(self.bin_dir.clone().into_os_string()),
        );
        let state: AgentState = serde_json::from_value(json!({ "enabled": true })).expect("state");
        let entries = self.specs.iter().map(|s| (s.clone(), state.clone())).collect();
        let agents = AgentsEnv {
            entries,
            installer,
            resolver,
            preflight,
            downloader,
            runtime_catalog,
            secrets: Arc::new(NoSecrets),
        };
        (agents, data)
    }
}
