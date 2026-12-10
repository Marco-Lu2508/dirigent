//! MCP servers section of the capabilities page (Dir8): the servers Dirigent manages (`GET/POST/DELETE
//! /api/v1/mcp/servers`, `POST .../confirm`) plus the servers scanned from the agents' own config files. Adding
//! stores a *pending* entry; the preview panel shows the exact command line and the secret variable names, and
//! only the Confirm button writes the agent config and starts the server. Editing replaces an entry (the server
//! has no update route): remove first, then add, honestly reported at each step. Draft logic is pure in
//! `mcp_logic` and tested natively. Untrusted text (names, paths) is rendered as text nodes only.

use dirigent_protocol::api::Ack;
use dirigent_protocol::routes;
use dirigent_types::{McpServer, McpTransport};
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::mcp_logic::{
    McpAddResponse, McpDraft, McpListResponse, McpServerView, McpSkippedFile, agent_choices, confirm_path,
    delete_confirm_body, delete_confirm_title, editing_warning, empty_text, is_pending, new_server_body,
    preview_lines, server_path, status_label,
};
use crate::api::{del, get, post};
use crate::app::Ctx;

/// The signals of the MCP section, bundled so the row, form and dialog helpers share them.
#[derive(Clone, Copy)]
struct Signals {
    /// The form draft.
    draft: RwSignal<McpDraft>,
    /// The entry being replaced, if any.
    editing: RwSignal<Option<McpServerView>>,
    /// The just-added entry awaiting confirmation, with the draft it was built from.
    pending: RwSignal<Option<(McpAddResponse, McpDraft)>>,
    /// The entry the delete dialog is about.
    deleting: RwSignal<Option<McpServerView>>,
    /// Managed servers as the server lists them.
    servers: RwSignal<Vec<McpServerView>>,
    /// Servers found in the agents' own config files (read-only).
    scanned: RwSignal<Vec<dirigent_types::McpScanHit>>,
    /// Config files the scan skipped.
    skipped: RwSignal<Vec<McpSkippedFile>>,
    /// The inline form error.
    form_error: RwSignal<Option<String>>,
    /// The last outcome line.
    status: RwSignal<String>,
    /// A request is in flight.
    busy: RwSignal<bool>,
}

/// Loads the managed servers, the scanned hits and the skipped files (`GET mcp/servers`).
async fn load(csrf: String, signals: Signals, loading: RwSignal<bool>, load_error: RwSignal<Option<String>>) {
    loading.set(true);
    load_error.set(None);
    match get::<McpListResponse>(routes::MCP_SERVERS, Some(csrf.as_str())).await {
        Ok(list) => {
            signals.servers.set(list.servers);
            signals.scanned.set(list.scanned);
            signals.skipped.set(list.skipped);
        }
        Err(err) => load_error.set(Some(err.message)),
    }
    loading.set(false);
}

/// Reloads the list into the section signals.
fn reload(ctx: Ctx, signals: Signals, loading: RwSignal<bool>, load_error: RwSignal<Option<String>>) {
    let csrf = ctx.csrf.get_untracked();
    spawn_local(load(csrf, signals, loading, load_error));
}

/// Sends the add (after removing the edited entry, when replacing) and shows the returned preview for
/// confirmation. A failure after the removal is reported as exactly that, never hidden.
async fn submit_request(
    csrf: String,
    signals: Signals,
    editing: Option<McpServerView>,
    body: serde_json::Value,
    draft: McpDraft,
) {
    let mut replaced: Option<String> = None;
    if let Some(old) = &editing {
        if let Err(err) = del(&server_path(&old.id), Some(csrf.as_str())).await {
            signals.form_error.set(Some(format!(
                "Could not remove the old entry for {}: {}",
                old.server.name, err.message
            )));
            signals.busy.set(false);
            return;
        }
        replaced = Some(old.server.name.clone());
    }
    match post::<_, McpAddResponse>(routes::MCP_SERVERS, Some(csrf.as_str()), &body).await {
        Ok(added) => {
            signals.pending.set(Some((added, draft)));
            signals.editing.set(None);
            signals.status.set(match &replaced {
                Some(name) => format!(
                    "Replaced {name}; confirm the preview below to write the new entry to the agent config."
                ),
                None => "Server added as pending; confirm the preview below to start it.".to_owned(),
            });
        }
        Err(err) => {
            signals.form_error.set(Some(match &replaced {
                Some(name) => format!(
                    "The old entry for {name} was removed, but the new one could not be created: {}",
                    err.message
                ),
                None => err.message,
            }));
        }
    }
    signals.busy.set(false);
}

/// Confirms one pending entry (`POST mcp/servers/{id}/confirm`): the server starts it and writes the agent
/// config. On failure the entry stays pending and the panel stays up.
async fn confirm_request(
    ctx: Ctx,
    signals: Signals,
    loading: RwSignal<bool>,
    load_error: RwSignal<Option<String>>,
    id: String,
    was_preview: bool,
) {
    let csrf = ctx.csrf.get_untracked();
    match post::<_, Ack>(&confirm_path(&id), Some(csrf.as_str()), &serde_json::json!({})).await {
        Ok(_) => {
            if was_preview {
                signals.pending.set(None);
                signals
                    .draft
                    .set(McpDraft { agent: signals.draft.get_untracked().agent, ..McpDraft::default() });
            }
            signals.status.set("Server confirmed: written to the agent config and started.".to_owned());
            reload(ctx, signals, loading, load_error);
        }
        Err(err) => signals.status.set(format!("Could not confirm the server: {}", err.message)),
    }
    signals.busy.set(false);
}

/// Deletes one managed server after the confirmation dialog, then reloads the list.
async fn delete_request(
    ctx: Ctx,
    signals: Signals,
    loading: RwSignal<bool>,
    load_error: RwSignal<Option<String>>,
    target: McpServerView,
) {
    let csrf = ctx.csrf.get_untracked();
    match del(&server_path(&target.id), Some(csrf.as_str())).await {
        Ok(()) => {
            signals.status.set(format!("Deleted {}.", target.server.name));
            if signals.editing.get_untracked().as_ref().is_some_and(|old| old.id == target.id) {
                signals.editing.set(None);
                signals.draft.set(McpDraft::default());
            }
            if signals.pending.get_untracked().as_ref().is_some_and(|(added, _)| added.id == target.id) {
                signals.pending.set(None);
            }
            reload(ctx, signals, loading, load_error);
        }
        Err(err) => {
            signals.status.set(format!("Could not delete {}: {}", target.server.name, err.message));
        }
    }
    signals.busy.set(false);
}

/// One line summary of a server entry: the command (stdio) or the endpoint (http).
fn transport_summary(server: &McpServer) -> String {
    match &server.transport {
        McpTransport::Stdio { command, args, .. } => std::iter::once(command.as_str())
            .chain(args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" "),
        McpTransport::Http { url } => url.clone(),
    }
}

/// One managed server as a list row: name, agent, status, command summary and its actions.
#[allow(clippy::needless_pass_by_value)] // The returned view is 'static and owns the row's clones.
fn server_row(
    view: McpServerView,
    ctx: Ctx,
    signals: Signals,
    loading: RwSignal<bool>,
    load_error: RwSignal<Option<String>>,
) -> impl IntoView {
    let name = view.server.name.clone();
    let summary = transport_summary(&view.server);
    let status = status_label(&view.status);
    let pending = is_pending(&view.status);
    let for_confirm = view.clone();
    let for_edit = view.clone();
    let for_delete = view.clone();
    view! {
        <li class="mcp-row">
            <div class="mcp-row-main">
                <span class="mcp-name">{name}</span>
                <span class="mcp-agent muted">{view.agent.clone()}</span>
                <span class="mcp-status muted">{status}</span>
                <span class="mcp-summary muted">{summary}</span>
            </div>
            <span class="mcp-row-actions">
                <button
                    type="button"
                    class="git-button"
                    hidden=!pending
                    disabled=move || signals.busy.get()
                    on:click=move |_| {
                        signals.busy.set(true);
                        signals.status.set(String::new());
                        spawn_local(confirm_request(
                            ctx,
                            signals,
                            loading,
                            load_error,
                            for_confirm.id.clone(),
                            false,
                        ));
                    }
                >
                    "Confirm"
                </button>
                <button
                    type="button"
                    class="git-button"
                    disabled=move || signals.busy.get()
                    on:click=move |_| {
                        signals.editing.set(Some(for_edit.clone()));
                        signals.draft.set(McpDraft::from_entry(&for_edit));
                        signals.form_error.set(None);
                        signals.status.set(String::new());
                    }
                >
                    "Edit"
                </button>
                <button
                    type="button"
                    class="git-button danger"
                    disabled=move || signals.busy.get()
                    on:click=move |_| signals.deleting.set(Some(for_delete.clone()))
                >
                    "Delete"
                </button>
            </span>
        </li>
    }
}

/// The add/edit form. On submit the draft is validated by `mcp_logic`, sent, and the server's preview is shown
/// for confirmation before anything is written to an agent config.
fn mcp_form(ctx: Ctx, signals: Signals, choices: Memo<Vec<(String, String)>>) -> impl IntoView {
    // Preselect the first offered agent until the user picks one.
    Effect::new(move |_| {
        if signals.draft.with(|d| d.agent.is_empty())
            && let Some((id, _)) = choices.get().first()
        {
            let first = id.clone();
            signals.draft.update(|d| {
                if d.agent.is_empty() {
                    d.agent = first;
                }
            });
        }
    });
    let submit = move || {
        if signals.busy.get_untracked() {
            return;
        }
        let draft = signals.draft.get_untracked();
        let body = match new_server_body(&draft) {
            Ok(body) => body,
            Err(err) => {
                signals.form_error.set(Some(err.message()));
                return;
            }
        };
        signals.form_error.set(None);
        signals.status.set(String::new());
        signals.busy.set(true);
        let editing = signals.editing.get_untracked();
        let csrf = ctx.csrf.get_untracked();
        spawn_local(submit_request(csrf, signals, editing, body, draft));
    };
    view! {
        <form
            class="mcp-form"
            on:submit=move |ev| {
                ev.prevent_default();
                submit();
            }
        >
            <label for="mcp-agent">"Agent"</label>
            <select
                id="mcp-agent"
                on:change=move |ev| signals.draft.update(|d| d.agent = event_target_value(&ev))
            >
                {move || {
                    let current = signals.draft.with(|d| d.agent.clone());
                    choices
                        .get()
                        .into_iter()
                        .map(|(id, label)| {
                            let value = id.clone();
                            let wanted = current.clone();
                            let selected_now = move || wanted == value;
                            view! { <option value=id selected=selected_now>{label}</option> }
                        })
                        .collect_view()
                }}
            </select>
            <label for="mcp-name">"Name (a-z, 0-9, -)"</label>
            <input
                id="mcp-name"
                type="text"
                prop:value=move || signals.draft.with(|d| d.name.clone())
                on:input=move |ev| signals.draft.update(|d| d.name = event_target_value(&ev))
            />
            <label for="mcp-transport">"Transport"</label>
            <select
                id="mcp-transport"
                on:change=move |ev| {
                    signals.draft.update(|d| d.http = event_target_value(&ev) == "http");
                }
            >
                <option value="stdio" selected=move || !signals.draft.with(|d| d.http)>"stdio (program)"</option>
                <option value="http" selected=move || signals.draft.with(|d| d.http)>"http (endpoint)"</option>
            </select>
            <div class="mcp-fields" hidden=move || signals.draft.with(|d| d.http)>
                <label for="mcp-command">"Command (absolute path)"</label>
                <input
                    id="mcp-command"
                    type="text"
                    prop:value=move || signals.draft.with(|d| d.command.clone())
                    on:input=move |ev| signals.draft.update(|d| d.command = event_target_value(&ev))
                />
                <label for="mcp-args">"Arguments (one per line)"</label>
                <textarea
                    id="mcp-args"
                    prop:value=move || signals.draft.with(|d| d.args_text.clone())
                    on:input=move |ev| signals.draft.update(|d| d.args_text = event_target_value(&ev))
                ></textarea>
                <label for="mcp-cwd">"Working directory (optional)"</label>
                <input
                    id="mcp-cwd"
                    type="text"
                    prop:value=move || signals.draft.with(|d| d.cwd.clone())
                    on:input=move |ev| signals.draft.update(|d| d.cwd = event_target_value(&ev))
                />
            </div>
            <div class="mcp-fields" hidden=move || !signals.draft.with(|d| d.http)>
                <label for="mcp-url">"Endpoint URL (https or loopback)"</label>
                <input
                    id="mcp-url"
                    type="text"
                    prop:value=move || signals.draft.with(|d| d.url.clone())
                    on:input=move |ev| signals.draft.update(|d| d.url = event_target_value(&ev))
                />
            </div>
            <label for="mcp-env">"Secret variables (one NAME=secret://reference per line)"</label>
            <textarea
                id="mcp-env"
                prop:value=move || signals.draft.with(|d| d.env_refs_text.clone())
                on:input=move |ev| signals.draft.update(|d| d.env_refs_text = event_target_value(&ev))
                placeholder="API_KEY=secret://api-key"
            ></textarea>
            <Show when=move || signals.editing.get().is_some()>
                <p class="muted">
                    {move || {
                        signals
                            .editing
                            .with(|e| e.as_ref().and_then(|view| editing_warning(&view.status)).unwrap_or_default())
                    }}
                </p>
            </Show>
            <Show when=move || signals.form_error.get().is_some()>
                <p role="alert" class="assistants-error">{move || signals.form_error.get().unwrap_or_default()}</p>
            </Show>
            <div class="mcp-actions">
                <button type="submit" class="git-button" disabled=move || signals.busy.get()>
                    {move || if signals.editing.get().is_some() { "Replace server" } else { "Add server" }}
                </button>
                <button
                    type="button"
                    class="git-button"
                    on:click=move |_| {
                        signals.editing.set(None);
                        signals.draft.set(McpDraft::default());
                        signals.form_error.set(None);
                    }
                >
                    "New"
                </button>
            </div>
        </form>
    }
}

/// The preview of a just-added pending entry: the exact command line and secret names, with Confirm and Discard.
fn preview_panel(
    ctx: Ctx,
    signals: Signals,
    loading: RwSignal<bool>,
    load_error: RwSignal<Option<String>>,
) -> impl IntoView {
    view! {
        <Show when=move || signals.pending.get().is_some()>
            <div class="mcp-preview" role="group" aria-label="Confirm new MCP server">
                <h4>"Confirm this server?"</h4>
                {move || {
                    signals.pending.with(|p| {
                        p.as_ref().map_or_else(Vec::new, |(added, _)| preview_lines(&added.preview))
                    }).into_iter().map(|line| view! { <p class="mcp-preview-line">{line}</p> }).collect_view()
                }}
                <p class="muted">
                    "Confirming writes the entry to the agent config and starts the server. Discarding removes
                    the pending entry again; nothing has been written yet."
                </p>
                <div class="mcp-actions">
                    <button
                        type="button"
                        class="git-button"
                        disabled=move || signals.busy.get()
                        on:click=move |_| {
                            let Some((added, _)) = signals.pending.get_untracked() else { return };
                            signals.busy.set(true);
                            signals.status.set(String::new());
                            spawn_local(confirm_request(ctx, signals, loading, load_error, added.id, true));
                        }
                    >
                        "Confirm server"
                    </button>
                    <button
                        type="button"
                        class="git-button danger"
                        disabled=move || signals.busy.get()
                        on:click=move |_| {
                            if let Some((added, draft)) = signals.pending.get_untracked() {
                                signals.deleting.set(Some(McpDraft::pending_view(&added, &draft)));
                            }
                        }
                    >
                        "Discard"
                    </button>
                </div>
            </div>
        </Show>
    }
}

/// The delete confirmation modal, over the section backdrop pattern of the assistants section. Cancel changes
/// nothing.
fn delete_dialog(
    ctx: Ctx,
    signals: Signals,
    loading: RwSignal<bool>,
    load_error: RwSignal<Option<String>>,
) -> impl IntoView {
    let confirm_delete = move |_| {
        let Some(target) = signals.deleting.get_untracked() else { return };
        signals.deleting.set(None);
        signals.busy.set(true);
        spawn_local(delete_request(ctx, signals, loading, load_error, target));
    };
    view! {
        <Show when=move || signals.deleting.get().is_some()>
            <div class="dialog-backdrop">
                <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="mcp-delete-title">
                    <h3 id="mcp-delete-title">
                        {move || {
                            signals.deleting.with(|d| {
                                d.as_ref().map_or_else(String::new, |v| delete_confirm_title(&v.server.name))
                            })
                        }}
                    </h3>
                    <p class="muted">
                        {move || {
                            signals
                                .deleting
                                .with(|d| d.as_ref().map_or_else(String::new, |v| {
                                    delete_confirm_body(&v.status).to_owned()
                                }))
                        }}
                    </p>
                    <div class="dialog-actions">
                        <button
                            type="button"
                            class="git-button"
                            on:click=move |_| signals.deleting.set(None)
                        >
                            "Cancel"
                        </button>
                        <button
                            type="button"
                            class="git-button danger"
                            disabled=move || signals.busy.get()
                            on:click=confirm_delete
                        >
                            "Delete"
                        </button>
                    </div>
                </div>
            </div>
        </Show>
    }
}

/// The MCP servers section of the capabilities page: managed servers with confirm/edit/delete, the servers
/// scanned from the agents' configs, and the add/replace form. Mounted inside `CapabilitiesPanel`.
#[component]
pub fn McpSection(ctx: Ctx) -> impl IntoView {
    let signals = Signals {
        draft: RwSignal::new(McpDraft::default()),
        editing: RwSignal::new(None),
        pending: RwSignal::new(None),
        deleting: RwSignal::new(None),
        servers: RwSignal::new(Vec::<McpServerView>::new()),
        scanned: RwSignal::new(Vec::<dirigent_types::McpScanHit>::new()),
        skipped: RwSignal::new(Vec::<McpSkippedFile>::new()),
        form_error: RwSignal::new(None),
        status: RwSignal::new(String::new()),
        busy: RwSignal::new(false),
    };
    let loading = RwSignal::new(true);
    let load_error = RwSignal::new(None::<String>);
    let choices = Memo::new(move |_| {
        ctx.state
            .with(|s| agent_choices(s.agents.iter().map(|a| (a.id.as_str(), a.name.as_str(), a.available))))
    });

    // Loads on mount; later reloads go through the same `load` future.
    reload(ctx, signals, loading, load_error);

    let retry = move |_| reload(ctx, signals, loading, load_error);
    view! {
        <section class="capabilities-subsection mcp" aria-labelledby="mcp-title">
            <h3 id="mcp-title">"MCP servers managed by Dirigent"</h3>
            <p class="muted">
                "Adding a server stores it as pending. Confirming the preview (exact command line and secret
                variable names) writes it to the agent config and starts it."
            </p>
            <Show when=move || loading.get()>
                <p role="status">"Loading MCP servers…"</p>
            </Show>
            <Show when=move || load_error.get().is_some()>
                <p role="alert" class="assistants-error">
                    {move || format!("Could not load MCP servers: {}", load_error.get().unwrap_or_default())}
                    <button type="button" class="git-button" on:click=retry>"Retry"</button>
                </p>
            </Show>
            <Show
                when=move || !loading.get() && load_error.get().is_none() && signals.servers.get().is_empty()
            >
                <p class="muted">{empty_text()}</p>
            </Show>
            <ul class="mcp-list">
                {move || {
                    signals
                        .servers
                        .get()
                        .into_iter()
                        .map(|view| server_row(view, ctx, signals, loading, load_error))
                        .collect_view()
                }}
            </ul>
            {preview_panel(ctx, signals, loading, load_error)}
            {mcp_form(ctx, signals, choices)}
            <p role="status">{move || signals.status.get()}</p>
            <Show when=move || signals.skipped.with(|s| !s.is_empty())>
                <h4>"Skipped config files"</h4>
                <ul class="mcp-skipped">
                    {move || {
                        signals
                            .skipped
                            .get()
                            .into_iter()
                            .map(|file| {
                                view! {
                                    <li>
                                        <span>{file.agent.clone()}</span>
                                        <span class="muted">{" — "}{file.reason.clone()}</span>
                                    </li>
                                }
                            })
                            .collect_view()
                    }}
                </ul>
            </Show>
            <Show when=move || signals.scanned.with(|s| !s.is_empty())>
                <h4>"Found in the agents' own config files"</h4>
                <p class="muted">"Read-only: these entries are managed by the agents themselves, not by Dirigent."</p>
                <ul class="mcp-list">
                    {move || {
                        signals
                            .scanned
                            .get()
                            .into_iter()
                            .map(|hit| {
                                let name = hit.server.name.clone();
                                let summary = transport_summary(&hit.server);
                                view! {
                                    <li class="mcp-row">
                                        <span class="mcp-name">{name}</span>
                                        <span class="mcp-agent muted">{hit.agent.clone()}</span>
                                        <span class="mcp-summary muted">{summary}</span>
                                    </li>
                                }
                            })
                            .collect_view()
                    }}
                </ul>
            </Show>
            {delete_dialog(ctx, signals, loading, load_error)}
        </section>
    }
}
