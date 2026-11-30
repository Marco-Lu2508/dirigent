//! CAT-5 acceptance tests: range table, managed Node, and npm installs. Fake npm and the local registry only; real npm
//! runs against 127.0.0.1 and is skipped, with a printed reason, when `node` or `npm` is absent.
//! Tests unwrap and expect freely: a failed unwrap is the test failure report.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use dirigent_catalog::testkit::{
    Entry, FakeNpm, FixturePackage, FixtureRegistry, FixtureServer, Route, build_tar_gz,
};
use dirigent_catalog::{
    Catalog, DownloadPolicy, Downloader, InstallEnv, InstallError, Mirror, NpmInstalled, PlatformKey,
    Progress, RuntimeId, RuntimeMode, Runtimes, install_npm, node_range_satisfied, reinstall_offline,
};
use dirigent_types::catalog::{NpmCompanion, NpmSpec};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const NODE_VERSION: &str = "24.22.3";
const NODE_DIR: &str = "node-v24.22.3";
const FAKE_INTEGRITY: &str = "sha512-fakeintegrity==";

fn noop(_: Progress) {}

fn host_key() -> String {
    PlatformKey::host().expect("this host has a managed runtime key").as_str().to_owned()
}

fn sha256_hex(data: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(data).iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// A Node "archive": one shell stub at `bin/node` that prints the pinned version.
fn node_stub_archive() -> Vec<u8> {
    build_tar_gz(&[
        Entry::Dir { name: NODE_DIR.to_owned() },
        Entry::Dir { name: format!("{NODE_DIR}/bin") },
        Entry::File {
            name: format!("{NODE_DIR}/bin/node"),
            data: format!("#!/bin/sh\necho v{NODE_VERSION}\n").into_bytes(),
            mode: 0o755,
        },
    ])
}

/// A catalog whose only runtime is Node, pinned for this host's platform.
fn catalog_with_node(url: &str, sha256: &str, cmd: &str, bin_dir: &str) -> Arc<Catalog> {
    let mut targets = serde_json::Map::new();
    targets.insert(
        host_key(),
        json!({ "url": url, "sha256": sha256, "format": "tar.gz", "cmd": cmd, "bin_dir": bin_dir }),
    );
    let line = json!({ "kind": "runtime", "id": "node", "version": NODE_VERSION, "targets": targets });
    Arc::new(Catalog::from_jsonl(&line.to_string()).expect("runtime line parses"))
}

fn downloader(cache: &Path) -> Arc<Downloader> {
    // Loopback is allowed for the local fixture only; private addresses stay blocked by the default policy.
    let policy = DownloadPolicy { allow_insecure_loopback: true, ..DownloadPolicy::default() };
    let mirror = Mirror { rewrites: Vec::new(), allow_http: true };
    Arc::new(Downloader::new(cache.to_path_buf(), policy, mirror, Vec::new()))
}

/// A data directory with its runtime store and downloader. Keeps the temp dir alive for the test.
struct Rig {
    _tmp: tempfile::TempDir,
    data: PathBuf,
    env: InstallEnv,
}

fn new_rig(registry: &str, catalog: Arc<Catalog>) -> Rig {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    let runtimes = Arc::new(Runtimes::new(
        data.join("runtimes"),
        catalog,
        downloader(&data.join("cache")),
        RuntimeMode::Managed,
    ));
    let env = InstallEnv {
        data_dir: data.clone(),
        registry: registry.to_owned(),
        runtimes,
        npm_program: None,
        home: None,
    };
    Rig { _tmp: tmp, data, env }
}

fn dest(rig: &Rig) -> PathBuf {
    rig.data.join("agents").join("fake-agent").join("install")
}

/// Serves the Node stub on a local fixture and returns the server (keep it alive) and a catalog pointing at it.
async fn node_server() -> (FixtureServer, Arc<Catalog>) {
    let bytes = node_stub_archive();
    let server = FixtureServer::start(vec![("/node.tar.gz".to_owned(), Route::Body(bytes.clone()))])
        .await
        .expect("fixture server");
    let url = format!("{}/node.tar.gz", server.base());
    let catalog = catalog_with_node(
        &url,
        &sha256_hex(&bytes),
        &format!("{NODE_DIR}/bin/node"),
        &format!("{NODE_DIR}/bin"),
    );
    (server, catalog)
}

fn fake_npm(rig: &Rig, integrity: &str, create_bin: bool) -> PathBuf {
    FakeNpm {
        package: "fake-agent".into(),
        version: "1.2.3".into(),
        bin: "fake-acp".into(),
        integrity: integrity.into(),
        create_bin,
        log: rig.data.join("npm.log"),
    }
    .write(&rig.data.join("fakebin"))
    .expect("fake npm written")
}

fn fake_spec(scripts: &[&str]) -> NpmSpec {
    NpmSpec {
        package: "fake-agent".into(),
        version: "1.2.3".into(),
        integrity: Some(FAKE_INTEGRITY.into()),
        bin: Some("fake-acp".into()),
        node: Some(">=22".into()),
        scripts: scripts.iter().map(|s| (*s).to_owned()).collect(),
        companions: vec![NpmCompanion {
            package: "fake-dep".into(),
            version: "2.0.0".into(),
            integrity: None,
            bin: "fake-dep-bin".into(),
        }],
        confirm: None,
    }
}

fn runs(log: &Path) -> Vec<Value> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).expect("log line is JSON"))
        .collect()
}

fn argv(run: &Value) -> Vec<String> {
    run["argv"]
        .as_array()
        .expect("argv array")
        .iter()
        .map(|a| a.as_str().expect("string argument").to_owned())
        .collect()
}

struct Fake {
    _server: FixtureServer,
    rig: Rig,
    result: Result<NpmInstalled, InstallError>,
}

/// Runs `install_npm` with the fake npm against a fixture Node. The server stays alive in the returned value.
async fn fake_install(spec: NpmSpec, integrity: &str, create_bin: bool) -> Fake {
    let (server, catalog) = node_server().await;
    let mut rig = new_rig("http://127.0.0.1:9", catalog);
    rig.env.npm_program = Some(fake_npm(&rig, integrity, create_bin));
    let result = install_npm(&rig.env, &spec, &dest(&rig), &noop).await;
    Fake { _server: server, rig, result }
}

/// Test 1: the range table, plus inputs that must be refused.
#[test]
fn t1_range_table_and_malformed_input() {
    let rows: &[(&str, &str, bool)] = &[
        (">=24.16.0 <25 || >=26.1.0", "24.22.3", true),
        (">=24.16.0 <25 || >=26.1.0", "25.0.0", false),
        (">=24.16.0 <25 || >=26.1.0", "26.0.9", false),
        (">=24.16.0 <25 || >=26.1.0", "26.1.0", true),
        (">=22.19 <23 || >=24 <27", "22.18.0", false),
        (">=22.19 <23 || >=24 <27", "22.19.0", true),
        (">=22.19 <23 || >=24 <27", "23.1.0", false),
        (">=22.19 <23 || >=24 <27", "24.22.3", true),
        (">=22.19 <23 || >=24 <27", "27.0.0", false),
        (">=20", "20.0.0", true),
        (">=20", "19.9.9", false),
        (">=22.19.0", "22.19.0", true),
        (">=22.19.0", "22.18.9", false),
        ("^22.19.0", "22.20.0", true),
        ("^22.19.0", "23.0.0", false),
        ("~24.22.0", "24.22.9", true),
        ("~24.22.0", "24.23.0", false),
        ("24.x", "24.5.1", true),
        ("*", "0.0.1", true),
        ("<=23", "23.99.99", true),
        ("<=23", "24.0.0", false),
        (">24", "24.0.0", false),
        (">24", "25.0.0", true),
        (">1.2", "1.2.9", false),
        (">1.2", "1.3.0", true),
        ("=22.19.0", "22.19.0", true),
        (">=20 <21 || >=22", "21.5.0", false),
    ];
    assert!(rows.len() >= 20, "range table has at least 20 rows");
    for (range, version, want) in rows {
        assert_eq!(node_range_satisfied(range, version), Ok(*want), "{range:?} vs {version}");
    }
    let refused: &[(&str, &str)] = &[
        ("", "24.0.0"),
        ("   ", "24.0.0"),
        (">= ", "24.0.0"),
        (">=abc", "24.0.0"),
        ("1.2.3.4", "1.2.3"),
        (">=20 || >=abc", "20.1.0"),
        (">=20", "v20"),
        (">=20", "20.1"),
    ];
    for (range, version) in refused {
        assert!(node_range_satisfied(range, version).is_err(), "{range:?} vs {version:?} must be an error");
    }
}

/// Test 2: the managed Node is downloaded once; a second call makes no request; a wrong pin installs nothing.
#[tokio::test]
async fn t2_managed_node_is_verified_and_cached() {
    let (server, catalog) = node_server().await;
    let rig = new_rig("http://127.0.0.1:9", catalog);
    let first = rig.env.runtimes.ensure(RuntimeId::Node, None, &noop).await.expect("node installs");
    assert_eq!(first.version, NODE_VERSION);
    assert!(first.program.is_file());
    assert_eq!(server.hits("/node.tar.gz"), 1);
    let again = rig.env.runtimes.ensure(RuntimeId::Node, None, &noop).await.expect("second call");
    assert_eq!(again, first);
    assert_eq!(server.hits("/node.tar.gz"), 1, "a second ensure makes no request");

    // The fixture serves the stub, but the pin is wrong: the download is refused and nothing is installed.
    let wrong_pin = catalog_with_node(&format!("{}/node.tar.gz", server.base()), &"0".repeat(64), "x", "x");
    let bad = new_rig("http://127.0.0.1:9", wrong_pin);
    let err = bad.env.runtimes.ensure(RuntimeId::Node, None, &noop).await.expect_err("bad checksum fails");
    assert!(matches!(err, InstallError::Fetch(_)), "{err}");
    assert!(bad.env.runtimes.find(RuntimeId::Node, None).await.is_none());
    assert!(!bad.data.join("runtimes").join("node").exists());
}

/// Test 3: argv, the two empty config files, PATH with the Node bin first, and the generated manifest.
#[tokio::test]
async fn t3_fake_npm_argv_env_and_manifest() {
    let f = fake_install(fake_spec(&[]), FAKE_INTEGRITY, true).await;
    let installed = f.result.as_ref().expect("fake install succeeds");
    assert_eq!(installed.version, "1.2.3");
    assert!(installed.bin.ends_with("npm/node_modules/.bin/fake-acp"));

    let log = runs(&f.rig.data.join("npm.log"));
    assert_eq!(log.len(), 1, "exactly one npm run");
    let cache = f.rig.data.join("cache").join("npm").display().to_string();
    let want: Vec<String> = [
        "install",
        "--ignore-scripts",
        "--include=optional",
        "--no-audit",
        "--no-fund",
        "--no-update-notifier",
        "--loglevel=error",
        "--cache",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .chain([cache, "--registry".to_owned(), "http://127.0.0.1:9".to_owned()])
    .collect();
    assert_eq!(argv(&log[0]), want);

    let node_bin = f.rig.env.runtimes.find(RuntimeId::Node, None).await.expect("node installed").bin_dir;
    let path = log[0]["env"]["PATH"].as_str().expect("PATH logged");
    assert!(
        path.starts_with(&format!("{}:", node_bin.display())),
        "PATH starts with the Node bin dir: {path}"
    );

    let user = log[0]["env"]["NPM_CONFIG_USERCONFIG"].as_str().expect("user config logged");
    let global = log[0]["env"]["NPM_CONFIG_GLOBALCONFIG"].as_str().expect("global config logged");
    assert_ne!(user, global, "the two config variables name different files");
    for file in [user, global] {
        assert!(std::fs::read(file).expect("config file exists").is_empty(), "{file} is empty");
    }

    let manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(installed.prefix.join("package.json")).expect("manifest written"),
    )
    .expect("manifest is JSON");
    assert_eq!(manifest["dependencies"]["fake-agent"], "1.2.3");
    assert_eq!(manifest["dependencies"]["fake-dep"], "2.0.0");
    assert_eq!(manifest["allowScripts"], json!({}));
}

fn has_rebuild(runs: &[Value]) -> bool {
    runs.iter().any(|r| argv(r).first().is_some_and(|a| a.as_str() == "rebuild"))
}

/// Test 4: no rebuild when `scripts` is empty; exactly one scoped rebuild when it names a package.
#[tokio::test]
async fn t4_rebuild_only_for_listed_scripts() {
    let none = fake_install(fake_spec(&[]), FAKE_INTEGRITY, true).await;
    none.result.as_ref().expect("installs");
    assert!(!has_rebuild(&runs(&none.rig.data.join("npm.log"))), "no rebuild for an empty scripts list");

    let one = fake_install(fake_spec(&["fake-agent"]), FAKE_INTEGRITY, true).await;
    one.result.as_ref().expect("installs");
    let log = runs(&one.rig.data.join("npm.log"));
    let rebuilds: Vec<&Value> =
        log.iter().filter(|r| argv(r).first().is_some_and(|a| a.as_str() == "rebuild")).collect();
    assert_eq!(rebuilds.len(), 1, "exactly one rebuild");
    let want: Vec<String> =
        vec!["rebuild".to_owned(), "fake-agent".to_owned(), "--foreground-scripts".to_owned()];
    assert_eq!(argv(rebuilds[0]), want);
    assert_eq!(argv(log.last().expect("runs")), want, "the rebuild runs after the install");
}

/// Test 5: a lockfile integrity that differs from the pin removes the install; a missing bin and an unsatisfied
/// `node` range are reported before any npm run would change anything.
#[tokio::test]
async fn t5_integrity_bin_and_runtime_failures() {
    let bad_integrity = fake_install(fake_spec(&[]), "sha512-someoneelse==", true).await;
    match bad_integrity.result {
        Err(InstallError::Integrity { ref expected, ref actual, .. }) => {
            assert_eq!(expected, FAKE_INTEGRITY);
            assert_eq!(actual, "sha512-someoneelse==");
        }
        ref other => panic!("expected Integrity, got {other:?}"),
    }
    assert!(!dest(&bad_integrity.rig).exists(), "a mismatched install is removed");

    let no_bin = fake_install(fake_spec(&[]), FAKE_INTEGRITY, false).await;
    match no_bin.result {
        Err(InstallError::BinMissing { ref bin, .. }) => assert_eq!(bin, "fake-acp"),
        ref other => panic!("expected BinMissing, got {other:?}"),
    }

    let mut needs_newer = fake_spec(&[]);
    needs_newer.node = Some(">=26".to_owned());
    let unsatisfied = fake_install(needs_newer, FAKE_INTEGRITY, true).await;
    match unsatisfied.result {
        Err(InstallError::NeedsRuntime { ref range, ref have }) => {
            assert_eq!(range, ">=26");
            assert_eq!(have, NODE_VERSION);
        }
        ref other => panic!("expected NeedsRuntime, got {other:?}"),
    }
    assert!(!unsatisfied.rig.data.join("npm.log").exists(), "no npm call before the range check");
}

/// Test 6: the offline reinstall runs `npm ci --offline --ignore-scripts` from the saved lockfile; without a lockfile
/// it is an error.
#[tokio::test]
async fn t6_offline_reinstall_uses_saved_lockfile() {
    let f = fake_install(fake_spec(&[]), FAKE_INTEGRITY, true).await;
    f.result.as_ref().expect("initial install succeeds");
    let env = &f.rig.env;
    reinstall_offline(env, &dest(&f.rig)).await.expect("offline reinstall");

    let log = runs(&f.rig.data.join("npm.log"));
    let last = argv(log.last().expect("reinstall was logged"));
    let head: Vec<&str> = last.iter().take(3).map(String::as_str).collect();
    assert_eq!(head, ["ci", "--offline", "--ignore-scripts"]);
    assert!(!has_rebuild(&log), "the offline reinstall runs no rebuild");

    let lock = dest(&f.rig).join("npm").join("package-lock.json");
    std::fs::remove_file(&lock).expect("lockfile removed");
    let err = reinstall_offline(env, &dest(&f.rig)).await.expect_err("no lockfile is an error");
    assert!(matches!(err, InstallError::NoLockfile(_)), "{err}");
}

/// Real npm, when both `node` and `npm` are on `PATH`. Returns the reason to skip otherwise.
fn real_npm_skip_reason() -> Option<String> {
    for tool in ["node", "npm"] {
        let found = std::process::Command::new(tool).arg("--version").output().map(|o| o.status.success());
        if found.ok() != Some(true) {
            return Some(format!("skipped: `{tool}` is not on PATH"));
        }
    }
    None
}

/// A real-npm rig: a managed Node whose `bin/node` execs the host's Node (so npm runs for real), and a local registry.
async fn real_install(
    packages: &[FixturePackage],
    spec: NpmSpec,
    hostile_home: bool,
) -> (FixtureRegistry, FixtureServer, Rig, Result<NpmInstalled, InstallError>) {
    let registry = FixtureRegistry::start(packages).await.expect("registry");
    let (node_srv, catalog) = real_node_server().await;
    let mut rig = new_rig(registry.base(), catalog);
    rig.env.npm_program = Some(host_npm());
    if hostile_home {
        let home = rig.data.join("home");
        std::fs::create_dir_all(&home).expect("home dir");
        std::fs::write(
            home.join(".npmrc"),
            "registry=http://127.0.0.1:1/\nignore-scripts=true\nomit=optional\n",
        )
        .expect("hostile npmrc");
        rig.env.home = Some(home);
    }
    let result = install_npm(&rig.env, &spec, &dest(&rig), &noop).await;
    (registry, node_srv, rig, result)
}

/// A managed Node whose `bin/node` execs the host's `node`, so real npm runs on the host Node.
async fn real_node_server() -> (FixtureServer, Arc<Catalog>) {
    let host_node = {
        let out = std::process::Command::new("sh").args(["-c", "command -v node"]).output().expect("sh runs");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    let bytes = build_tar_gz(&[
        Entry::Dir { name: NODE_DIR.to_owned() },
        Entry::Dir { name: format!("{NODE_DIR}/bin") },
        Entry::File {
            name: format!("{NODE_DIR}/bin/node"),
            data: format!("#!/bin/sh\nexec {host_node} \"$@\"\n").into_bytes(),
            mode: 0o755,
        },
    ]);
    let server = FixtureServer::start(vec![("/node.tar.gz".to_owned(), Route::Body(bytes.clone()))])
        .await
        .expect("fixture server");
    let url = format!("{}/node.tar.gz", server.base());
    let catalog = catalog_with_node(
        &url,
        &sha256_hex(&bytes),
        &format!("{NODE_DIR}/bin/node"),
        &format!("{NODE_DIR}/bin"),
    );
    (server, catalog)
}

/// The host's npm executable, resolved from `PATH` so that `npm_program` can point at it.
fn host_npm() -> PathBuf {
    let out = std::process::Command::new("sh").args(["-c", "command -v npm"]).output().expect("sh runs");
    PathBuf::from(String::from_utf8_lossy(&out.stdout).trim())
}

fn real_fixtures(tamper_agent: bool) -> Vec<FixturePackage> {
    vec![
        FixturePackage {
            name: "fake-agent".into(),
            version: "1.0.0".into(),
            bin: Some(("fake-acp".into(), "fake-acp.js".into())),
            postinstall: Some("echo ran > \"$INIT_CWD/agent-postinstall.txt\"".into()),
            deps: vec![("fake-dep".into(), "1.0.0".into())],
            tampered: tamper_agent,
        },
        FixturePackage {
            name: "fake-dep".into(),
            version: "1.0.0".into(),
            bin: None,
            postinstall: Some("echo ran > \"$INIT_CWD/dep-postinstall.txt\"".into()),
            deps: Vec::new(),
            tampered: false,
        },
    ]
}

fn real_spec(integrity: String, scripts: &[&str]) -> NpmSpec {
    NpmSpec {
        package: "fake-agent".into(),
        version: "1.0.0".into(),
        integrity: Some(integrity),
        bin: Some("fake-acp".into()),
        node: None,
        scripts: scripts.iter().map(|s| (*s).to_owned()).collect(),
        companions: Vec::new(),
        confirm: None,
    }
}

/// Test 7: real npm. With `scripts = ["fake-agent"]` the agent's postinstall runs and the dependency's does not, the
/// bin runs, and a tampered tarball fails with `Integrity`.
#[tokio::test]
async fn t7_real_npm_runs_only_the_listed_script() {
    if let Some(reason) = real_npm_skip_reason() {
        println!("t7 {reason}");
        return;
    }
    let good = real_fixtures(false);
    let agent_sri = {
        let registry = FixtureRegistry::start(&good).await.expect("registry");
        registry.integrity("fake-agent").expect("agent integrity")
    };
    let (_registry, _node, rig, result) =
        real_install(&good, real_spec(agent_sri, &["fake-agent"]), false).await;
    let installed = result.expect("real install succeeds");
    let prefix = installed.prefix.clone();
    assert!(prefix.join("agent-postinstall.txt").exists(), "the agent's postinstall ran");
    assert!(!prefix.join("dep-postinstall.txt").exists(), "the dependency's postinstall did not run");
    let out = std::process::Command::new(&installed.bin).output().expect("bin runs");
    assert!(out.status.success(), "the bin exits 0");
    drop(rig);

    let tampered = real_fixtures(true);
    let good_sri = {
        let registry = FixtureRegistry::start(&good).await.expect("registry");
        registry.integrity("fake-agent").expect("agent integrity")
    };
    let (_r2, _n2, _rig2, bad) = real_install(&tampered, real_spec(good_sri, &["fake-agent"]), false).await;
    assert!(
        matches!(bad, Err(InstallError::Integrity { .. })),
        "a tampered tarball gives Integrity: {bad:?}"
    );
}

/// Test 8: a hostile `HOME/.npmrc` (another registry, ignore-scripts, omit optional) does not break the install.
#[tokio::test]
async fn t8_hostile_home_npmrc_does_not_break_install() {
    if let Some(reason) = real_npm_skip_reason() {
        println!("t8 {reason}");
        return;
    }
    let fixtures = real_fixtures(false);
    let sri = {
        let registry = FixtureRegistry::start(&fixtures).await.expect("registry");
        registry.integrity("fake-agent").expect("agent integrity")
    };
    let (_registry, _node, _rig, result) = real_install(&fixtures, real_spec(sri, &[]), true).await;
    result.expect("the install ignores the hostile home .npmrc");
}
