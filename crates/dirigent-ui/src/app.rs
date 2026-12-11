//! Root component: the pairing gate, the Codeg-style workbench layout and event stream wiring.

use std::rc::Rc;

use dirigent_protocol::api::PairRequest;
use dirigent_protocol::routes;
use leptos::ev::{KeyboardEvent, SubmitEvent, keydown};
use leptos::prelude::*;
use leptos::task::spawn_local;

use dirigent_i18n::Locale;

use crate::actions::{bootstrap, reload};
use crate::admin::AdminPage;
use crate::agents::view::AgentsPage;
use crate::api::post_empty;
use crate::browser::BrowserPane;
use crate::canvas::CanvasPane;
use crate::capabilities::CapabilitiesPanel;
use crate::composer::Composer;
use crate::desktop::pane::DesktopPane;
use crate::forge::ForgePane;
use crate::fork_banner::ForkBanner;
use crate::git::GitPanel;
use crate::history::view::HistoryPage;
use crate::i18n::{apply_html, locale_from_tag};
use crate::logs::view::LogsPanel;
use crate::panel_activity::ActivityPanel;
use crate::panel_projects::ProjectsPanel;
use crate::panel_settings::SettingsPanel;
use crate::personal::PersonalPane;
use crate::schedules::SchedulesPanel;
use crate::session_controls::SessionControls;
use crate::socket::{self, SocketEvent};
use crate::state::{Action, AppState, Panel};
use crate::tasks::TasksPage;
use crate::terminal::TerminalPanel;
use crate::transcript::Transcript;
use crate::usage::view::UsagePane;
use crate::wb_chrome::{StatusBar, TopChrome};
use crate::wb_icons as ico;
use crate::wb_inspector::RightInspector;
use crate::wb_search::UniversalSearch;
use crate::wb_sidebar::WbSidebar;
use crate::wb_state::{WorkbenchState, status_dot_class, status_label};
use crate::wb_welcome::WelcomeTipBar;

/// Where the app is in its start-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Loading,
    /// The first bootstrap failed (not 401): the failure screen with a retry button is shown instead of
    /// spinning on "Connecting…" forever.
    Failed,
    Pairing,
    Ready,
}

/// Reactive handles shared by all components.
#[derive(Debug, Clone, Copy)]
pub struct Ctx {
    pub state: RwSignal<AppState>,
    pub csrf: RwSignal<String>,
    pub gate: RwSignal<Gate>,
    pub error: RwSignal<Option<String>>,
    /// Message of the failed first bootstrap, shown on the `Failed` gate.
    pub boot_error: RwSignal<Option<String>>,
    /// Whether a resync reload is already running (see `actions::reload`).
    pub resync_in_flight: RwSignal<bool>,
    pub socket_started: RwSignal<bool>,
}

/// Root component.
#[component]
pub fn App() -> impl IntoView {
    let ctx = Ctx {
        state: RwSignal::new(AppState::default()),
        csrf: RwSignal::new(String::new()),
        gate: RwSignal::new(Gate::Loading),
        error: RwSignal::new(None),
        boot_error: RwSignal::new(None),
        resync_in_flight: RwSignal::new(false),
        socket_started: RwSignal::new(false),
    };
    let locale = RwSignal::new(Locale::En);
    provide_context(locale);
    Effect::new(move |_| {
        let tag = ctx.state.with(|s| s.settings.appearance.locale.clone());
        locale.set(locale_from_tag(&tag));
    });
    Effect::new(move |_| apply_html(locale.get()));
    spawn_local(start(ctx));
    view! {
        <main class="app dirigent-custom">
            <Show when=move || ctx.gate.get() == Gate::Loading>
                <div class="wb-boot" role="status">
                    <span class="wb-boot-mark" aria-hidden="true">{ico::icon(ico::BRAND, 22)}</span>
                    <span>"Connecting to Dirigent…"</span>
                </div>
            </Show>
            <Show when=move || ctx.gate.get() == Gate::Failed>
                <div class="wb-boot" role="alert">
                    <span class="wb-boot-mark" aria-hidden="true">{ico::icon(ico::BRAND, 22)}</span>
                    <span>"Could not connect to Dirigent."</span>
                    <span>{move || ctx.boot_error.get().unwrap_or_default()}</span>
                    <button
                        type="button"
                        class="btn"
                        on:click=move |_| {
                            ctx.boot_error.set(None);
                            ctx.error.set(None);
                            ctx.gate.set(Gate::Loading);
                            spawn_local(start(ctx));
                        }
                    >
                        "Retry"
                    </button>
                </div>
            </Show>
            <Show when=move || ctx.gate.get() == Gate::Pairing>
                <PairForm ctx=ctx />
            </Show>
            <Show when=move || ctx.gate.get() == Gate::Ready>
                <Workspace ctx=ctx />
            </Show>
            <crate::theme::GlobalTheme ctx=ctx />
            <crate::theme::links::AppearanceLinks ctx=ctx />
            <crate::orch_ui::OrchOverlay ctx=ctx />
            <crate::search::SearchLayer ctx=ctx />
            <crate::palette::Palette ctx=ctx />
            <Show when=move || ctx.error.get().is_some()>
                <div role="alert" class="banner banner-error">
                    {move || ctx.error.get().unwrap_or_default()}
                    <button type="button" class="banner-close" on:click=move |_| ctx.error.set(None)>
                        "Dismiss"
                    </button>
                </div>
            </Show>
        </main>
    }
}

async fn start(ctx: Ctx) {
    if bootstrap(ctx).await.is_ok() && !ctx.socket_started.get_untracked() {
        ctx.socket_started.set(true);
        socket::connect(Rc::new(move |event| on_socket(ctx, event)));
    }
}

fn pair(ctx: Ctx, token: String) {
    spawn_local(async move {
        let body = PairRequest { token };
        match post_empty(routes::PAIR, None, &body).await {
            Ok(()) => {
                ctx.error.set(None);
                start(ctx).await;
            }
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

fn on_socket(ctx: Ctx, event: SocketEvent) {
    let message = match event {
        SocketEvent::Message(message) => message,
        SocketEvent::Browser(wire) => {
            ctx.state.update(|s| s.browser.apply_wire(wire));
            return;
        }
        SocketEvent::Closed => return,
    };
    let mut action = Action::None;
    ctx.state.update(|s| action = s.on_server_message(*message));
    match action {
        Action::None => {}
        Action::Send(message) => {
            let _ = socket::send(&message);
        }
        Action::Resync => spawn_local(reload(ctx)),
    }
}

#[component]
fn PairForm(ctx: Ctx) -> impl IntoView {
    let token = RwSignal::new(String::new());
    let revealed = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let on_submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        let value = token.get_untracked().trim().to_owned();
        if value.is_empty() {
            return;
        }
        busy.set(true);
        token.set(String::new());
        pair(ctx, value);
        busy.set(false);
    };
    view! {
        <div class="wb-auth-stage">
            <form class="pair wb-auth-card" on:submit=on_submit>
                <div class="pair-head">
                    <span class="pair-mark" aria-hidden="true">{ico::icon(ico::BRAND, 22)}</span>
                    <div class="pair-title-wrap">
                        <div class="pair-badge-row">
                            <h1>"Dirigent"</h1>
                            <span class="wb-auth-chip">"Workspace"</span>
                        </div>
                        <p class="muted">"Multi-agent coding workspace"</p>
                    </div>
                </div>
                <div class="wb-auth-field">
                    <label for="pair-token">"Access token"</label>
                    <div class="wb-token-row">
                        <input
                            id="pair-token"
                            type=move || if revealed.get() { "text" } else { "password" }
                            autocomplete="off"
                            autofocus=true
                            placeholder="Paste server access token…"
                            prop:value=move || token.get()
                            on:input=move |ev| token.set(event_target_value(&ev))
                        />
                        <button
                            type="button"
                            class="wb-mini-btn wb-reveal-btn"
                            aria-label="Toggle token visibility"
                            aria-pressed=move || revealed.get().to_string()
                            on:click=move |_| revealed.update(|v| *v = !*v)
                        >
                            {ico::icon(ico::EYE, 15)}
                        </button>
                    </div>
                    <p class="wb-auth-hint">
                        "Find the token in your server logs or "
                        <code>"DIRIGENT_TOKEN"</code>
                        "."
                    </p>
                </div>
                <button type="submit" disabled=move || busy.get() || token.get().trim().is_empty()>
                    "Connect to workspace"
                </button>
            </form>
        </div>
    }
}

#[component]
fn Workspace(ctx: Ctx) -> impl IntoView {
    let wb = RwSignal::new(WorkbenchState::for_viewport());
    provide_context(wb);

    // Keep open conversation tabs synced whenever a session is opened/created.
    Effect::new(move |_| {
        if let Some(id) = ctx.state.with(|s| s.open.clone()) {
            wb.update(|w| w.ensure_tab(&id));
        }
    });

    // Global Codeg-style workspace shortcuts: Cmd/Ctrl + B / E / J / K / T.
    let key_listener = window_event_listener(keydown, move |ev: KeyboardEvent| {
        if !(ev.ctrl_key() || ev.meta_key()) || ev.alt_key() || ev.shift_key() {
            return;
        }
        match ev.key().to_ascii_lowercase().as_str() {
            "b" => {
                ev.prevent_default();
                wb.update(|w| w.sidebar_open = !w.sidebar_open);
            }
            "e" => {
                ev.prevent_default();
                wb.update(|w| w.inspector_open = !w.inspector_open);
            }
            "j" => {
                ev.prevent_default();
                wb.update(|w| w.terminal_open = !w.terminal_open);
            }
            "k" => {
                ev.prevent_default();
                wb.update(|w| w.search_open = !w.search_open);
            }
            "t" => {
                ev.prevent_default();
                ctx.state.update(|s| {
                    s.panel = Panel::Sessions;
                    s.open = None;
                });
            }
            _ => {}
        }
    });
    on_cleanup(move || key_listener.remove());

    let panel_memo = Memo::new(move |_| ctx.state.with(|s| s.panel));
    let panel = move || panel_memo.get();
    let is_sessions = move || panel() == Panel::Sessions;

    view! {
        <div class="wb-shell">
            <TopChrome ctx=ctx />
            <div class="wb-body">
                <Show when=move || wb.with(|w| w.sidebar_open)>
                    <WbSidebar ctx=ctx />
                </Show>

                <div class="wb-center">
                    <section class="main wb-main" aria-label="Workspace">
                        {move || match panel() {
                            Panel::Sessions => view! {
                                <SessionSubHeader ctx=ctx />
                                <SessionControls ctx=ctx />
                                <ForkBanner ctx=ctx />
                                <Transcript ctx=ctx />
                                <Composer ctx=ctx />
                                <Show when=move || ctx.state.with(|s| s.open.is_none())>
                                    <WelcomeTipBar />
                                </Show>
                            }
                            .into_any(),
                            Panel::Agents | Panel::Capabilities | Panel::Personal | Panel::Admin => {
                                view! { <AgentsHub ctx=ctx /> }.into_any()
                            }
                            Panel::Activity => view! { <ActivityPanel ctx=ctx /> }.into_any(),
                            Panel::Projects => view! { <ProjectsPanel ctx=ctx /> }.into_any(),
                            Panel::History => view! { <HistoryPage ctx=ctx /> }.into_any(),
                            Panel::Settings => view! { <SettingsPanel ctx=ctx /> }.into_any(),
                            Panel::Git => view! { <GitPanel ctx=ctx /> }.into_any(),
                            Panel::Browser => view! { <BrowserPane ctx=ctx /> }.into_any(),
                            Panel::Canvas => view! { <CanvasPane ctx=ctx /> }.into_any(),
                            Panel::Tasks => view! { <TasksPage ctx=ctx /> }.into_any(),
                            Panel::Layout => view! { <crate::layout::LayoutHost ctx=ctx /> }.into_any(),
                            Panel::Desktop => view! { <DesktopPane ctx=ctx /> }.into_any(),
                            Panel::Usage => view! { <UsagePane ctx=ctx /> }.into_any(),
                            Panel::Schedules => view! { <SchedulesPanel ctx=ctx /> }.into_any(),
                            Panel::Forge => view! { <ForgePane ctx=ctx /> }.into_any(),
                            Panel::Logs => view! { <LogsPanel ctx=ctx /> }.into_any(),
                        }}
                    </section>

                    <Show when=move || is_sessions() && wb.with(|w| w.terminal_open)>
                        <div class="wb-terminal-drawer">
                            <div class="wb-drawer-head">
                                <span>"Terminal"</span>
                                <button
                                    type="button"
                                    class="wb-mini-btn"
                                    aria-label="Close terminal"
                                    on:click=move |_| wb.update(|w| w.terminal_open = false)
                                >
                                    {ico::icon(ico::CLOSE, 13)}
                                </button>
                            </div>
                            <div class="wb-drawer-body">
                                <TerminalPanel ctx=ctx />
                            </div>
                        </div>
                    </Show>
                </div>

                <Show when=is_sessions>
                    <RightInspector ctx=ctx />
                </Show>
            </div>
            <StatusBar ctx=ctx />
            <UniversalSearch ctx=ctx />
        </div>
    }
}

#[component]
fn SessionSubHeader(ctx: Ctx) -> impl IntoView {
    let info = move || {
        ctx.state.with(|s| {
            let id = s.open.as_ref()?;
            let session = s.sessions.iter().find(|i| &i.id == id)?;
            let project = session
                .project_id
                .as_ref()
                .and_then(|pid| s.projects.iter().find(|p| &p.id == pid))
                .map_or_else(|| "Chat".to_owned(), |p| p.name.clone());
            let title = if session.title.trim().is_empty() {
                session.agent_id.to_string()
            } else {
                session.title.clone()
            };
            let usage = s.details.get(id).and_then(|d| d.usage.clone());
            let ctx_text = usage.as_ref().and_then(|u| {
                (u.size > 0).then(|| {
                    let pct = u.used.saturating_mul(100) / u.size;
                    format!("{pct}% ctx")
                })
            });
            Some((
                project,
                title,
                session.agent_id.to_string(),
                status_dot_class(&session.state),
                status_label(&session.state),
                ctx_text,
            ))
        })
    };
    view! {
        <Show when=move || info().is_some()>
            <div class="wb-subhead">
                {move || info().map(|(proj, title, agent, dot, st_label, ctx_text)| view! {
                    <div class="wb-subhead-crumbs">
                        <span class="wb-sub-proj">{proj}</span>
                        <span class="wb-crumb-sep" aria-hidden="true">"›"</span>
                        <span class="wb-sub-title">{title}</span>
                    </div>
                    <div class="wb-telemetry-strip" aria-label="Session status">
                        <span class="wb-tel-pill">{agent}</span>
                        <span class="wb-tel-pill">
                            <span class=format!("wb-dot {dot}") aria-hidden="true"></span>
                            <span>{st_label}</span>
                        </span>
                        {ctx_text.map(|c| view! { <span class="wb-tel-pill wb-tel-mono">{c}</span> })}
                    </div>
                })}
            </div>
        </Show>
    }
}

#[component]
fn AgentsHub(ctx: Ctx) -> impl IntoView {
    let panel = move || ctx.state.with(|s| s.panel);
    let sub_btn = move |target: Panel, label: &'static str| {
        view! {
            <button
                type="button"
                class="wb-cat-pill"
                aria-pressed=move || (panel() == target).to_string()
                on:click=move |_| ctx.state.update(|s| s.panel = target)
            >
                {label}
            </button>
        }
    };
    view! {
        <div class="wb-hub">
            <div class="wb-hub-bar" role="navigation" aria-label="Agent sections">
                {sub_btn(Panel::Agents, "Agent Catalog")}
                {sub_btn(Panel::Capabilities, "Skills & MCP")}
                {sub_btn(Panel::Personal, "Personal Assistants")}
                {sub_btn(Panel::Admin, "Hermes Admin")}
            </div>
            {move || match panel() {
                Panel::Capabilities => view! { <CapabilitiesPanel ctx=ctx /> }.into_any(),
                Panel::Personal => view! { <PersonalPane ctx=ctx /> }.into_any(),
                Panel::Admin => view! { <AdminPage ctx=ctx /> }.into_any(),
                _ => view! { <AgentsPage ctx=ctx /> }.into_any(),
            }}
        </div>
    }
}
