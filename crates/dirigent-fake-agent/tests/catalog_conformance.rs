//! CAT-16 conformance suite: every built-in catalog entry is installed from a local fixture, resolved, probed and run
//! through `AcpDriver` with the fake agent standing in for the real program. No network, no model.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, missing_docs)]

#[path = "catalog_conformance/cases.rs"]
mod cases;
#[path = "catalog_conformance/support.rs"]
mod support;

use dirigent_catalog::{FetchError, InstallError, InstallOptions, NoEvents};
use dirigent_types::ids::AgentId;

/// Smoke test for the rig: a binary entry installs from its fixture and its launcher answers.
#[tokio::test]
async fn rig_installs_a_binary_entry_from_its_fixture() {
    let rig = support::rig("opencode", false).await;
    let _record = rig
        .installer
        .install(&rig.spec, InstallOptions::default(), None, &NoEvents)
        .await
        .expect("install from fixture");
    assert!(rig.server.total_hits() > 0, "the artifact came from the fixture server");
    assert_eq!(rig.spec.id, AgentId::new("opencode"));
}

/// Runs the rig for one entry and returns the install error, if any.
async fn install_error(id: &str, corrupt: bool) -> Option<InstallError> {
    let rig = support::rig_with(id, false, corrupt).await;
    rig.installer.install(&rig.spec, InstallOptions::default(), None, &NoEvents).await.err()
}

/// Spec test 6: one wrong sha256 fails exactly that entry, with `ChecksumMismatch`, and nothing else.
#[tokio::test]
async fn a_corrupted_checksum_fails_only_its_own_entry() {
    let broken = install_error("opencode", true).await;
    let intact = install_error("cursor", false).await;
    assert!(
        matches!(&broken, Some(InstallError::Fetch(FetchError::ChecksumMismatch { .. }))),
        "opencode: expected ChecksumMismatch, got {broken:?}"
    );
    assert!(intact.is_none(), "cursor: the untouched entry must install, got {intact:?}");
}

/// The same corruption on a script entry is also a `ChecksumMismatch`, and nothing is installed.
#[tokio::test]
async fn a_corrupted_script_checksum_is_refused() {
    let rig = support::rig_with("trae", false, true).await;
    let err = rig.installer.install(&rig.spec, InstallOptions::default(), None, &NoEvents).await.err();
    assert!(
        matches!(&err, Some(InstallError::Fetch(FetchError::ChecksumMismatch { .. }))),
        "trae: expected ChecksumMismatch, got {err:?}"
    );
    assert!(rig.installer.installed(&rig.spec.id).is_none(), "trae: a refused script left an install");
}
