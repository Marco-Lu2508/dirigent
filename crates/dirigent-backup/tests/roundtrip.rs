//! Round trip, wrong passphrase, flipped bits, truncation and plaintext absence (PFP3 acceptance 1, 2, 5).
#![allow(clippy::expect_used)] // test code: a failed setup step should panic with its message

use std::fs::{self, File};
use std::io::BufReader;
use std::path::Path;

use age::secrecy::SecretString;
use dirigent_backup::restore::{Limits, restore, stage};
use dirigent_backup::{BackupError, write_backup};
use dirigent_types::platform::BackupScope;

const SETTINGS: &str = "{\"theme\":\"dark\",\"marker\":\"PLAINTEXT-MARKER-4471\"}";
const PROJECTS: &str = "[{\"id\":\"p1\",\"name\":\"demo\"}]";
const TASKS: &str = "[{\"id\":\"t1\"},{\"id\":\"t2\"}]";

fn pass(text: &str) -> SecretString {
    SecretString::from(text.to_owned())
}

/// Writes the three synthetic data files of a fixture workspace into `root`.
fn fixture(root: &Path) {
    fs::write(root.join("settings.json"), SETTINGS).expect("settings");
    fs::write(root.join("projects.json"), PROJECTS).expect("projects");
    fs::write(root.join("tasks.json"), TASKS).expect("tasks");
}

/// Writes a backup of all three scopes of `src` into `dir` and returns its path and bytes.
fn make_backup(src: &Path, dir: &Path, passphrase: &SecretString) -> (std::path::PathBuf, Vec<u8>) {
    let out = dir.join("backup.dgb");
    let all = [BackupScope::Settings, BackupScope::Projects, BackupScope::Tasks];
    write_backup(src, &all, passphrase, &out).expect("backup");
    let bytes = fs::read(&out).expect("read backup");
    (out, bytes)
}

#[test]
fn round_trip_restores_byte_identical_files() {
    let src = tempfile::tempdir().expect("src");
    let dst = tempfile::tempdir().expect("dst");
    let work = tempfile::tempdir().expect("work");
    fixture(src.path());
    let p = pass("round-trip-passphrase");
    let (out, _) = make_backup(src.path(), work.path(), &p);
    let staged =
        stage(BufReader::new(File::open(&out).expect("open")), &p, Limits::default()).expect("stage");
    restore(&staged, dst.path(), true, false).expect("restore");
    for name in ["settings.json", "projects.json", "tasks.json"] {
        let original = fs::read(src.path().join(name)).expect("src");
        let restored = fs::read(dst.path().join(name)).expect("dst");
        assert_eq!(original, restored, "{name} differs after round trip");
    }
}

#[test]
fn wrong_passphrase_writes_nothing_and_leaks_no_secret() {
    let src = tempfile::tempdir().expect("src");
    let dst = tempfile::tempdir().expect("dst");
    let work = tempfile::tempdir().expect("work");
    fixture(src.path());
    let good = pass("right-passphrase-77");
    let wrong = pass("wrong-passphrase-88");
    let (out, _) = make_backup(src.path(), work.path(), &good);
    let err = stage(BufReader::new(File::open(&out).expect("open")), &wrong, Limits::default())
        .expect_err("wrong passphrase must fail");
    assert!(matches!(err, BackupError::Decrypt), "got {err:?}");
    let text = err.to_string();
    assert!(!text.contains("wrong-passphrase-88"), "passphrase leaked into error text");
    assert!(!text.contains("right-passphrase-77"), "passphrase leaked into error text");
    assert_eq!(fs::read_dir(dst.path()).expect("dir").count(), 0, "files were written");
}

#[test]
fn flipped_bit_in_header_body_or_tag_is_rejected() {
    let src = tempfile::tempdir().expect("src");
    let work = tempfile::tempdir().expect("work");
    fixture(src.path());
    let p = pass("flip-passphrase-99");
    let (out, bytes) = make_backup(src.path(), work.path(), &p);
    let prefix = dirigent_backup::crypto::PREFIX_LEN;
    let header_at = prefix + 30;
    let body_at = prefix + (bytes.len() - prefix) / 2;
    let tag_at = bytes.len() - 3;
    for at in [header_at, body_at, tag_at] {
        let mut bad = bytes.clone();
        bad[at] ^= 0x01;
        let tampered = work.path().join("tampered.dgb");
        fs::write(&tampered, &bad).expect("write");
        let result = stage(BufReader::new(File::open(&tampered).expect("open")), &p, Limits::default());
        assert!(result.is_err(), "flipped bit at offset {at} was accepted");
    }
    assert!(out.exists());
}

#[test]
fn truncated_archive_is_rejected() {
    let src = tempfile::tempdir().expect("src");
    let work = tempfile::tempdir().expect("work");
    fixture(src.path());
    let p = pass("truncate-passphrase-11");
    let (_, bytes) = make_backup(src.path(), work.path(), &p);
    for keep in [bytes.len() - 1, bytes.len() / 2, dirigent_backup::crypto::PREFIX_LEN + 4] {
        let cut = work.path().join("cut.dgb");
        fs::write(&cut, &bytes[..keep]).expect("write");
        let result = stage(BufReader::new(File::open(&cut).expect("open")), &p, Limits::default());
        assert!(result.is_err(), "truncation to {keep} bytes was accepted");
    }
}

#[test]
fn plaintext_marker_is_absent_from_the_ciphertext() {
    let src = tempfile::tempdir().expect("src");
    let work = tempfile::tempdir().expect("work");
    fixture(src.path());
    let p = pass("marker-passphrase-22");
    let (_, bytes) = make_backup(src.path(), work.path(), &p);
    let needle = b"PLAINTEXT-MARKER-4471";
    assert!(!bytes.windows(needle.len()).any(|w| w == needle), "plaintext found in backup");
}
