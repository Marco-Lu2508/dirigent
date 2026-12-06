//! Acceptance tests of ED7: directory listing and file kind sniffing.
//!
//! Fixtures live in a temporary directory under `TMPDIR` (the scratch directory). Files outside the root are siblings
//! of the root, never inside it. Content is synthetic and written by hand. The listing is taken from the subdirectory
//! `list/`, because a `WorkspacePath` cannot name the root itself.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::fs;
use std::path::{Path, PathBuf};

use dirigent_files::{WorkspaceRoot, kind_of, list_dir, list_dir_counted};
use dirigent_types::{DirEntry, FileKind, WorkspacePath};
use tempfile::TempDir;

const TEN_MIB: u64 = 10 * 1024 * 1024;

fn wp(s: &str) -> WorkspacePath {
    WorkspacePath::new(s).unwrap()
}

fn nothing_ignored(_: &WorkspacePath) -> bool {
    false
}

fn names(entries: &[DirEntry]) -> Vec<&str> {
    entries.iter().map(|e| e.name.as_str()).collect()
}

fn find<'a>(entries: &'a [DirEntry], name: &str) -> &'a DirEntry {
    entries.iter().find(|e| e.name == name).unwrap()
}

/// A temporary directory holding `root/list/` with `b.txt`, `A.md`, `C.md`, `dir/` and `.hidden`.
fn fixture() -> (TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("root");
    let list = root.join("list");
    fs::create_dir_all(list.join("dir")).unwrap();
    fs::write(list.join("b.txt"), b"bee\n").unwrap();
    fs::write(list.join("A.md"), b"# Alpha\n").unwrap();
    fs::write(list.join("C.md"), b"# Charlie\n").unwrap();
    fs::write(list.join(".hidden"), b"hidden text\n").unwrap();
    (tmp, root)
}

fn register(root: &Path) -> WorkspaceRoot {
    WorkspaceRoot::register(root).unwrap()
}

// Test 1: directories first, then names case-insensitively; `.hidden` sorts by byte order (0x2E before letters).
#[test]
fn listing_sorts_dirs_first_then_case_insensitive_names() {
    let (_tmp, root) = fixture();
    let reg = register(&root);
    let entries = list_dir(&reg, &wp("list"), &nothing_ignored).unwrap();
    assert_eq!(names(&entries), ["dir", ".hidden", "A.md", "b.txt", "C.md"]);
    assert!(entries[0].is_dir);
    assert_eq!(entries[0].path, wp("list/dir"));
}

// Test 2: kinds by magic bytes and extension.
#[test]
fn kind_follows_magic_bytes_and_extension() {
    let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];
    assert_eq!(kind_of(Path::new("a.png"), &png, 12, "png"), FileKind::Image);
    assert_eq!(kind_of(Path::new("a.jpg"), &png, 12, "jpg"), FileKind::Binary);
    assert_eq!(kind_of(Path::new("a.pdf"), b"%PDF-1.7\n", 9, "pdf"), FileKind::Pdf);
    let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>";
    assert_eq!(kind_of(Path::new("a.svg"), svg, svg.len() as u64, "svg"), FileKind::Binary);
}

// Test 3: the size bar of the open limit.
#[test]
fn size_over_ten_mib_is_too_large_and_exact_limit_is_text() {
    let text = b"hello\n";
    assert_eq!(kind_of(Path::new("big.txt"), text, TEN_MIB + 1, "txt"), FileKind::TooLarge);
    assert_eq!(kind_of(Path::new("edge.txt"), text, TEN_MIB, "txt"), FileKind::Text);
}

// Test 4: NUL and invalid UTF-8 are binary; a UTF-8 BOM is text.
#[test]
fn nul_and_invalid_utf8_are_binary_and_bom_is_text() {
    assert_eq!(kind_of(Path::new("n.txt"), b"abc\0def", 7, "txt"), FileKind::Binary);
    assert_eq!(kind_of(Path::new("i.txt"), &[b'a', 0xFF, b'b'], 3, "txt"), FileKind::Binary);
    let bom = [0xEF, 0xBB, 0xBF, b'h', b'i'];
    assert_eq!(kind_of(Path::new("b.txt"), &bom, 5, "txt"), FileKind::Text);
}

// Test 5: a symlink to a text file outside the root is listed as a binary non-directory with size 0. Its target
// content is never sniffed: a sniffed `.txt` target would be `Text` with its real size.
#[cfg(unix)]
#[test]
fn outside_symlink_is_listed_as_binary_without_reading_target() {
    let (tmp, root) = fixture();
    let outside = tmp.path().join("outside.txt");
    fs::write(&outside, b"outside content, plain text\n").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("list/link.txt")).unwrap();
    let reg = register(&root);
    let entries = list_dir(&reg, &wp("list"), &nothing_ignored).unwrap();
    let link = find(&entries, "link.txt");
    assert!(!link.is_dir);
    assert_eq!(link.kind, FileKind::Binary);
    assert_eq!(link.size, 0);
}

// Test 6: a non-UTF-8 name is skipped and counted; the rest of the listing is returned.
#[cfg(unix)]
#[test]
fn non_utf8_name_is_skipped_and_counted() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let (_tmp, root) = fixture();
    let bad = OsStr::from_bytes(&[b'b', 0xFF, b'.', b't', b'x', b't']);
    fs::write(root.join("list").join(bad), b"x").unwrap();
    let reg = register(&root);
    let listing = list_dir_counted(&reg, &wp("list"), &nothing_ignored).unwrap();
    assert_eq!(listing.skipped, 1);
    assert_eq!(names(&listing.entries), ["dir", ".hidden", "A.md", "b.txt", "C.md"]);
}
