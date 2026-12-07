//! Finder overlay glue (`Ctrl/Cmd+P`). The state is `finder::Finder`; this component only renders it and forwards the
//! DOM events. Results and file names are rendered as text nodes. Not executed on this host (no browser).

use std::time::Duration;

use dirigent_protocol::api::{SearchFilesRequest, SearchFilesResponse};
use dirigent_protocol::routes;
use dirigent_types::WorkspacePath;
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::finder::{DEBOUNCE_MS, FINDER_LIMIT, Finder, FinderKey, key_of};
use crate::api::post;
use crate::app::Ctx;

/// Milliseconds since the Unix epoch, as the browser clock reports them. The value is far below 2^63.
#[allow(clippy::cast_possible_truncation)]
fn now_millis() -> i64 {
    web_sys::js_sys::Date::now() as i64
}

/// Sends `SEARCH_FILES` for `query` against the first project and stores the answer. A failure goes to the banner.
fn run_query(ctx: Ctx, finder: RwSignal<Finder>, query: String) {
    let root = ctx.state.with_untracked(|s| s.projects.first().map(|p| p.id.as_str().to_owned()));
    let Some(root) = root else {
        return;
    };
    let body = SearchFilesRequest { root, query: query.clone(), limit: FINDER_LIMIT };
    spawn_local(async move {
        match post::<_, SearchFilesResponse>(routes::SEARCH_FILES, None, &body).await {
            Ok(answer) => finder.update(|f| f.set_results(&query, answer.matches)),
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

/// The file finder overlay. `on_open` receives the path chosen with Enter; the caller passes the ED24 preview here.
/// Without it, Enter closes the overlay and the choice stays in `Finder::opened`.
#[component]
pub fn FinderOverlay(ctx: Ctx, #[prop(optional)] on_open: Option<Callback<WorkspacePath>>) -> impl IntoView {
    let finder = RwSignal::new(Finder::default());

    // Ctrl/Cmd+P opens the overlay; Shift is left to the content panel.
    let open_key = window_event_listener(leptos::ev::keydown, move |ev| {
        if (ev.ctrl_key() || ev.meta_key()) && !ev.shift_key() && ev.key().eq_ignore_ascii_case("p") {
            ev.prevent_default();
            finder.update(Finder::open);
        }
    });
    on_cleanup(move || open_key.remove());

    // Each keystroke restarts the debounce; the query is sent once the input has been quiet for DEBOUNCE_MS.
    let on_input = move |value: String| {
        finder.update(|f| f.set_query(&value, now_millis()));
        set_timeout(
            move || {
                let due = finder.try_update(|f| f.take_due(now_millis())).flatten();
                if let Some(query) = due {
                    run_query(ctx, finder, query);
                }
            },
            Duration::from_millis(u64::try_from(DEBOUNCE_MS).unwrap_or(0)),
        );
    };

    let on_key = move |ev: web_sys::KeyboardEvent| {
        let Some(key) = key_of(&ev.key()) else {
            return;
        };
        match key {
            FinderKey::Up => {
                ev.prevent_default();
                finder.update(|f| f.move_by(-1));
            }
            FinderKey::Down => {
                ev.prevent_default();
                finder.update(|f| f.move_by(1));
            }
            FinderKey::Enter => {
                ev.prevent_default();
                if let Some(path) = finder.try_update(Finder::choose).flatten()
                    && let Some(on_open) = on_open
                {
                    on_open.run(path);
                }
            }
            FinderKey::Escape => finder.update(Finder::close),
        }
    };

    view! {
        <Show when=move || finder.with(|f| f.open)>
            <div class="finder" role="dialog" aria-modal="true" aria-label="Find file">
                <input
                    type="text"
                    class="finder-input"
                    aria-label="Find file by name"
                    aria-controls="finder-results"
                    prop:value=move || finder.with(|f| f.query.clone())
                    on:input=move |ev| on_input(event_target_value(&ev))
                    on:keydown=on_key
                />
                <ul id="finder-results" class="finder-results" role="listbox">
                    {move || {
                        finder.with(|f| {
                            f.results
                                .iter()
                                .enumerate()
                                .map(|(i, m)| {
                                    let selected = i == f.selected;
                                    view! {
                                        <li role="option" aria-selected=selected.to_string() class="finder-row">
                                            {m.path.0.clone()}
                                        </li>
                                    }
                                })
                                .collect_view()
                        })
                    }}
                </ul>
            </div>
        </Show>
    }
}
