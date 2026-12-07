//! Content search panel glue (`Ctrl/Cmd+Shift+F`). The state is `content::ContentSearch`, held in `AppState` and filled by the
//! `GlobalEvent::Search` arm. Matched lines and file names are rendered as text nodes only. Not executed on this host.

use dirigent_protocol::api::{SearchCancelRequest, SearchContentRequest, SearchStartResponse};
use dirigent_protocol::routes;
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::content::{ContentSearch, NOTICE, PanelOptions, ROW_PX, visible_rows};
use crate::api::post;
use crate::app::Ctx;

/// Height of the result viewport in CSS pixels. The CSS of the result list must match it.
const VIEWPORT_PX: f64 = 480.0;

/// Row index to its top offset in pixels. The row count is far below 2^52, so the conversion is exact.
#[allow(clippy::cast_precision_loss)]
fn row_top(index: usize) -> f64 {
    index as f64 * ROW_PX
}

/// Sends `SEARCH_CONTENT_START` and records the id the server returns. Matches arrive as `GlobalEvent::Search`.
fn start(ctx: Ctx, query: String, options: &PanelOptions) {
    let root = ctx.state.with_untracked(|s| s.projects.first().map(|p| p.id.as_str().to_owned()));
    let Some(root) = root else {
        return;
    };
    let body = SearchContentRequest { root, query, options: options.to_search_options() };
    ctx.state.update(|s| s.content_search = ContentSearch::default());
    spawn_local(async move {
        match post::<_, SearchStartResponse>(routes::SEARCH_CONTENT_START, None, &body).await {
            Ok(answer) => ctx.state.update(|s| s.content_search.start(answer.search_id)),
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

/// Sends `SEARCH_CONTENT_CANCEL` for the running stream. Local state is finished first, so no row arrives after Stop.
fn stop(ctx: Ctx) {
    let id = ctx.state.try_update(|s| s.content_search.stop()).flatten();
    if let Some(search_id) = id {
        spawn_local(async move {
            let body = SearchCancelRequest { search_id };
            if let Err(err) = post::<_, serde_json::Value>(routes::SEARCH_CONTENT_CANCEL, None, &body).await {
                ctx.error.set(Some(err.message));
            }
        });
    }
}

/// The content search panel. Results are windowed: only the rows in view are mounted.
#[component]
pub fn ContentPanel(ctx: Ctx) -> impl IntoView {
    let query = RwSignal::new(String::new());
    let options = RwSignal::new(PanelOptions::default());
    let scroll_top = RwSignal::new(0.0_f64);
    let search = move || ctx.state.with(|s| s.content_search.clone());
    let progress_visible = move || {
        let s = search();
        s.total > 0 && !s.finished
    };
    let rows_mounted = move || {
        let total = ctx.state.with(|s| s.content_search.rows.len());
        visible_rows(total, scroll_top.get(), VIEWPORT_PX)
    };

    view! {
        <section class="content-search" aria-label="Search in files">
            <p class="content-search-notice">{NOTICE}</p>
            <input
                type="text"
                aria-label="Search query"
                prop:value=move || query.get()
                on:input=move |ev| query.set(event_target_value(&ev))
            />
            <label><input type="checkbox" on:change=move |ev| options.update(|o| o.regex = event_target_checked(&ev)) /> " Regex"</label>
            <label><input type="checkbox" on:change=move |ev| options.update(|o| o.case_sensitive = event_target_checked(&ev)) /> " Case"</label>
            <label><input type="checkbox" on:change=move |ev| options.update(|o| o.whole_word = event_target_checked(&ev)) /> " Whole word"</label>
            <input
                type="text"
                aria-label="Include globs, comma separated"
                on:input=move |ev| options.update(|o| o.include = event_target_value(&ev))
            />
            <input
                type="text"
                aria-label="Exclude globs, comma separated"
                on:input=move |ev| options.update(|o| o.exclude = event_target_value(&ev))
            />
            <button type="button" on:click=move |_| start(ctx, query.get_untracked(), &options.get_untracked())>
                "Search"
            </button>
            <button type="button" on:click=move |_| stop(ctx)>"Stop"</button>
            <Show when=progress_visible>
                <progress max="1" value=move || search().fraction().to_string()></progress>
            </Show>
            <Show when=move || search().finished>
                <p role="status">
                    {move || {
                        let s = search();
                        let mut text = format!("{} matches", s.rows.len());
                        if s.truncated {
                            text.push_str(" (truncated)");
                        }
                        if let Some(msg) = s.failed.clone() {
                            text = msg;
                        }
                        text
                    }}
                </p>
            </Show>
            <div class="content-search-list" role="list" style="overflow-y: auto; height: 480px" on:scroll=move |ev| {
                scroll_top.set(f64::from(event_target::<web_sys::HtmlElement>(&ev).scroll_top()));
            }>
                <div style=move || format!("padding-block-start: {}px", row_top(rows_mounted().start))>
                    <For
                        each=rows_mounted
                        key=|i| *i
                        children=move |i| {
                            let text = ctx.state.with(|s| {
                                s.content_search.rows.get(i).map(|m| format!("{}:{}: {}", m.path.0, m.line + 1, m.preview))
                            });
                            view! { <div role="listitem" class="content-search-row">{text.unwrap_or_default()}</div> }
                        }
                    />
                </div>
            </div>
        </section>
    }
}
