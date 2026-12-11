//! Round trip against the real database, wrong passphrase, flipped bits, truncation, plaintext absence,
//! manifest tampering, the pre-restore snapshot, and the empty-backup refusal (PFP3 acceptance 1, 2, 5 plus the
//! snapshot/manifest contract).
#![allow(clippy::expect_used)] // test code: a failed setup step should panic with its message

use std::fs::{self, File};
use std::io::BufReader;
use std::path::Path;

use age::secrecy::SecretString;
use dirigent_backup::archive::seal;
use dirigent_backup::manifest::{DATABASE_FILE, MANIFEST_FILE, Manifest, ManifestFile};
use dirigent_backup::restore::{Limits, restore, stage};
use dirigent_backup::{BackupError, write_backup};
use dirigent_store::Store;
use dirigent_types::platform::BackupScope;
use dirigent_types::{AgentId, SessionId, SessionInfo, SessionState};
use sha2::{Digest, Sha256};

fn pass(text: &str) -> SecretString {
    SecretString::from(text.to_owned())
}

/// A minimal session row to prove rows (not JSON files) survive the round trip.
fn session(id: &str) -> SessionInfo {
    SessionInfo {
        id: SessionId::new(id),
        agent_id: AgentId::new("test-agent"),
        title: format!("Session {id}"),
        cwd: "/tmp/work".to_owned(),
        state: SessionState::Idle,
        created_at_ms: 1_000,
        updated_at_ms: 2_000,
        project_id: None,
        archived_at_ms: None,
        forked_from: None,
        activity: None,
        agent_session_id: None,
        profile: None,
    }
}

/// Creates the real database `<root>/dirigent.sqlite3` with a settings row and one session row.
fn fixture(root: &Path, theme: &str) {
    let store = Store::open(&root.join(DATABASE_FILE)).expect("open store");
    store
        .set_setting("app", &serde_json::json!({ "theme": theme, "marker": "PLAINTEXT-MARKER-4471" }))
        .expect("setting");
    store.insert_session(&session("s1")).expect("session");
}

/// Writes a backup of all scopes of `src` into `dir` and returns its path and bytes.
fn make_backup(src: &Path, dir: &Path, passphrase: &SecretString) -> (std::path::PathBuf, Vec<u8>) {
    let out = dir.join("backup.dgb");
    let all = [BackupScope::Settings, BackupScope::Projects, BackupScope::Tasks];
    write_backup(src, &all, passphrase, &out).expect("backup");
    let bytes = fs::read(&out).expect("read backup");
    (out, bytes)
}

#[test]
fn round_trip_restores_database_rows_into_an_empty_instance() {
    let src = tempfile::tempdir().expect("src");
    let dst = tempfile::tempdir().expect("dst");
    let work = tempfile::tempdir().expect("work");
    fixture(src.path(), "dark");
    let p = pass("round-trip-passphrase");
    let (out, _) = make_backup(src.path(), work.path(), &p);
    let staged =
        stage(BufReader::new(File::open(&out).expect("open")), &p, Limits::default()).expect("stage");
    assert_eq!(staged.manifest.files.len(), 1);
    assert!(staged.manifest.schema_version > 0, "manifest must carry the snapshot schema version");
    assert!(staged.manifest.created_unix_ms > 0, "manifest must carry a creation timestamp");
    restore(&staged, dst.path(), true, false).expect("restore");

    let restored = Store::open(&dst.path().join(DATABASE_FILE)).expect("open restored");
    let setting = restored.get_setting("app").expect("setting").expect("app setting present");
    assert_eq!(setting["theme"], "dark");
    let sessions = restored.list_sessions().expect("sessions");
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].id.as_str(), "s1");
    // The legacy phantom files must not appear: the database is the data.
    assert!(!dst.path().join("settings.json").exists());
}

#[test]
fn restore_takes_a_pre_restore_snapshot_of_the_current_database() {
    let src = tempfile::tempdir().expect("src");
    let dst = tempfile::tempdir().expect("dst");
    let work = tempfile::tempdir().expect("work");
    fixture(src.path(), "dark");
    fixture(dst.path(), "light");
    let p = pass("pre-restore-passphrase");
    let (out, _) = make_backup(src.path(), work.path(), &p);
    let staged =
        stage(BufReader::new(File::open(&out).expect("open")), &p, Limits::default()).expect("stage");
    let outcome = restore(&staged, dst.path(), true, true).expect("restore");

    let pre = outcome.pre_snapshot.expect("pre-restore snapshot path");
    assert!(pre.is_file(), "pre-restore snapshot must exist");
    let sidecar = std::path::PathBuf::from(format!("{}.manifest.json", pre.display()));
    assert!(sidecar.is_file(), "pre-restore manifest sidecar must exist");
    let before = Store::open(&pre).expect("open pre-restore snapshot");
    assert_eq!(before.get_setting("app").expect("setting").expect("present")["theme"], "light");
    drop(before);

    let after = Store::open(&dst.path().join(DATABASE_FILE)).expect("open restored");
    assert_eq!(after.get_setting("app").expect("setting").expect("present")["theme"], "dark");
}

#[test]
fn missing_database_or_empty_scopes_is_an_error_not_an_empty_backup() {
    let empty = tempfile::tempdir().expect("empty");
    let work = tempfile::tempdir().expect("work");
    let p = pass("empty-passphrase");
    let out = work.path().join("none.dgb");
    let err = write_backup(empty.path(), &[BackupScope::Settings], &p, &out).expect_err("must refuse");
    assert!(matches!(err, BackupError::Snapshot(_)), "got {err:?}");
    assert!(!out.exists(), "no archive may be left behind");

    fixture(empty.path(), "dark");
    let err = write_backup(empty.path(), &[], &p, &out).expect_err("must refuse");
    assert!(matches!(err, BackupError::Snapshot(_)), "got {err:?}");
    assert!(!out.exists(), "no archive may be left behind");
}

#[test]
fn manifest_tampering_is_detected_before_any_restore() {
    let src = tempfile::tempdir().expect("src");
    let work = tempfile::tempdir().expect("work");
    fixture(src.path(), "dark");
    let snapshot = work.path().join("snap.sqlite3");
    let info =
        dirigent_store::snapshot_database(&src.path().join(DATABASE_FILE), &snapshot).expect("snapshot");
    let db_bytes = fs::read(&snapshot).expect("snapshot bytes");
    let p = pass("tamper-passphrase");

    // Wrong SHA-256 in the manifest.
    let forged = Manifest {
        format: "dirigent-backup".to_owned(),
        manifest_version: 1,
        created_unix_ms: 1,
        schema_version: info.schema_version,
        scopes: vec![BackupScope::Settings],
        files: vec![ManifestFile {
            name: DATABASE_FILE.to_owned(),
            bytes: info.bytes,
            sha256: "00".repeat(32),
        }],
    };
    seal_archive(&work.path().join("forged.dgb"), &p, &forged, &db_bytes);
    let err = stage(open(&work.path().join("forged.dgb")), &p, Limits::default()).expect_err("must refuse");
    assert!(matches!(&err, BackupError::Manifest(msg) if msg.contains("sha256 mismatch")), "got {err:?}");

    // Wrong size in the manifest.
    let mut wrong_size = forged.clone();
    wrong_size.files[0].sha256 = hex(&Sha256::digest(&db_bytes));
    wrong_size.files[0].bytes += 1;
    seal_archive(&work.path().join("sized.dgb"), &p, &wrong_size, &db_bytes);
    let err = stage(open(&work.path().join("sized.dgb")), &p, Limits::default()).expect_err("must refuse");
    assert!(matches!(&err, BackupError::Manifest(msg) if msg.contains("size mismatch")), "got {err:?}");

    // No manifest entry at all (legacy shape: database alone, and the old JSON shape).
    seal(&work.path().join("nomanifest.dgb"), &p, |builder| {
        let mut header = tar::Header::new_gnu();
        header.set_size(db_bytes.len() as u64);
        header.set_mode(0o600);
        builder.append_data(&mut header, DATABASE_FILE, &db_bytes[..])
    })
    .expect("seal");
    let err =
        stage(open(&work.path().join("nomanifest.dgb")), &p, Limits::default()).expect_err("must refuse");
    assert!(matches!(&err, BackupError::Manifest(msg) if msg.contains("manifest.json")), "got {err:?}");

    seal(&work.path().join("legacy.dgb"), &p, |builder| {
        let body = b"{\"theme\":\"dark\"}";
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o600);
        builder.append_data(&mut header, "settings.json", &body[..])
    })
    .expect("seal");
    let err = stage(open(&work.path().join("legacy.dgb")), &p, Limits::default()).expect_err("must refuse");
    assert!(matches!(err, BackupError::UnsafeEntry(_)), "got {err:?}");
}

/// Seals an archive from an explicit manifest and database bytes.
fn seal_archive(path: &Path, passphrase: &SecretString, manifest: &Manifest, db_bytes: &[u8]) {
    let manifest_bytes = serde_json::to_vec(manifest).expect("manifest json");
    seal(path, passphrase, |builder| {
        for (name, body) in [(MANIFEST_FILE, &manifest_bytes[..]), (DATABASE_FILE, db_bytes)] {
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(0o600);
            builder.append_data(&mut header, name, body)?;
        }
        Ok(())
    })
    .expect("seal");
}

fn open(path: &Path) -> BufReader<File> {
    BufReader::new(File::open(path).expect("open"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, b| {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
        out
    })
}

#[test]
fn wrong_passphrase_writes_nothing_and_leaks_no_secret() {
    let src = tempfile::tempdir().expect("src");
    let dst = tempfile::tempdir().expect("dst");
    let work = tempfile::tempdir().expect("work");
    fixture(src.path(), "dark");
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
    fixture(src.path(), "dark");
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
    fixture(src.path(), "dark");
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
    fixture(src.path(), "dark");
    let p = pass("marker-passphrase-22");
    let (_, bytes) = make_backup(src.path(), work.path(), &p);
    let needle = b"PLAINTEXT-MARKER-4471";
    assert!(!bytes.windows(needle.len()).any(|w| w == needle), "plaintext found in backup");
}
