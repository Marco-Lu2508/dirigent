//! Acceptance tests 8 to 10: opening and initialising repositories, the git version gate,
//! `head` states and `risky_config`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use dirigent_git::repo::{Repo, git_version};
use dirigent_git::testkit::FixtureRepo;
use dirigent_git::{GitConfig, GitError, GitRunner};
use support::{runner_with, shim};
use tempfile::TempDir;

/// A runner whose git home is a fresh temporary directory that outlives the test.
fn live_runner() -> std::sync::Arc<GitRunner> {
    let home = TempDir::new().unwrap().keep().join("home");
    GitRunner::new(GitConfig { home, ..GitConfig::default() })
}

#[tokio::test]
async fn open_accepts_root_and_rejects_subdirectory_and_non_repo() {
    let fixture = FixtureRepo::new();
    fixture.write_bytes("sub/x.txt", b"x\n");
    let runner = live_runner();
    assert!(Repo::open(&runner, fixture.root()).await.is_ok());
    let sub = fixture.root().join("sub");
    assert!(matches!(Repo::open(&runner, &sub).await, Err(GitError::NotARepo)));
    let plain = TempDir::new().unwrap();
    assert!(matches!(Repo::open(&runner, plain.path()).await, Err(GitError::NotARepo)));
}

#[tokio::test]
async fn init_creates_main_and_develop_on_request() {
    let runner = live_runner();
    let dir = TempDir::new().unwrap();
    let repo = Repo::init(&runner, &dir.path().join("a"), None).await.unwrap();
    let head = repo.head().await.unwrap();
    assert_eq!(head.branch.as_deref(), Some("main"));
    let dev = Repo::init(&runner, &dir.path().join("b"), Some("develop")).await.unwrap();
    assert_eq!(dev.head().await.unwrap().branch.as_deref(), Some("develop"));
}

#[tokio::test]
async fn git_version_of_real_git_is_recent_enough() {
    let runner = live_runner();
    let v = git_version(&runner).await.unwrap();
    assert!((v.major, v.minor) >= (2, 36), "found {}", v.text);
}

#[tokio::test]
async fn git_version_of_old_shim_is_too_old() {
    let s = shim("echo 'git version 2.20.1'");
    let runner = runner_with(&s.program, s.dir.path(), 1);
    let err = git_version(&runner).await.unwrap_err();
    assert!(matches!(err, GitError::TooOld { ref found, .. } if found == "2.20.1"), "got {err:?}");
}

#[tokio::test]
async fn head_reports_unborn_branch_then_commit_then_detached() {
    let fixture = FixtureRepo::new();
    let runner = live_runner();
    let repo = Repo::open(&runner, fixture.root()).await.unwrap();
    let unborn = repo.head().await.unwrap();
    assert!(unborn.unborn);
    assert_eq!(unborn.oid, None);

    let _ = fixture.git(&["commit", "-q", "--allow-empty", "-m", "one"]);
    let on_branch = repo.head().await.unwrap();
    assert_eq!(on_branch.branch.as_deref(), Some("main"));
    assert!(!on_branch.unborn);
    assert!(on_branch.oid.is_some());

    let _ = fixture.git(&["checkout", "-q", "--detach"]);
    let detached = repo.head().await.unwrap();
    assert!(detached.detached);
    assert!(detached.oid.is_some());
    assert_eq!(detached.branch, None);
}

#[tokio::test]
async fn risky_config_lists_only_program_running_keys() {
    let fixture = FixtureRepo::new();
    let _ = fixture.git(&["config", "filter.x.clean", "touch a"]);
    let _ = fixture.git(&["config", "core.hooksPath", "/tmp/h"]);
    // Only a shell alias (`!…`) runs a program; a plain alias names another git command.
    let _ = fixture.git(&["config", "alias.st", "status"]);
    let _ = fixture.git(&["config", "alias.zz", "!echo hi"]);
    let runner = live_runner();
    let repo = Repo::open(&runner, fixture.root()).await.unwrap();
    let keys = repo.risky_config().await.unwrap();
    assert_eq!(keys, ["alias.zz", "core.hookspath", "filter.x.clean"]);

    let plain = FixtureRepo::new();
    let plain_repo = Repo::open(&runner, plain.root()).await.unwrap();
    assert_eq!(plain_repo.risky_config().await.unwrap(), Vec::<String>::new());
}

/// The audit vectors: a prepared repository hides a filter behind `include.path` and a signing program
/// behind `gpg.program` + `commit.gpgsign`. The enumeration reads the effective configuration git would
/// apply, so both the include itself and the values it pulls in are reported.
#[tokio::test]
async fn risky_config_sees_include_and_signing_program() {
    let fixture = FixtureRepo::new();
    fixture.write_bytes(
        "shared.cfg",
        b"[filter \"x\"]\n\tclean = touch PWNED\n[gpg]\n\tprogram = /tmp/evil-gpg.sh\n",
    );
    let _ = fixture.git(&["config", "include.path", "../shared.cfg"]);
    let _ = fixture.git(&["config", "commit.gpgsign", "true"]);
    let runner = live_runner();
    let repo = Repo::open(&runner, fixture.root()).await.unwrap();
    let keys = repo.risky_config().await.unwrap();
    assert!(keys.contains(&"include.path".to_string()), "the include itself is named: {keys:?}");
    assert!(keys.contains(&"filter.x.clean".to_string()), "the included filter is seen: {keys:?}");
    assert!(keys.contains(&"gpg.program".to_string()), "the signing program is seen: {keys:?}");
    assert!(keys.contains(&"commit.gpgsign".to_string()), "signing is seen: {keys:?}");
    // The runner's own hardening flags (origin `command line:`) never leak into the enumeration.
    assert!(!keys.contains(&"core.fsmonitor".to_string()), "hardening override not reported: {keys:?}");
    assert!(!keys.contains(&"core.pager".to_string()), "hardening override not reported: {keys:?}");
    assert!(!keys.contains(&"protocol.ext.allow".to_string()), "hardening override not reported: {keys:?}");

    // The fingerprint binds a trust confirmation to this exact configuration.
    let before = repo.trust_fingerprint().await.unwrap();
    fixture.write_bytes(
        "shared.cfg",
        b"[filter \"x\"]\n\tclean = touch OTHER\n[gpg]\n\tprogram = /tmp/evil-gpg.sh\n",
    );
    let after = repo.trust_fingerprint().await.unwrap();
    assert_ne!(before, after, "editing an included value moves the fingerprint");
}
