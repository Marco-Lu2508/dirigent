//! Add-agent dialog logic: the three tabs, the validate gate that debounces and orders requests, the registry row rules
//! and the command-tab status. Pure logic, tested natively. The view renders it.

use std::collections::BTreeMap;

use dirigent_protocol::api::{AddAgentRequest, Lint, ValidateResponse};
use dirigent_types::{AgentId, LintLevel, RegistryAgentView};
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::Closure;

use crate::agents::api;
use crate::agents::view::refetch;
use crate::app::Ctx;

/// How long the text must stay unchanged before a validate request is sent.
pub const QUIET_MS: u64 = 400;

/// The three tabs of the add dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddTab {
    /// Search the ACP registry.
    Registry,
    /// Paste the distribution JSON.
    Distribution,
    /// Type a command line.
    Command,
}

/// Debounces edits and orders validate requests. Each edit bumps the edit sequence; a request is due once the text
/// has been quiet for [`QUIET_MS`] and that edit has not been sent yet. A response is accepted only if it answers the
/// newest request sent, so an older response that arrives late is ignored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ValidateGate {
    edit_seq: u64,
    last_edit_ms: Option<u64>,
    sent_seq: Option<u64>,
}

impl ValidateGate {
    /// Records one keystroke or paste at `now_ms`.
    pub fn edit(&mut self, now_ms: u64) {
        self.edit_seq += 1;
        self.last_edit_ms = Some(now_ms);
    }

    /// Returns the sequence number of a validate request to send now, or `None` when the text is still settling or
    /// that version has already been sent.
    pub fn due(&mut self, now_ms: u64) -> Option<u64> {
        let last = self.last_edit_ms?;
        if now_ms.saturating_sub(last) < QUIET_MS || self.sent_seq == Some(self.edit_seq) {
            return None;
        }
        self.sent_seq = Some(self.edit_seq);
        self.sent_seq
    }

    /// Whether a response with sequence `seq` may update the dialog: only the newest request sent is accepted.
    #[must_use]
    pub fn accepts(&self, seq: u64) -> bool {
        self.sent_seq == Some(seq)
    }
}

/// A row of the registry tab, with what the view must disable or show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryRowVm {
    /// Registry id, sent in `AddAgentRequest::Registry`.
    pub registry_id: String,
    /// Display name.
    pub name: String,
    /// Not runnable on this host, so the row is disabled.
    pub unsupported: bool,
    /// Covered by a built-in agent; the row says so instead of offering an install.
    pub built_in_as: Option<AgentId>,
    /// The downloads carry no checksum, so the warning chip and the `accept_unverified` checkbox apply.
    pub needs_unverified_ack: bool,
    /// Whether the row's Add button may run.
    pub can_add: bool,
}

/// Builds the view model of one registry row. `accept_unverified` is the state of the checkbox.
#[must_use]
pub fn registry_row(view: &RegistryAgentView, accept_unverified: bool) -> RegistryRowVm {
    let unsupported = !view.runs_here;
    let needs_unverified_ack = !view.has_checksums;
    RegistryRowVm {
        registry_id: view.registry_id.clone(),
        name: view.name.clone(),
        unsupported,
        built_in_as: view.built_in_as.clone(),
        needs_unverified_ack,
        can_add: !unsupported && !view.added && (!needs_unverified_ack || accept_unverified),
    }
}

/// Status of the command or distribution tab after validation: messages to show inline and whether Add is enabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationVm {
    /// Lints and errors, in the order the server sent them.
    pub messages: Vec<(LintLevel, String)>,
    /// Add is enabled only when the server reports ok and no error-level lint is present.
    pub add_enabled: bool,
}

impl ValidationVm {
    /// Maps an `agents/validate` response. Entries in `errors` are shown as error messages too.
    #[must_use]
    pub fn from_response(response: &ValidateResponse) -> Self {
        let mut messages: Vec<(LintLevel, String)> = response.lints.iter().map(lint_message).collect();
        messages.extend(response.errors.iter().map(|error| (LintLevel::Error, error.clone())));
        let has_error = messages.iter().any(|(level, _)| *level == LintLevel::Error);
        Self { messages, add_enabled: response.ok && !has_error }
    }
}

fn lint_message(lint: &Lint) -> (LintLevel, String) {
    (lint.level, lint.message.clone())
}

/// Current time in milliseconds for the validate gate.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Milliseconds since the epoch fit in u64.
fn now_ms() -> u64 {
    web_sys::js_sys::Date::now() as u64
}

/// Runs `f` once after `ms` milliseconds on the browser timer.
fn after(ms: i32, f: impl FnOnce() + 'static) {
    let callback = Closure::once_into_js(f);
    if let Some(window) = web_sys::window() {
        let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(callback.unchecked_ref(), ms);
    }
}

/// Parses `KEY=VALUE` lines. Blank lines and lines without `=` are skipped; the key is trimmed.
#[must_use]
pub fn parse_env(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
        .filter(|(key, _)| !key.is_empty())
        .collect()
}

/// Records an edit and, after the quiet period, sends one validate request built by `build`. Only the request for the
/// newest text is sent, and only its response updates `result`.
fn schedule_validate(
    ctx: Ctx,
    gate: RwSignal<ValidateGate>,
    result: RwSignal<Option<ValidationVm>>,
    build: impl Fn() -> Result<AddAgentRequest, String> + 'static,
) {
    gate.update(|g| g.edit(now_ms()));
    let delay = i32::try_from(QUIET_MS).unwrap_or(400);
    after(delay, move || {
        let mut seq = None;
        gate.update(|g| seq = g.due(now_ms()));
        let Some(seq) = seq else { return };
        let request = match build() {
            Ok(request) => request,
            Err(message) => {
                result.set(Some(ValidationVm {
                    messages: vec![(LintLevel::Error, message)],
                    add_enabled: false,
                }));
                return;
            }
        };
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move {
            let response = api::validate(&csrf, &request).await;
            if !gate.with_untracked(|g| g.accepts(seq)) {
                return;
            }
            match response {
                Ok(found) => result.set(Some(ValidationVm::from_response(&found))),
                Err(err) => result.set(Some(ValidationVm {
                    messages: vec![(LintLevel::Error, err.message)],
                    add_enabled: false,
                })),
            }
        });
    });
}

/// Add-agent dialog: the registry search, the distribution JSON tab and the command line tab.
#[component]
pub fn AddAgentDialog(ctx: Ctx, open: RwSignal<bool>) -> impl IntoView {
    let tab = RwSignal::new(AddTab::Registry);
    let search = RwSignal::new(String::new());
    let registry: RwSignal<Vec<RegistryAgentView>> = RwSignal::new(vec![]);
    let accept = RwSignal::new(false);
    let json_gate = RwSignal::new(ValidateGate::default());
    let json_result: RwSignal<Option<ValidationVm>> = RwSignal::new(None);
    let json_text = RwSignal::new(String::new());
    let cmd_gate = RwSignal::new(ValidateGate::default());
    let cmd_result: RwSignal<Option<ValidationVm>> = RwSignal::new(None);
    let cmd_line = RwSignal::new(String::new());
    let cmd_env = RwSignal::new(String::new());
    let new_id = RwSignal::new(String::new());
    let new_name = RwSignal::new(String::new());
    let error: RwSignal<Option<String>> = RwSignal::new(None);

    // Loads the registry once, when the dialog opens.
    spawn_local(async move {
        let csrf = ctx.csrf.get_untracked();
        match api::registry(&csrf).await {
            Ok(response) => registry.set(response.agents),
            Err(err) => error.set(Some(err.message)),
        }
    });

    let add_request = move |request: AddAgentRequest| {
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move {
            match api::add(&csrf, &request).await {
                Ok(_) => {
                    open.set(false);
                    refetch(ctx);
                }
                Err(err) => error.set(Some(err.message)),
            }
        });
    };

    let on_json_input = move |ev: leptos::ev::Event| {
        json_text.set(event_target_value(&ev));
        let id = new_id.get_untracked();
        let name = new_name.get_untracked();
        schedule_validate(ctx, json_gate, json_result, move || {
            let text = json_text.get_untracked();
            let distribution = serde_json::from_str::<serde_json::Value>(&text)
                .map_err(|err| format!("The JSON does not parse: {err}"))?;
            Ok(AddAgentRequest::Distribution {
                id: AgentId::new(id.clone()),
                name: name.clone(),
                distribution,
                version: None,
                accept_unverified: false,
            })
        });
    };

    let on_command_input = move || {
        let id = new_id.get_untracked();
        let name = new_name.get_untracked();
        schedule_validate(ctx, cmd_gate, cmd_result, move || {
            Ok(AddAgentRequest::Command {
                id: AgentId::new(id.clone()),
                name: name.clone(),
                command_line: cmd_line.get_untracked(),
                env: parse_env(&cmd_env.get_untracked()),
                path_map: None,
                client_fs: None,
            })
        });
    };

    let json_add_enabled = move || json_result.with(|r| r.as_ref().is_some_and(|v| v.add_enabled));
    let cmd_add_enabled = move || cmd_result.with(|r| r.as_ref().is_some_and(|v| v.add_enabled));

    view! {
        <div role="dialog" aria-modal="true" aria-label="Add agent" class="agent-dialog add-agent">
            <div role="tablist" aria-label="Add agent source">
                <button type="button" role="tab" aria-selected=move || (tab.get() == AddTab::Registry).to_string()
                    on:click=move |_| tab.set(AddTab::Registry)>"Registry"</button>
                <button type="button" role="tab" aria-selected=move || (tab.get() == AddTab::Distribution).to_string()
                    on:click=move |_| tab.set(AddTab::Distribution)>"Distribution JSON"</button>
                <button type="button" role="tab" aria-selected=move || (tab.get() == AddTab::Command).to_string()
                    on:click=move |_| tab.set(AddTab::Command)>"Command line"</button>
            </div>
            <Show when=move || error.with(Option::is_some)>
                <p role="alert" class="banner banner-warn">{move || error.get().unwrap_or_default()}</p>
            </Show>
            <Show when=move || tab.get() == AddTab::Registry>
                <label>"Search " <input type="search" on:input=move |ev| search.set(event_target_value(&ev)) /></label>
                <label>
                    <input type="checkbox" on:change=move |ev| accept.set(event_target_checked(&ev)) />
                    " Accept downloads without checksums"
                </label>
                <ul aria-label="Registry agents">
                    {move || {
                        let needle = search.get().to_lowercase();
                        registry
                            .get()
                            .into_iter()
                            .filter(|agent| {
                                needle.is_empty()
                                    || agent.name.to_lowercase().contains(&needle)
                                    || agent.registry_id.to_lowercase().contains(&needle)
                            })
                            .map(|agent| registry_item(agent, accept, add_request))
                            .collect_view()
                    }}
                </ul>
            </Show>
            <Show when=move || tab.get() == AddTab::Distribution>
                <label>"Id " <input type="text" on:input=move |ev| new_id.set(event_target_value(&ev)) /></label>
                <label>"Name " <input type="text" on:input=move |ev| new_name.set(event_target_value(&ev)) /></label>
                <textarea aria-label="Distribution JSON" rows="10" on:input=on_json_input></textarea>
                <Show when=move || json_result.with(Option::is_some)>
                    <ul role="status" aria-label="Validation">
                        {move || json_result.get().map(|v| messages_view(v.messages)).collect_view()}
                    </ul>
                </Show>
                <button type="button" disabled=move || !json_add_enabled()
                    on:click=move |_| {
                        if let Some(request) = build_last_json(new_id, new_name, json_text) {
                            add_request(request);
                        }
                    }>"Add and install"</button>
            </Show>
            <Show when=move || tab.get() == AddTab::Command>
                <label>"Id " <input type="text" on:input=move |ev| new_id.set(event_target_value(&ev)) /></label>
                <label>"Name " <input type="text" on:input=move |ev| new_name.set(event_target_value(&ev)) /></label>
                <label>"Command line " <input type="text" on:input=move |ev| { cmd_line.set(event_target_value(&ev)); on_command_input() } /></label>
                <label>"Environment, KEY=VALUE per line " <textarea rows="3" on:input=move |ev| cmd_env.set(event_target_value(&ev))></textarea></label>
                <Show when=move || cmd_result.with(Option::is_some)>
                    <ul role="status" aria-label="Validation">
                        {move || cmd_result.get().map(|v| messages_view(v.messages)).collect_view()}
                    </ul>
                </Show>
                <button type="button" disabled=move || !cmd_add_enabled()
                    on:click=move |_| {
                        let line = cmd_line.get_untracked();
                        let request = AddAgentRequest::Command {
                            id: AgentId::new(new_id.get_untracked()),
                            name: new_name.get_untracked(),
                            command_line: line,
                            env: parse_env(&cmd_env.get_untracked()),
                            path_map: None,
                            client_fs: None,
                        };
                        add_request(request);
                    }>"Add"</button>
            </Show>
            <button type="button" on:click=move |_| open.set(false)>"Cancel"</button>
        </div>
    }
}

/// Builds the distribution request from the current text, or `None` when the JSON does not parse.
fn build_last_json(
    id: RwSignal<String>,
    name: RwSignal<String>,
    text: RwSignal<String>,
) -> Option<AddAgentRequest> {
    let distribution = serde_json::from_str::<serde_json::Value>(&text.get_untracked()).ok()?;
    Some(AddAgentRequest::Distribution {
        id: AgentId::new(id.get_untracked()),
        name: name.get_untracked(),
        distribution,
        version: None,
        accept_unverified: false,
    })
}

/// Inline lint and error messages, one list item each.
fn messages_view(messages: Vec<(LintLevel, String)>) -> impl IntoView {
    messages
        .into_iter()
        .map(|(level, text)| {
            let label = match level {
                LintLevel::Warn => "Warning",
                LintLevel::Error => "Error",
            };
            view! { <li>{format!("{label}: {text}")}</li> }
        })
        .collect_view()
}

/// One registry row. Unsupported rows are disabled, built-ins say so, and missing checksums need the checkbox.
fn registry_item(
    agent: RegistryAgentView,
    accept: RwSignal<bool>,
    add: impl Fn(AddAgentRequest) + Copy + 'static,
) -> impl IntoView {
    let built_in = agent.built_in_as.clone();
    let name = agent.name.clone();
    let registry_id = agent.registry_id.clone();
    let needs_ack = !agent.has_checksums;
    let row_source = agent;
    let row = move || registry_row(&row_source, accept.get());
    let label = match &built_in {
        Some(id) => format!("{name} (built in as {})", id.as_str()),
        None => name,
    };
    view! {
        <li>
            <span>{label}</span>
            <Show when=move || needs_ack>
                <span class="chip">"No checksum"</span>
            </Show>
            <button type="button" disabled=move || !row().can_add
                on:click=move |_| add(AddAgentRequest::Registry {
                    registry_id: registry_id.clone(),
                    method: None,
                    accept_unverified: accept.get_untracked(),
                })>"Add and install"</button>
        </li>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dirigent_types::InstallMethod;

    fn view(has_checksums: bool, runs_here: bool, built_in: Option<&str>) -> RegistryAgentView {
        RegistryAgentView {
            registry_id: "fake-agent".into(),
            name: "Fake agent".into(),
            description: String::new(),
            version: "1.0.0".into(),
            license: None,
            website: None,
            methods: vec![InstallMethod::Binary],
            runs_here,
            built_in_as: built_in.map(AgentId::new),
            added: false,
            has_checksums,
        }
    }

    fn response(ok: bool, lints: Vec<Lint>, errors: Vec<&str>) -> ValidateResponse {
        ValidateResponse { ok, errors: errors.into_iter().map(str::to_owned).collect(), lints, preview: None }
    }

    #[test]
    fn five_keystrokes_give_one_request_and_old_responses_are_ignored() {
        let mut gate = ValidateGate::default();
        for t in [0, 50, 100, 150, 200] {
            gate.edit(t);
            assert_eq!(gate.due(t), None, "still typing at {t} ms");
        }
        assert_eq!(gate.due(300), None, "only 100 ms quiet");
        assert_eq!(gate.due(600), Some(5), "400 ms quiet after the last edit");
        assert_eq!(gate.due(700), None, "the same text is not sent twice");
        gate.edit(800);
        assert_eq!(gate.due(1_300), Some(6));
        assert!(!gate.accepts(5), "an older response must be ignored");
        assert!(gate.accepts(6));
    }

    #[test]
    fn registry_rows_disable_unsupported_and_show_built_ins() {
        let unsupported = registry_row(&view(true, false, None), false);
        assert!(unsupported.unsupported && !unsupported.can_add);

        let built_in = registry_row(&view(true, true, Some("claude-code")), false);
        assert_eq!(built_in.built_in_as, Some(AgentId::new("claude-code")));
        assert!(built_in.can_add);
    }

    #[test]
    fn missing_checksum_needs_the_checkbox() {
        let row = registry_row(&view(false, true, None), false);
        assert!(row.needs_unverified_ack);
        assert!(!row.can_add, "Add stays disabled without the checkbox");
        assert!(registry_row(&view(false, true, None), true).can_add);
    }

    #[test]
    fn command_lints_map_to_inline_messages() {
        let lints = vec![Lint { level: LintLevel::Warn, message: "Slow start.".into() }];
        let vm = ValidationVm::from_response(&response(true, lints, vec![]));
        assert_eq!(vm.messages, vec![(LintLevel::Warn, "Slow start.".into())]);
        assert!(vm.add_enabled, "a warning does not block Add");
    }

    #[test]
    fn an_error_disables_add() {
        let lints = vec![Lint { level: LintLevel::Error, message: "Empty command.".into() }];
        let vm = ValidationVm::from_response(&response(true, lints, vec![]));
        assert!(!vm.add_enabled);
        let vm = ValidationVm::from_response(&response(false, vec![], vec!["bad id"]));
        assert!(!vm.add_enabled);
        assert_eq!(vm.messages, vec![(LintLevel::Error, "bad id".into())]);
    }
}
