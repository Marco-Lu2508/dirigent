//! The agents page view: catalog cards, the status filter, install progress, the offline banner and the confirmation
//! dialog. Logic lives in `state`, `card` and `dialog`; this file renders and wires events to `api`.

use dirigent_protocol::api::{InstallRequest, PinRequest, PreflightRequest, UninstallRequest};
use dirigent_types::{AgentId, PreflightLevel};
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;

use crate::agents::add::AddAgentDialog;
use crate::agents::api;
use crate::agents::card::{CardAction, CardVm, Chip, Progress, StatusFilter, actions_for};
use crate::agents::dialog::{Confirm, Key, closes_on, next_row};
use crate::agents::hub::{JobsSection, SandboxSection};
use crate::agents::hub_logic::{PREFLIGHT_LEVELS, control_lines, level_label, preflight_lines};
use crate::agents::signin::SignInPanel;
use crate::app::Ctx;

/// The card a confirmation dialog is about, with the dialog state.
type Pending = Option<(CardVm, Confirm)>;

/// Loads the catalog into the shared state. Errors go to the banner.
pub(crate) fn refetch(ctx: Ctx) {
    spawn_local(async move {
        let csrf = ctx.csrf.get_untracked();
        match api::list(&csrf).await {
            Ok(response) => ctx.state.update(|s| s.catalog.load(response)),
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

/// Runs one card action on the server, then refetches the catalog. Install and uninstall progress arrives on the
/// socket as `Job` events.
fn run(ctx: Ctx, card: &CardVm, action: CardAction, echo: Option<String>) {
    let csrf = ctx.csrf.get_untracked();
    let agent_id = card.agent_id.clone();
    let version = card.update.as_ref().map(|offer| offer.version.clone());
    let installed = card.installed_version.clone();
    let unreviewed = action == CardAction::UpdateUnreviewed;
    spawn_local(async move {
        let result = match action {
            CardAction::Install | CardAction::Update | CardAction::UpdateUnreviewed => {
                let request = InstallRequest {
                    agent_id,
                    version,
                    method: None,
                    accept_unreviewed: unreviewed,
                    accept_unverified: false,
                    confirm: echo,
                };
                api::install(&csrf, &request).await.map(|_| ())
            }
            CardAction::Uninstall => {
                let request = UninstallRequest { agent_id, version: installed, purge_home: false };
                api::uninstall(&csrf, &request).await.map(|_| ())
            }
            CardAction::Pin => {
                let request = PinRequest { agent_id, version: installed, hold: true, confirm: None };
                api::pin(&csrf, &request).await.map(|_| ())
            }
            CardAction::Check => api::updates(&csrf, Some(agent_id)).await.map(|_| ()),
            CardAction::Remove => api::remove(&csrf, agent_id).await.map(|_| ()),
            CardAction::SignIn => Ok(()),
        };
        match result {
            Ok(()) => refetch(ctx),
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

/// Moves keyboard focus to the list row at `index`.
fn focus_row(list: &web_sys::Element, index: usize) {
    let mut node = list.first_element_child();
    for _ in 0..index {
        node = node.and_then(|el| el.next_element_sibling());
    }
    if let Some(el) = node.and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok()) {
        let _ = el.focus();
    }
}

/// Agents page: the filter, the cards, the offline banner and the confirmation dialog.
#[component]
pub fn AgentsPage(ctx: Ctx) -> impl IntoView {
    let adding = RwSignal::new(false);
    let signing_in: RwSignal<Option<AgentId>> = RwSignal::new(None);
    let filter = RwSignal::new(StatusFilter::All);
    let focused = RwSignal::new(0_usize);
    let pending: RwSignal<Pending> = RwSignal::new(None);
    let summary = move || ctx.state.with(|s| s.catalog.summary());
    // A memo on the reload counter alone: the page refetches when the server asks, not on every state change.
    let reloads = Memo::new(move |_| ctx.state.with(|s| s.catalog.summary().reloads));
    let cards = move || {
        let wanted = filter.get();
        ctx.state
            .with(|s| s.catalog.cards())
            .into_iter()
            .filter(|card| wanted.matches(card))
            .collect::<Vec<_>>()
    };

    // Loads on mount (the memo runs once) and again after each server-requested reload.
    Effect::new(move |_| {
        let _ = reloads.get();
        refetch(ctx);
    });

    let on_list_key = move |ev: leptos::ev::KeyboardEvent| {
        let key = match ev.key().as_str() {
            "ArrowDown" => Key::Down,
            "ArrowUp" => Key::Up,
            "Home" => Key::Home,
            "End" => Key::End,
            _ => return,
        };
        ev.prevent_default();
        if let Some(next) = next_row(focused.get_untracked(), cards().len(), key) {
            focused.set(next);
            if let Some(list) = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
                focus_row(&list, next);
            }
        }
    };

    let on_dialog_key = move |ev: leptos::ev::KeyboardEvent| {
        if ev.key() == "Escape" && closes_on(Key::Escape) {
            ev.prevent_default();
            pending.set(None);
        }
    };

    let confirm = move |_| {
        if let Some((card, dialog)) = pending.get_untracked() {
            let echo = dialog.echo.as_ref().map(|_| dialog.typed.clone());
            run(ctx, &card, dialog.action, echo);
        }
        pending.set(None);
    };

    view! {
        <section class="agents" aria-label="Agents">
            <h2>"Agents"</h2>
            <Show when=move || summary().offline>
                <p role="status" class="banner banner-warn">
                    "The registry is offline; the list shows the last snapshot."
                </p>
            </Show>
            <div class="agents-toolbar">
                <label>
                    "Status "
                    <select on:change=move |ev| {
                        let value = event_target_value(&ev);
                        if let Some(next) = StatusFilter::ALL.into_iter().find(|f| f.label() == value) {
                            filter.set(next);
                        }
                    }>
                        {StatusFilter::ALL
                            .into_iter()
                            .map(|option| view! { <option value=option.label()>{option.label()}</option> })
                            .collect_view()}
                    </select>
                </label>
                <button type="button" on:click=move |_| adding.set(true)>"Add agent"</button>
                <button type="button" on:click=move |_| refetch(ctx)>"Reload"</button>
                <button type="button" on:click=move |_| {
                    let csrf = ctx.csrf.get_untracked();
                    spawn_local(async move {
                        match api::refresh(&csrf).await {
                            Ok(_) => refetch(ctx),
                            Err(err) => ctx.error.set(Some(err.message)),
                        }
                    });
                }>"Refresh registry"</button>
            </div>
            <Show when=move || summary().entries == 0>
                <p class="muted empty">"No agents in the catalog yet."</p>
            </Show>
            <ul class="agent-list" aria-label="Catalog" on:keydown=on_list_key>
                <For each=cards key=|card| card.agent_id.clone() let:card>
                    <AgentCard card=card pending=pending signing_in=signing_in ctx=ctx />
                </For>
            </ul>
            <JobsSection ctx=ctx />
            <SandboxSection ctx=ctx />
            <Show when=move || adding.get()>
                <AddAgentDialog ctx=ctx open=adding />
            </Show>
            <Show when=move || signing_in.with(Option::is_some)>
                <div class="agent-dialog" role="region" aria-label="Sign in panel">
                    <button type="button" on:click=move |_| signing_in.set(None)>"Close sign-in"</button>
                    {move || signing_in.get().map(|id| view! { <SignInPanel ctx=ctx agent_id=id /> })}
                </div>
            </Show>
            <Show when=move || pending.with(Option::is_some)>
                <div role="dialog" aria-modal="true" aria-label="Confirm" class="agent-dialog" on:keydown=on_dialog_key>
                    <p>{move || pending.with(|p| p.as_ref().map_or_else(String::new, |(_, c)| c.text.clone()))}</p>
                    <Show when=move || pending.with(|p| p.as_ref().is_some_and(|(_, c)| c.echo.is_some()))>
                        <label>
                            "Type the agent name to confirm "
                            <input type="text" on:input=move |ev| {
                                let value = event_target_value(&ev);
                                pending.update(|p| if let Some((_, c)) = p { c.typed = value; });
                            } />
                        </label>
                    </Show>
                    <label>
                        <input type="checkbox" on:change=move |ev| {
                            let checked = event_target_checked(&ev);
                            pending.update(|p| if let Some((_, c)) = p { c.acknowledged = checked; });
                        } />
                        " I have read this"
                    </label>
                    <button
                        type="button"
                        disabled=move || !pending.with(|p| p.as_ref().is_some_and(|(_, c)| c.can_confirm()))
                        on:click=confirm
                    >
                        "Confirm"
                    </button>
                    <button type="button" on:click=move |_| pending.set(None)>"Cancel"</button>
                </div>
            </Show>
        </section>
    }
}

/// One card: name, badges, chip, progress and its actions. Actions that need a confirmation open the dialog; the
/// rest run at once. Below the actions, the health check (`agents/preflight`) and the probe-session controls
/// (`agents/controls`) can be run and their results shown in place.
#[component]
fn AgentCard(
    card: CardVm,
    pending: RwSignal<Pending>,
    signing_in: RwSignal<Option<AgentId>>,
    ctx: Ctx,
) -> impl IntoView {
    let actions = actions_for(&card);
    let percent = card.progress.as_ref().and_then(Progress::percent);
    let chip = card.chip;
    let name = card.name.clone();
    let bar_label = format!("{} progress", card.name);
    let agent_id = card.agent_id.clone();
    let agent_id_check = agent_id.clone();
    let level = RwSignal::new(PreflightLevel::Probe);
    let check_lines = RwSignal::new(Option::<Vec<String>>::None);
    let check_error = RwSignal::new(None::<String>);
    let checking = RwSignal::new(false);
    let seen_controls = RwSignal::new(Option::<Vec<crate::agents::hub_logic::ControlLine>>::None);
    let controls_error = RwSignal::new(None::<String>);
    let probing = RwSignal::new(false);

    let run_check = move |_| {
        if checking.get_untracked() {
            return;
        }
        checking.set(true);
        check_error.set(None);
        let csrf = ctx.csrf.get_untracked();
        let request = PreflightRequest { agent_id: agent_id_check.clone(), level: level.get_untracked() };
        let for_state = agent_id_check.clone();
        spawn_local(async move {
            match api::preflight(&csrf, &request).await {
                Ok(status) => {
                    let lines = preflight_lines(&status);
                    ctx.state.update(|s| {
                        if let Some(entry) = s.catalog.entries.iter_mut().find(|e| e.info.id == for_state) {
                            entry.status = status;
                        }
                    });
                    check_lines.set(Some(lines));
                }
                Err(err) => check_error.set(Some(err.message)),
            }
            checking.set(false);
        });
    };
    let run_controls = move |_| {
        if probing.get_untracked() {
            return;
        }
        probing.set(true);
        controls_error.set(None);
        let csrf = ctx.csrf.get_untracked();
        let for_request = agent_id.clone();
        spawn_local(async move {
            match api::controls(&csrf, for_request).await {
                Ok(controls) => seen_controls.set(Some(control_lines(&controls))),
                Err(err) => controls_error.set(Some(err.message)),
            }
            probing.set(false);
        });
    };

    view! {
        <li class="agent-card" tabindex="-1" aria-label=name.clone()>
            <h3>{name.clone()}</h3>
            <span class="badge">{format!("{:?}", card.trust)}</span>
            <span class="badge">{format!("{:?}", card.source)}</span>
            <span class="chip" data-ready=(chip == Chip::Ready).to_string()>{chip.label()}</span>
            {percent.map(|value| view! { <progress aria-label=bar_label value=value max="100" /> })}
            <div class="agent-actions">
                {actions
                    .into_iter()
                    .map(|action| {
                        let card = card.clone();
                        view! {
                            <button type="button" on:click=move |_| match action {
                                CardAction::SignIn => signing_in.set(Some(card.agent_id.clone())),
                                _ => match Confirm::for_action(&card, action) {
                                    Some(confirm) => pending.set(Some((card.clone(), confirm))),
                                    None => run(ctx, &card, action, None),
                                },
                            }>
                                {action.label()}
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
            <div class="agent-checks">
                <label>
                    "Check depth "
                    <select on:change=move |ev| {
                        let value = event_target_value(&ev);
                        if let Some(next) = PREFLIGHT_LEVELS.into_iter().find(|l| level_label(*l) == value) {
                            level.set(next);
                        }
                    }>
                        {PREFLIGHT_LEVELS
                            .into_iter()
                            .map(|option| {
                                let selected_now = level.get_untracked() == option;
                                view! { <option value=level_label(option) selected=selected_now>{level_label(option)}</option> }
                            })
                            .collect_view()}
                    </select>
                </label>
                <button type="button" disabled=move || checking.get() on:click=run_check>
                    {move || if checking.get() { "Checking…" } else { "Run check" }}
                </button>
                <button type="button" disabled=move || probing.get() on:click=run_controls>
                    {move || if probing.get() { "Probing…" } else { "Controls" }}
                </button>
            </div>
            <Show when=move || check_error.get().is_some()>
                <p role="alert" class="assistants-error">
                    {move || format!("Check failed: {}", check_error.get().unwrap_or_default())}
                </p>
            </Show>
            <Show when=move || check_lines.get().is_some()>
                <ul class="check-lines">
                    {move || {
                        check_lines
                            .get()
                            .unwrap_or_default()
                            .into_iter()
                            .map(|line| view! { <li>{line}</li> })
                            .collect_view()
                    }}
                </ul>
            </Show>
            <Show when=move || controls_error.get().is_some()>
                <p role="alert" class="assistants-error">
                    {move || format!("Controls failed: {}", controls_error.get().unwrap_or_default())}
                </p>
            </Show>
            <Show when=move || seen_controls.get().is_some()>
                {move || {
                    match seen_controls.get() {
                        Some(lines) if lines.is_empty() => {
                            view! { <p class="muted">"This agent reports no controls."</p> }.into_any()
                        }
                        Some(lines) => view! {
                            <ul class="check-lines">
                                {lines
                                    .into_iter()
                                    .map(|line| {
                                        let detail = if line.choices > 0 {
                                            format!("{} ({} choices)", line.value, line.choices)
                                        } else {
                                            line.value.clone()
                                        };
                                        view! {
                                            <li>
                                                {format!("{} ({}): ", line.name, line.kind)}
                                                {detail}
                                            </li>
                                        }
                                    })
                                    .collect_view()}
                            </ul>
                        }
                        .into_any(),
                        None => view! { <span hidden=true></span> }.into_any(),
                    }
                }}
            </Show>
        </li>
    }
}
