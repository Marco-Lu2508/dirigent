//! Acceptance tests for skill pack install, adopt, remove and backup (P4 PB19).
#![allow(clippy::expect_used, clippy::unwrap_used, missing_docs)]

use std::fs;
use std::path::{Path, PathBuf};

use dirigent_drivers::skills::{
    Index, PackError, adopt, backup, check_recorded, index_path, install, remove, restore_archive, sha256_hex,
};

/// Synthetic fixture pack used by every test. Its agent is `example-agent`.
fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/skills/valid_pack")
}

/// Key the index uses for the fixture pack.
const KEY: &str = "example-agent:example-pack";

/// Skill root for the fixture agent, inside the given home.
fn skill_root(home: &Path) -> PathBuf {
    home.join("agents").join("example-agent").join("skills")
}

/// Every file under `root` with its SHA-256, sorted by relative path. Two trees are equal when these lists are.
fn tree(root: &Path) -> Vec<(String, String)> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
        let Ok(read) = fs::read_dir(dir) else { return };
        for entry in read {
            let entry = entry.expect("entry");
            let path = entry.path();
            if entry.file_type().expect("type").is_dir() {
                walk(base, &path, out);
            } else {
                let rel = path.strip_prefix(base).expect("prefix").to_string_lossy().into_owned();
                let digest = sha256_hex(&fs::read(&path).expect("read"));
                out.push((rel, digest));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

#[test]
fn install_then_remove_leaves_no_residue() {
    let home = tempfile::tempdir().expect("home");
    let before = tree(home.path());
    install(home.path(), &skill_root(home.path()), &fixture()).expect("install");
    assert_ne!(tree(home.path()).len(), 0, "install wrote files");
    remove(home.path(), KEY).expect("remove");
    assert_eq!(tree(home.path()), before, "home tree must be byte-identical after remove");
}

#[test]
fn install_refuses_existing_foreign_file() {
    let home = tempfile::tempdir().expect("home");
    let root = skill_root(home.path());
    fs::create_dir_all(&root).expect("mkdir");
    fs::write(root.join("SKILL.md"), b"user's own skill").expect("write");
    let before = tree(home.path());

    let err = install(home.path(), &root, &fixture()).expect_err("must conflict");
    assert!(matches!(err, PackError::Conflict { ref path } if path == "SKILL.md"), "got {err:?}");
    assert_eq!(tree(home.path()), before, "nothing written after a conflict");
    assert!(!index_path(home.path()).exists());
}

#[test]
fn remove_keeps_user_file_and_removes_pack_files() {
    let home = tempfile::tempdir().expect("home");
    let root = skill_root(home.path());
    install(home.path(), &root, &fixture()).expect("install");
    fs::write(root.join("notes.md"), b"my notes").expect("user file");

    remove(home.path(), KEY).expect("remove");
    assert!(root.join("notes.md").is_file(), "user file must survive removal");
    assert!(!root.join("SKILL.md").exists(), "pack file must be removed");
    assert!(!root.join("references/notes.md").exists(), "pack file must be removed");
}

#[test]
fn adopt_records_existing_skill_without_moving_it() {
    let home = tempfile::tempdir().expect("home");
    let root = skill_root(home.path());
    fs::create_dir_all(root.join("mine")).expect("mkdir");
    let original = b"# my skill\n".to_vec();
    fs::write(root.join("mine/SKILL.md"), &original).expect("write");

    let rel = "agents/example-agent/skills/mine/SKILL.md".to_owned();
    adopt(home.path(), "example-agent", "mine", "0.1.0", std::slice::from_ref(&rel)).expect("adopt");

    let index = Index::load(home.path()).expect("index");
    let entry = index.packs.get("example-agent:mine").expect("indexed");
    assert_eq!(entry.files.len(), 1);
    assert_eq!(entry.files[0].path, rel);
    assert_eq!(fs::read(root.join("mine/SKILL.md")).expect("read"), original, "bytes and location unchanged");
    check_recorded(home.path(), entry).expect("recorded hash matches disk");
}

#[test]
fn remove_of_adopted_pack_keeps_the_skill_folder() {
    let home = tempfile::tempdir().expect("home");
    let root = skill_root(home.path());
    fs::create_dir_all(root.join("mine")).expect("mkdir");
    fs::write(root.join("mine/SKILL.md"), b"# mine\n").expect("write");
    let rel = "agents/example-agent/skills/mine/SKILL.md".to_owned();
    adopt(home.path(), "example-agent", "mine", "0.1.0", &[rel]).expect("adopt");

    remove(home.path(), "example-agent:mine").expect("remove");
    assert!(!root.join("mine/SKILL.md").exists());
    assert!(root.join("mine").is_dir(), "a directory that existed before adoption stays");
}

#[test]
fn backup_then_restore_reproduces_verified_hashes() {
    let home = tempfile::tempdir().expect("home");
    install(home.path(), &skill_root(home.path()), &fixture()).expect("install");
    let archive = backup(home.path(), KEY).expect("backup");
    assert!(archive.starts_with(home.path().join("backups").join("skills")));

    let target = tempfile::tempdir().expect("target");
    let restored = restore_archive(&archive, target.path()).expect("restore");
    assert_eq!(restored.len(), 2, "both pack files are in the archive");
    for file in &restored {
        let pack_rel = file.strip_prefix("agents/example-agent/skills/").expect("entry under skill root");
        let src = fs::read(fixture().join(pack_rel)).expect("fixture file");
        assert_eq!(fs::read(target.path().join(file)).expect("restored"), src);
    }
    let index = Index::load(home.path()).expect("index");
    check_recorded(home.path(), index.packs.get(KEY).expect("entry")).expect("installed hashes verify");
}

#[cfg(unix)]
#[test]
fn symlinked_skill_root_is_refused() {
    let home = tempfile::tempdir().expect("home");
    let outside = tempfile::tempdir().expect("outside");
    fs::create_dir_all(home.path().join("agents")).expect("mkdir");
    std::os::unix::fs::symlink(outside.path(), home.path().join("agents/example-agent")).expect("symlink");

    let err =
        install(home.path(), &skill_root(home.path()), &fixture()).expect_err("symlink must be refused");
    assert!(matches!(err, PackError::SymlinkRefused { .. }), "got {err:?}");
    assert!(tree(outside.path()).is_empty(), "nothing written through the link");
}

#[test]
fn file_larger_than_the_limit_is_refused_and_nothing_is_written() {
    let pack = tempfile::tempdir().expect("pack");
    let big =
        vec![b'a'; usize::try_from(dirigent_drivers::skills::MAX_FILE_BYTES + 1).expect("limit fits usize")];
    fs::write(pack.path().join("SKILL.md"), &big).expect("write");
    let digest = sha256_hex(&big);
    fs::write(
        pack.path().join("pack.toml"),
        format!(
            "name = \"big\"\nversion = \"1.0.0\"\nagent = \"example-agent\"\n\n[[files]]\npath = \"SKILL.md\"\nsha256 = \"{digest}\"\n"
        ),
    )
    .expect("manifest");

    let home = tempfile::tempdir().expect("home");
    let before = tree(home.path());
    let err = install(home.path(), &skill_root(home.path()), pack.path()).expect_err("too large");
    assert!(matches!(err, PackError::TooLargeFile { .. }), "got {err:?}");
    assert_eq!(tree(home.path()), before);
}

#[test]
fn archive_entry_with_parent_dir_is_refused() {
    let dir = tempfile::tempdir().expect("dir");
    let archive = dir.path().join("evil.tar");
    {
        let file = fs::File::create(&archive).expect("create");
        let mut builder = tar::Builder::new(file);
        let mut header = tar::Header::new_gnu();
        header.set_size(1);
        header.set_mode(0o644);
        header.set_cksum();
        // The header name is written raw so the traversal reaches the archive as-is.
        let name = b"../escape.md";
        header.as_gnu_mut().expect("gnu").name[..name.len()].copy_from_slice(name);
        header.set_cksum();
        builder.append(&header, &b"x"[..]).expect("append");
        builder.finish().expect("finish");
    }
    let target = dir.path().join("target");
    fs::create_dir_all(&target).expect("mkdir");
    let err = restore_archive(&archive, &target).expect_err("traversal refused");
    assert!(matches!(err, PackError::BadArchive(_)), "got {err:?}");
    assert!(!dir.path().join("escape.md").exists(), "nothing written outside the root");
}
