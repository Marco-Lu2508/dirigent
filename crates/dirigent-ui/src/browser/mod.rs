//! The browser pane (P4 PB11): the page viewer, the toolbar with takeover, share and annotate, the annotation form and the
//! chips above the composer. The state changes live in `state` and `logic` (tested natively); this file connects them to
//! the event socket and to the browser routes. Page text reaches the DOM only as text nodes.

pub mod annotate;
pub mod chips;
pub mod form;
pub mod logic;
pub mod overlay;
pub mod state;
pub mod toolbar;
pub mod viewer;
pub mod wire;

use dirigent_protocol::api::TakeoverRequest;
use dirigent_protocol::routes;
use dirigent_types::{BrowserAction, PageShare, Rect, SessionId, TabId};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;

use self::annotate::rect_from_drag;
use self::form::AnnotateForm;
use self::logic::{Throttle, share_status, to_natural};
use self::toolbar::Toolbar;
use self::viewer::Viewer;
use crate::api::{post, post_empty};
use crate::app::Ctx;
use crate::socket;

/// Body of the share route: the agent session whose next prompt carries the share.
#[derive(Debug, Serialize)]
struct ShareBody {
    /// The agent session the share is for.
    session_id: SessionId,
}

/// Milliseconds on the page's clock, for the input throttle. Zero when the clock is missing.
fn now_ms() -> f64 {
    web_sys::window().and_then(|w| w.performance()).map_or(0.0, |p| p.now())
}

/// The browser pane. Shows the server-reported unavailable reason instead of dead controls when the server
/// has no browser service wired in (empty `browser_session`, or an unavailable reason in the bootstrap).
#[component]
pub fn BrowserPane(ctx: Ctx) -> impl IntoView {
    let annotate_mode = RwSignal::new(false);
    let status = RwSignal::new(String::new());
    let press = RwSignal::new(None::<(f64, f64)>);
    let draft = RwSignal::new(None::<Rect>);
    let throttle = StoredValue::new(Throttle::default());
    let subscribed = StoredValue::new(None::<TabId>);

    // The frames of the shown tab are subscribed; the tab it replaces is unsubscribed.
    Effect::new(move |_| {
        let tab = ctx.state.with(|s| s.browser.active.clone());
        let prev = subscribed.get_value();
        if prev == tab {
            return;
        }
        if let Some(old) = &prev {
            socket::send_text(&wire::unsubscribe_text(old));
        }
        if let Some(new) = &tab {
            socket::send_text(&wire::subscribe_text(new));
        }
        subscribed.set_value(tab);
    });

    // One input message per allowed event, and only while the user has taken over.
    let send_input = move |tab: TabId, action: BrowserAction| {
        if !ctx.state.with_untracked(|s| s.browser.takeover_on()) {
            return;
        }
        let now = now_ms();
        let mut allowed = false;
        throttle.update_value(|t| allowed = t.allow(now));
        if allowed {
            socket::send_text(&wire::input_text(&tab, &action));
        }
    };

    let shown_tab = move || {
        ctx.state.with_untracked(|s| s.browser.shown_frame().map(|f| (f.tab.clone(), (f.width, f.height))))
    };

    let on_press = Callback::new(move |(x, y): (f64, f64)| {
        if annotate_mode.get_untracked() {
            press.set(Some((x, y)));
            return;
        }
        let Some((tab, natural)) = shown_tab() else {
            return;
        };
        let size = (f64::from(natural.0), f64::from(natural.1));
        if let Some((nx, ny)) = to_natural((x, y), size, natural) {
            send_input(tab, BrowserAction::Click { x: nx, y: ny });
        }
    });

    let on_release = Callback::new(move |(x, y): (f64, f64)| {
        if !annotate_mode.get_untracked() {
            return;
        }
        if let Some(start) = press.get_untracked() {
            draft.set(Some(rect_from_drag(start, (x, y))));
        }
        press.set(None);
    });

    let on_key = Callback::new(move |key: String| {
        let Some((tab, _)) = shown_tab() else {
            return;
        };
        let action = if key.chars().count() == 1 {
            BrowserAction::Type { text: key }
        } else {
            BrowserAction::Key { key }
        };
        send_input(tab, action);
    });

    // The takeover button sends one request per click; the mirror is confirmed by the answer.
    let on_takeover = Callback::new(move |()| {
        let Some(value) = ctx.state.try_update(|s| s.browser.takeover.click()).flatten() else {
            return;
        };
        let own = ctx.state.with_untracked(|s| s.browser.own.clone());
        let body = TakeoverRequest { session: SessionId::new(own), on: value };
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move {
            if post_empty(routes::BROWSER_TAKEOVER, Some(csrf.as_str()), &body).await.is_ok() {
                ctx.state.update(|s| s.browser.takeover.confirm(value));
            } else {
                ctx.state.update(|s| s.browser.takeover.fail());
            }
        });
    });

    // Share: the console errors of the shown tab are kept for the next prompt of the open session.
    let on_share = Callback::new(move |()| {
        let Some(tab) = ctx.state.with_untracked(|s| s.browser.active.clone()) else {
            return;
        };
        let Some(session) = ctx.state.with_untracked(|s| s.open.clone()) else {
            status.set("Open an agent session first.".to_owned());
            return;
        };
        let Some(path) = wire::tab_path(routes::BROWSER_SHARE, &tab) else {
            return;
        };
        let csrf = ctx.csrf.get_untracked();
        let body = ShareBody { session_id: session };
        spawn_local(async move {
            match post::<_, PageShare>(&path, Some(csrf.as_str()), &body).await {
                Ok(page) => status.set(share_status(page.errors.len())),
                Err(err) => status.set(err.message.clone()),
            }
        });
    });

    view! {
        <section class="browser-pane" aria-label="Browser">
            <Show
                when=move || ctx.state.with(|s| s.browser.available())
                fallback=move || {
                    view! {
                        <p class="muted">
                            {move || {
                                ctx.state.with(|s| {
                                    s.browser
                                        .unavailable_reason
                                        .clone()
                                        .unwrap_or_else(|| state::UNAVAILABLE.to_owned())
                                })
                            }}
                        </p>
                    }
                }
            >
                <Toolbar ctx=ctx on_takeover=on_takeover on_share=on_share annotate=annotate_mode />
                <p class="browser-status" role="status">{move || status.get()}</p>
                <p class="browser-notice" role="status">
                    {move || ctx.state.with(|s| s.browser.notice.unwrap_or(""))}
                </p>
                <Viewer ctx=ctx on_press=on_press on_release=on_release on_key=on_key />
                <Show when=move || draft.get().is_some()>
                    <AnnotateForm ctx=ctx draft=draft />
                </Show>
            </Show>
        </section>
    }
}
