//! Session checkpoints section (Dir7): the workspace snapshots of the open session from
//! `POST /api/v1/sessions/checkpoints/list`, with rollback behind a confirmation modal
//! (`POST /api/v1/sessions/checkpoints/rollback`). Mounted in the inspector's session-details tab.
//! The list follows the open session: switching sessions reloads it, and a late answer for a session the
//! user already left is dropped instead of overwriting the new list. Labels are rendered as text nodes only.

pub mod logic;

use dirigent_protocol::api::{
    CheckpointInfo, CheckpointList, CheckpointListRequest, CheckpointRollbackRequest,
    CheckpointRollbackResponse,
};
use dirigent_protocol::routes;
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api::post;
use crate::app::Ctx;
use crate::checkpoints::logic::{
    applies_to, empty_text, format_stamp, list_session, no_session_text, rollback_message, row_detail,
    row_title,
};

/// Loads the checkpoint list of one session and applies it only while that session is still open.
fn reload(
    ctx: Ctx,
    session_id: dirigent_types::SessionId,
    items: RwSignal<Vec<CheckpointInfo>>,
    loading: RwSignal<bool>,
    load_error: RwSignal<Option<String>>,
) {
    loading.set(true);
    load_error.set(None);
    let csrf = ctx.csrf.get_untracked();
    let body = CheckpointListRequest { session_id: session_id.clone() };
    let requested = session_id;
    spawn_local(async move {
        match post::<_, CheckpointList>(routes::CHECKPOINTS, Some(csrf.as_str()), &body).await {
            Ok(list) => {
                let open = ctx.state.with_untracked(|s| s.open.clone());
                if applies_to(open.as_ref(), &requested) {
                    items.set(list.checkpoints);
                }
            }
            Err(err) => {
                let open = ctx.state.with_untracked(|s| s.open.clone());
                if applies_to(open.as_ref(), &requested) {
                    load_error.set(Some(err.message));
                }
            }
        }
        loading.set(false);
    });
}

/// The checkpoints section of the session-details tab. Without an open session it shows the honest empty text
/// and sends no request.
#[component]
pub fn CheckpointsSection(ctx: Ctx) -> impl IntoView {
    let items = RwSignal::new(Vec::<CheckpointInfo>::new());
    let loaded_for = RwSignal::new(None::<dirigent_types::SessionId>);
    let loading = RwSignal::new(false);
    let load_error = RwSignal::new(None::<String>);
    let status = RwSignal::new(String::new());
    let pending = RwSignal::new(None::<CheckpointInfo>);
    let busy = RwSignal::new(false);

    // Follow the open session: a switch clears the old list and loads the new session's checkpoints.
    Effect::new(move |_| {
        let open = ctx.state.with(|s| list_session(s.open.as_ref()));
        if open != loaded_for.get_untracked() {
            loaded_for.set(open.clone());
            items.set(Vec::new());
            load_error.set(None);
            status.set(String::new());
            pending.set(None);
            if let Some(session_id) = open {
                reload(ctx, session_id, items, loading, load_error);
            }
        }
    });

    let retry = move |_| {
        if let Some(session_id) = ctx.state.with_untracked(|s| s.open.clone()) {
            reload(ctx, session_id, items, loading, load_error);
        }
    };

    let confirm_rollback = move |_| {
        let (Some(target), Some(session_id)) =
            (pending.get_untracked(), ctx.state.with_untracked(|s| s.open.clone()))
        else {
            return;
        };
        pending.set(None);
        busy.set(true);
        status.set(String::new());
        let csrf = ctx.csrf.get_untracked();
        let body =
            CheckpointRollbackRequest { session_id: session_id.clone(), checkpoint_id: target.id.clone() };
        spawn_local(async move {
            match post::<_, CheckpointRollbackResponse>(
                routes::CHECKPOINT_ROLLBACK,
                Some(csrf.as_str()),
                &body,
            )
            .await
            {
                Ok(response) => {
                    status.set(rollback_message(&response));
                    reload(ctx, session_id.clone(), items, loading, load_error);
                }
                Err(err) => status.set(format!("Rollback failed: {}", err.message)),
            }
            busy.set(false);
        });
    };

    view! {
        <section class="wb-detail-section checkpoints" aria-labelledby="checkpoints-title">
            <div class="wb-section-bar">
                <span id="checkpoints-title">"Checkpoints"</span>
                <span class="wb-count-pill">{move || items.get().len()}</span>
            </div>
            <Show when=move || ctx.state.with(|s| s.open.is_none())>
                <p class="muted">{no_session_text()}</p>
            </Show>
            <Show when=move || loading.get()>
                <p role="status">"Loading checkpoints…"</p>
            </Show>
            <Show when=move || load_error.get().is_some()>
                <p role="alert" class="assistants-error">
                    {move || format!("Could not load checkpoints: {}", load_error.get().unwrap_or_default())}
                    <button type="button" class="git-button" on:click=retry>"Retry"</button>
                </p>
            </Show>
            <Show
                when=move || {
                    !loading.get() && load_error.get().is_none() && items.get().is_empty()
                        && ctx.state.with(|s| s.open.is_some())
                }
            >
                <p class="muted">{empty_text()}</p>
            </Show>
            <ul class="checkpoints-list">
                {move || {
                    items
                        .get()
                        .into_iter()
                        .map(|checkpoint| {
                            let title = row_title(&checkpoint);
                            let detail = row_detail(&checkpoint);
                            let stamp = format_stamp(checkpoint.created_at_ms);
                            let for_rollback = checkpoint.clone();
                            view! {
                                <li class="checkpoints-row">
                                    <div class="checkpoints-row-main">
                                        <span class="checkpoints-label">{title}</span>
                                        <span class="checkpoints-meta muted">{stamp}</span>
                                        <span class="checkpoints-meta muted">{detail}</span>
                                    </div>
                                    <button
                                        type="button"
                                        class="git-button"
                                        disabled=move || busy.get()
                                        on:click=move |_| pending.set(Some(for_rollback.clone()))
                                    >
                                        "Roll back"
                                    </button>
                                </li>
                            }
                        })
                        .collect_view()
                }}
            </ul>
            <p role="status">{move || status.get()}</p>

            <Show when=move || pending.get().is_some()>
                <div class="dialog-backdrop">
                    <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="checkpoint-rollback-title">
                        <h3 id="checkpoint-rollback-title">"Roll back the workspace?"</h3>
                        <p class="muted">
                            {move || {
                                pending.with(|p| {
                                    p.as_ref().map_or_else(String::new, |cp| {
                                        format!(
                                            "Files created after {} will be removed and the snapshot restored. This cannot be undone from here.",
                                            format_stamp(cp.created_at_ms)
                                        )
                                    })
                                })
                            }}
                        </p>
                        <div class="dialog-actions">
                            <button type="button" class="git-button" on:click=move |_| pending.set(None)>"Cancel"</button>
                            <button
                                type="button"
                                class="git-button danger"
                                disabled=move || busy.get()
                                on:click=confirm_rollback
                            >
                                "Roll back"
                            </button>
                        </div>
                    </div>
                </div>
            </Show>
        </section>
    }
}
