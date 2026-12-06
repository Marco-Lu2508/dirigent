//! Acceptance tests 5 and 6 of TERM2 for the working-directory guard.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::PathBuf;

use dirigent_term::TermError;
use dirigent_term::cwd::resolve_cwd;

/// A fresh temporary root containing `src/`, created by the test. Removed on drop.
struct Fixture {
    base: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let base = std::env::temp_dir().join(format!("dirigent-term-cwd-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("root/src")).unwrap();
        Self { base }
    }

    fn root(&self) -> PathBuf {
        self.base.join("root")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

/// Test 5: an existing relative directory resolves to the canonical `root/src`.
#[test]
fn existing_relative_dir_resolves_inside_root() {
    let fx = Fixture::new("relative");
    let got = resolve_cwd(&fx.root(), &PathBuf::from("src")).unwrap();
    assert_eq!(got, fx.root().canonicalize().unwrap().join("src"));
}

/// Test 5: `../etc` escapes the root and is refused.
#[test]
fn parent_escape_is_outside_root() {
    let fx = Fixture::new("parent");
    let err = resolve_cwd(&fx.root(), &PathBuf::from("../etc")).unwrap_err();
    assert!(matches!(err, TermError::CwdOutsideRoot), "got {err:?}");
}

/// Test 5: a missing relative path is `CwdNotFound`.
#[test]
fn missing_path_is_not_found() {
    let fx = Fixture::new("missing");
    let err = resolve_cwd(&fx.root(), &PathBuf::from("missing")).unwrap_err();
    assert!(matches!(err, TermError::CwdNotFound), "got {err:?}");
}

/// Test 5: a symlink inside the root that points outside is refused through the canonical check.
#[test]
fn symlink_outside_root_is_outside_root() {
    let fx = Fixture::new("symlink");
    let target = fx.base.join("outside");
    fs::create_dir_all(&target).unwrap();
    std::os::unix::fs::symlink(&target, fx.root().join("link")).unwrap();
    let err = resolve_cwd(&fx.root(), &PathBuf::from("link")).unwrap_err();
    assert!(matches!(err, TermError::CwdOutsideRoot), "got {err:?}");
}

/// Test 6: an absolute path inside the root is accepted; the same directory's absolute path
/// outside the root is rejected.
#[test]
fn absolute_path_inside_accepted_outside_rejected() {
    let fx = Fixture::new("absolute");
    let inside = fx.root().join("src");
    let got = resolve_cwd(&fx.root(), &inside).unwrap();
    assert_eq!(got, inside.canonicalize().unwrap());

    let outside = fx.base.clone();
    let err = resolve_cwd(&fx.root(), &outside).unwrap_err();
    assert!(matches!(err, TermError::CwdOutsideRoot), "got {err:?}");
}
