//! Acceptance tests for the encrypted secrets store (P1-CAT20). Synthetic values only.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests may unwrap; a failed unwrap is a failed test.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use base64::prelude::{BASE64_STANDARD, Engine as _};
use dirigent_store::{SecretError, SecretStore};
use tempfile::TempDir;

const VALUE: &str = "synthetic-value-7f3a9c";
const ENV_KEY_A: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
const ENV_KEY_B: &str = "BAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";

fn values_path(data: &Path) -> std::path::PathBuf {
    data.join("secrets").join("values.enc")
}

fn read_json(data: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(values_path(data)).unwrap()).unwrap()
}

fn write_json(data: &Path, doc: &serde_json::Value) {
    fs::write(values_path(data), serde_json::to_vec(doc).unwrap()).unwrap();
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn round_trip_across_reopen() {
    let dir = TempDir::new().unwrap();
    let store = SecretStore::open(dir.path(), None).unwrap();
    store.put("agent:claude", "api_key", VALUE.as_bytes()).unwrap();
    store.put("agent:claude", "api_key", b"replaced").unwrap();
    store.put("agent:claude", "other", VALUE.as_bytes()).unwrap();

    let reopened = SecretStore::open(dir.path(), None).unwrap();
    assert_eq!(&reopened.get("agent:claude", "api_key").unwrap()[..], b"replaced");
    assert_eq!(&reopened.get("agent:claude", "other").unwrap()[..], VALUE.as_bytes());
    assert_eq!(reopened.names("agent:claude").unwrap(), vec!["api_key".to_owned(), "other".to_owned()]);
    assert_eq!(reopened.names("agent:other").unwrap(), Vec::<String>::new());

    reopened.delete("agent:claude", "other").unwrap();
    assert!(matches!(reopened.get("agent:claude", "other"), Err(SecretError::NotFound)));
    assert!(matches!(reopened.delete("agent:claude", "other"), Err(SecretError::NotFound)));
}

#[test]
fn wrong_env_key_fails_closed() {
    let dir = TempDir::new().unwrap();
    let store = SecretStore::open(dir.path(), Some(ENV_KEY_A)).unwrap();
    store.put("s", "n", VALUE.as_bytes()).unwrap();

    let wrong = SecretStore::open(dir.path(), Some(ENV_KEY_B)).unwrap();
    assert!(matches!(wrong.get("s", "n"), Err(SecretError::Decrypt)));
}

#[test]
fn tampered_ciphertext_fails_closed() {
    let dir = TempDir::new().unwrap();
    let store = SecretStore::open(dir.path(), None).unwrap();
    store.put("s", "n", VALUE.as_bytes()).unwrap();

    let mut doc = read_json(dir.path());
    let ct = doc["entries"][0]["ciphertext"].as_str().unwrap().to_owned();
    let mut raw = BASE64_STANDARD.decode(&ct).unwrap();
    raw[0] ^= 0x01;
    doc["entries"][0]["ciphertext"] = BASE64_STANDARD.encode(&raw).into();
    write_json(dir.path(), &doc);

    assert!(matches!(store.get("s", "n"), Err(SecretError::Decrypt)));
}

#[test]
fn swapped_ciphertexts_fail_closed() {
    let dir = TempDir::new().unwrap();
    let store = SecretStore::open(dir.path(), None).unwrap();
    store.put("s", "first", b"one-value").unwrap();
    store.put("s", "second", b"two-value").unwrap();

    // Move the sealed bytes (nonce and ciphertext) of "first" under the name "second" and vice versa.
    let mut doc = read_json(dir.path());
    let entries = doc["entries"].as_array_mut().unwrap();
    let (a, b) = entries.split_at_mut(1);
    std::mem::swap(&mut a[0]["nonce"], &mut b[0]["nonce"]);
    std::mem::swap(&mut a[0]["ciphertext"], &mut b[0]["ciphertext"]);
    write_json(dir.path(), &doc);

    assert!(matches!(store.get("s", "first"), Err(SecretError::Decrypt)));
    assert!(matches!(store.get("s", "second"), Err(SecretError::Decrypt)));
}

#[test]
fn scope_is_bound_to_the_value() {
    let dir = TempDir::new().unwrap();
    let store = SecretStore::open(dir.path(), None).unwrap();
    store.put("scope-a", "n", b"value").unwrap();

    let mut doc = read_json(dir.path());
    doc["entries"][0]["scope"] = "scope-b".into();
    write_json(dir.path(), &doc);

    assert!(matches!(store.get("scope-b", "n"), Err(SecretError::Decrypt)));
}

#[test]
fn key_and_values_files_are_private() {
    let dir = TempDir::new().unwrap();
    let store = SecretStore::open(dir.path(), None).unwrap();
    store.put("s", "n", VALUE.as_bytes()).unwrap();

    let secrets = dir.path().join("secrets");
    assert_eq!(mode(&secrets), 0o700);
    assert_eq!(mode(&secrets.join("key")), 0o600);
    assert_eq!(mode(&values_path(dir.path())), 0o600);
}

#[test]
fn group_readable_key_file_is_refused() {
    let dir = TempDir::new().unwrap();
    let store = SecretStore::open(dir.path(), None).unwrap();
    store.put("s", "n", VALUE.as_bytes()).unwrap();
    drop(store);

    let key_path = dir.path().join("secrets").join("key");
    fs::set_permissions(&key_path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(SecretStore::open(dir.path(), None), Err(SecretError::KeyFilePermissions)));
}

#[test]
fn environment_key_wins_over_key_file() {
    let dir = TempDir::new().unwrap();
    // Creating the file-key store first leaves a key file behind.
    let file_store = SecretStore::open(dir.path(), None).unwrap();
    file_store.put("s", "from-file", VALUE.as_bytes()).unwrap();
    drop(file_store);

    // With an environment key, the file-key value must not decrypt: the file key was not used.
    let env_store = SecretStore::open(dir.path(), Some(ENV_KEY_A)).unwrap();
    assert!(matches!(env_store.get("s", "from-file"), Err(SecretError::Decrypt)));

    // A fresh directory with an environment key writes no key file at all.
    let fresh = TempDir::new().unwrap();
    let store = SecretStore::open(fresh.path(), Some(ENV_KEY_A)).unwrap();
    store.put("s", "n", VALUE.as_bytes()).unwrap();
    assert!(!fresh.path().join("secrets").join("key").exists());
}

#[test]
fn malformed_env_key_is_rejected_without_echo() {
    let dir = TempDir::new().unwrap();
    let bad = "not-base64-but-secret-looking-text!!";
    let err = SecretStore::open(dir.path(), Some(bad)).unwrap_err();
    assert!(matches!(err, SecretError::InvalidKey));
    assert!(!err.to_string().contains(bad));

    let short = BASE64_STANDARD.encode([7u8; 16]);
    assert!(matches!(SecretStore::open(dir.path(), Some(&short)), Err(SecretError::InvalidKey)));
}

#[test]
fn no_value_or_key_in_debug_or_errors() {
    let dir = TempDir::new().unwrap();
    let store = SecretStore::open(dir.path(), Some(ENV_KEY_A)).unwrap();
    store.put("s", "n", VALUE.as_bytes()).unwrap();

    let debug = format!("{store:?}");
    assert!(debug.contains("SecretStore"));
    assert!(!debug.contains(VALUE));
    assert!(!debug.contains(ENV_KEY_A));

    let wrong = SecretStore::open(dir.path(), Some(ENV_KEY_B)).unwrap();
    let err = wrong.get("s", "n").unwrap_err();
    assert!(!err.to_string().contains(VALUE));
    assert!(!format!("{err:?}").contains(VALUE));
    assert!(!format!("{wrong:?}").contains(ENV_KEY_B));
}

#[test]
fn concurrent_writers_do_not_corrupt_the_file() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(SecretStore::open(dir.path(), None).unwrap());
    let handles: Vec<_> = (0..8)
        .map(|i| {
            let store = Arc::clone(&store);
            std::thread::spawn(move || {
                for j in 0..10 {
                    let name = format!("n{i}-{j}");
                    store.put("s", &name, name.as_bytes()).unwrap();
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }

    let names = store.names("s").unwrap();
    assert_eq!(names.len(), 80);
    for name in &names {
        assert_eq!(&store.get("s", name).unwrap()[..], name.as_bytes());
    }
    // No temp files left behind.
    let leftovers: Vec<_> = fs::read_dir(dir.path().join("secrets"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".tmp-"))
        .collect();
    assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");
}

#[test]
fn invalid_names_are_rejected() {
    let dir = TempDir::new().unwrap();
    let store = SecretStore::open(dir.path(), None).unwrap();
    assert!(matches!(store.put("", "n", b"v"), Err(SecretError::InvalidName)));
    assert!(matches!(store.put("s", "", b"v"), Err(SecretError::InvalidName)));
    assert!(matches!(store.get("s", "a\0b"), Err(SecretError::InvalidName)));
}

#[test]
fn fresh_nonce_per_write() {
    let dir = TempDir::new().unwrap();
    let store = SecretStore::open(dir.path(), None).unwrap();
    store.put("s", "n", VALUE.as_bytes()).unwrap();
    let first = read_json(dir.path())["entries"][0]["nonce"].as_str().unwrap().to_owned();
    store.put("s", "n", VALUE.as_bytes()).unwrap();
    let second = read_json(dir.path())["entries"][0]["nonce"].as_str().unwrap().to_owned();
    assert_ne!(first, second, "nonce must change on every write");
}
