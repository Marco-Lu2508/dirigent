//! Acceptance tests of ED6: path safety and workspace root resolution.
//!
//! Symlink fixtures live in a temporary directory (under `TMPDIR`, which points at the scratch directory); the
//! outside targets are siblings of the root, never inside it.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::fs;
use std::path::{Path, PathBuf};

use dirigent_files::{FilesError, WorkspaceRoot};
use dirigent_types::{PathError, WorkspacePath};
use tempfile::TempDir;

fn wp(s: &str) -> WorkspacePath {
    WorkspacePath::new(s).unwrap()
}

/// A temporary directory holding `root/dir/a.txt`. Returns the guard and the (non-canonical) root path.
fn fixture() -> (TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("root");
    fs::create_dir_all(root.join("dir")).unwrap();
    fs::write(root.join("dir/a.txt"), b"a").unwrap();
    (tmp, root)
}

fn register(root: &Path) -> WorkspaceRoot {
    WorkspaceRoot::register(root).unwrap()
}

// Test 1: an existing file resolves under the canonical root.
#[test]
fn existing_file_resolves_under_canonical_root() {
    let (_tmp, root) = fixture();
    let reg = register(&root);
    let got = reg.resolve(&wp("dir/a.txt")).unwrap();
    assert!(got.ends_with("dir/a.txt"), "got {got:?}");
    assert!(got.starts_with(fs::canonicalize(&root).unwrap()), "got {got:?}");
}

// Test 2: a percent-encoded `..` is a literal name, not a parent reference.
#[test]
fn percent_encoded_dotdot_is_a_literal_name() {
    let (_tmp, root) = fixture();
    let reg = register(&root);
    let p = wp("%2e%2e/x");
    // No such directory: the literal name is joined under the root and is not found, nothing escapes.
    assert_eq!(reg.resolve(&p), Err(FilesError::NotFound));
    // With a real directory named `%2e%2e`, the literal name resolves inside the root, not to the parent.
    fs::create_dir(root.join("%2e%2e")).unwrap();
    fs::write(root.join("%2e%2e/x"), b"x").unwrap();
    let got = reg.resolve(&p).unwrap();
    assert!(got.ends_with("%2e%2e/x"), "got {got:?}");
    assert!(got.starts_with(fs::canonicalize(&root).unwrap()), "got {got:?}");
}

// Test 3: symlinks whose target lies outside the root are refused, at the final component, in the middle of
// the path, when dangling, and for a sibling directory that shares the root's name as a string prefix.
#[cfg(unix)]
#[test]
fn symlink_out_of_root_is_refused() {
    let (tmp, root) = fixture();
    let outside = tmp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret.txt"), b"s").unwrap();
    let sibling = tmp.path().join("root-evil");
    fs::create_dir(&sibling).unwrap();
    fs::write(sibling.join("x"), b"x").unwrap();

    std::os::unix::fs::symlink(outside.join("secret.txt"), root.join("link")).unwrap();
    std::os::unix::fs::symlink(sibling.join("x"), root.join("evil")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("outdir")).unwrap();
    std::os::unix::fs::symlink(outside.join("missing"), root.join("dangling")).unwrap();
    let reg = register(&root);

    // final component
    assert_eq!(reg.resolve(&wp("link")), Err(FilesError::PathEscapesRoot));
    // sibling directory whose name starts with the root's name
    assert_eq!(reg.resolve(&wp("evil")), Err(FilesError::PathEscapesRoot));
    // intermediate component
    assert_eq!(reg.resolve(&wp("outdir/secret.txt")), Err(FilesError::PathEscapesRoot));
    // dangling link to outside: the target cannot be checked, so it is refused
    assert_eq!(reg.resolve(&wp("dangling")), Err(FilesError::PathEscapesRoot));
}

// Test 4: symlinks whose target lies inside the root are allowed, final and intermediate component.
#[cfg(unix)]
#[test]
fn symlink_inside_root_is_allowed() {
    let (_tmp, root) = fixture();
    std::os::unix::fs::symlink(root.join("dir/a.txt"), root.join("a")).unwrap();
    std::os::unix::fs::symlink(root.join("dir"), root.join("inner")).unwrap();
    let reg = register(&root);
    let canon = fs::canonicalize(&root).unwrap();
    let a = reg.resolve(&wp("a")).unwrap();
    assert!(a.starts_with(&canon), "got {a:?}");
    let inner = reg.resolve(&wp("inner/a.txt")).unwrap();
    assert!(inner.starts_with(&canon), "got {inner:?}");
}

// Test 5: registering a file (not a directory) as the root is refused.
#[test]
fn register_refuses_a_file() {
    let (_tmp, root) = fixture();
    let err = WorkspaceRoot::register(&root.join("dir/a.txt")).unwrap_err();
    assert_eq!(err, FilesError::NotADirectory);
}

// Test 6: a new file whose parent exists resolves; a missing parent gives NotFound.
#[test]
fn new_file_resolves_when_parent_exists() {
    let (_tmp, root) = fixture();
    let reg = register(&root);
    let got = reg.resolve(&wp("dir/new.txt")).unwrap();
    assert!(got.ends_with("dir/new.txt"), "got {got:?}");
    assert!(got.starts_with(fs::canonicalize(&root).unwrap()), "got {got:?}");
    assert_eq!(reg.resolve(&wp("missing/new.txt")), Err(FilesError::NotFound));
}

// Client input that cannot reach `resolve` at all: validation of `WorkspacePath` rejects these first.
#[test]
fn hostile_client_paths_fail_validation() {
    assert_eq!(WorkspacePath::new("/etc/hostname"), Err(PathError::Absolute));
    assert_eq!(WorkspacePath::new("../x"), Err(PathError::DotComponent));
    assert_eq!(WorkspacePath::new("dir/../../x"), Err(PathError::DotComponent));
    assert_eq!(WorkspacePath::new("a\0b"), Err(PathError::Nul));
    assert_eq!(WorkspacePath::new("..\\x"), Err(PathError::Backslash));
    assert_eq!(WorkspacePath::new("C:/x"), Err(PathError::DrivePrefix));
    assert_eq!(WorkspacePath::new(""), Err(PathError::Empty));
    // Non-UTF-8 bytes cannot be expressed as a client path: the JSON decoder refuses them.
    assert!(serde_json::from_slice::<WorkspacePath>(b"\"a\xffb\"").is_err());
}

// Very long paths are refused by the operating system, not by a panic or an escape.
#[test]
fn very_long_paths_are_refused_without_escape() {
    let (_tmp, root) = fixture();
    let reg = register(&root);
    let long_component = "a".repeat(300);
    assert!(reg.resolve(&wp(&long_component)).is_err());
    let deep = vec!["d"; 2000].join("/");
    assert!(reg.resolve(&wp(&deep)).is_err());
}

// Case and Unicode normalisation: a name that differs only by case or by normalisation form must never reach
// outside the root. On a case-sensitive file system it is simply not found.
#[test]
fn case_and_unicode_variants_stay_inside_root() {
    let (_tmp, root) = fixture();
    let reg = register(&root);
    let canon = fs::canonicalize(&root).unwrap();
    for variant in ["DIR/a.txt", "dir/A.TXT", "dir/a\u{0301}.txt", "di\u{0301}r/a.txt"] {
        if let Ok(got) = reg.resolve(&wp(variant)) {
            assert!(got.starts_with(&canon), "{variant:?} resolved outside root: {got:?}");
        }
    }
    #[cfg(target_os = "linux")]
    assert_eq!(reg.resolve(&wp("DIR/a.txt")), Err(FilesError::NotFound));
}
