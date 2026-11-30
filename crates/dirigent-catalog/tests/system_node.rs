//! System Node mode (`runtimes.node=system`): `node` and `npm` come from the search path and must satisfy the entry's
//! `node` range. Fake `node`/`npm` scripts on a temp PATH; nothing real is run and no process PATH is changed.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;

use dirigent_catalog::{
    Catalog, DownloadPolicy, Downloader, InstallError, Mirror, Progress, RuntimeId, RuntimeMode, Runtimes,
};

fn noop(_: Progress) {}

#[cfg(unix)]
fn write_script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, body).expect("script written");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("script executable");
}

/// A temp directory holding a fake `node` that prints `version` and a fake `npm`, and the PATH that finds them.
fn fake_path(version: &str, with_npm: bool) -> (tempfile::TempDir, std::ffi::OsString) {
    let dir = tempfile::tempdir().expect("tempdir");
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).expect("bin dir");
    write_script(&bin.join("node"), &format!("#!/bin/sh\necho v{version}\n"));
    if with_npm {
        write_script(&bin.join("npm"), "#!/bin/sh\necho 11.19.1\n");
    }
    let path = std::env::join_paths([bin]).expect("PATH joins");
    (dir, path)
}

fn system_runtimes(path: std::ffi::OsString) -> Runtimes {
    let root = tempfile::tempdir().expect("tempdir").keep();
    let catalog = Arc::new(Catalog::from_jsonl("").expect("empty catalog"));
    let downloader = Arc::new(Downloader::new(
        root.join("cache"),
        DownloadPolicy::default(),
        Mirror::default(),
        Vec::new(),
    ));
    Runtimes::new(root, catalog, downloader, RuntimeMode::System).with_system_path(path)
}

/// A satisfying system Node: `ensure` returns a handle pointing at the system binaries, with no download.
#[tokio::test]
async fn s1_satisfying_system_node_is_used_in_place() {
    let (dir, path) = fake_path("24.22.3", true);
    let runtimes = system_runtimes(path);
    let handle =
        runtimes.ensure(RuntimeId::Node, Some(">=24.16.0 <25"), &noop).await.expect("system node ok");
    assert_eq!(handle.version, "24.22.3");
    assert_eq!(handle.program, dir.path().join("bin").join("node"));
    assert_eq!(handle.npm, dir.path().join("bin").join("npm"));
    assert_eq!(handle.bin_dir, dir.path().join("bin"));
    assert!(runtimes.find(RuntimeId::Node, Some(">=24.16.0 <25")).await.is_some());
}

/// A system Node below the entry's range is refused, and the error names the found version and the range.
#[tokio::test]
async fn s2_too_old_system_node_is_refused_with_both_versions() {
    let (_dir, path) = fake_path("22.18.0", true);
    let runtimes = system_runtimes(path);
    let err = runtimes.ensure(RuntimeId::Node, Some(">=22.19 <23"), &noop).await.expect_err("too old");
    match &err {
        InstallError::NeedsRuntime { range, have } => {
            assert_eq!(range, ">=22.19 <23");
            assert_eq!(have, "22.18.0");
        }
        other => panic!("expected NeedsRuntime, got {other:?}"),
    }
    let text = err.to_string();
    assert!(text.contains("22.18.0") && text.contains(">=22.19 <23"), "message names both: {text}");
    assert!(runtimes.find(RuntimeId::Node, Some(">=22.19 <23")).await.is_none());
}

/// No `node` on the search path: with a range the error says Node is needed for it.
#[tokio::test]
async fn s3_missing_system_node_names_the_range() {
    let empty = tempfile::tempdir().expect("tempdir");
    let runtimes = system_runtimes(std::env::join_paths([empty.path()]).expect("PATH joins"));
    let err = runtimes.ensure(RuntimeId::Node, Some(">=24"), &noop).await.expect_err("missing");
    match &err {
        InstallError::NeedsRuntime { range, have } => {
            assert_eq!(range, ">=24");
            assert_eq!(have, "none");
        }
        other => panic!("expected NeedsRuntime, got {other:?}"),
    }
    // Without a range there is nothing to check against: the error names the missing program.
    let bare = runtimes.ensure(RuntimeId::Node, None, &noop).await.expect_err("missing, no range");
    assert!(matches!(bare, InstallError::SystemMissing { program: "node" }), "{bare}");
}

/// A system Node that satisfies the range but has no `npm` beside it is refused with a precise error.
#[tokio::test]
async fn s4_missing_system_npm_is_named() {
    let (_dir, path) = fake_path("24.22.3", false);
    let runtimes = system_runtimes(path);
    let err = runtimes.ensure(RuntimeId::Node, Some(">=24"), &noop).await.expect_err("no npm");
    assert!(matches!(err, InstallError::SystemMissing { program: "npm" }), "{err}");
}

/// A non-Node runtime cannot use system mode yet: the refusal is explicit, not a silent download.
#[tokio::test]
async fn s5_uv_system_mode_is_explicitly_unsupported() {
    let (_dir, path) = fake_path("24.22.3", true);
    let runtimes = system_runtimes(path);
    let err = runtimes.ensure(RuntimeId::Uv, None, &noop).await.expect_err("uv system unsupported");
    assert!(matches!(err, InstallError::Unsupported(_)), "{err}");
}
