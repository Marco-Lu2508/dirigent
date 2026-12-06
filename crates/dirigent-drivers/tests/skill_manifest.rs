//! Acceptance tests for the skill pack manifest, verification and index (P4 PB18).
#![allow(clippy::expect_used)] // test code: a failed setup step should panic with its message

use std::fs;
use std::path::{Path, PathBuf};

use dirigent_drivers::skills::{Index, IndexEntry, IndexFile, PackError, PackManifest, index_path};

/// Synthetic fixture directory for a named pack.
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/skills").join(name)
}

/// Copies a fixture pack into a fresh scratch directory, so a test can change it freely.
fn scratch_copy(name: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    copy_tree(&fixture(name), dir.path());
    dir
}

fn copy_tree(from: &Path, to: &Path) {
    for entry in fs::read_dir(from).expect("read fixture") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            fs::create_dir_all(&target).expect("mkdir");
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy");
        }
    }
}

#[test]
fn valid_pack_loads_with_fixture_values() {
    let pack = PackManifest::load(&fixture("valid_pack")).expect("valid pack loads");
    assert_eq!(pack.manifest.name, "example-pack");
    assert_eq!(pack.manifest.version, "1.0.0");
    assert_eq!(pack.manifest.agent, "example-agent");
    assert_eq!(pack.manifest.files.len(), 2);
}

#[test]
fn escape_path_is_refused_before_any_read() {
    let err = PackManifest::load(&fixture("escape_path")).expect_err("must refuse ..");
    assert!(matches!(err, PackError::PathEscapes { ref path } if path == "../../.bashrc"), "got {err:?}");
}

#[cfg(unix)]
#[test]
fn symlink_out_of_pack_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::os::unix::fs::symlink("/etc/passwd", dir.path().join("link.md")).expect("symlink");
    fs::write(
        dir.path().join("pack.toml"),
        concat!(
            "name = \"example-pack\"\n",
            "version = \"1.0.0\"\n",
            "agent = \"example-agent\"\n",
            "[[files]]\n",
            "path = \"link.md\"\n",
            "sha256 = \"0000000000000000000000000000000000000000000000000000000000000000\"\n",
        ),
    )
    .expect("write manifest");

    let err = PackManifest::load(dir.path()).expect_err("symlink out must be refused");
    assert!(matches!(err, PackError::PathEscapes { ref path } if path == "link.md"), "got {err:?}");
}

#[test]
fn bad_hash_names_the_changed_file() {
    let err = PackManifest::verify(&fixture("bad_hash")).expect_err("one byte changed");
    assert!(matches!(err, PackError::HashMismatch { ref path } if path == "SKILL.md"), "got {err:?}");
}

#[test]
fn valid_pack_verifies() {
    let dir = scratch_copy("valid_pack");
    PackManifest::verify(dir.path()).expect("untouched fixture verifies");
}

#[test]
fn index_round_trip_is_atomic_and_equal() {
    let home = tempfile::tempdir().expect("tempdir");
    let pack = PackManifest::load(&fixture("valid_pack")).expect("load");

    let mut index = Index::default();
    index.packs.insert(pack.manifest.name.clone(), IndexEntry::from_manifest(&pack.manifest));
    index.save(home.path()).expect("save");

    let loaded = Index::load(home.path()).expect("reload");
    assert_eq!(loaded, index);
    assert_eq!(loaded.packs["example-pack"].files[0].path, "SKILL.md");

    // Atomic write: the temporary file is renamed away, nothing else is left next to the index.
    let names: Vec<String> = fs::read_dir(index_path(home.path()).parent().expect("dir"))
        .expect("read dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["index.json".to_owned()]);
}

#[test]
fn missing_index_is_empty() {
    let home = tempfile::tempdir().expect("tempdir");
    let index = Index::load(home.path()).expect("missing index loads as empty");
    assert!(index.packs.is_empty());
}

#[test]
fn index_entry_keeps_manifest_hashes() {
    let pack = PackManifest::load(&fixture("valid_pack")).expect("load");
    let entry = IndexEntry::from_manifest(&pack.manifest);
    assert_eq!(
        entry.files[0],
        IndexFile { path: "SKILL.md".into(), sha256: pack.manifest.files[0].sha256.clone() }
    );
}
