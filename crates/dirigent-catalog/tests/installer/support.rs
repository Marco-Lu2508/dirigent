//! Shared rig of the installer tests: a data directory, a fixture server, a managed Node stub, fake npm.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dirigent_catalog::testkit::{Entry, FakeNpm, FixtureServer, Route, build_tar_gz};
use dirigent_catalog::{
    Catalog, DownloadPolicy, Downloader, InstallEnv, Installer, Mirror, PlatformKey, Resolver, RuntimeMode,
    Runtimes,
};
use dirigent_types::catalog::AgentSpec;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const NODE_VERSION: &str = "24.22.3";
pub const FAKE_INTEGRITY: &str = "sha512-fakeintegrity==";

pub fn sha256_hex(data: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(data).iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

pub fn host_key() -> String {
    PlatformKey::host().expect("host key").as_str().to_owned()
}

/// A one-file archive: `agent-<version>/bin/agent` prints its version.
pub fn agent_archive(version: &str) -> Vec<u8> {
    let dir = format!("agent-{version}");
    build_tar_gz(&[
        Entry::Dir { name: dir.clone() },
        Entry::Dir { name: format!("{dir}/bin") },
        Entry::File {
            name: format!("{dir}/bin/agent"),
            data: format!("#!/bin/sh\necho agent {version}\n").into_bytes(),
            mode: 0o755,
        },
    ])
}

/// The binary install method for `agent_archive(version)` served at `/agent-<version>.tar.gz`.
pub fn binary_method(base: &str, version: &str) -> Value {
    let bytes = agent_archive(version);
    json!({ "method": "binary", "version": version, "targets": { host_key(): {
        "url": format!("{base}/agent-{version}.tar.gz"), "sha256": sha256_hex(&bytes), "format": "tar.gz",
        "cmd": format!("agent-{version}/bin/agent"), "args": ["--acp"] } } })
}

pub fn npm_method(version: &str) -> Value {
    json!({ "method": "npm", "package": "fake-agent", "version": version, "integrity": FAKE_INTEGRITY,
        "bin": "fake-acp", "node": ">=22" })
}

#[allow(clippy::needless_pass_by_value)]
pub fn spec(id: &str, install: Vec<Value>, launch: &Value, system: Option<Value>) -> AgentSpec {
    let mut value = json!({ "id": id, "name": id, "protocol": "acp", "source": "builtin",
        "links": { "docs": "https://example.invalid/docs" }, "trust": "community",
        "install": install, "launch": launch });
    if let Some(system) = system {
        value["system"] = system;
    }
    serde_json::from_value(value).expect("spec parses")
}

pub struct Rig {
    pub _tmp: tempfile::TempDir,
    pub data: PathBuf,
    pub server: FixtureServer,
    pub installer: Installer,
    pub npm_log: PathBuf,
}

/// Serves the Node stub and `extra` routes; `seeds` are read-only download directories.
pub async fn rig(extra: Vec<(String, Route)>, seeds: Vec<PathBuf>, resolver: Resolver) -> Rig {
    rig_with(extra, seeds, resolver, Scripts::default()).await
}

/// Replacement programs for the fake npm and the fake uv (which the managed uv runtime archive carries).
#[derive(Default)]
pub struct Scripts {
    pub npm: Option<String>,
    pub uv: Option<String>,
}

pub async fn rig_with(
    extra: Vec<(String, Route)>,
    seeds: Vec<PathBuf>,
    resolver: Resolver,
    scripts: Scripts,
) -> Rig {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    let node = build_tar_gz(&[
        Entry::Dir { name: "node-v24".to_owned() },
        Entry::Dir { name: "node-v24/bin".to_owned() },
        Entry::File {
            name: "node-v24/bin/node".to_owned(),
            data: format!("#!/bin/sh\necho v{NODE_VERSION}\n").into_bytes(),
            mode: 0o755,
        },
    ]);
    let mut routes = vec![("/node.tar.gz".to_owned(), Route::Body(node.clone()))];
    let uv = scripts.uv.as_ref().map(|script| {
        build_tar_gz(&[
            Entry::Dir { name: "uv-x".to_owned() },
            Entry::File { name: "uv-x/uv".to_owned(), data: script.clone().into_bytes(), mode: 0o755 },
        ])
    });
    if let Some(uv) = &uv {
        routes.push(("/uv.tar.gz".to_owned(), Route::Body(uv.clone())));
    }
    routes.extend(extra);
    let server = FixtureServer::start(routes).await.expect("fixture server");
    let targets: BTreeMap<String, Value> = BTreeMap::from([(
        host_key(),
        json!({ "url": format!("{}/node.tar.gz", server.base()), "sha256": sha256_hex(&node),
            "format": "tar.gz", "cmd": "node-v24/bin/node", "bin_dir": "node-v24/bin" }),
    )]);
    let line = json!({ "kind": "runtime", "id": "node", "version": NODE_VERSION, "targets": targets });
    let mut lines = line.to_string();
    if let Some(uv) = &uv {
        let uv_targets = BTreeMap::from([(
            host_key(),
            json!({ "url": format!("{}/uv.tar.gz", server.base()), "sha256": sha256_hex(uv),
                "format": "tar.gz", "cmd": "uv-x/uv", "bin_dir": "uv-x" }),
        )]);
        let uv_line = json!({ "kind": "runtime", "id": "uv", "version": "0.13.10", "targets": uv_targets });
        lines = format!("{lines}\n{uv_line}");
    }
    let catalog = Arc::new(Catalog::from_jsonl(&lines).expect("runtime line"));
    let policy = DownloadPolicy { allow_insecure_loopback: true, ..DownloadPolicy::default() };
    let mirror = Mirror { rewrites: Vec::new(), allow_http: true };
    let downloader = Arc::new(Downloader::new(data.join("cache"), policy, mirror, seeds.clone()));
    let runtimes = Arc::new(Runtimes::new(data.join("runtimes"), catalog, downloader, RuntimeMode::Managed));
    let npm_log = data.join("npm.log");
    let npm = FakeNpm {
        package: "fake-agent".into(),
        version: "1.2.3".into(),
        bin: "fake-acp".into(),
        integrity: FAKE_INTEGRITY.into(),
        create_bin: true,
        log: npm_log.clone(),
    }
    .write(&data.join("fakebin"))
    .expect("fake npm");
    if let Some(script) = &scripts.npm {
        std::fs::write(&npm, script).expect("npm override");
    }
    let env = InstallEnv {
        data_dir: data.clone(),
        registry: "http://127.0.0.1:9".to_owned(),
        runtimes,
        npm_program: Some(npm),
        home: None,
    };
    let installer = Installer::new(env, Arc::new(resolver), seeds);
    Rig { _tmp: tmp, data, server, installer, npm_log }
}

/// The agent directory of `id` below the rig's data directory.
pub fn agent_dir(rig: &Rig, id: &str) -> PathBuf {
    rig.data.join("agents").join(id)
}

pub fn exists(path: &Path) -> bool {
    path.exists()
}
