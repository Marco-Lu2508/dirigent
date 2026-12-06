//! Acceptance tests of the signature, digest, host and version checks (plan P5 section PFP4, tests 1 to 3 and 5).
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code: a failed setup step should panic with its message

mod support;

use dirigent_update::UpdateError;
use dirigent_update::manifest::{ensure_same_host, require_https};
use dirigent_update::verify::{check_version, verify_artifact, verify_manifest};
use support::{flip_bit, release, test_keypair};

const ARTIFACT: &[u8] = b"synthetic dirigent binary v1.4.2\n";

#[test]
fn valid_release_verifies() {
    // Acceptance 1: a signed artifact and matching manifest verify.
    let key = test_keypair();
    let rel = release(&key, "1.4.2", ARTIFACT);
    let manifest = verify_manifest(&rel.public, &rel.manifest_bytes, &rel.signature).expect("signature ok");
    assert_eq!(manifest.version, "1.4.2");
    verify_artifact(&manifest, &rel.artifact).expect("digest ok");
}

#[test]
fn flipped_bit_in_artifact_is_digest_mismatch() {
    // Acceptance 2: one flipped byte in the artifact fails the signed digest.
    let key = test_keypair();
    let rel = release(&key, "1.4.2", ARTIFACT);
    let manifest = verify_manifest(&rel.public, &rel.manifest_bytes, &rel.signature).expect("signature ok");
    let tampered = flip_bit(&rel.artifact, 3);
    assert_eq!(verify_artifact(&manifest, &tampered), Err(UpdateError::DigestMismatch));
}

#[test]
fn flipped_bit_in_manifest_is_bad_signature() {
    // A manifest changed after signing must fail the signature, before it is parsed.
    let key = test_keypair();
    let rel = release(&key, "1.4.2", ARTIFACT);
    let tampered = flip_bit(&rel.manifest_bytes, 10);
    assert_eq!(verify_manifest(&rel.public, &tampered, &rel.signature), Err(UpdateError::BadSignature));
}

#[test]
fn signature_from_another_key_is_bad_signature() {
    // Acceptance 3: valid digest, signature by another key.
    let signer = test_keypair();
    let other = test_keypair();
    let rel = release(&signer, "1.4.2", ARTIFACT);
    assert_eq!(
        verify_manifest(&other.pk, &rel.manifest_bytes, &rel.signature),
        Err(UpdateError::BadSignature)
    );
}

#[test]
fn truncated_download_is_truncated() {
    // A download shorter than the signed size is reported as truncated, not as a digest mismatch.
    let key = test_keypair();
    let rel = release(&key, "1.4.2", ARTIFACT);
    let manifest = verify_manifest(&rel.public, &rel.manifest_bytes, &rel.signature).expect("signature ok");
    let short = &rel.artifact[..rel.artifact.len() - 4];
    assert_eq!(
        verify_artifact(&manifest, short),
        Err(UpdateError::Truncated { expected: ARTIFACT.len() as u64, got: (ARTIFACT.len() - 4) as u64 })
    );
}

#[test]
fn redirect_to_another_host_is_refused() {
    // Acceptance 5: a manifest URL that redirects to another host is refused.
    assert_eq!(
        ensure_same_host("https://updates.example.invalid/m.json", "https://mirror.example.invalid/m.json"),
        Err(UpdateError::HostChanged)
    );
    assert_eq!(
        ensure_same_host("https://updates.example.invalid/m.json", "https://UPDATES.example.invalid/x"),
        Ok(())
    );
}

#[test]
fn non_https_url_is_refused() {
    assert_eq!(require_https("http://updates.example.invalid/m.json"), Err(UpdateError::InsecureUrl));
    assert_eq!(require_https("https://updates.example.invalid/m.json"), Ok(()));
}

#[test]
fn downgrade_is_refused_without_flag() {
    // Rollback protection: a version equal to or lower than the running one is refused.
    assert!(matches!(check_version("1.4.2", "1.4.1", false), Err(UpdateError::NotNewer { .. })));
    assert!(matches!(check_version("1.4.2", "1.4.2", false), Err(UpdateError::NotNewer { .. })));
    assert_eq!(check_version("1.4.2", "1.10.0", false), Ok(()));
    assert_eq!(check_version("1.4.2", "1.4.1", true), Ok(()));
}
