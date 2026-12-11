//! Install layout, versions, rollback, locking and offline behaviour.

use std::io::BufRead as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dirigent_catalog::testkit::{Entry, Route, build_tar_gz};
use dirigent_catalog::{
    InstallError, InstallOptions, InstalledRecord, NoEvents, NoSecrets, ResolvedLaunch, Resolver, Verifier,
};
use dirigent_types::catalog::{AgentState, InstallMethod, LaunchOrigin};
use dirigent_types::ids::AgentId;
use futures::future::BoxFuture;
use serde_json::{Value, json};

use crate::support::{
    FAKE_INTEGRITY, agent_archive, agent_dir, binary_method, host_key, npm_method, rig, sha256_hex, spec,
};

pub fn state() -> AgentState {
    serde_json::from_value(json!({ "enabled": true })).expect("state")
}

fn routes(versions: &[&str]) -> Vec<(String, Route)> {
    versions.iter().map(|v| (format!("/agent-{v}.tar.gz"), Route::Body(agent_archive(v)))).collect()
}

struct Verdict(AtomicBool);

impl Verifier for Verdict {
    fn verify(&self, launch: &ResolvedLaunch) -> BoxFuture<'_, Result<(), String>> {
        let program = launch.command.program.clone();
        let ok = self.0.load(Ordering::SeqCst);
        Box::pin(async move {
            // The program is already at its final place when it is checked.
            assert!(std::path::Path::new(&program).is_file(), "{program} should exist while it is verified");
            if ok { Ok(()) } else { Err("handshake failed".to_owned()) }
        })
    }
}

fn active_version(data: &std::path::Path, id: &str) -> Option<String> {
    let text = std::fs::read_to_string(data.join("agents").join(id).join("active.json")).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value["version"].as_str().map(str::to_owned)
}

#[tokio::test]
async fn binary_install_lays_out_files_and_resolves_inside_the_install_dir() {
    let rig = rig(routes(&["1.0.0"]), Vec::new(), Resolver::new()).await;
    let spec = spec(
        "alpha",
        vec![binary_method(&rig.server.base(), "1.0.0")],
        &json!({ "args": ["--fallback"] }),
        None,
    );
    let record =
        rig.installer.install(&spec, InstallOptions::default(), None, &NoEvents).await.expect("install");
    let dir = agent_dir(&rig, "alpha").join("1.0.0").join(host_key());
    assert_eq!(record.dir, dir);
    assert!(dir.join(".dirigent-install.json").is_file());
    assert_eq!(active_version(&rig.data, "alpha").as_deref(), Some("1.0.0"));
    let stored: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join(".dirigent-install.json")).unwrap()).unwrap();
    assert_eq!(stored["method"], "binary");
    assert_eq!(stored["sha256"], sha256_hex(&agent_archive("1.0.0")));
    let installed = rig.installer.installed(&AgentId::new("alpha")).expect("installed");
    assert_eq!(installed.version, "1.0.0");
    let launch = Resolver::new().resolve(&spec, &state(), Some(&installed), &NoSecrets).expect("resolve");
    assert_eq!(launch.origin, LaunchOrigin::Managed);
    assert!(PathBuf::from(&launch.command.program).starts_with(&dir), "{}", launch.command.program);
    assert_eq!(launch.command.args, ["--acp"], "the platform target's args replace launch.args");
    assert!(
        std::fs::read_dir(agent_dir(&rig, "alpha")).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".staging-"))
    );
}

#[tokio::test]
async fn npm_install_puts_the_node_bin_first_and_expands_install_dir() {
    let rig = rig(Vec::new(), Vec::new(), Resolver::new().with_search_path("/usr/bin:/bin".into())).await;
    let launch = json!({ "args": ["--acp"], "env": { "PI_PACKAGE_DIR": "{install_dir}/npm/node_modules/fake-agent" } });
    let spec = spec("pi", vec![npm_method("1.2.3")], &launch, None);
    let record =
        rig.installer.install(&spec, InstallOptions::default(), None, &NoEvents).await.expect("install");
    assert_eq!(record.method, InstallMethod::Npm);
    assert_eq!(record.integrity.as_deref(), Some(FAKE_INTEGRITY));
    assert!(record.lockfile_sha256.is_some() && record.runtime.is_some());
    let launch = Resolver::new()
        .with_search_path("/usr/bin:/bin".into())
        .resolve(&spec, &state(), Some(&record), &NoSecrets)
        .expect("resolve");
    let env: std::collections::BTreeMap<_, _> = launch.command.env.iter().cloned().collect();
    let node_bin = record.runtime.as_ref().unwrap().bin_dir.display().to_string();
    let path = &env["PATH"];
    assert!(path.starts_with(&format!("{node_bin}:")), "{path}");
    assert!(
        path.contains(&format!("{}/npm/node_modules/.bin:/usr/bin:/bin", record.dir.display())),
        "{path}"
    );
    assert_eq!(env["PI_PACKAGE_DIR"], format!("{}/npm/node_modules/fake-agent", record.dir.display()));
    assert!(launch.command.program.ends_with("npm/node_modules/.bin/fake-acp"));
}

#[tokio::test]
async fn versions_swap_atomically_and_uninstall_and_gc_follow_the_rules() {
    let rig = rig(routes(&["1.0.0", "2.0.0"]), Vec::new(), Resolver::new()).await;
    let id = AgentId::new("alpha");
    let base = rig.server.base();
    for v in ["1.0.0", "2.0.0"] {
        let spec = spec("alpha", vec![binary_method(&base, v)], &json!({}), None);
        rig.installer.install(&spec, InstallOptions::default(), None, &NoEvents).await.expect("install");
    }
    assert_eq!(rig.installer.versions(&id).len(), 2);
    assert_eq!(active_version(&rig.data, "alpha").as_deref(), Some("2.0.0"));
    // 200 concurrent reads, while the active version flips back and forth, never see a partial file.
    let active_file = agent_dir(&rig, "alpha").join("active.json");
    let done = Arc::new(AtomicBool::new(false));
    let readers: Vec<_> = (0..4)
        .map(|_| {
            let (path, done) = (active_file.clone(), done.clone());
            std::thread::spawn(move || {
                let mut reads = 0;
                while reads < 50 || !done.load(Ordering::SeqCst) {
                    let text = std::fs::read_to_string(&path).expect("active.json always exists");
                    let value: Value = serde_json::from_str(&text).expect("never partial");
                    assert!(value["version"] == "1.0.0" || value["version"] == "2.0.0");
                    reads += 1;
                }
                reads
            })
        })
        .collect();
    for i in 0..300 {
        rig.installer.set_active(&id, if i % 2 == 0 { "1.0.0" } else { "2.0.0" }).expect("set_active");
    }
    done.store(true, Ordering::SeqCst);
    let reads: usize = readers.into_iter().map(|r| r.join().expect("readers saw only whole files")).sum();
    assert!(reads >= 200, "{reads} reads");
    rig.installer.set_active(&id, "2.0.0").unwrap();
    assert!(matches!(rig.installer.uninstall(&id, Some("2.0.0")), Err(InstallError::ActiveVersion(_))));
    assert_eq!(rig.installer.gc(&id, 1).expect("gc"), 1);
    let left = rig.installer.versions(&id);
    assert_eq!(left.iter().map(|r| r.version.as_str()).collect::<Vec<_>>(), ["2.0.0"]);
    assert!(!agent_dir(&rig, "alpha").join("1.0.0").exists());
    rig.installer.uninstall(&id, Some("2.0.0")).expect("the only version can go");
    assert!(rig.installer.installed(&id).is_none() && !active_file.exists());
}

#[tokio::test]
async fn a_failing_verifier_removes_the_new_version_and_keeps_the_old_one() {
    let rig = rig(routes(&["1.0.0", "2.0.0"]), Vec::new(), Resolver::new()).await;
    let id = AgentId::new("alpha");
    let base = rig.server.base();
    let old = spec("alpha", vec![binary_method(&base, "1.0.0")], &json!({}), None);
    let new = spec("alpha", vec![binary_method(&base, "2.0.0")], &json!({}), None);
    let good = Verdict(AtomicBool::new(true));
    rig.installer.install(&old, InstallOptions::default(), Some(&good), &NoEvents).await.expect("first");
    let bad = Verdict(AtomicBool::new(false));
    let err =
        rig.installer.install(&new, InstallOptions::default(), Some(&bad), &NoEvents).await.unwrap_err();
    assert!(matches!(&err, InstallError::VerifyFailed(m) if m == "handshake failed"), "{err}");
    assert_eq!(active_version(&rig.data, "alpha").as_deref(), Some("1.0.0"));
    assert!(!agent_dir(&rig, "alpha").join("2.0.0").exists(), "the new version is gone");
    assert_eq!(rig.installer.versions(&id).len(), 1);
}

#[allow(clippy::print_stderr)]
fn hold_lock(path: &std::path::Path) -> Option<std::process::Child> {
    if Command::new("flock").arg("--version").stdout(Stdio::null()).status().is_err() {
        eprintln!("skipped: no flock program");
        return None;
    }
    let script = format!("exec 9>'{}'; flock -x 9; echo held; exec sleep 60", path.display());
    let mut child = Command::new("sh").arg("-c").arg(script).stdout(Stdio::piped()).spawn().expect("spawn");
    let mut line = String::new();
    std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).expect("held");
    assert_eq!(line.trim(), "held");
    Some(child)
}

#[tokio::test]
async fn staging_is_swept_and_a_second_process_holding_the_lock_gives_busy() {
    let rig = rig(routes(&["1.0.0"]), Vec::new(), Resolver::new()).await;
    let dir = agent_dir(&rig, "alpha");
    std::fs::create_dir_all(dir.join(".staging-x").join("sub")).unwrap();
    std::fs::create_dir_all(dir.join("0.9.0").join(host_key())).unwrap(); // a platform dir without a record
    rig.installer.sweep_staging();
    assert!(!dir.join(".staging-x").exists());
    assert!(!dir.join("0.9.0").exists(), "an install that never wrote its record is removed");
    let Some(mut child) = hold_lock(&dir.join(".lock")) else { return };
    let spec = spec("alpha", vec![binary_method(&rig.server.base(), "1.0.0")], &json!({}), None);
    let err = rig.installer.install(&spec, InstallOptions::default(), None, &NoEvents).await.unwrap_err();
    child.kill().expect("kill our own child");
    child.wait().expect("reap");
    assert!(matches!(err, InstallError::Busy), "{err}");
    rig.installer.install(&spec, InstallOptions::default(), None, &NoEvents).await.expect("free again");
}

#[tokio::test]
async fn offline_names_missing_files_and_works_from_a_seed_dir_with_the_server_stopped() {
    let archive = agent_archive("1.0.0");
    let seed = tempfile::tempdir().expect("seed");
    let plain = rig(Vec::new(), Vec::new(), Resolver::new()).await;
    let offline = InstallOptions { offline: true, ..InstallOptions::default() };
    let spec_plain = spec("alpha", vec![binary_method(&plain.server.base(), "1.0.0")], &json!({}), None);
    let err = plain.installer.install(&spec_plain, offline.clone(), None, &NoEvents).await.unwrap_err();
    assert!(matches!(&err, InstallError::Offline { missing } if missing == &["agent-1.0.0.tar.gz"]), "{err}");
    assert_eq!(plain.server.hits("/agent-1.0.0.tar.gz"), 0);

    std::fs::write(seed.path().join(sha256_hex(&archive)), &archive).unwrap();
    let seeded = rig(Vec::new(), vec![seed.path().to_path_buf()], Resolver::new()).await;
    let spec_seeded = spec("alpha", vec![binary_method(&seeded.server.base(), "1.0.0")], &json!({}), None);
    drop(seeded.server); // the server is stopped: any request would fail
    let record: InstalledRecord =
        seeded.installer.install(&spec_seeded, offline, None, &NoEvents).await.expect("seeded install");
    assert_eq!(record.version, "1.0.0");
}

/// A program that only exits 3: passes the magic-bytes check, must fail the mandatory verification
/// probe (`--version` and the handshake fallback) and never become active — even with no verifier passed.
#[tokio::test]
async fn a_broken_program_is_never_activated() {
    let bytes = build_tar_gz(&[
        Entry::Dir { name: "agent-1.0.0".into() },
        Entry::Dir { name: "agent-1.0.0/bin".into() },
        Entry::File {
            name: "agent-1.0.0/bin/agent".into(),
            data: b"#!/bin/sh\nexit 3\n".to_vec(),
            mode: 0o755,
        },
    ]);
    let rig = rig(
        vec![("/agent-1.0.0.tar.gz".to_owned(), Route::Body(bytes.clone()))],
        Vec::new(),
        Resolver::new(),
    )
    .await;
    let method = json!({ "method": "binary", "version": "1.0.0", "targets": { host_key(): {
        "url": format!("{}/agent-1.0.0.tar.gz", rig.server.base()), "sha256": sha256_hex(&bytes),
        "format": "tar.gz", "cmd": "agent-1.0.0/bin/agent", "args": ["--acp"] } } });
    let spec = spec("alpha", vec![method], &json!({}), None);
    let err = rig.installer.install(&spec, InstallOptions::default(), None, &NoEvents).await.unwrap_err();
    assert!(matches!(&err, InstallError::VerifyFailed(_)), "{err}");
    assert!(rig.installer.installed(&AgentId::new("alpha")).is_none(), "nothing may be installed");
    assert_eq!(active_version(&rig.data, "alpha"), None, "nothing may be activated");
    assert!(!agent_dir(&rig, "alpha").join("1.0.0").exists(), "the broken version is removed");
}

/// Unreviewed update, honestly: without acceptance the target version is refused; with it, the target
/// version is what gets built, verified and activated (the fake npm installs the manifest's version).
#[tokio::test]
async fn unreviewed_npm_update_installs_the_requested_version_or_fails_honestly() {
    let rig = rig(Vec::new(), Vec::new(), Resolver::new()).await;
    let spec = spec("alpha", vec![npm_method("1.2.3")], &json!({}), None);
    let refused = InstallOptions { version: Some("1.2.4".to_owned()), ..InstallOptions::default() };
    let err = rig.installer.install(&spec, refused, None, &NoEvents).await.unwrap_err();
    assert!(
        matches!(&err, InstallError::UnreviewedVersion { requested, pinned } if requested == "1.2.4" && pinned == "1.2.3"),
        "{err}"
    );
    assert!(rig.installer.installed(&AgentId::new("alpha")).is_none());
    let accepted = InstallOptions {
        version: Some("1.2.4".to_owned()),
        accept_unreviewed: true,
        ..InstallOptions::default()
    };
    let record = rig.installer.install(&spec, accepted, None, &NoEvents).await.expect("unreviewed update");
    assert_eq!(record.version, "1.2.4", "success names the version that was actually built");
    assert_eq!(active_version(&rig.data, "alpha").as_deref(), Some("1.2.4"));
}

/// A binary entry carries exactly one artifact: an unreviewed target version cannot be installed from
/// it, so the update fails instead of reinstalling the pin and reporting success.
#[tokio::test]
async fn unreviewed_binary_update_fails_instead_of_reinstalling_the_pin() {
    let rig = rig(routes(&["1.0.0"]), Vec::new(), Resolver::new()).await;
    let spec = spec("alpha", vec![binary_method(&rig.server.base(), "1.0.0")], &json!({}), None);
    let opts = InstallOptions {
        version: Some("2.0.0".to_owned()),
        accept_unreviewed: true,
        ..InstallOptions::default()
    };
    let err = rig.installer.install(&spec, opts, None, &NoEvents).await.unwrap_err();
    assert!(
        matches!(&err, InstallError::VersionUnavailable { requested, pinned } if requested == "2.0.0" && pinned == "1.0.0"),
        "{err}"
    );
    assert!(rig.installer.installed(&AgentId::new("alpha")).is_none(), "the pin was not quietly installed");
    assert_eq!(rig.server.hits("/agent-1.0.0.tar.gz"), 0, "nothing was downloaded for a refused target");
}

/// The npm confirmation lives in the installer now, not only in the HTTP layer: no caller runs the
/// rebuild path without it, and the agent-id alias confirms (translated to the method's text).
#[tokio::test]
async fn npm_confirm_is_enforced_by_the_installer_and_accepts_the_agent_id() {
    let rig = rig(Vec::new(), Vec::new(), Resolver::new()).await;
    let mut method = npm_method("1.2.3");
    method["confirm"] = json!("Run the rebuild scripts of fake-agent");
    let spec = spec("alpha", vec![method], &json!({}), None);
    let err = rig.installer.install(&spec, InstallOptions::default(), None, &NoEvents).await.unwrap_err();
    assert!(
        matches!(&err, InstallError::ConfirmationRequired { text } if text == "Run the rebuild scripts of fake-agent"),
        "{err}"
    );
    let by_id = InstallOptions { confirm: Some("alpha".to_owned()), ..InstallOptions::default() };
    let record = rig.installer.install(&spec, by_id, None, &NoEvents).await.expect("id confirms");
    assert_eq!(record.version, "1.2.3");
}

/// A binary without a published checksum takes the same confirmation path as npm: refused without it
/// (naming the generated text), accepted with the agent id or the text.
#[tokio::test]
async fn binary_without_checksum_needs_the_same_confirmation_as_npm() {
    let rig = rig(routes(&["1.0.0"]), Vec::new(), Resolver::new()).await;
    let method = json!({ "method": "binary", "version": "1.0.0", "targets": { host_key(): {
        "url": format!("{}/agent-1.0.0.tar.gz", rig.server.base()),
        "format": "tar.gz", "cmd": "agent-1.0.0/bin/agent", "args": ["--acp"] } } });
    let spec = spec("alpha", vec![method], &json!({}), None);
    let err = rig.installer.install(&spec, InstallOptions::default(), None, &NoEvents).await.unwrap_err();
    assert!(
        matches!(&err, InstallError::ConfirmationRequired { text } if text == "Install agent-1.0.0.tar.gz without a published checksum"),
        "{err}"
    );
    let by_id = InstallOptions { confirm: Some("alpha".to_owned()), ..InstallOptions::default() };
    let record = rig.installer.install(&spec, by_id, None, &NoEvents).await.expect("id confirms binary");
    assert_eq!(record.version, "1.0.0");
}
