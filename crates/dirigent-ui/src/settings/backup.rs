//! Backup pane: create an encrypted backup, plan a restore and apply it only after the confirm checkbox. The
//! passphrase field is a password input, cleared as soon as a request is sent.

use dirigent_protocol::routes;
use dirigent_types::platform::BackupScope;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use serde_json::json;

use crate::api::post;
use crate::app::Ctx;

/// Every scope a backup can include, in the order the picker shows them.
pub const ALL_SCOPES: [BackupScope; 3] = [BackupScope::Settings, BackupScope::Projects, BackupScope::Tasks];

/// One file of a restore plan, as the server describes it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PlanFile {
    /// File name inside the data directory.
    pub name: String,
    /// Size in bytes.
    pub bytes: u64,
    /// `true` when the restore would replace an existing file.
    pub exists: bool,
}

/// The restore plan the server returned. Only the fields the pane shows are read.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RestorePlanView {
    /// Identifier of the staged backup.
    pub id: String,
    /// Files the restore would write.
    pub files: Vec<PlanFile>,
}

/// The reply of the restore route: whether it applied, what it wrote, and the plan it followed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RestoreReply {
    /// `true` when the files were written; `false` for a dry run.
    pub applied: bool,
    /// Paths written, empty for a dry run.
    pub written: Vec<String>,
}

/// One row of the plan table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRow {
    /// File name.
    pub name: String,
    /// Size, as shown to the user.
    pub size: String,
    /// What the restore does to the file.
    pub status: &'static str,
}

/// Human label of a scope.
#[must_use]
pub fn scope_label(scope: BackupScope) -> &'static str {
    match scope {
        BackupScope::Settings => "Settings",
        BackupScope::Projects => "Projects",
        BackupScope::Tasks => "Tasks",
    }
}

/// One row per planned file, in plan order.
#[must_use]
pub fn plan_rows(plan: &RestorePlanView) -> Vec<PlanRow> {
    plan.files
        .iter()
        .map(|file| PlanRow {
            name: file.name.clone(),
            size: format!("{} bytes", file.bytes),
            status: if file.exists { "will be replaced" } else { "new" },
        })
        .collect()
}

/// The confirm button is enabled only with a plan that writes at least one file and the checkbox set.
#[must_use]
pub fn confirm_enabled(confirmed: bool, plan: Option<&RestorePlanView>) -> bool {
    confirmed && plan.is_some_and(|plan| !plan.files.is_empty())
}

/// A backup needs at least one scope and a passphrase.
#[must_use]
pub fn can_create(scopes: &[BackupScope], passphrase: &str) -> bool {
    !scopes.is_empty() && !passphrase.is_empty()
}

/// Adds or removes `scope` from the selection.
pub fn set_scope(selected: RwSignal<Vec<BackupScope>>, scope: BackupScope, on: bool) {
    selected.update(|list| {
        list.retain(|s| *s != scope);
        if on {
            list.push(scope);
        }
    });
}

/// Takes the passphrase out of its signal and clears the signal, so the value lives only in the request body.
pub fn take_passphrase(signal: RwSignal<String>) -> String {
    let value = signal.get_untracked();
    signal.set(String::new());
    value
}

/// The backup pane. It sends the passphrase once and clears the field.
#[component]
pub fn BackupPane(ctx: Ctx) -> impl IntoView {
    let selected = RwSignal::new(vec![BackupScope::Settings]);
    let passphrase = RwSignal::new(String::new());
    let file = RwSignal::new(String::new());
    let plan: RwSignal<Option<RestorePlanView>> = RwSignal::new(None);
    let confirmed = RwSignal::new(false);
    let message: RwSignal<Option<String>> = RwSignal::new(None);

    let create = move |_| {
        let scopes = selected.get_untracked();
        let secret = take_passphrase(passphrase);
        let token = ctx.csrf.get_untracked();
        spawn_local(async move {
            let body = json!({ "scopes": scopes, "passphrase": secret });
            let result =
                post::<_, serde_json::Value>(routes::BACKUP_CREATE, Some(token.as_str()), &body).await;
            message.set(Some(match result {
                Ok(report) => format!("Backup written: {}", report["path"].as_str().unwrap_or_default()),
                Err(err) => err.message,
            }));
        });
    };

    let plan_restore = move |_| {
        let name = file.get_untracked();
        let secret = take_passphrase(passphrase);
        let token = ctx.csrf.get_untracked();
        confirmed.set(false);
        spawn_local(async move {
            let body = json!({ "file": name, "passphrase": secret });
            match post::<_, RestorePlanView>(routes::BACKUP_RESTORE_PLAN, Some(token.as_str()), &body).await {
                Ok(view) => {
                    plan.set(Some(view));
                    message.set(None);
                }
                Err(err) => {
                    plan.set(None);
                    message.set(Some(err.message));
                }
            }
        });
    };

    let apply_restore = move |_| {
        let name = file.get_untracked();
        let secret = take_passphrase(passphrase);
        let token = ctx.csrf.get_untracked();
        spawn_local(async move {
            let body = json!({ "file": name, "passphrase": secret, "confirm": true });
            let result = post::<_, RestoreReply>(routes::BACKUP_RESTORE, Some(token.as_str()), &body).await;
            message.set(Some(match result {
                Ok(reply) => format!("Restore applied: {} files written.", reply.written.len()),
                Err(err) => err.message,
            }));
            plan.set(None);
        });
    };

    view! {
        <section class="settings-section platform-pane" aria-labelledby="settings-backup">
            <h3 id="settings-backup">"Backup"</h3>
            <fieldset class="settings-field">
                <legend>"Include"</legend>
                {ALL_SCOPES
                    .into_iter()
                    .map(|scope| {
                        view! {
                            <label>
                                <input
                                    type="checkbox"
                                    prop:checked=move || selected.get().contains(&scope)
                                    on:change=move |ev| set_scope(selected, scope, event_target_checked(&ev))
                                />
                                {scope_label(scope)}
                            </label>
                        }
                    })
                    .collect_view()}
            </fieldset>
            <label class="settings-field">
                "Passphrase"
                <input
                    type="password"
                    autocomplete="new-password"
                    prop:value=move || passphrase.get()
                    on:input=move |ev| passphrase.set(event_target_value(&ev))
                />
            </label>
            <button type="button" disabled=move || !can_create(&selected.get(), &passphrase.get()) on:click=create>
                "Create backup"
            </button>
            <label class="settings-field">
                "Backup file name"
                <input
                    type="text"
                    prop:value=move || file.get()
                    on:input=move |ev| file.set(event_target_value(&ev))
                />
            </label>
            <button type="button" on:click=plan_restore>"Plan restore"</button>
            {move || {
                plan.get().map(|view| {
                    let rows = plan_rows(&view);
                    view! {
                        <table class="restore-plan" aria-label="Restore plan">
                            <tbody>
                                {rows
                                    .into_iter()
                                    .map(|row| view! { <tr><td>{row.name}</td><td>{row.size}</td><td>{row.status}</td></tr> })
                                    .collect_view()}
                            </tbody>
                        </table>
                        <label>
                            <input type="checkbox" prop:checked=move || confirmed.get()
                                on:change=move |ev| confirmed.set(event_target_checked(&ev)) />
                            "I understand these files will be written"
                        </label>
                        <button type="button" disabled=move || !confirm_enabled(confirmed.get(), plan.get().as_ref())
                            on:click=apply_restore>
                            "Restore"
                        </button>
                    }
                })
            }}
            {move || message.get().map(|text| view! { <p role="status">{text}</p> })}
        </section>
    }
}
