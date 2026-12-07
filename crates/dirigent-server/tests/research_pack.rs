//! Acceptance tests for the `research` skill pack (DOC-02, PFP2).
//!
//! The pack is an ordinary CAP-03 pack. These tests use the merged PB18 code: manifest parsing,
//! digest verification and the install index. The install, remove and two-agent tests (acceptance
//! 1 to 3) need the PB19 installer, which is not on main yet; they are not written here and wait
//! for PB19.
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code: a failed setup step should panic with its message

use std::fs;
use std::path::{Path, PathBuf};

use dirigent_drivers::skills::{Index, IndexEntry, PackError, PackManifest, index_path};

/// The research pack in the repository root, found from this crate's manifest directory.
fn pack_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs/research")
}

/// Copies the pack into a fresh temporary directory so a test can change it freely.
fn scratch_copy() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    copy_tree(&pack_dir(), dir.path());
    dir
}

fn copy_tree(from: &Path, to: &Path) {
    for entry in fs::read_dir(from).expect("read pack") {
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

/// Every file the pack lists, by manifest path.
const SKILL_PATHS: [&str; 3] =
    ["skills/web-research/SKILL.md", "skills/citation-check/SKILL.md", "skills/source-table/SKILL.md"];

/// Rejects a pack directory that contains a `scripts/` directory anywhere below it.
///
/// The PB18 loader checks only the files a manifest lists, so it does not see an unlisted
/// `scripts/` tree. The research pack is Markdown only, so this check runs on top of PB18.
fn reject_scripts(dir: &Path) -> Result<(), String> {
    fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).expect("read dir") {
            let entry = entry.expect("entry");
            let path = entry.path();
            if entry.file_type().expect("type").is_dir() {
                if entry.file_name() == "scripts" {
                    found.push(path.clone());
                }
                walk(&path, found);
            }
        }
    }
    let mut found = Vec::new();
    walk(dir, &mut found);
    if found.is_empty() {
        Ok(())
    } else {
        Err(format!("pack contains a scripts directory: {}", found[0].display()))
    }
}

#[test]
fn research_pack_manifest_verifies_with_pb18_code() {
    let pack = PackManifest::verify(&pack_dir()).expect("research pack verifies");
    assert_eq!(pack.manifest.name, "research");
    assert_eq!(pack.manifest.version, "1.0.0");
    assert_eq!(pack.manifest.agent, "any");
    let paths: Vec<&str> = pack.manifest.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, SKILL_PATHS);
}

#[test]
fn research_pack_has_three_skill_directories_and_no_scripts() {
    for path in SKILL_PATHS {
        assert!(pack_dir().join(path).is_file(), "missing {path}");
    }
    reject_scripts(&pack_dir()).expect("no scripts directory in the pack");
}

#[test]
fn research_pack_builds_index_entry() {
    let pack = PackManifest::verify(&pack_dir()).expect("verifies");
    let home = tempfile::tempdir().expect("tempdir");

    let mut index = Index::default();
    index.packs.insert(pack.manifest.name.clone(), IndexEntry::from_manifest(&pack.manifest));
    index.save(home.path()).expect("save index");

    let loaded = Index::load(home.path()).expect("reload index");
    let entry = loaded.packs.get("research").expect("research entry present");
    assert_eq!(entry.version, "1.0.0");
    assert_eq!(entry.agent, "any");
    let indexed: Vec<&str> = entry.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(indexed, SKILL_PATHS);
    assert!(index_path(home.path()).is_file());
}

#[test]
fn changed_skill_file_fails_verification() {
    let dir = scratch_copy();
    PackManifest::verify(dir.path()).expect("untouched pack verifies");

    let target = dir.path().join("skills/citation-check/SKILL.md");
    let mut bytes = fs::read(&target).expect("read skill");
    bytes.push(b'\n');
    fs::write(&target, bytes).expect("write skill");

    let err = PackManifest::verify(dir.path()).expect_err("one byte added must fail");
    assert!(
        matches!(err, PackError::HashMismatch { ref path } if path == "skills/citation-check/SKILL.md"),
        "got {err:?}"
    );
}

#[test]
fn scripts_directory_is_rejected() {
    let dir = scratch_copy();
    reject_scripts(dir.path()).expect("clean copy has no scripts directory");

    let scripts = dir.path().join("skills/web-research/scripts");
    fs::create_dir_all(&scripts).expect("mkdir scripts");
    fs::write(scripts.join("fetch.sh"), "#!/bin/sh\necho hi\n").expect("write script");

    let err = reject_scripts(dir.path()).expect_err("scripts directory must be rejected");
    assert!(err.contains("scripts"), "got {err}");
}
