//! Update routes of P5 PFP4 (server half): `GET /api/v1/update/status`, `POST /api/v1/update/check` and
//! `POST /api/v1/update/apply`. The manifest URL comes from `DIRIGENT_UPDATE_URL`; without it the routes answer
//! `Unsupported`. Downloads are HTTPS only, bounded in size, and never follow redirects. Nothing is installed before
//! the signature, the artifact digest and the version all pass, and an apply needs an explicit `confirm`.
//!
//! Before anything is installed, the apply route snapshots the live database into `<data_dir>/backups/` (with a
//! JSON manifest sidecar) and refuses to continue when that snapshot fails. The health probe after the install
//! runs the new binary's `--version` *and* opens a copy of the database for real (integrity check, schema check,
//! one read query, store open); a failed probe rolls the binary back. The store additionally snapshots the
//! database before the first post-update migration, so rolling the binary back never strands newer data:
//! point the old binary at the pre-update/pre-migration snapshot (the apply response names it) or start a newer
//! build — an old binary meeting a newer schema refuses to start with that recovery instruction instead of a
//! cryptic error. `restart_required: true` in the responses says the same thing about the running process: the
//! new binary only takes over at the next restart.

use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::routing::{get, post};
use dirigent_protocol::api::ErrorCode;
use dirigent_protocol::routes;
use dirigent_types::platform::UpdateStatus;
use dirigent_update::apply::{previous_path, stage};
use dirigent_update::manifest::{
    MAX_ARTIFACT_BYTES, MAX_MANIFEST_BYTES, Manifest, ensure_same_host, require_https,
};
use dirigent_update::rollback::{HEALTH_DEADLINE, restore_previous};
use dirigent_update::verify::{RELEASE_PUBLIC_KEY, verify_artifact, verify_manifest};
use dirigent_update::{ApplyStatus, UpdateError, apply_binary, check_version, health_check};
use ed25519_compact::PublicKey;
use serde::Deserialize;
use serde_json::json;

use crate::app::AppState;
use crate::error::HttpError;
use crate::files::blocking;

/// Environment variable holding the `https://` URL of the signed release manifest.
const UPDATE_URL_VAR: &str = "DIRIGENT_UPDATE_URL";
/// Size limit of a detached signature (64 bytes for Ed25519, with headroom).
const SIGNATURE_LIMIT: u64 = 1024;
/// Timeout of one download.
const FETCH_TIMEOUT: Duration = Duration::from_secs(60);
/// Version of the running server.
const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Newest version of the last check that passed signature verification. `None` until a check succeeds.
static LAST_VERIFIED: Mutex<Option<String>> = Mutex::new(None);

/// Body of `POST /api/v1/update/apply`. `confirm` must be true.
#[derive(Deserialize)]
struct ApplyRequest {
    #[serde(default)]
    confirm: bool,
}

/// The update routes. Merged into the guarded router by `routes/mod.rs`.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::UPDATE_STATUS, get(status))
        .route(routes::UPDATE_CHECK, post(check))
        .route(routes::UPDATE_APPLY, post(apply))
        .route(routes::UPDATE_ROLLBACK, post(rollback))
}

/// `POST /api/v1/update/rollback`: copies the kept previous binary back over the running one when `confirm` is true.
///
/// # Errors
///
/// 400 without `confirm`; 409 when there is no previous binary to return to.
async fn rollback(Json(req): Json<ApplyRequest>) -> Result<Json<serde_json::Value>, HttpError> {
    if !req.confirm {
        return Err(HttpError::new(ErrorCode::BadRequest, "rolling back needs confirm: true"));
    }
    let current = std::env::current_exe().map_err(|_| HttpError::internal())?;
    blocking(move || rollback_at(&current)).await??;
    Ok(Json(json!({ "status": "rolled_back", "restart_required": true })))
}

/// Restores the previous binary of `current`. Refuses with 409 when none is kept; the messages carry no path.
fn rollback_at(current: &Path) -> Result<(), HttpError> {
    if !previous_path(current).is_file() {
        return Err(HttpError::new(ErrorCode::Conflict, "no previous version to return to"));
    }
    restore_previous(current).map_err(|_| HttpError::internal())
}

/// `GET /api/v1/update/status`: the running version and the last verified latest version.
async fn status() -> Json<UpdateStatus> {
    Json(status_with(last_verified()))
}

/// `POST /api/v1/update/check`: fetches the manifest and its signature and verifies both.
///
/// # Errors
///
/// 422 when no manifest URL is configured, 400 for an insecure URL, a bad signature or a malformed manifest.
async fn check() -> Result<Json<UpdateStatus>, HttpError> {
    let url = release_url()?;
    let (manifest, _) = fetch_manifest(&url).await.map_err(update_error)?;
    *LAST_VERIFIED.lock().unwrap_or_else(PoisonError::into_inner) = Some(manifest.version.clone());
    Ok(Json(status_with(Some(manifest.version))))
}

/// `POST /api/v1/update/apply`: installs a verified artifact when `confirm` is true, then runs a health check.
/// The live database is snapshotted (with a manifest sidecar) before anything is installed; a failed snapshot
/// aborts the update. The health probe starts the new binary and opens a database copy for real.
///
/// # Errors
///
/// 400 without `confirm`, for a failed verification, or when the artifact is not newer; 409 when the version does
/// not move past the running one; 500 when the pre-update database snapshot cannot be taken.
async fn apply(
    State(state): State<AppState>,
    Json(req): Json<ApplyRequest>,
) -> Result<Json<serde_json::Value>, HttpError> {
    if !req.confirm {
        return Err(HttpError::new(ErrorCode::BadRequest, "applying an update needs confirm: true"));
    }
    let url = release_url()?;
    let (manifest, _) = fetch_manifest(&url).await.map_err(update_error)?;
    check_version(CURRENT, &manifest.version, false).map_err(update_error)?;
    let artifact = fetch(&manifest.artifact_url, MAX_ARTIFACT_BYTES).await.map_err(update_error)?;
    verify_artifact(&manifest, &artifact).map_err(update_error)?;
    let current = std::env::current_exe().map_err(|_| HttpError::internal())?;
    let database = state.config.database_path();
    let data_dir = state.config.data_dir.clone();
    let (outcome, pre_snapshot) = blocking(move || -> Result<(ApplyStatus, Option<String>), UpdateError> {
        let snapshot = pre_update_snapshot(&database, &data_dir)?;
        let staged = stage(&current, &artifact)?;
        // The health probe runs the installed binary with `--version` and opens a copy of the database for real
        // (integrity, schema, one read query, store open); a failure rolls back to the previous binary.
        let health_binary = current.clone();
        let health_database = database.clone();
        let mut health = move || health_check(&health_binary, &health_database);
        let status = apply_binary(&current, &staged, &mut health, HEALTH_DEADLINE)?;
        Ok((status, snapshot))
    })
    .await?
    .map_err(update_error)?;
    Ok(Json(match outcome {
        ApplyStatus::Applied => json!({
            "status": "applied",
            "version": manifest.version,
            "database_snapshot": pre_snapshot,
            "restart_required": true,
        }),
        ApplyStatus::RolledBack { reason } => json!({
            "status": "rolled_back",
            "reason": reason,
            "database_snapshot": pre_snapshot,
            "restart_required": true,
        }),
    }))
}

/// Snapshots the live database into `<data_dir>/backups/` before an update installs anything, with a JSON
/// manifest sidecar. Returns the snapshot path, or `None` when no database file exists yet. A failed snapshot
/// aborts the update: installing against a database that cannot be protected is how rollbacks strand data.
fn pre_update_snapshot(database: &Path, data_dir: &Path) -> Result<Option<String>, UpdateError> {
    if !database.is_file() {
        return Ok(None);
    }
    let dir = data_dir.join("backups");
    std::fs::create_dir_all(&dir)?;
    let stamp = dirigent_store::now_unix_ms();
    let dest = dir.join(format!("pre-update-{stamp}.sqlite3"));
    let info = dirigent_store::snapshot_database(database, &dest)
        .map_err(|err| UpdateError::Io(format!("pre-update database snapshot failed: {err}")))?;
    let sidecar = dir.join(format!("pre-update-{stamp}.sqlite3.manifest.json"));
    let body = serde_json::json!({
        "kind": "pre-update-snapshot",
        "created_unix_ms": stamp,
        "schema_version": info.schema_version,
        "file": dest.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
        "bytes": info.bytes,
        "sha256": info.sha256,
    });
    let body = serde_json::to_vec_pretty(&body)
        .map_err(|err| UpdateError::Io(format!("cannot serialise pre-update snapshot manifest: {err}")))?;
    std::fs::write(&sidecar, body)?;
    Ok(Some(dest.display().to_string()))
}

/// The configured manifest URL, or `Unsupported` when none is set.
fn release_url() -> Result<String, HttpError> {
    std::env::var(UPDATE_URL_VAR)
        .ok()
        .filter(|url| !url.is_empty())
        .ok_or_else(|| HttpError::new(ErrorCode::Unsupported, "updates are not configured on this server"))
}

/// The status view for a given latest version. `signed` is true only when a check has verified a manifest.
fn status_with(latest: Option<String>) -> UpdateStatus {
    let signed = latest.is_some();
    UpdateStatus { current: CURRENT.to_owned(), latest, pinned: None, signed }
}

/// The last verified latest version, if any.
fn last_verified() -> Option<String> {
    LAST_VERIFIED.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Fetches the manifest and `<url>.sig`, then verifies the signature against the compiled-in release key.
async fn fetch_manifest(url: &str) -> Result<(Manifest, Vec<u8>), UpdateError> {
    let bytes = fetch(url, MAX_MANIFEST_BYTES).await?;
    let signature = fetch(&format!("{url}.sig"), SIGNATURE_LIMIT).await?;
    let manifest = verify_manifest(&PublicKey::new(RELEASE_PUBLIC_KEY), &bytes, &signature)?;
    Ok((manifest, bytes))
}

/// GET of `url` through an HTTPS-only client that follows no redirects, reading at most `limit` bytes.
async fn fetch(url: &str, limit: u64) -> Result<Vec<u8>, UpdateError> {
    require_https(url)?;
    let client = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(FETCH_TIMEOUT)
        .build()
        .map_err(|_| UpdateError::Io("http client".to_owned()))?;
    let mut resp = client.get(url).send().await.map_err(|_| UpdateError::Io("request failed".to_owned()))?;
    ensure_same_host(url, resp.url().as_str())?;
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| UpdateError::Io("read failed".to_owned()))? {
        if body.len() as u64 + chunk.len() as u64 > limit {
            return Err(UpdateError::TooLarge { limit });
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Maps an update error to a status. Messages never carry key material.
fn update_error(err: UpdateError) -> HttpError {
    match err {
        UpdateError::Io(_) => HttpError::internal(),
        UpdateError::NotNewer { .. } => HttpError::new(ErrorCode::Conflict, err.to_string()),
        other => HttpError::new(ErrorCode::BadRequest, other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use ed25519_compact::{KeyPair, Seed};

    use super::*;

    #[tokio::test]
    async fn fetch_refuses_plain_http_before_any_connection() {
        let err = fetch("http://127.0.0.1:9/manifest.json", 1024).await.unwrap_err();
        assert_eq!(err, UpdateError::InsecureUrl);
    }

    #[test]
    fn a_tampered_manifest_is_refused() {
        let pair = KeyPair::from_seed(Seed::new([7u8; 32]));
        let manifest =
            br#"{"version":"9.0.0","artifact_url":"https://example.invalid/a","sha256":"00","size":1}"#;
        let signature = pair.sk.sign(manifest, None);
        let mut tampered = manifest.to_vec();
        tampered[12] ^= 0x01;
        let key = pair.pk;
        assert!(verify_manifest(&key, manifest, signature.as_ref()).is_ok());
        assert_eq!(
            verify_manifest(&key, &tampered, signature.as_ref()).unwrap_err(),
            UpdateError::BadSignature
        );
    }

    #[test]
    fn rollback_copies_the_previous_binary_back() {
        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("dirigent");
        std::fs::write(&current, b"new build").unwrap();
        std::fs::write(previous_path(&current), b"old build").unwrap();
        rollback_at(&current).unwrap();
        assert_eq!(std::fs::read(&current).unwrap(), b"old build");
    }

    #[test]
    fn rollback_without_a_previous_binary_is_a_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("dirigent");
        std::fs::write(&current, b"new build").unwrap();
        let err = rollback_at(&current).unwrap_err();
        assert_eq!(err.status(), axum::http::StatusCode::CONFLICT);
        assert_eq!(std::fs::read(&current).unwrap(), b"new build");
    }

    #[test]
    fn the_placeholder_release_key_fails_closed() {
        let manifest =
            br#"{"version":"9.0.0","artifact_url":"https://example.invalid/a","sha256":"00","size":1}"#;
        let key = PublicKey::new(RELEASE_PUBLIC_KEY);
        assert!(verify_manifest(&key, manifest, &[0u8; 64]).is_err());
    }
}
