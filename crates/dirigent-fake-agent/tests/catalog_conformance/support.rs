//! Conformance rig: turns one built-in catalog entry into a local install whose artifact is a fixture.
//!
//! The spec is patched in memory: artifact URLs point at a loopback fixture server, and digests and integrity values
//! match the fixture bytes. Every program the entry launches is the fake agent binary, so no real agent, network or
//! model is involved. The fixture only replaces artifacts; the install, resolve, preflight and driver code is real.
#![allow(dead_code, clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, missing_docs)]

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dirigent_acp::AcpProbe;
use dirigent_catalog::testkit::{Entry, FixtureServer, Route, build_tar_gz};
use dirigent_catalog::{
    Catalog, DownloadPolicy, Downloader, InstallEnv, Installer, Mirror, PlatformKey, Preflight, Resolver,
    RuntimeMode, Runtimes,
};
use dirigent_types::catalog::AgentSpec;
use dirigent_types::ids::AgentId;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Node version the fixture runtime claims; it satisfies every built-in `node` range.
pub const NODE_VERSION: &str = "24.22.3";
/// Integrity written into the fixture lockfile for npm entries.
pub const FAKE_INTEGRITY: &str = "sha512-conformance-fixture==";

pub fn sha256_hex(data: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(data).iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

pub fn host_key() -> String {
    PlatformKey::host().expect("host platform").as_str().to_owned()
}

/// A running fixture for one catalog entry. Dropping it stops the fixture server.
pub struct Rig {
    pub _tmp: tempfile::TempDir,
    pub data: PathBuf,
    pub bin_dir: PathBuf,
    pub server: FixtureServer,
    pub installer: Arc<Installer>,
    pub resolver: Arc<Resolver>,
    pub runtimes: Arc<Runtimes>,
    pub spec: AgentSpec,
    pub state_file: PathBuf,
}

/// The launcher every fixture program runs: the fake agent with a scenario file.
pub fn launcher_text(fake: &Path, scenario: &Path) -> String {
    format!("#!/bin/sh\nexec '{}' --script '{}' \"$@\"\n", fake.display(), scenario.display())
}

/// The built-in spec of `id`, as JSON, for patching.
pub fn builtin_value(id: &str) -> Value {
    let spec = Catalog::builtin().get(&AgentId::new(id)).unwrap_or_else(|| panic!("no built-in entry {id}"));
    serde_json::to_value(spec).expect("spec serialises")
}

/// Builds the fixture rig for `id`. `auth_required` makes the fake agent demand sign-in.
pub async fn rig(id: &str, auth_required: bool) -> Rig {
    rig_with(id, auth_required, false).await
}

/// Like [`rig`]; `corrupt_checksum` pins a wrong sha256 for every downloaded artifact of the entry.
pub async fn rig_with(id: &str, auth_required: bool, corrupt_checksum: bool) -> Rig {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().to_path_buf();
    let data = root.join("data");
    let bin_dir = root.join("bin");
    std::fs::create_dir_all(&data).expect("data dir");
    std::fs::create_dir_all(&bin_dir).expect("bin dir");
    let fake = PathBuf::from(env!("CARGO_BIN_EXE_dirigent-fake-agent"));
    let scenario = root.join("scenario.json");
    let state_file = root.join("signed-in");
    std::fs::write(&scenario, scenario_text(auth_required, &state_file)).expect("scenario");
    let launcher = root.join("launcher.sh");
    std::fs::write(&launcher, launcher_text(&fake, &scenario)).expect("launcher");
    // Programs the entry must find on the search path: its system command and any `requires_native` command.
    for name in native_and_system_programs(id) {
        let path = bin_dir.join(name);
        std::fs::write(&path, launcher_text(&fake, &scenario)).expect("native program");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("native mode");
    }

    // Artifact URLs keep a fixed fake origin; the mirror rewrites it to the loopback server below.
    let mut routes: Vec<(String, Route)> = Vec::new();
    let mut spec_value = builtin_value(id);
    patch_install(&mut spec_value, id, &launcher, &mut routes, corrupt_checksum);
    let spec: AgentSpec = serde_json::from_value(spec_value).expect("patched spec parses");
    // The Node runtime's `npm-cli.js` is the fake npm itself, and `bin/npm` links to it, as in the real runtime. The
    // install therefore runs the extracted npm through the symlink, so a dropped file mode fails it.
    let node = node_archive(&npm_script(&spec, &launcher));
    routes.push(("/runtime/node.tar.gz".to_owned(), Route::Body(node.clone())));
    let server = FixtureServer::start(routes).await.expect("fixture server");
    let node_line = json!({ "kind": "runtime", "id": "node", "version": NODE_VERSION, "targets": {
        host_key(): { "url": format!("{FIXTURE_ORIGIN}/runtime/node.tar.gz"), "sha256": sha256_hex(&node),
            "format": "tar.gz", "cmd": "node-v24/bin/node", "bin_dir": "node-v24/bin" } } });
    let catalog = Arc::new(Catalog::from_jsonl(&node_line.to_string()).expect("runtime catalog"));
    let policy = DownloadPolicy { allow_insecure_loopback: true, ..DownloadPolicy::default() };
    let mirror = Mirror { rewrites: vec![(FIXTURE_ORIGIN.to_owned(), server.base())], allow_http: true };
    let downloader = Arc::new(Downloader::new(data.join("cache"), policy, mirror, Vec::new()));
    let runtimes = Arc::new(Runtimes::new(data.join("runtimes"), catalog, downloader, RuntimeMode::Managed));
    let env = InstallEnv {
        data_dir: data.clone(),
        registry: "http://127.0.0.1:9".to_owned(),
        runtimes: runtimes.clone(),
        npm_program: None,
        home: Some(root.join("home")),
    };
    let resolver = Arc::new(
        Resolver::new().with_home(root.join("home")).with_search_path(bin_dir.clone().into_os_string()),
    );
    let installer = Arc::new(Installer::new(env, resolver.clone(), Vec::new()));
    Rig { _tmp: tmp, data, bin_dir, server, installer, resolver, runtimes, spec, state_file }
}

/// Programs the entry needs on the search path, under their own names: its system command and `requires_native`.
pub fn native_and_system_programs(id: &str) -> Vec<&'static str> {
    match id {
        "hermes" => vec!["hermes"],
        "primecortex" => vec!["primecortex"],
        "zcode" => vec!["zcode"],
        _ => Vec::new(),
    }
}

/// The preflight runner of a rig, searching the rig's bin directory for system programs.
pub fn preflight(rig: &Rig) -> Preflight {
    let path: OsString = rig.bin_dir.clone().into_os_string();
    Preflight::new(rig.installer.clone(), rig.resolver.clone(), rig.runtimes.clone(), Arc::new(AcpProbe))
        .with_search_path(path)
}

pub fn scenario_text(auth_required: bool, state_file: &Path) -> String {
    let auth = if auth_required {
        json!({ "methods": [{ "id": "api-key", "name": "API key", "type": "agent" }],
                "required": true, "logout": true })
    } else {
        json!(null)
    };
    let mut value = json!({ "chunk_delay_ms": 1, "prompts": [{ "steps": [
        { "message": "fixture reply" }, { "end": "end_turn" } ] }] });
    if !auth.is_null() {
        value["auth"] = auth;
    }
    let _ = state_file;
    value.to_string()
}

/// A gzip'd tar shaped like the real Node runtime: `bin/node` and `npm-cli.js` are 0755, every other file is 0644, and
/// `bin/npm` is a symlink to `npm-cli.js`. Dropping the archive modes therefore breaks every npm entry, as it did on
/// the real network. `bin/node` prints the fixture version.
pub fn node_archive(npm_cli_text: &str) -> Vec<u8> {
    let npm_cli = "node-v24/lib/node_modules/npm/bin/npm-cli.js";
    build_tar_gz(&[
        Entry::Dir { name: "node-v24".to_owned() },
        Entry::Dir { name: "node-v24/bin".to_owned() },
        Entry::Dir { name: "node-v24/lib".to_owned() },
        Entry::Dir { name: "node-v24/lib/node_modules".to_owned() },
        Entry::Dir { name: "node-v24/lib/node_modules/npm".to_owned() },
        Entry::Dir { name: "node-v24/lib/node_modules/npm/bin".to_owned() },
        Entry::File {
            name: "node-v24/bin/node".to_owned(),
            data: format!("#!/bin/sh\necho v{NODE_VERSION}\n").into_bytes(),
            mode: 0o755,
        },
        Entry::File { name: npm_cli.to_owned(), data: npm_cli_text.as_bytes().to_vec(), mode: 0o755 },
        Entry::File {
            name: "node-v24/lib/node_modules/npm/package.json".to_owned(),
            data: b"{\"name\":\"npm\",\"version\":\"0.0.0-fixture\"}\n".to_vec(),
            mode: 0o644,
        },
        Entry::Symlink {
            name: "node-v24/bin/npm".to_owned(),
            target: "../lib/node_modules/npm/bin/npm-cli.js".to_owned(),
        },
    ])
}

/// The fake origin every patched artifact URL uses; the mirror maps it to the fixture server.
pub const FIXTURE_ORIGIN: &str = "https://fixture.invalid";

/// Rewrites the host target and the digests of every install entry to fixtures, in place.
pub fn patch_install(
    spec: &mut Value,
    id: &str,
    launcher: &Path,
    routes: &mut Vec<(String, Route)>,
    corrupt: bool,
) {
    let pin = |bytes: &[u8]| if corrupt { "0".repeat(64) } else { sha256_hex(bytes) };
    let launcher_bytes = std::fs::read(launcher).expect("launcher bytes");
    let Some(methods) = spec.get_mut("install").and_then(Value::as_array_mut) else { return };
    for (n, method) in methods.iter_mut().enumerate() {
        match method["method"].as_str().unwrap_or_default().to_owned().as_str() {
            "npm" => method["integrity"] = json!(FAKE_INTEGRITY),
            "binary" => {
                let key = host_key();
                let target = method["targets"].get_mut(&key).expect("binary entry has a host target");
                let cmd = target["cmd"].as_str().expect("cmd").to_owned();
                let bytes =
                    build_tar_gz(&[Entry::File { name: cmd, data: launcher_bytes.clone(), mode: 0o755 }]);
                let path = format!("/{id}/{n}/{key}.tar.gz");
                target["url"] = json!(format!("{FIXTURE_ORIGIN}{path}"));
                target["sha256"] = json!(pin(&bytes));
                target["format"] = json!("tar.gz");
                routes.push((path, Route::Body(bytes)));
            }
            "script" => {
                let body = script_body(method["bin"].as_str().expect("bin"), launcher);
                let path = format!("/{id}/{n}/install.sh");
                method["url"] = json!(format!("{FIXTURE_ORIGIN}{path}"));
                method["sha256"] = json!(pin(body.as_bytes()));
                routes.push((path, Route::Body(body.into_bytes())));
            }
            _ => {}
        }
    }
}

/// A script installer that copies the launcher to `$HOME/<bin>`.
fn script_body(bin: &str, launcher: &Path) -> String {
    format!(
        "#!/bin/sh\nset -e\nmkdir -p \"$(dirname \"$HOME/{bin}\")\"\ncp '{}' \"$HOME/{bin}\"\nchmod 755 \"$HOME/{bin}\"\n",
        launcher.display()
    )
}

/// Text of the fake npm (the Node runtime's `npm-cli.js`): on `install` it writes a lockfile with the fixture integrity
/// and a bin that runs the fake agent.
pub fn npm_script(spec: &AgentSpec, launcher: &Path) -> String {
    let (pkg, ver, bin) = npm_identity(spec);
    format!(
        "#!/bin/sh\nif [ \"$1\" = install ]; then\n  mkdir -p 'node_modules/{pkg}' 'node_modules/.bin'\n  printf '%s' '{{\"lockfileVersion\":3,\"packages\":{{\"node_modules/{pkg}\":{{\"version\":\"{ver}\",\"integrity\":\"{FAKE_INTEGRITY}\"}}}}}}' > package-lock.json\n  cp '{}' 'node_modules/.bin/{bin}'\n  chmod 755 'node_modules/.bin/{bin}'\nfi\nexit 0\n",
        launcher.display()
    )
}

/// `npm-cli.js` text for fixtures whose npm is a separate program (`npm_program`). It is never run.
pub const UNUSED_NPM: &str = "#!/bin/sh\necho 'fixture npm is not used here' >&2\nexit 1\n";

/// Package, version and bin of the first npm method of a spec. Entries without an npm method get empty names; their
/// fake npm is never run.
pub fn npm_identity(spec: &AgentSpec) -> (String, String, String) {
    let value = serde_json::to_value(spec).expect("json");
    let method = value["install"].as_array().and_then(|m| m.iter().find(|m| m["method"] == "npm"));
    let field = |key: &str| method.and_then(|m| m[key].as_str()).unwrap_or_default().to_owned();
    (field("package"), field("version"), field("bin"))
}
