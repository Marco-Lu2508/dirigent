//! Settings actions: send a merge patch to the server and apply the document it returns.

use dirigent_protocol::api::SettingsUpdateRequest;
use dirigent_protocol::routes;
use dirigent_types::Settings;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::Value;

use crate::api::post;
use crate::app::Ctx;

/// A refused patch: the dotted key it was for and the server's message, shown next to that control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingError {
    /// Dotted key path, for example `conversation.auto_title`.
    pub path: String,
    /// Message from the server. Safe to show.
    pub message: String,
}

/// Errors of the settings page, one slot: the last refused control.
pub type SettingErrors = RwSignal<Option<SettingError>>;

/// Sends `patch` to the server. On success the returned document replaces `state.settings`; on refusal the
/// message goes to `errors`, tagged with `path`, and the stored settings stay as they were.
pub fn update(ctx: Ctx, errors: SettingErrors, key: String, patch: Value) {
    errors.set(None);
    spawn_local(async move {
        let token = ctx.csrf.get_untracked();
        let body = SettingsUpdateRequest { patch };
        match post::<_, Settings>(routes::SETTINGS_UPDATE, Some(token.as_str()), &body).await {
            Ok(settings) => ctx.state.update(|state| state.settings = settings),
            Err(err) => errors.set(Some(SettingError { path: key, message: err.message })),
        }
    });
}

/// Settings key of the terminal shell.
pub const TERMINAL_SHELL: &str = "terminal.shell";
/// Settings key of the terminal scrollback lines.
pub const SCROLLBACK: &str = "terminal.scrollback";
/// Settings key of the terminal idle minutes.
pub const IDLE_MINUTES: &str = "terminal.idle_minutes";

/// The message for `path`, when the last refused patch was for that control.
#[must_use]
pub fn error_for(errors: SettingErrors, path: &str) -> Option<String> {
    errors.get().filter(|error| error.path == path).map(|error| error.message)
}
