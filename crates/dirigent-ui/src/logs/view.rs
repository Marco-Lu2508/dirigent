//! The Logs panel: filter bar (outside the list's reactive scope, so typed text survives live entries), the virtual list,
//! the clear confirmation and the download link. Log text is drawn as text nodes only; nothing is set as inner HTML.

use dirigent_types::LogLevel;
use leptos::prelude::*;

use super::filter::{Filter, LEVEL_OPTIONS, level_from_name, level_name};
use super::list::{ROW_HEIGHT, format_time, rendered_rows};
use super::{Debounce, Follow, MAX_ENTRIES, net};
use crate::app::Ctx;

/// Rows fetched per `LOG_QUERY` page.
const PAGE_SIZE: u32 = 200;

/// Height of the list viewport, in CSS pixels.
const VIEWPORT_PX: f64 = 600.0;

/// The panel. Opened by the sidebar; loads the first pages when it mounts.
#[component]
pub fn LogsPanel(ctx: Ctx) -> impl IntoView {
    let text = RwSignal::new(String::new());
    let confirming = RwSignal::new(false);
    let scroll_top = RwSignal::new(0.0_f64);
    let debounce = RwSignal::new(Debounce::default());
    let follow = RwSignal::new(Follow::default());
    let list_ref = NodeRef::<leptos::html::Div>::new();
    ctx.state.update(|s| s.logs.open = true);
    on_cleanup(move || ctx.state.update(|s| s.logs.open = false));
    reload(ctx);

    // Follow tail: when the list grows and the user is at the bottom, scroll to the newest entry.
    Effect::new(move |_| {
        let count = ctx.state.with(|s| s.logs.entries.len());
        if count > 0
            && follow.get_untracked().scrolls_on_append()
            && let Some(el) = list_ref.get_untracked()
        {
            el.set_scroll_top(el.scroll_height());
        }
    });

    // Debounced text box: 250 ms after the last keystroke, only the latest input applies.
    let on_text = move |ev| {
        let value = event_target_value(&ev);
        text.set(value.clone());
        let token = debounce.try_update(Debounce::bump).unwrap_or_default();
        set_timeout(
            move || {
                if debounce.with_untracked(|d| d.is_current(token)) {
                    ctx.state.update(|s| s.logs.filter = Filter::new(s.logs.filter.level, &value));
                    reload(ctx);
                }
            },
            std::time::Duration::from_millis(250),
        );
    };
    let on_level = move |ev| {
        let level: Option<LogLevel> = level_from_name(&event_target_value(&ev));
        ctx.state.update(|s| s.logs.filter.level = level);
        reload(ctx);
    };

    view! {
        <section class="logs-panel" aria-label="Logs">
            <div class="logs-filter">
                <label>
                    "Level "
                    <select on:change=on_level>
                        <option value="">"All"</option>
                        {LEVEL_OPTIONS
                            .into_iter()
                            .map(|level| view! { <option value=level_name(level)>{level_name(level)}</option> })
                            .collect_view()}
                    </select>
                </label>
                <label>
                    "Text "
                    <input type="text" prop:value=move || text.get() on:input=on_text
                        placeholder="text or /regex/" maxlength="200" />
                </label>
                <button type="button" class="git-button" on:click=move |_| confirming.set(true)>"Clear"</button>
                <a class="git-button" href=net::download_href() download=super::download::DOWNLOAD_FILE_NAME>"Download"</a>
            </div>
            <Show when=move || ctx.state.with(|s| s.logs.notice.is_some())>
                <p class="logs-notice" role="status">
                    {move || ctx.state.with(|s| s.logs.notice.clone().unwrap_or_default())}
                </p>
            </Show>
            <Show when=move || confirming.get()>
                <ClearDialog ctx=ctx confirming=confirming />
            </Show>
            <div class="logs-list" node_ref=list_ref on:scroll=move |ev| {
                let el = event_target::<web_sys::HtmlElement>(&ev);
                scroll_top.set(f64::from(el.scroll_top()));
                let at_bottom = f64::from(el.scroll_top() + el.client_height()) >= f64::from(el.scroll_height()) - 2.0;
                follow.set(Follow::after_scroll(at_bottom));
            }>
                {move || {
                    let count = ctx.state.with(|s| s.logs.entries.len());
                    let rows = rendered_rows(count, scroll_top.get(), VIEWPORT_PX);
                    let top = u32::try_from(rows.start).map_or(0.0, f64::from) * ROW_HEIGHT;
                    let bottom = u32::try_from(count - rows.end).map_or(0.0, f64::from) * ROW_HEIGHT;
                    // Copy only the visible rows out of the signal; a view cannot borrow from inside `with`.
                    let visible: Vec<dirigent_types::LogEntry> =
                        ctx.state.with(|s| s.logs.entries[rows].to_vec());
                    let shown = visible.into_iter().map(row).collect_view();
                    view! {
                        <div style=format!("padding-top:{top}px;padding-bottom:{bottom}px")>
                            {shown}
                        </div>
                    }
                }}
            </div>
        </section>
    }
}

/// One log row: time, level, target, redacted message and fields, as text nodes only.
fn row(entry: dirigent_types::LogEntry) -> impl IntoView {
    let fields = entry.fields.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ");
    view! {
        <div class="logs-row">
            <span class="logs-time">{format_time(entry.time_ms)}</span>
            <span class="logs-level">{level_name(entry.level)}</span>
            <span class="logs-target">{entry.target}</span>
            <span class="logs-message">{entry.message}</span>
            <span class="logs-fields">{fields}</span>
        </div>
    }
}

/// The confirmation before `LOG_CLEAR`. Cancel leaves the list unchanged.
#[component]
fn ClearDialog(ctx: Ctx, confirming: RwSignal<bool>) -> impl IntoView {
    let on_confirm = move |_| {
        confirming.set(false);
        leptos::task::spawn_local(async move {
            match net::clear(ctx).await {
                Ok(()) => {
                    ctx.state.update(|s| s.logs.entries.clear());
                    reload(ctx);
                }
                Err(err) => ctx.error.set(Some(err.message)),
            }
        });
    };
    view! {
        <div class="dialog-backdrop">
            <div class="dialog" role="dialog" aria-modal="true" aria-label="Clear logs">
                <h3>"Clear all log entries?"</h3>
                <p class="muted">"The server's log ring and log file are emptied. An audit line is written."</p>
                <div class="dialog-actions">
                    <button type="button" class="git-button" on:click=move |_| confirming.set(false)>"Cancel"</button>
                    <button type="button" class="git-button danger" on:click=on_confirm>"Clear"</button>
                </div>
            </div>
        </div>
    }
}

/// Loads all pages that match the applied filter (at most [`MAX_ENTRIES`]) and replaces the list.
fn reload(ctx: Ctx) {
    let filter = ctx.state.with_untracked(|s| s.logs.filter.clone());
    leptos::task::spawn_local(async move {
        let mut collected = Vec::new();
        let mut since = None;
        loop {
            match net::query(&filter, since, PAGE_SIZE).await {
                Ok(page) => {
                    collected.extend(page.entries.into_iter().filter(|e| filter.matches(e)));
                    match page.next {
                        Some(next) if collected.len() < MAX_ENTRIES => since = Some(next),
                        _ => break,
                    }
                }
                Err(err) => {
                    ctx.state.update(|s| s.logs.notice = Some(err.message));
                    return;
                }
            }
        }
        ctx.state.update(|s: &mut crate::state::AppState| {
            s.logs.replace_entries(collected);
            s.logs.notice = None;
        });
    });
}
