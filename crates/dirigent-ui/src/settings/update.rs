//! Update pane: current and latest version, the signed state and the rollback note. Apply is enabled only for a
//! signed, verified release, and the server still needs `confirm`.

use dirigent_protocol::routes;
use dirigent_types::platform::UpdateStatus;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use crate::api::post;
use crate::app::Ctx;

/// Shown when the running release is not verified.
pub const UNSIGNED_WARNING: &str = "This release is not signed. It cannot be installed.";

/// Shown under the apply control so the user knows a failed health check reverts the update.
pub const ROLLBACK_NOTE: &str =
    "If the new version fails its health check, the previous version is restored.";

/// Apply is enabled only for a signed release with a verified newer version.
#[must_use]
pub fn apply_enabled(status: &UpdateStatus) -> bool {
    status.signed && status.latest.is_some()
}

/// A warning for an unsigned release, `None` for a signed one.
#[must_use]
pub fn unsigned_warning(status: &UpdateStatus) -> Option<&'static str> {
    (!status.signed).then_some(UNSIGNED_WARNING)
}

/// The version line: the running version and the latest verified one, or a note that no check has run.
#[must_use]
pub fn version_line(status: &UpdateStatus) -> String {
    match &status.latest {
        Some(latest) => format!("Running {}, latest {latest}", status.current),
        None => format!("Running {}, no check yet", status.current),
    }
}

/// The update pane. It loads the status on mount, checks for a release on request and applies only after a second,
/// explicit action.
#[component]
pub fn UpdatePane(ctx: Ctx) -> impl IntoView {
    let status: RwSignal<Option<UpdateStatus>> = RwSignal::new(None);
    let message: RwSignal<Option<String>> = RwSignal::new(None);

    spawn_local(async move {
        let fetched = gloo_net::http::Request::get(routes::UPDATE_STATUS)
            .credentials(web_sys::RequestCredentials::Include)
            .send()
            .await;
        let Ok(resp) = fetched else { return };
        if let Ok(value) = resp.json::<UpdateStatus>().await {
            status.set(Some(value));
        }
    });

    let check = move |_| {
        let token = ctx.csrf.get_untracked();
        spawn_local(async move {
            match post::<_, UpdateStatus>(routes::UPDATE_CHECK, Some(token.as_str()), &json!({})).await {
                Ok(value) => {
                    status.set(Some(value));
                    message.set(None);
                }
                Err(err) => message.set(Some(err.message)),
            }
        });
    };

    let apply = move |_| {
        let token = ctx.csrf.get_untracked();
        spawn_local(async move {
            let result = post::<_, serde_json::Value>(
                routes::UPDATE_APPLY,
                Some(token.as_str()),
                &json!({ "confirm": true }),
            )
            .await;
            message.set(Some(match result {
                Ok(reply) => reply["status"].as_str().unwrap_or("done").to_owned(),
                Err(err) => err.message,
            }));
        });
    };

    view! {
        <section class="settings-section platform-pane" aria-labelledby="settings-update">
            <h3 id="settings-update">"Updates"</h3>
            {move || {
                status.get().map(|value| {
                    let line = version_line(&value);
                    let warning = unsigned_warning(&value);
                    let enabled = apply_enabled(&value);
                    view! {
                        <p>{line}</p>
                        {warning.map(|text| view! { <p role="alert" class="field-error">{text}</p> })}
                        <button type="button" on:click=check>"Check for updates"</button>
                        <button type="button" disabled=!enabled on:click=apply>"Install update"</button>
                        <p class="settings-note">{ROLLBACK_NOTE}</p>
                    }
                })
            }}
            {move || message.get().map(|text| view! { <p role="status">{text}</p> })}
        </section>
    }
}
