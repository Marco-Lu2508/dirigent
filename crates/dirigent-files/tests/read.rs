//! Acceptance tests of ED9: text read, large-file guard, kind check and range reads, in `crates/dirigent-files`.
//!
//! Fixtures live in a temporary directory under `TMPDIR` (the scratch directory). Content is synthetic and written
//! by hand. The workspace root is the subdirectory `root/`.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::fs;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use dirigent_files::{FilesError, WorkspaceRoot, read_range, read_text};
use dirigent_types::{LineEnding, WorkspacePath};
use tempfile::TempDir;

const MIB: usize = 1024 * 1024;

fn wp(s: &str) -> WorkspacePath {
    WorkspacePath::new(s).unwrap()
}

/// A temporary directory with `root/` created; returns the guard, the root path and a registered root.
fn fixture() -> (TempDir, PathBuf, WorkspaceRoot) {
    let tmp = tempfile::tempdir().unwrap();
    let root_dir = tmp.path().join("root");
    fs::create_dir_all(&root_dir).unwrap();
    let root = WorkspaceRoot::register(&root_dir).unwrap();
    (tmp, root_dir, root)
}

/// Test 3 (read side): a file starting with the BOM is read with `bom true` and its text without the mark.
#[test]
fn bom_file_reads_with_bom_flag() {
    let (_tmp, dir, root) = fixture();
    fs::write(dir.join("b.txt"), "\u{feff}x\n".as_bytes()).unwrap();
    let opened = read_text(&root, &wp("b.txt")).unwrap();
    assert!(opened.bom);
    assert_eq!(opened.text, "x\n");
}

/// CRLF files read as `\n` text with `line_ending Crlf`; a file without `\r\n` reads as LF.
#[test]
fn crlf_file_reads_as_lf_text() {
    let (_tmp, dir, root) = fixture();
    fs::write(dir.join("c.txt"), b"a\r\nb\r\n").unwrap();
    fs::write(dir.join("l.txt"), b"a\nb\n").unwrap();
    let crlf = read_text(&root, &wp("c.txt")).unwrap();
    assert_eq!(crlf.text, "a\nb\n");
    assert_eq!(crlf.line_ending, LineEnding::Crlf);
    let lf = read_text(&root, &wp("l.txt")).unwrap();
    assert_eq!(lf.line_ending, LineEnding::Lf);
}

/// Test 7 (size): a file of 10 MiB + 1 byte is refused with `TooLarge` carrying its exact size.
#[test]
fn file_above_ten_mib_is_too_large_with_exact_size() {
    let (_tmp, dir, root) = fixture();
    let size = 10 * MIB + 1;
    fs::write(dir.join("big.txt"), vec![b'a'; size]).unwrap();
    let err = read_text(&root, &wp("big.txt")).unwrap_err();
    assert_eq!(err, FilesError::TooLarge { size: size as u64 });
}

/// Test 7 (size, boundary): a file of exactly 10 MiB is not refused for its size.
#[test]
fn file_of_exactly_ten_mib_is_read() {
    let (_tmp, dir, root) = fixture();
    fs::write(dir.join("edge.txt"), vec![b'a'; 10 * MIB]).unwrap();
    let opened = read_text(&root, &wp("edge.txt")).unwrap();
    assert_eq!(opened.version.size, (10 * MIB) as u64);
}

/// Test 7 (2 MiB): a 2 MiB text file reads within 2 s on a worker thread. This checks that the read completes, not
/// its speed; the timeout only catches a hang.
#[test]
fn two_mib_text_file_reads_within_timeout() {
    let (_tmp, dir, root) = fixture();
    fs::write(dir.join("two.txt"), "é".repeat(MIB).as_bytes()).unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = read_text(&root, &wp("two.txt")).map(|o| o.version.size);
        let _ = tx.send(result);
    });
    let size = rx.recv_timeout(Duration::from_secs(2)).expect("read did not finish in 2 s").unwrap();
    assert_eq!(size, (MIB * 2) as u64);
}

/// A non-text kind is refused with `NotText`: a PNG by magic bytes, and an SVG by extension.
#[test]
fn non_text_kinds_are_not_text() {
    let (_tmp, dir, root) = fixture();
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    png.extend_from_slice(&[0u8; 16]);
    fs::write(dir.join("i.png"), &png).unwrap();
    fs::write(dir.join("s.svg"), b"<svg/>\n").unwrap();
    assert_eq!(read_text(&root, &wp("i.png")).unwrap_err(), FilesError::NotText);
    assert_eq!(read_text(&root, &wp("s.svg")).unwrap_err(), FilesError::NotText);
}

/// Invalid UTF-8 and NUL bytes in a text-named file give `NotText`.
#[test]
fn invalid_utf8_is_not_text() {
    let (_tmp, dir, root) = fixture();
    fs::write(dir.join("bad.txt"), [b'a', 0xFF, b'b']).unwrap();
    fs::write(dir.join("nul.txt"), [b'a', 0, b'b']).unwrap();
    assert_eq!(read_text(&root, &wp("bad.txt")).unwrap_err(), FilesError::NotText);
    assert_eq!(read_text(&root, &wp("nul.txt")).unwrap_err(), FilesError::NotText);
}

/// A directory gives `NotAFile`, not a read.
#[test]
fn directory_is_not_a_file() {
    let (_tmp, dir, root) = fixture();
    fs::create_dir(dir.join("sub")).unwrap();
    assert_eq!(read_text(&root, &wp("sub")).unwrap_err(), FilesError::NotAFile);
}

/// `read_range` returns the requested bytes, caps `len` at 1 MiB and returns nothing past the end.
#[test]
fn read_range_returns_bytes_capped_and_bounded() {
    let (_tmp, dir, root) = fixture();
    fs::write(dir.join("r.bin"), vec![7u8; 3 * MIB]).unwrap();
    let path = wp("r.bin");
    assert_eq!(read_range(&root, &path, 10, 5).unwrap(), vec![7u8; 5]);
    assert_eq!(read_range(&root, &path, 0, 5 * MIB as u64).unwrap().len(), MIB);
    assert_eq!(read_range(&root, &path, 10 * MIB as u64, 4).unwrap(), Vec::<u8>::new());
}

/// The bounded read (the memory guard behind the metadata fast path): a file larger than the limit is refused after
/// reading at most `limit + 1` bytes, so a file that grew between the size check and the read cannot exhaust memory.
#[test]
fn bounded_read_refuses_a_file_that_is_larger_than_its_limit_without_reading_it_all() {
    let (_tmp, dir, _root) = fixture();
    let path = dir.join("grown.txt");
    fs::write(&path, vec![b'a'; 4096]).unwrap();
    // Within the limit: the whole content comes back.
    assert_eq!(dirigent_files::read_bounded(&path, 4096).unwrap().len(), 4096);
    // One byte over: refused, and the reported size is the number of bytes read (limit + 1), not the file size.
    let err = dirigent_files::read_bounded(&path, 4095).unwrap_err();
    assert_eq!(err, FilesError::TooLarge { size: 4096 });
    // A file far above the limit reports only limit + 1: it was not read to the end.
    fs::write(&path, vec![b'a'; 1_000_000]).unwrap();
    let err = dirigent_files::read_bounded(&path, 1000).unwrap_err();
    assert_eq!(err, FilesError::TooLarge { size: 1001 }, "the read must stop at limit + 1 bytes");
}
