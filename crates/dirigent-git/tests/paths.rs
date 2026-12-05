//! Acceptance test 7: path, reference name and revision checks, and `valid_branch_name`
//! against real git.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use dirigent_git::paths::{check_ref_name, check_rel_path, check_rev, redact_url};
use dirigent_git::repo::Repo;
use dirigent_git::testkit::FixtureRepo;
use dirigent_git::{GitConfig, GitRunner};
use tempfile::TempDir;

#[test]
fn check_rel_path_accepts_ordinary_names() {
    assert!(check_rel_path("src/a b.rs").is_ok());
    assert!(check_rel_path("ü/ß.txt").is_ok());
}

#[test]
fn check_rel_path_rejects_unsafe_names() {
    for bad in ["", "/etc/passwd", "../x", "a/../b", "a\\b", "a\u{0}b"] {
        assert!(check_rel_path(bad).is_err(), "accepted {bad:?}");
    }
    let long = "a".repeat(4097);
    assert!(check_rel_path(&long).is_err(), "accepted a 4,097-byte path");
}

#[test]
fn check_ref_name_rejects_option_like_and_spaced_names() {
    for bad in ["-x", "--upload-pack=x", "a..b", "a b"] {
        assert!(check_ref_name(bad).is_err(), "accepted {bad:?}");
    }
}

#[test]
fn check_rev_accepts_real_revisions_and_rejects_options() {
    for good in ["HEAD~3", "origin/main", "v1.0^{}", "0123456789abcdef0123456789abcdef01234567"] {
        assert!(check_rev(good).is_ok(), "rejected {good:?}");
    }
    for bad in ["--x", "a b", "a".repeat(300).as_str()] {
        assert!(check_rev(bad).is_err(), "accepted {bad:?}");
    }
}

#[test]
fn redact_url_removes_only_userinfo() {
    assert_eq!(redact_url("https://u:***@h/x.git"), "https://h/x.git");
}

#[tokio::test]
async fn valid_branch_name_asks_real_git() {
    let fixture = FixtureRepo::new();
    let _ = fixture.git(&["commit", "-q", "--allow-empty", "-m", "init"]);
    let runner = GitRunner::new(GitConfig {
        home: TempDir::new().unwrap().keep().join("home"),
        ..GitConfig::default()
    });
    let repo = Repo::open(&runner, fixture.root()).await.unwrap();
    assert!(repo.valid_branch_name("ok/name").await.is_ok());
    assert!(repo.valid_branch_name("a..b").await.is_err());
}
