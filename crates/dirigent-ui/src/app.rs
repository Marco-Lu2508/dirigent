//! Root component: the pairing gate, the workspace layout and the wiring from the event stream into the state.

use std::rc::Rc;

use dirigent_protocol::api::PairRequest;
use dirigent_protocol::routes;
use leptos::ev::SubmitEvent;
use leptos::prelude::*;
use leptos::task::spawn_local;

use dirigent_i18n::Locale;

use crate::actions::{bootstrap, reload};
use crate::admin::AdminPage;
use crate::agents::view::AgentsPage;
use crate::api::post_empty;
use crate::browser::BrowserPane;
use crate::canvas::CanvasPane;
use crate::composer::Composer;
use crate::desktop::{desktop_tab, pane::DesktopPane};
use crate::fork_banner::ForkBanner;
use crate::git::GitPanel;
use crate::history::view::HistoryPage;
use crate::i18n::{apply_html, locale_from_tag};
use crate::panel_activity::ActivityPanel;
use crate::panel_projects::ProjectsPanel;
use crate::panel_settings::SettingsPanel;
use crate::roster::Roster;
use crate::session_controls::SessionControls;
use crate::sidebar::Sidebar;
use crate::socket::{self, SocketEvent};
use crate::state::{Action, AppState, Panel};
use crate::tasks::TasksPage;
use crate::transcript::Transcript;

/// Where the app is in its start-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// Waiting for the first bootstrap.
    Loading,
    /// The server answered 401; the token field is shown.
    Pairing,
    /// Bootstrap succeeded; the workspace is shown.
    Ready,
}

/// Reactive handles shared by all components. Copying it copies handles, not data.
#[derive(Debug, Clone, Copy)]
pub struct Ctx {
    /// Sessions, transcripts and the open session.
    pub state: RwSignal<AppState>,
    /// CSRF token for state-changing requests.
    pub csrf: RwSignal<String>,
    /// Start-up progress.
    pub gate: RwSignal<Gate>,
    /// Last error to show in the banner.
    pub error: RwSignal<Option<String>>,
    /// Whether the event socket has been opened.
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
        socket_started: RwSignal::new(false),
    };
    // The interface locale follows the server's appearance settings, and one effect mirrors it to `<html>`.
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
                <p role="status" class="muted">"Connecting to Dirigent…"</p>
            </Show>
            <Show when=move || ctx.gate.get() == Gate::Pairing>
                <PairForm ctx=ctx />
            </Show>
            <Show when=move || ctx.gate.get() == Gate::Ready>
                <Workspace ctx=ctx />
            </Show>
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

/// Bootstraps and, once authorised, opens the event stream. Runs once per page.
async fn start(ctx: Ctx) {
    if bootstrap(ctx).await.is_ok() && !ctx.socket_started.get_untracked() {
        ctx.socket_started.set(true);
        socket::connect(Rc::new(move |event| on_socket(ctx, event)));
    }
}

/// Exchanges the access token for a session cookie, then bootstraps again.
fn pair(ctx: Ctx, token: String) {
    spawn_local(async move {
        let body = PairRequest { token };
        match post_empty(routes::PAIR, None, &body).await {
            Ok(()) => start(ctx).await,
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

/// Handles one message or notification from the event socket.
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
            socket::send(&message);
        }
        Action::Resync => spawn_local(reload(ctx)),
    }
}

#[component]
fn PairForm(ctx: Ctx) -> impl IntoView {
    let token = RwSignal::new(String::new());
    let on_submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        let value = token.get_untracked();
        token.set(String::new());
        pair(ctx, value);
    };
    view! {
        <form class="pair" on:submit=on_submit>
            <div class="pair-head">
                <span class="pair-mark" aria-hidden="true">
                    <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                        <path d="M4 18L20 6" />
                        <circle cx="19" cy="7" r="2" />
                        <path d="M5 9h5" />
                        <path d="M13 17h6" />
                    </svg>
                </span>
                <div>
                    <h1>"Dirigent"</h1>
                    <p class="muted">"Connect this browser to your workspace."</p>
                </div>
            </div>
            <label for="pair-token">"Access token"</label>
            <input
                id="pair-token"
                type="password"
                autocomplete="off"
                placeholder="Paste access token…"
                prop:value=move || token.get()
                on:input=move |ev| token.set(event_target_value(&ev))
            />
            <button type="submit">"Connect"</button>
        </form>
    }
}

#[component]
fn Workspace(ctx: Ctx) -> impl IntoView {
    // `ctx.state` is one signal, so reading `s.panel` inside the closure below re-ran it on EVERY state change and rebuilt
    // the whole panel: a pane that loads data on mount (Usage, Admin skills) then changed the state, which rebuilt the
    // panel, which loaded again: 40 to 300 requests per second in a real browser, ending in a disposed-signal panic.
    // The memo only notifies when the panel itself changes.
    let panel_memo = Memo::new(move |_| ctx.state.with(|s| s.panel));
    let panel = move || panel_memo.get();
    view! {
        <div class="layout">
            // The left column of the two-column grid: the session list, with the roster below it.
            <div class="left-column">
                <Sidebar ctx=ctx />
                <Roster ctx=ctx />
            </div>
            <div class="main-column">
                <Nav ctx=ctx />
                <section class="main" aria-label="Session">
                    {move || match panel() {
                        Panel::Sessions => view! {
                            <SessionControls ctx=ctx />
                            <ForkBanner ctx=ctx />
                            <Transcript ctx=ctx />
                            <Composer ctx=ctx />
                        }
                        .into_any(),
                        Panel::Activity => view! { <ActivityPanel ctx=ctx /> }.into_any(),
                        Panel::Projects => view! { <ProjectsPanel ctx=ctx /> }.into_any(),
                        Panel::Agents => view! { <AgentsPage ctx=ctx /> }.into_any(),
                        Panel::History => view! { <HistoryPage ctx=ctx /> }.into_any(),
                        Panel::Admin => view! { <AdminPage ctx=ctx /> }.into_any(),
                        Panel::Settings => view! { <SettingsPanel ctx=ctx /> }.into_any(),
                        Panel::Git => view! { <GitPanel ctx=ctx /> }.into_any(),
                        Panel::Browser => view! { <BrowserPane ctx=ctx /> }.into_any(),
                        Panel::Canvas => view! { <CanvasPane ctx=ctx /> }.into_any(),
                        Panel::Tasks => view! { <TasksPage ctx=ctx /> }.into_any(),
                        Panel::Layout => view! { <crate::layout::LayoutHost ctx=ctx /> }.into_any(),
                        Panel::Desktop => view! { <DesktopPane ctx=ctx /> }.into_any(),
                    }}
                </section>
            </div>
        </div>
    }
}

/// The Git tab of the navigation bar, with the number of changed files of the selected repository.
fn git_tab(ctx: Ctx) -> impl IntoView {
    let selected = move || ctx.state.with(|s| s.panel) == Panel::Git;
    view! {
        <button
            type="button"
            class="nav-tab"
            aria-current=move || if selected() { "page" } else { "false" }
            on:click=move |_| ctx.state.update(|s| s.panel = Panel::Git)
        >
            "Changes"
            <Show when=move || ctx.state.with(|s| s.git.changed_count() > 0)>
                <span class="nav-badge">{move || ctx.state.with(|s| s.git.changed_count())}</span>
            </Show>
        </button>
    }
}

/// Navigation between the panels. The Activity tab shows how many sessions need the user.
#[component]
fn Nav(ctx: Ctx) -> impl IntoView {
    let attention = move || ctx.state.with(AppState::attention_count);
    let tab = move |panel: Panel, label: &'static str| {
        let selected = move || ctx.state.with(|s| s.panel) == panel;
        view! {
            <button
                type="button"
                class="nav-tab"
                aria-current=move || if selected() { "page" } else { "false" }
                on:click=move |_| ctx.state.update(|s| s.panel = panel)
            >
                {label}
            </button>
        }
    };
    view! {
        <nav class="nav" aria-label="Panels">
            <span class="nav-brand" aria-hidden="true">
                <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M4 18L20 6" />
                    <circle cx="19" cy="7" r="2" />
                </svg>
                "Dirigent"
            </span>
            {tab(Panel::Sessions, "Sessions")}
            {tab(Panel::Activity, "Activity")}
            <Show when=move || { attention() > 0 }>
                <span class="badge badge-warn nav-badge" aria-label="Sessions needing attention">
                    {move || attention()}
                </span>
            </Show>
            {tab(Panel::Projects, "Projects")}
            {git_tab(ctx)}
            {tab(Panel::Agents, "Agents")}
            {tab(Panel::Browser, "Browser")}
            {tab(Panel::Canvas, "Canvas")}
            {tab(Panel::Tasks, "Tasks")}
            {tab(Panel::Layout, "Layout")}
            {desktop_tab(ctx)}
            {tab(Panel::History, "History")}
            {tab(Panel::Admin, "Admin")}
            {tab(Panel::Settings, "Settings")}
        </nav>
    }
}
