//! Timeline list of the personal agent (P3 CS13b): cursor paging on `GET /api/v1/personal/timeline`. The paging state
//! lives in `logic::TimelineState`; this file holds the fetch and the list view. Entry bodies are untrusted text and
//! are rendered as text nodes only, never as HTML. DOM parts only compile for wasm32; they were not executed.

use dirigent_protocol::api::PersonalTimelineResponse;
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::logic::{TimelineState, kind_label};

/// Loads the next page of the timeline of `agent` into `state`. Does nothing while a page is in flight or when the
/// timeline is exhausted.
pub fn load_next(agent: &str, state: RwSignal<TimelineState>) {
    let url = state.try_update(|s| if s.start() { s.next_page_url(agent) } else { None }).flatten();
    let Some(url) = url else { return };
    spawn_local(async move {
        let response =
            gloo_net::http::Request::get(&url).credentials(web_sys::RequestCredentials::Include).send().await;
        let page = match response {
            Ok(r) if r.ok() => r.json::<PersonalTimelineResponse>().await.ok(),
            _ => None,
        };
        state.update(|s| match page {
            Some(page) => s.apply_page(page),
            None => s.fail(),
        });
    });
}

/// The timeline list. Each entry shows its kind as text, its sequence number and its body as a text node.
#[component]
pub fn TimelineList(agent: Signal<Option<String>>, state: RwSignal<TimelineState>) -> impl IntoView {
    view! {
        <section class="personal-timeline" aria-labelledby="personal-timeline-title">
            <h3 id="personal-timeline-title">"Timeline"</h3>
            <ol class="personal-timeline-list">
                {move || state.get().entries.into_iter().map(|entry| {
                    let seq = format!("#{}", entry.seq);
                    view! {
                        <li>
                            <span class="badge">{kind_label(&entry.kind)}</span>
                            <span class="personal-timeline-seq">{seq}</span>
                            <p class="personal-timeline-body">{entry.body}</p>
                        </li>
                    }
                }).collect_view()}
            </ol>
            <Show when=move || state.with(|s| !s.exhausted)>
                <button type="button" disabled=move || state.with(|s| s.loading) on:click=move |_| {
                    if let Some(id) = agent.get_untracked() {
                        load_next(&id, state);
                    }
                }>
                    "Load older entries"
                </button>
            </Show>
        </section>
    }
}
