//! Acceptance tests for archive unpacking (CAT-3 tests 8-10). Each malicious archive must be refused with a typed
//! error and must leave nothing outside the destination.

use std::path::Path;

use dirigent_catalog::testkit::{
    Entry, MaliciousKind, build_raw_zip_entry, build_tar_bz2, build_tar_gz, build_zip,
};
use dirigent_catalog::{ArchiveError, ArchiveFormat, UnpackLimits, unpack};

fn file(name: &str, data: &[u8], mode: u32) -> Entry {
    Entry::File { name: name.into(), data: data.to_vec(), mode }
}

/// Lists every path under `root` (relative), for proving nothing was written outside the destination.
fn tree(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path();
                out.push(p.strip_prefix(root).unwrap_or(&p).display().to_string());
                if p.is_dir() && !p.is_symlink() {
                    stack.push(p);
                }
            }
        }
    }
    out.sort();
    out
}

/// Test 8: `.tar.gz`, `.tar.bz2` and `.zip` keep their tree; `raw` is stored under `cmd` with mode 0755.
#[test]
fn t08_formats_keep_the_tree_and_raw_is_executable() {
    let entries = vec![
        Entry::Dir { name: "agent/".into() },
        file("agent/bin/run", b"#!/bin/sh\necho hi\n", 0o755),
        file("agent/README", b"doc", 0o644),
    ];
    let work = tempfile::tempdir().unwrap();
    for (format, bytes, ext) in [
        (ArchiveFormat::TarGz, build_tar_gz(&entries), "tar.gz"),
        (ArchiveFormat::TarBz2, build_tar_bz2(&entries), "tar.bz2"),
        (ArchiveFormat::Zip, build_zip(&entries), "zip"),
    ] {
        let archive = work.path().join(format!("a.{ext}"));
        std::fs::write(&archive, bytes).unwrap();
        let dest = work.path().join(format!("out-{ext}"));
        let report = unpack(&archive, format, &dest, "", UnpackLimits::default()).unwrap();
        assert!(report.files.iter().any(|p| p.ends_with("bin/run")), "{ext}: {report:?}");
        assert_eq!(std::fs::read(dest.join("agent/README")).unwrap(), b"doc");
    }

    let raw = work.path().join("tool.bin");
    std::fs::write(&raw, b"\x7fELF-fake").unwrap();
    let dest = work.path().join("raw");
    unpack(&raw, ArchiveFormat::Raw, &dest, "agent-cli", UnpackLimits::default()).unwrap();
    let stored = dest.join("agent-cli");
    assert_eq!(std::fs::read(&stored).unwrap(), b"\x7fELF-fake");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&stored).unwrap().permissions().mode() & 0o777, 0o755);
    }
}

/// Test 9: each malicious archive gives `UnsafeEntry` and writes nothing outside `dest`.
#[test]
fn t09_malicious_archives_are_refused_and_contained() {
    let cases: Vec<(MaliciousKind, ArchiveFormat, Vec<u8>)> = vec![
        (
            MaliciousKind::AbsolutePath,
            ArchiveFormat::TarGz,
            build_tar_gz(&[file("/tmp/dirigent-pwned", b"x", 0o644)]),
        ),
        (MaliciousKind::ParentDir, ArchiveFormat::TarGz, build_tar_gz(&[file("../escape.txt", b"x", 0o644)])),
        (
            MaliciousKind::SymlinkToEtc,
            ArchiveFormat::TarGz,
            build_tar_gz(&[Entry::Symlink { name: "etc".into(), target: "/etc".into() }]),
        ),
        (
            MaliciousKind::SymlinkEscape,
            ArchiveFormat::TarGz,
            build_tar_gz(&[
                Entry::Symlink { name: "a".into(), target: "..".into() },
                file("a/x", b"x", 0o644),
            ]),
        ),
        (
            MaliciousKind::HardlinkOutside,
            ArchiveFormat::TarGz,
            build_tar_gz(&[Entry::Hardlink { name: "h".into(), target: "/etc/passwd".into() }]),
        ),
        (MaliciousKind::ZipSlip, ArchiveFormat::Zip, build_zip(&[file("../../zip-slip.txt", b"x", 0o644)])),
        (MaliciousKind::DeviceNode, ArchiveFormat::Zip, build_raw_zip_entry("dev/null-like", 0o020_666)),
    ];
    for (kind, format, bytes) in cases {
        let work = tempfile::tempdir().unwrap();
        let archive = work.path().join("evil");
        std::fs::write(&archive, bytes).unwrap();
        let dest = work.path().join("dest");
        let err = unpack(&archive, format, &dest, "", UnpackLimits::default())
            .expect_err(&format!("{kind:?} was accepted"));
        assert!(matches!(err, ArchiveError::UnsafeEntry { .. }), "{kind:?}: got {err:?}");
        // Nothing may appear outside dest: the work dir holds only the archive and dest.
        let outside: Vec<_> =
            tree(work.path()).into_iter().filter(|p| !p.starts_with("dest") && p != "evil").collect();
        assert!(outside.is_empty(), "{kind:?} wrote outside dest: {outside:?}");
        assert!(!Path::new("/tmp/dirigent-pwned").exists());
    }
}

/// Test 10: entry-count and unpacked-size caps stop a zip bomb with `LimitExceeded`; setuid bits are stripped.
#[test]
fn t10_zip_bomb_caps_and_setuid_strip() {
    let work = tempfile::tempdir().unwrap();

    let many: Vec<Entry> = (0..20).map(|i| file(&format!("f{i}"), b"x", 0o644)).collect();
    let archive = work.path().join("many.zip");
    std::fs::write(&archive, build_zip(&many)).unwrap();
    let limits = UnpackLimits { max_entries: 5, max_total_bytes: 1 << 30 };
    let err = unpack(&archive, ArchiveFormat::Zip, &work.path().join("d1"), "", limits).unwrap_err();
    assert!(matches!(err, ArchiveError::LimitExceeded { what: "entry count", .. }), "{err:?}");

    let big = vec![0_u8; 4 << 20];
    let archive = work.path().join("big.tar.gz");
    std::fs::write(&archive, build_tar_gz(&[file("big", &big, 0o644)])).unwrap();
    let limits = UnpackLimits { max_entries: 100, max_total_bytes: 1 << 20 };
    let err = unpack(&archive, ArchiveFormat::TarGz, &work.path().join("d2"), "", limits).unwrap_err();
    assert!(matches!(err, ArchiveError::LimitExceeded { what: "unpacked size", .. }), "{err:?}");

    let archive = work.path().join("suid.tar.gz");
    std::fs::write(&archive, build_tar_gz(&[file("tool", b"x", 0o4755)])).unwrap();
    let dest = work.path().join("d3");
    unpack(&archive, ArchiveFormat::TarGz, &dest, "", UnpackLimits::default()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dest.join("tool")).unwrap().permissions().mode();
        assert_eq!(mode & 0o7000, 0, "setuid kept: {mode:o}");
    }
}

/// Mode of `path` without the file-type bits, for mode assertions.
#[cfg(unix)]
#[allow(clippy::unwrap_used)]
fn perm(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

/// Test 11: archive modes survive unpacking from `.tar.gz` and `.tar.bz2`. The npm regression: a 0755 file inside a
/// subdirectory reached through a symlink keeps its executable bit, and the link runs.
#[cfg(unix)]
#[test]
fn t11_tar_modes_keep_executable_bits_through_symlinks() {
    let entries = vec![
        Entry::Dir { name: "node-v24/".into() },
        Entry::Dir { name: "node-v24/bin/".into() },
        Entry::Dir { name: "node-v24/lib/node_modules/npm/bin/".into() },
        file("node-v24/bin/node", b"#!/bin/sh\necho node\n", 0o755),
        file("node-v24/lib/node_modules/npm/bin/npm-cli.js", b"#!/bin/sh\necho npm-ok\n", 0o755),
        file("node-v24/lib/node_modules/npm/README", b"doc", 0o644),
        Entry::Symlink {
            name: "node-v24/bin/npm".into(),
            target: "../lib/node_modules/npm/bin/npm-cli.js".into(),
        },
        file("node-v24/data.txt", b"data", 0o644),
        file("node-v24/tool-suid", b"#!/bin/sh\necho s\n", 0o4755),
        file("node-v24/locked", b"secret", 0o000),
    ];
    let work = tempfile::tempdir().unwrap();
    for (format, bytes, ext) in [
        (ArchiveFormat::TarGz, build_tar_gz(&entries), "tar.gz"),
        (ArchiveFormat::TarBz2, build_tar_bz2(&entries), "tar.bz2"),
    ] {
        let archive = work.path().join(format!("node.{ext}"));
        std::fs::write(&archive, bytes).unwrap();
        let dest = work.path().join(format!("out-{ext}"));
        unpack(&archive, format, &dest, "", UnpackLimits::default()).unwrap();

        let target = dest.join("node-v24/lib/node_modules/npm/bin/npm-cli.js");
        assert_eq!(perm(&target), 0o755, "{ext}: npm-cli.js lost its executable bit");
        assert_eq!(perm(&dest.join("node-v24/bin/node")), 0o755, "{ext}: bin/node");
        // The symlink resolves to the executable target and the link itself runs.
        let out = std::process::Command::new(dest.join("node-v24/bin/npm")).output().unwrap();
        assert!(out.status.success(), "{ext}: bin/npm failed: {:?}", out.stderr);
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "npm-ok", "{ext}");
        assert_eq!(perm(&dest.join("node-v24/data.txt")), 0o644, "{ext}: data file mode");
        assert_eq!(
            perm(&dest.join("node-v24/tool-suid")),
            0o755,
            "{ext}: setuid must be stripped, 0755 kept"
        );
        // A file with no mode bits is still readable and writable by its owner.
        let locked = dest.join("node-v24/locked");
        assert_eq!(std::fs::read(&locked).unwrap(), b"secret", "{ext}: owner could not read 0000 file");
        assert_eq!(perm(&locked) & 0o600, 0o600, "{ext}: owner read/write missing: {:o}", perm(&locked));
    }
}
