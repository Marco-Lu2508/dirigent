//! Restore safety: dry run, traversal, absolute paths, symlinks, overwrite refusal and the size limit
//! (PFP3 acceptance 3 and 4 and the security rules of the section).
#![allow(clippy::expect_used)] // test code: a failed setup step should panic with its message

use std::fs::{self, File};
use std::io::BufReader;
use std::path::Path;

use age::secrecy::SecretString;
use dirigent_backup::BackupError;
use dirigent_backup::archive::seal;
use dirigent_backup::restore::{Limits, plan, restore, stage};

fn pass() -> SecretString {
    SecretString::from("safety-passphrase-33".to_owned())
}

/// Builds a backup whose single entry has the raw name `name` and the given type and content.
fn raw_backup(path: &Path, name: &str, kind: tar::EntryType, body: &[u8]) {
    seal(path, &pass(), |builder| {
        let mut header = tar::Header::new_gnu();
        let raw = header.as_old_mut();
        raw.name[..name.len()].copy_from_slice(name.as_bytes());
        header.set_size(body.len() as u64);
        header.set_mode(0o600);
        header.set_entry_type(kind);
        if kind == tar::EntryType::Symlink {
            header.set_link_name("/etc/passwd")?;
            header.set_size(0);
        }
        header.set_cksum();
        builder.append(&header, body)
    })
    .expect("seal raw backup");
}

fn open(path: &Path) -> BufReader<File> {
    BufReader::new(File::open(path).expect("open"))
}

#[test]
fn parent_traversal_entry_is_refused_and_nothing_written() {
    let work = tempfile::tempdir().expect("work");
    let dst = tempfile::tempdir().expect("dst");
    let out = work.path().join("evil.dgb");
    raw_backup(&out, "../../etc/x", tar::EntryType::Regular, b"owned");
    let err = stage(open(&out), &pass(), Limits::default()).expect_err("must refuse");
    assert!(matches!(err, BackupError::UnsafeEntry(_)), "got {err:?}");
    assert_eq!(fs::read_dir(dst.path()).expect("dir").count(), 0);
}

#[test]
fn absolute_path_entry_is_refused() {
    let work = tempfile::tempdir().expect("work");
    let out = work.path().join("abs.dgb");
    raw_backup(&out, "/etc/x", tar::EntryType::Regular, b"owned");
    let err = stage(open(&out), &pass(), Limits::default()).expect_err("must refuse");
    assert!(matches!(err, BackupError::UnsafeEntry(_)), "got {err:?}");
}

#[test]
fn symlink_entry_is_refused() {
    let work = tempfile::tempdir().expect("work");
    let out = work.path().join("link.dgb");
    raw_backup(&out, "settings.json", tar::EntryType::Symlink, b"");
    let err = stage(open(&out), &pass(), Limits::default()).expect_err("must refuse");
    assert!(matches!(err, BackupError::UnsafeEntry(_)), "got {err:?}");
}

#[test]
fn oversized_entry_is_refused_by_the_limit() {
    let work = tempfile::tempdir().expect("work");
    let out = work.path().join("big.dgb");
    raw_backup(&out, "settings.json", tar::EntryType::Regular, &[b'x'; 100]);
    let limits = Limits { max_entry_bytes: 10, max_total_bytes: 1000 };
    let err = stage(open(&out), &pass(), limits).expect_err("must refuse");
    assert!(matches!(err, BackupError::TooLarge(_)), "got {err:?}");
}

#[test]
fn dry_run_lists_plan_and_settings_diff_and_writes_nothing() {
    let work = tempfile::tempdir().expect("work");
    let dst = tempfile::tempdir().expect("dst");
    fs::write(dst.path().join("settings.json"), "{\"theme\":\"dark\"}").expect("seed");
    let out = work.path().join("ok.dgb");
    seal(&out, &pass(), |builder| {
        let body = b"{\"theme\":\"light\"}";
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o600);
        header.set_cksum();
        builder.append_data(&mut header, "settings.json", &body[..])
    })
    .expect("seal");
    let staged = stage(open(&out), &pass(), Limits::default()).expect("stage");
    let planned = plan(&staged, dst.path()).expect("plan");
    assert_eq!(planned.files.len(), 1);
    assert!(planned.files[0].exists);
    assert_eq!(planned.settings_diff.len(), 1);
    assert_eq!(planned.settings_diff[0].key, "theme");
    let outcome = restore(&staged, dst.path(), false, false).expect("dry run");
    assert_eq!(outcome.written.len(), 0);
    let kept = fs::read_to_string(dst.path().join("settings.json")).expect("read");
    assert_eq!(kept, "{\"theme\":\"dark\"}", "dry run changed the target");
}

#[test]
fn existing_file_is_not_overwritten_without_the_flag() {
    let work = tempfile::tempdir().expect("work");
    let dst = tempfile::tempdir().expect("dst");
    fs::write(dst.path().join("settings.json"), "{\"keep\":true}").expect("seed");
    let out = work.path().join("ow.dgb");
    seal(&out, &pass(), |builder| {
        let body = b"{\"keep\":false}";
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o600);
        header.set_cksum();
        builder.append_data(&mut header, "settings.json", &body[..])
    })
    .expect("seal");
    let staged = stage(open(&out), &pass(), Limits::default()).expect("stage");
    let err = restore(&staged, dst.path(), true, false).expect_err("must refuse");
    assert!(matches!(err, BackupError::Overwrite(_)), "got {err:?}");
    let kept = fs::read_to_string(dst.path().join("settings.json")).expect("read");
    assert_eq!(kept, "{\"keep\":true}");
}
