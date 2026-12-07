//! Saving the layout through the settings patch route (`SETTINGS_UPDATE`), the same call the other panes use.
//! The server replaces the stored layout as one piece; a refusal reverts the host and shows the message.

use dirigent_protocol::api::SettingsUpdateRequest;
use dirigent_protocol::routes;
use dirigent_types::{LayoutState, Settings};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::Value;

use super::state::{HostState, LayoutCommand, default_layout};
use super::tree::LayoutError;
use crate::api::post;
use crate::app::Ctx;
use crate::panel_settings::patch_for;

/// The merge patch that sets `layout`: `{"layout": {"root": ...}}`.
///
/// # Errors
///
/// A serialisation error (cannot happen for a `LayoutState`).
pub fn layout_patch(layout: &LayoutState) -> Result<Value, serde_json::Error> {
    Ok(patch_for(&["layout"], serde_json::to_value(layout)?))
}

/// Sends `layout` and applies the settings document the server returns. Returns the stored layout.
///
/// # Errors
///
/// The server's refusal message, safe to show.
pub async fn send_layout(ctx: Ctx, layout: LayoutState) -> Result<LayoutState, String> {
    let patch = layout_patch(&layout).map_err(|err| err.to_string())?;
    let token = ctx.csrf.get_untracked();
    let body = SettingsUpdateRequest { patch };
    match post::<_, Settings>(routes::SETTINGS_UPDATE, Some(token.as_str()), &body).await {
        Ok(settings) => {
            let stored = settings.layout.clone();
            ctx.state.update(|state| state.settings = settings);
            Ok(stored)
        }
        Err(err) => Err(err.message),
    }
}

/// Saves the tree on screen. On refusal the host goes back to the last accepted tree and the error banner shows
/// the server's message.
pub fn persist(ctx: Ctx, host: RwSignal<HostState>) {
    let Some(layout) = host.try_update(HostState::begin_persist) else { return };
    spawn_local(async move {
        match send_layout(ctx, layout).await {
            Ok(stored) => host.update(|h| h.finish_ok(&stored)),
            Err(message) => {
                host.update(HostState::finish_err);
                ctx.error.set(Some(message));
            }
        }
    });
}

/// The one reset path (palette `ResetLayout` and the settings button): through the open layout host when one is
/// mounted, otherwise by saving the TERM0 default straight to the settings.
pub fn reset(ctx: Ctx, message: RwSignal<String>) {
    if super::bus::send(LayoutCommand::Reset) {
        message.set("Layout reset to the default".to_owned());
        return;
    }
    message.set("Resetting the layout…".to_owned());
    spawn_local(async move {
        match send_layout(ctx, default_layout()).await {
            Ok(_) => message.set("Layout reset to the default".to_owned()),
            Err(err) => {
                message.set(String::new());
                ctx.error.set(Some(err));
            }
        }
    });
}

/// Applies a tree edit; a refused edit shows its reason, an accepted one is saved.
pub fn edit(
    ctx: Ctx,
    host: RwSignal<HostState>,
    change: impl FnOnce(&mut HostState) -> Result<(), LayoutError>,
) {
    match host.try_update(change) {
        Some(Ok(())) => persist(ctx, host),
        Some(Err(err)) => ctx.error.set(Some(err.to_string())),
        None => {}
    }
}
