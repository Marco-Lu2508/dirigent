//! Toolbar of the browser pane: the takeover button, the share button with its error count, and the tab strip. The
//! takeover state machine and the input throttle are pure and tested natively; the components render text only.

use leptos::prelude::*;

use crate::app::Ctx;

/// Input events forwarded per second while taken over (PB11: at most 30).
pub const INPUT_PER_SECOND: f64 = 30.0;

/// The takeover mirror of the UI. It holds the last state the server confirmed and whether a request is in flight.
/// A click while a request is in flight is ignored, so one click sends exactly one request.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Takeover {
    /// The state the server confirmed.
    pub on: bool,
    /// A `takeover` request is waiting for its answer.
    pub inflight: bool,
}

impl Takeover {
    /// A click on the button: returns the value to send, or `None` while a request is in flight.
    pub fn click(&mut self) -> Option<bool> {
        if self.inflight {
            return None;
        }
        self.inflight = true;
        Some(!self.on)
    }

    /// The server confirmed `on` (the answer to a request or an event from the server).
    pub fn confirm(&mut self, on: bool) {
        self.on = on;
        self.inflight = false;
    }

    /// The request failed: the state stays as it was and the next click may send again.
    pub fn fail(&mut self) {
        self.inflight = false;
    }
}

/// Rate limit of `browser.input` messages: a minimum interval between two sends, so a burst of events yields at most
/// `INPUT_PER_SECOND` messages in any one second (31 for 100 events inside one second, counting the first).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Throttle {
    last_ms: Option<f64>,
}

impl Throttle {
    /// Whether an event at `now_ms` may be sent. A NaN or infinite time is refused.
    pub fn allow(&mut self, now_ms: f64) -> bool {
        if !now_ms.is_finite() {
            return false;
        }
        let interval = 1000.0 / INPUT_PER_SECOND;
        match self.last_ms {
            Some(last) if now_ms - last < interval => false,
            _ => {
                self.last_ms = Some(now_ms);
                true
            }
        }
    }
}

/// The share button's status line: the error count of the last share, as text.
#[must_use]
pub fn share_status(errors: usize) -> String {
    match errors {
        0 => "Page shared. No console errors.".to_owned(),
        1 => "Page shared. 1 console error.".to_owned(),
        n => format!("Page shared. {n} console errors."),
    }
}

/// Renders a message as a text node. Page text (titles, console errors, URLs) always passes through here or through
/// a `{}` text child; no `inner_html` anywhere in the pane.
#[component]
pub fn ErrorLine(#[prop(into)] text: Signal<String>) -> impl IntoView {
    view! { <p class="browser-error" role="status">{move || text.get()}</p> }
}

/// The toolbar: takeover, share and the tab strip. Actions are wired in the pane module.
#[component]
pub fn Toolbar(ctx: Ctx, on_takeover: Callback<()>, on_share: Callback<()>) -> impl IntoView {
    let takeover_on = move || ctx.state.with(|s| s.browser.takeover_on());
    let tabs = move || ctx.state.with(|s| s.browser.tabs.clone());
    let active = move || ctx.state.with(|s| s.browser.active.clone());
    view! {
        <div class="browser-toolbar">
            <button type="button" class="browser-takeover" aria-pressed=move || takeover_on().to_string()
                on:click=move |_| on_takeover.run(())>
                {move || if takeover_on() { "Hand back to the agent" } else { "Take over" }}
            </button>
            <button type="button" class="browser-share" on:click=move |_| on_share.run(())>
                "Share page with the agent"
            </button>
            <nav class="browser-tabs" aria-label="Browser tabs">
                {move || {
                    let current = active();
                    tabs()
                        .into_iter()
                        .map(|tab| {
                            let is_active = current.as_ref() == Some(&tab);
                            let label = tab.as_str().to_owned();
                            let id = tab.clone();
                            view! {
                                <button type="button" class="browser-tab" aria-current=if is_active { "page" } else { "false" }
                                    on:click=move |_| ctx.state.update(|s| s.browser.active = Some(id.clone()))>
                                    {label}
                                </button>
                            }
                        })
                        .collect_view()
                }}
            </nav>
        </div>
    }
}
