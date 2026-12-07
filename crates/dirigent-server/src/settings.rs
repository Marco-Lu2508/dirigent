//! Settings service: owns the settings document, reads it without a store call and changes it only through
//! validated merge patches. Updates are serialised, so two concurrent patches both land.

use std::sync::{Arc, Mutex as StdMutex, MutexGuard, PoisonError};

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::routing::post;
use dirigent_protocol::api::{ErrorCode, SettingsUpdateRequest};
use dirigent_protocol::routes;
use dirigent_store::Store;
use dirigent_types::{GlobalEvent, Settings, SettingsError};
use serde_json::Value;

use crate::app::AppState;
use crate::error::HttpError;
use crate::hub::EventHub;

/// The settings routes: read the document and change it with a merge patch.
pub(crate) fn router() -> Router<AppState> {
    Router::new().route(routes::SETTINGS_GET, post(get)).route(routes::SETTINGS_UPDATE, post(update))
}

/// `POST /api/v1/settings/get`: the current settings document.
pub async fn get(State(state): State<AppState>) -> Json<Settings> {
    Json((*state.settings.get()).clone())
}

/// `POST /api/v1/settings/update`: applies a merge patch, then publishes `SettingsChanged` with the new document.
///
/// # Errors
///
/// `BadRequest` with the problem named when the patch is refused; nothing changes and nothing is published.
pub async fn update(
    State(state): State<AppState>,
    Json(req): Json<SettingsUpdateRequest>,
) -> Result<Json<Settings>, HttpError> {
    let settings = state
        .settings
        .update(&req.patch)
        .map_err(|err| HttpError::new(ErrorCode::BadRequest, err.to_string()))?;
    let snapshot = (*settings).clone();
    state.git.runner().set_policy(snapshot.git.run_hooks, snapshot.git.trust_foreign_owner);
    state.hub.publish_global(GlobalEvent::SettingsChanged(Box::new(snapshot.clone())));
    Ok(Json(snapshot))
}

/// Key under which the settings document is stored in the key/value table.
pub const SETTINGS_KEY: &str = "app";

/// The settings document of this process.
pub struct SettingsService {
    store: Arc<Store>,
    // The routes publish `SettingsChanged` through the server's hub; the service keeps its own handle.
    #[allow(dead_code)]
    hub: Arc<EventHub>,
    current: StdMutex<Arc<Settings>>,
    writer: StdMutex<()>,
}

impl SettingsService {
    /// Loads the stored document. A missing or invalid document gives the defaults; the problem is logged.
    #[must_use]
    pub fn new(store: Arc<Store>, hub: Arc<EventHub>) -> Self {
        let loaded = load(&store);
        crate::files::converter::warn_if_unusable(&loaded.files);
        Self { store, hub, current: StdMutex::new(Arc::new(loaded)), writer: StdMutex::new(()) }
    }

    /// The current settings.
    #[must_use]
    pub fn get(&self) -> Arc<Settings> {
        Arc::clone(&lock(&self.current))
    }

    /// Applies a merge patch, stores the result and makes it current.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError`] when the patch is refused or the document cannot be stored. On error the current
    /// settings and the stored document are unchanged.
    pub fn update(&self, patch: &Value) -> Result<Arc<Settings>, SettingsError> {
        let _writer = lock(&self.writer);
        let next = Arc::new(self.get().apply_patch(patch)?);
        // The shell is run as a program, so it gets the same check as a terminal create (TERM8 `host_shell`).
        if let Some(shell) = next.terminal.shell.as_deref() {
            crate::terminals::program::check_shell(shell)
                .map_err(|e| SettingsError(format!("terminal.shell: {e}")))?;
        }
        crate::catalog::sandbox::validate_settings(&next.sandbox)
            .map_err(|e| SettingsError(e.to_string()))?;
        let value =
            serde_json::to_value(next.as_ref()).map_err(|e| SettingsError(format!("settings: {e}")))?;
        self.store
            .set_setting(SETTINGS_KEY, &value)
            .map_err(|e| SettingsError(format!("settings: could not be saved: {e}")))?;
        *lock(&self.current) = Arc::clone(&next);
        Ok(next)
    }
}

/// Reads the stored document, falling back to the defaults.
fn load(store: &Store) -> Settings {
    match store.get_setting(SETTINGS_KEY) {
        Ok(Some(value)) => match serde_json::from_value::<Settings>(value) {
            Ok(settings) => match settings.validate() {
                Ok(()) => settings,
                Err(err) => {
                    tracing::warn!(error = %err, "stored settings are invalid; using defaults");
                    Settings::default()
                }
            },
            Err(err) => {
                tracing::warn!(error = %err, "stored settings do not decode; using defaults");
                Settings::default()
            }
        },
        Ok(None) => Settings::default(),
        Err(err) => {
            tracing::warn!(error = %err, "could not read settings; using defaults");
            Settings::default()
        }
    }
}

/// Locks a plain-data mutex. A poisoned lock still holds valid data.
fn lock<T>(mutex: &StdMutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
