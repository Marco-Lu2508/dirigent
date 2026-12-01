//! Jobs (single flight, global limit, progress, cancel) and update detection.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use dirigent_catalog::Progress;
use dirigent_catalog::testkit::{FixturePackage, FixtureRegistry, Route};
use dirigent_catalog::update::{is_newer, parse_version};
use dirigent_catalog::{
    InstallError, InstallEvents, InstallOptions, InstalledRecord, JobHandle, Jobs, NoEvents, Resolver,
    UpdateChecker,
};
use dirigent_types::catalog::{ChecksumState, InstallMethod, JobKind, JobPhase, JobState, UpdateOffer};
use dirigent_types::ids::AgentId;
use serde_json::json;
use tokio::sync::Semaphore;

use crate::support::{Scripts, agent_archive, agent_dir, binary_method, npm_method, rig, rig_with, spec};

fn record(id: &str, version: &str, method: InstallMethod) -> InstalledRecord {
    InstalledRecord {
        agent_id: AgentId::new(id),
        version: version.to_owned(),
        platform: "test".to_owned(),
        method,
        program: "bin/agent".to_owned(),
        spec_digest: String::new(),
        runtime: None,
        sha256: None,
        integrity: None,
        lockfile_sha256: None,
        checksum: ChecksumState::None,
        size_bytes: 0,
        installed_at_ms: 0,
        dir: "/nonexistent".into(),
        active: false,
    }
}

/// Opens the gate when the test ends, even by a failed assertion: the jobs behind it then finish, and the runtime
/// does not wait for them forever.
struct Release(Arc<Semaphore>);

impl Drop for Release {
    fn drop(&mut self) {
        self.0.add_permits(100);
    }
}

async fn eventually(what: &str, mut ready: impl FnMut() -> bool) {
    for _ in 0..400 {
        if ready() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

#[tokio::test]
async fn two_installs_of_one_agent_run_once_and_return_the_same_record() {
    let routes = vec![("/agent-1.0.0.tar.gz".to_owned(), Route::Body(agent_archive("1.0.0")))];
    let rig = rig(routes, Vec::new(), Resolver::new()).await;
    let spec = spec("alpha", vec![binary_method(&rig.server.base(), "1.0.0")], &json!({}), None);
    let (jobs, runs, gate) = (Jobs::new(), Arc::new(AtomicUsize::new(0)), Arc::new(Semaphore::new(0)));
    let _release = Release(gate.clone());
    let submit = || {
        let (installer, spec, runs, gate) = (rig.installer.clone(), spec.clone(), runs.clone(), gate.clone());
        jobs.submit(spec.id.clone(), JobKind::Install, move |ctx| async move {
            runs.fetch_add(1, Ordering::SeqCst);
            gate.acquire().await.expect("gate").forget();
            installer.install(&spec, InstallOptions::default(), None, &ctx).await
        })
    };
    let (first, second) = (submit(), submit());
    assert_eq!(first.id(), second.id(), "the second request returns the running job");
    gate.add_permits(1);
    let (a, b) = (first.wait().await.expect("first"), second.wait().await.expect("second"));
    assert_eq!(a, b);
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert_eq!(rig.installer.versions(&AgentId::new("alpha")).len(), 1);
    assert_eq!(jobs.list().iter().filter(|v| v.state == JobState::Succeeded).count(), 1);
    assert_eq!(rig.server.hits("/agent-1.0.0.tar.gz"), 1);
}

#[tokio::test]
async fn a_third_agent_waits_while_two_jobs_run() {
    let (jobs, gate) = (Jobs::new(), Arc::new(Semaphore::new(0)));
    let _release = Release(gate.clone());
    let (now, peak) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let start = |name: &'static str| -> JobHandle {
        let (gate, now, peak) = (gate.clone(), now.clone(), peak.clone());
        jobs.submit(AgentId::new(name), JobKind::Install, move |_ctx| async move {
            let current = now.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(current, Ordering::SeqCst);
            gate.acquire().await.expect("gate").forget();
            now.fetch_sub(1, Ordering::SeqCst);
            Ok(record(name, "1.0.0", InstallMethod::Binary))
        })
    };
    let (a, b, c) = (start("a"), start("b"), start("c"));
    eventually("two running", || now.load(Ordering::SeqCst) == 2).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(c.view().state, JobState::Queued);
    assert_eq!(now.load(Ordering::SeqCst), 2, "the third has not started");
    gate.add_permits(3);
    for handle in [&a, &b, &c] {
        handle.wait().await.expect("job finishes");
    }
    assert_eq!(peak.load(Ordering::SeqCst), 2, "never more than two at once");
    assert_eq!(c.view().state, JobState::Succeeded);
}

#[tokio::test]
async fn progress_reaches_listeners_and_cancel_stops_the_job_and_removes_staging() {
    let stalled = Route::Stall { body: agent_archive("1.0.0"), delay: Duration::from_secs(60) };
    let rig = rig(vec![("/agent-1.0.0.tar.gz".to_owned(), stalled)], Vec::new(), Resolver::new()).await;
    let spec = spec("alpha", vec![binary_method(&rig.server.base(), "1.0.0")], &json!({}), None);
    let jobs = Jobs::new();
    let mut events = jobs.subscribe();
    let installer = rig.installer.clone();
    let handle = jobs.submit(spec.id.clone(), JobKind::Install, move |ctx| async move {
        installer.install(&spec, InstallOptions::default(), None, &ctx).await
    });
    let mut watch = handle.watch();
    tokio::time::timeout(Duration::from_secs(10), watch.wait_for(|v| v.phase == Some(JobPhase::Download)))
        .await
        .expect("phase arrives")
        .expect("watch open");
    assert_eq!(handle.view().state, JobState::Running);
    let mut seen = Vec::new();
    while let Ok(view) = events.try_recv() {
        seen.push((view.state, view.phase));
    }
    assert!(
        seen.contains(&(JobState::Queued, None))
            && seen.contains(&(JobState::Running, Some(JobPhase::Download)))
    );
    assert!(jobs.cancel(&handle.id()));
    let err = handle.wait().await.unwrap_err();
    assert!(matches!(*err, InstallError::Cancelled), "{err}");
    assert_eq!(handle.view().state, JobState::Cancelled);
    let staging_left = std::fs::read_dir(agent_dir(&rig, "alpha")).is_ok_and(|d| {
        d.filter_map(Result::ok).any(|e| e.file_name().to_string_lossy().starts_with(".staging-"))
    });
    assert!(!staging_left, "cancel removes staging");
    assert_eq!(rig.installer.versions(&AgentId::new("alpha")), Vec::<InstalledRecord>::new());
    rig.installer.sweep_staging();
    // Direct events: a progress value lands in the job's view.
    let jobs = Jobs::new();
    let h = jobs.submit(AgentId::new("p"), JobKind::Install, |ctx| async move {
        ctx.phase(JobPhase::Download);
        ctx.progress(Progress { downloaded: 5, total: Some(10) });
        NoEvents.phase(JobPhase::Check);
        Err(InstallError::Busy)
    });
    let err = h.wait().await.unwrap_err();
    assert!(matches!(*err, InstallError::Busy));
    let view = h.view();
    assert_eq!((view.state, view.bytes_done, view.bytes_total), (JobState::Failed, 5, Some(10)));
    assert!(view.error.is_some_and(|e| e.contains("another operation")));
}

fn packages(version: &str) -> Vec<FixturePackage> {
    vec![FixturePackage {
        name: "fake-agent".into(),
        version: version.into(),
        bin: None,
        postinstall: None,
        deps: Vec::new(),
        tampered: false,
    }]
}

fn offer(version: &str, reviewed: bool) -> UpdateOffer {
    UpdateOffer { version: version.to_owned(), reviewed, channel: None }
}

#[tokio::test]
async fn update_offers_are_reviewed_only_when_the_catalog_ships_the_version() {
    let installed = record("pi", "1.0.0", InstallMethod::Npm);
    let latest = FixtureRegistry::start(&packages("1.5.0")).await.expect("registry");
    let checker = UpdateChecker::new(latest.base().to_owned(), "http://127.0.0.1:9".to_owned());
    let spec_old = spec("pi", vec![npm_method("1.0.0")], &json!({}), None);
    let got = checker.check(&spec_old, Some(&installed)).await.expect("check");
    assert_eq!((got.offer, got.offline), (Some(offer("1.5.0", false)), false), "npm latest is not reviewed");
    let again = checker.check(&spec_old, Some(&installed)).await.expect("cached");
    assert_eq!(again.offer, Some(offer("1.5.0", false)));
    assert_eq!(latest.hits("/fake-agent"), 1, "the answer is cached");

    let spec_new = spec("pi", vec![npm_method("1.2.0")], &json!({}), None);
    let got = checker.check(&spec_new, Some(&installed)).await.expect("check");
    assert_eq!(got.offer, Some(offer("1.5.0", false)), "the higher unreviewed version wins");
    let same = FixtureRegistry::start(&packages("1.0.0")).await.expect("registry");
    let checker = UpdateChecker::new(same.base().to_owned(), "http://127.0.0.1:9".to_owned());
    let got = checker.check(&spec_new, Some(&installed)).await.expect("check");
    assert_eq!(got.offer, Some(offer("1.2.0", true)), "a catalog pin newer than the install is reviewed");
    let none = checker.check(&spec_old, Some(&installed)).await.expect("check");
    assert_eq!(none.offer, None);
}

#[tokio::test]
async fn offline_gives_no_offer_and_prereleases_are_ignored() {
    let installed = record("pi", "1.0.0", InstallMethod::Npm);
    let spec = spec("pi", vec![npm_method("1.0.0")], &json!({}), None);
    let dead = std::net::TcpListener::bind("127.0.0.1:0").expect("bind").local_addr().expect("addr");
    let checker = UpdateChecker::new(format!("http://{dead}"), "http://127.0.0.1:9".to_owned());
    let got = checker.check(&spec, Some(&installed)).await.expect("offline is not an error");
    assert!(got.offline && got.offer.is_none());
    let newer_pin = crate::support::spec("pi", vec![npm_method("1.2.0")], &json!({}), None);
    let got = checker.check(&newer_pin, Some(&installed)).await.expect("offline is not an error");
    assert!(got.offline && got.offer.is_none(), "not even a catalog pin newer than the install is offered");

    let beta = FixtureRegistry::start(&packages("2.0.0-beta.1")).await.expect("registry");
    let checker = UpdateChecker::new(beta.base().to_owned(), "http://127.0.0.1:9".to_owned());
    let got = checker.check(&spec, Some(&installed)).await.expect("check");
    assert!(!got.offline && got.offer.is_none(), "a prerelease is never offered");
    let pre_pin = crate::support::spec("pi", vec![npm_method("3.0.0-rc.1")], &json!({}), None);
    assert_eq!(checker.check(&pre_pin, Some(&installed)).await.expect("check").offer, None);
}

#[test]
fn versions_compare_as_semver_and_unparsable_ones_by_difference() {
    assert!(is_newer("2026.11.12", "2026.9.3"), "calver parses as semver");
    assert!(!is_newer("1.2.3", "1.2.3") && !is_newer("1.2.2", "1.2.3"));
    assert!(is_newer("1.10.0", "1.9.0"), "not a string comparison");
    assert!(is_newer("nightly-b", "nightly-a") && !is_newer("nightly-a", "nightly-a"));
    assert_eq!(parse_version("v1.2").map(|v| v.to_string()).as_deref(), Some("1.2.0"));
}

/// True while a process with this id exists (signal 0).
fn alive(pid: i32) -> bool {
    rustix::process::Pid::from_raw(pid).is_some_and(|p| rustix::process::test_kill_process(p).is_ok())
}

/// Runs `install` as a job against a fake tool that records its pid and sleeps; cancels; the tool must die.
async fn cancel_kills_the_tool_at(method: serde_json::Value, scripts: Scripts, pid_path: &std::path::Path) {
    let rig = rig_with(Vec::new(), Vec::new(), Resolver::new(), scripts).await;
    let spec = spec("alpha", vec![method], &json!({}), None);
    let jobs = Jobs::new();
    let installer = rig.installer.clone();
    let handle = jobs.submit(spec.id.clone(), JobKind::Install, move |ctx| async move {
        installer.install(&spec, InstallOptions::default(), None, &ctx).await
    });
    eventually("the tool to start", || pid_path.exists()).await;
    let pid: i32 = std::fs::read_to_string(pid_path).expect("pid").trim().parse().expect("number");
    assert!(alive(pid), "the tool runs before the cancel");
    assert!(jobs.cancel(&handle.id()));
    assert!(matches!(*handle.wait().await.unwrap_err(), InstallError::Cancelled));
    eventually("the tool to die", || !alive(pid)).await;
}

#[tokio::test]
async fn cancelling_an_install_kills_a_running_npm() {
    let script = |dir: &str| format!("#!/bin/sh\necho $$ > '{dir}/npm.pid'\nexec sleep 60\n");
    let tmp = tempfile::tempdir().expect("tmp");
    let dir = tmp.path().display().to_string();
    let scripts = Scripts { npm: Some(script(&dir)), uv: None };
    let pid_file = tmp.path().join("npm.pid");
    cancel_kills_the_tool_at(npm_method("1.2.3"), scripts, &pid_file).await;
}

#[tokio::test]
async fn cancelling_an_install_kills_a_running_uv() {
    let tmp = tempfile::tempdir().expect("tmp");
    let script = format!("#!/bin/sh\necho $$ > '{}/uv.pid'\nexec sleep 60\n", tmp.path().display());
    let uv = json!({ "method": "uv", "package": "fake-agent", "version": "1.2.3" });
    let scripts = Scripts { npm: None, uv: Some(script) };
    cancel_kills_the_tool_at(uv, scripts, &tmp.path().join("uv.pid")).await;
}
