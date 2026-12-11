//! Restore safety: dry run, traversal, absolute paths, symlinks, overwrite refusal and the size limit
//! (PFP3 acceptance 3 and 4 and the security rules of the section).
#![allow(clippy::expect_used)] // test code: a failed setup step should panic with its message

use std::fs::{self, File};
use std::io::BufReader;
use std::path::Path;

use age::secrecy::SecretString;
use dirigent_backup::BackupError;
use dirigent_backup::archive::seal;
use dirigent_backup::manifest::{DATABASE_FILE, MANIFEST_FILE, Manifest, ManifestFile};
use dirigent_backup::restore::{Limits, plan, restore, stage};
use dirigent_store::Store;
use dirigent_types::platform::BackupScope;
use sha2::{Digest, Sha256};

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

/// Seals a well-formed backup (manifest + database snapshot) from a snapshot of the database at `db_path`.
fn valid_backup(path: &Path, db_path: &Path) {
    let snapshot = path.with_extension("snap.sqlite3");
    let info = dirigent_store::snapshot_database(db_path, &snapshot).expect("snapshot");
    let db_bytes = fs::read(&snapshot).expect("snapshot bytes");
    let db_hash = dirigent_backup::crypto::hex(&Sha256::digest(&db_bytes));
    let manifest = Manifest {
        format: "dirigent-backup".to_owned(),
        manifest_version: 1,
        created_unix_ms: 42,
        schema_version: info.schema_version,
        scopes: vec![BackupScope::Settings],
        files: vec![ManifestFile { name: DATABASE_FILE.to_owned(), bytes: info.bytes, sha256: db_hash }],
    };
    let manifest_bytes = serde_json::to_vec(&manifest).expect("manifest");
    seal(path, &pass(), |builder| {
        for (name, body) in [(MANIFEST_FILE, &manifest_bytes[..]), (DATABASE_FILE, &db_bytes[..])] {
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(0o600);
            builder.append_data(&mut header, name, body)?;
        }
        Ok(())
    })
    .expect("seal");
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
    raw_backup(&out, DATABASE_FILE, tar::EntryType::Symlink, b"");
    let err = stage(open(&out), &pass(), Limits::default()).expect_err("must refuse");
    assert!(matches!(err, BackupError::UnsafeEntry(_)), "got {err:?}");
}

#[test]
fn oversized_entry_is_refused_by_the_limit() {
    let work = tempfile::tempdir().expect("work");
    let out = work.path().join("big.dgb");
    raw_backup(&out, DATABASE_FILE, tar::EntryType::Regular, &[b'x'; 100]);
    let limits = Limits { max_entry_bytes: 10, max_total_bytes: 1000 };
    let err = stage(open(&out), &pass(), limits).expect_err("must refuse");
    assert!(matches!(err, BackupError::TooLarge(_)), "got {err:?}");
}

#[test]
fn dry_run_lists_the_plan_and_writes_nothing() {
    let work = tempfile::tempdir().expect("work");
    let src = tempfile::tempdir().expect("src");
    let dst = tempfile::tempdir().expect("dst");
    {
        let store = Store::open(&src.path().join(DATABASE_FILE)).expect("src store");
        store.set_setting("theme", &serde_json::json!("dark")).expect("src setting");
    }
    {
        let store = Store::open(&dst.path().join(DATABASE_FILE)).expect("dst store");
        store.set_setting("theme", &serde_json::json!("light")).expect("dst setting");
    }
    let out = work.path().join("ok.dgb");
    valid_backup(&out, &src.path().join(DATABASE_FILE));

    let staged = stage(open(&out), &pass(), Limits::default()).expect("stage");
    let planned = plan(&staged, dst.path());
    assert_eq!(planned.files.len(), 1);
    assert_eq!(planned.files[0].name, DATABASE_FILE);
    assert!(planned.files[0].exists);
    assert_eq!(planned.schema_version, staged.manifest.schema_version);
    assert_eq!(planned.scopes, vec![BackupScope::Settings]);

    let outcome = restore(&staged, dst.path(), false, false).expect("dry run");
    assert_eq!(outcome.written.len(), 0);
    assert!(outcome.pre_snapshot.is_none());
    assert!(!dst.path().join("pre-restore").exists(), "a dry run must not snapshot anything");
    let kept = Store::open(&dst.path().join(DATABASE_FILE)).expect("dst reopen");
    assert_eq!(kept.get_setting("theme").expect("read"), Some(serde_json::json!("light")));
}

#[test]
fn existing_database_is_not_replaced_without_the_overwrite_flag() {
    let work = tempfile::tempdir().expect("work");
    let src = tempfile::tempdir().expect("src");
    let dst = tempfile::tempdir().expect("dst");
    {
        let store = Store::open(&src.path().join(DATABASE_FILE)).expect("src store");
        store.set_setting("theme", &serde_json::json!("dark")).expect("src setting");
    }
    {
        let store = Store::open(&dst.path().join(DATABASE_FILE)).expect("dst store");
        store.set_setting("theme", &serde_json::json!("light")).expect("dst setting");
    }
    let out = work.path().join("ow.dgb");
    valid_backup(&out, &src.path().join(DATABASE_FILE));

    let staged = stage(open(&out), &pass(), Limits::default()).expect("stage");
    let err = restore(&staged, dst.path(), true, false).expect_err("must refuse");
    assert!(matches!(err, BackupError::Overwrite(_)), "got {err:?}");
    assert!(!dst.path().join("pre-restore").exists(), "a refused restore must not snapshot");
    let kept = Store::open(&dst.path().join(DATABASE_FILE)).expect("dst reopen");
    assert_eq!(kept.get_setting("theme").expect("read"), Some(serde_json::json!("light")));
}
