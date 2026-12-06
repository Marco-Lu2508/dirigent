//! Acceptance tests of ED9: atomic save with an expected-version check (D10), in `crates/dirigent-files`.
//!
//! Fixtures live in a temporary directory under `TMPDIR` (the scratch directory). Content is synthetic and written
//! by hand. The workspace root is the subdirectory `root/`; files outside it are siblings, never inside.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::fs;
use std::path::{Path, PathBuf};

use dirigent_files::{FilesError, WorkspaceRoot, read_text, save_text};
use dirigent_types::{FileVersion, LineEnding, WorkspacePath};
use tempfile::TempDir;

const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn wp(s: &str) -> WorkspacePath {
    WorkspacePath::new(s).unwrap()
}

/// The expected version of a file that does not exist yet.
fn empty_version() -> FileVersion {
    FileVersion { size: 0, modified_ms: 0, sha256_hex: EMPTY_SHA256.to_owned() }
}

/// A temporary directory with `root/` created; returns the guard, the root path and a registered root.
fn fixture() -> (TempDir, PathBuf, WorkspaceRoot) {
    let tmp = tempfile::tempdir().unwrap();
    let root_dir = tmp.path().join("root");
    fs::create_dir_all(&root_dir).unwrap();
    let root = WorkspaceRoot::register(&root_dir).unwrap();
    (tmp, root_dir, root)
}

/// The names of the entries in `dir`, sorted.
fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> =
        fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

/// Test 1: a round trip through a new file: the version returned by save equals the version read back.
#[test]
fn round_trip_through_a_new_file() {
    let (_tmp, _dir, root) = fixture();
    let path = wp("a.txt");
    let saved = save_text(&root, &path, "a\nb\n", &empty_version(), LineEnding::Lf, false).unwrap();
    let opened = read_text(&root, &path).unwrap();
    assert_eq!(opened.text, "a\nb\n");
    assert_eq!(opened.line_ending, LineEnding::Lf);
    assert!(!opened.bom);
    assert_eq!(opened.version, saved);
}

/// Test 2: CRLF mode writes `\r\n` on disk, checked byte for byte.
#[test]
fn crlf_mode_writes_crlf_bytes() {
    let (_tmp, dir, root) = fixture();
    save_text(&root, &wp("c.txt"), "a\nb\n", &empty_version(), LineEnding::Crlf, false).unwrap();
    assert_eq!(fs::read(dir.join("c.txt")).unwrap(), b"a\r\nb\r\n");
}

/// Test 3: a BOM read is kept, and a save with `bom` writes the three BOM bytes first.
#[test]
fn bom_is_written_back_first() {
    let (_tmp, dir, root) = fixture();
    save_text(&root, &wp("b.txt"), "x", &empty_version(), LineEnding::Lf, true).unwrap();
    let bytes = fs::read(dir.join("b.txt")).unwrap();
    assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]);
    assert_eq!(&bytes[3..], b"x");
    let opened = read_text(&root, &wp("b.txt")).unwrap();
    assert!(opened.bom);
    assert_eq!(opened.text, "x");
}

/// Test 4: the file changed on disk after the read (same size, other content) gives `Conflict` carrying the current
/// version; the bytes stay as the other writer left them and no temp file remains.
#[test]
fn changed_on_disk_is_a_conflict_and_nothing_is_written() {
    let (_tmp, dir, root) = fixture();
    let path = wp("k.txt");
    fs::write(dir.join("k.txt"), b"one\n").unwrap();
    let opened = read_text(&root, &path).unwrap();
    fs::write(dir.join("k.txt"), b"two\n").unwrap();

    let err = save_text(&root, &path, "mine\n", &opened.version, LineEnding::Lf, false).unwrap_err();
    match err {
        FilesError::Conflict { current } => {
            assert_eq!(current.size, 4);
            assert_ne!(current.sha256_hex, opened.version.sha256_hex);
        }
        other => panic!("expected Conflict, got {other:?}"),
    }
    assert_eq!(fs::read(dir.join("k.txt")).unwrap(), b"two\n");
    assert_eq!(entries(&dir), vec!["k.txt".to_owned()]);
}

/// Test 5: on Unix the mode of the original file (`0o640`) survives the save.
#[cfg(unix)]
#[test]
fn original_mode_is_kept() {
    use std::os::unix::fs::PermissionsExt;
    let (_tmp, dir, root) = fixture();
    let path = wp("m.txt");
    fs::write(dir.join("m.txt"), b"old\n").unwrap();
    fs::set_permissions(dir.join("m.txt"), fs::Permissions::from_mode(0o640)).unwrap();
    let opened = read_text(&root, &path).unwrap();
    save_text(&root, &path, "new\n", &opened.version, LineEnding::Lf, false).unwrap();
    let mode = fs::metadata(dir.join("m.txt")).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o640);
    assert_eq!(fs::read(dir.join("m.txt")).unwrap(), b"new\n");
}

/// A save goes through a rename: the inode of the file changes (a direct write would keep it).
#[cfg(unix)]
#[test]
fn save_replaces_the_file_by_rename() {
    use std::os::unix::fs::MetadataExt;
    let (_tmp, dir, root) = fixture();
    let path = wp("ino.txt");
    fs::write(dir.join("ino.txt"), b"old\n").unwrap();
    let before = fs::metadata(dir.join("ino.txt")).unwrap().ino();
    let opened = read_text(&root, &path).unwrap();
    save_text(&root, &path, "new\n", &opened.version, LineEnding::Lf, false).unwrap();
    assert_ne!(fs::metadata(dir.join("ino.txt")).unwrap().ino(), before);
}

/// Test 6: the target is a directory named like the file; the save fails with `Io` and no temp file remains.
#[test]
fn rename_failure_leaves_no_temp_file() {
    let (_tmp, dir, root) = fixture();
    fs::create_dir(dir.join("d")).unwrap();
    let path = wp("d");
    let err = save_text(&root, &path, "x\n", &empty_version(), LineEnding::Lf, false).unwrap_err();
    assert!(matches!(err, FilesError::Io(_)), "{err:?}");
    assert!(entries(&dir).iter().all(|n| !n.contains(".tmp.")), "{:?}", entries(&dir));
}

/// A missing file with a non-empty expected version is `NotFound`, not a create.
#[test]
fn missing_file_with_a_real_expected_version_is_not_found() {
    let (_tmp, dir, root) = fixture();
    let mut expected = empty_version();
    expected.size = 3;
    let err = save_text(&root, &wp("gone.txt"), "x", &expected, LineEnding::Lf, false).unwrap_err();
    assert_eq!(err, FilesError::NotFound);
    assert_eq!(entries(&dir), Vec::<String>::new());
}

/// A symlink in the root whose target lies outside is refused; the outside file is not touched.
#[cfg(unix)]
#[test]
fn symlink_to_an_outside_file_is_refused() {
    let (tmp, dir, root) = fixture();
    let outside = tmp.path().join("outside.txt");
    fs::write(&outside, b"secret\n").unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("link.txt")).unwrap();
    let err =
        save_text(&root, &wp("link.txt"), "pwned\n", &empty_version(), LineEnding::Lf, false).unwrap_err();
    assert_eq!(err, FilesError::PathEscapesRoot);
    assert_eq!(fs::read(&outside).unwrap(), b"secret\n");
}

/// A symlink whose target lies inside the root is followed: the real file is written and the link is kept.
#[cfg(unix)]
#[test]
fn symlink_inside_the_root_is_kept_and_its_target_written() {
    let (_tmp, dir, root) = fixture();
    fs::write(dir.join("real.txt"), b"old\n").unwrap();
    std::os::unix::fs::symlink(dir.join("real.txt"), dir.join("alias.txt")).unwrap();
    let opened = read_text(&root, &wp("alias.txt")).unwrap();
    save_text(&root, &wp("alias.txt"), "new\n", &opened.version, LineEnding::Lf, false).unwrap();
    assert!(fs::symlink_metadata(dir.join("alias.txt")).unwrap().file_type().is_symlink());
    assert_eq!(fs::read(dir.join("real.txt")).unwrap(), b"new\n");
}
