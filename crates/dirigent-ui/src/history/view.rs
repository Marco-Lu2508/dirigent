//! The history page: filter chips, a debounced search box, sessions grouped by project and a status line.
//!
//! The view models (snippet segments, row labels, request bodies) are pure and tested natively; the component
//! only wires signals to [`api`](super::api).

use std::time::Duration;

use dirigent_protocol::api::{
    HistoryListRequest, HistorySearchRequest, HistoryStatusResponse, HistoryTranscriptResponse,
};
use dirigent_types::{HistoryFilter, HistoryHit, HistorySession, HistorySnippet, TranscriptItem};
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::api;
use super::state::{
    DEFAULT_VIEWPORT, DateChip, Debouncer, Filter, ListRow, ROW_HEIGHT, SEARCH_DEBOUNCE_MS, date_from,
    flatten_rows, list_window, refetch_due, refresh_request,
};
use crate::app::Ctx;
use crate::state::Panel;
use crate::windowing::Window;

/// One piece of a snippet: plain text, or text to highlight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// The text of the piece.
    pub text: String,
    /// True for a highlighted range.
    pub marked: bool,
}

/// Splits a snippet into plain and highlighted pieces.
///
/// A range is used only when it lies inside the text and both ends fall on character boundaries; anything else
/// is ignored, so a malformed range never panics or cuts a character in half. Overlapping ranges are merged.
#[must_use]
pub fn snippet_segments(snippet: &HistorySnippet) -> Vec<Segment> {
    let text = snippet.text.as_str();
    let mut ranges: Vec<(usize, usize)> = snippet
        .highlights
        .iter()
        .filter_map(|[start, end]| {
            let (start, end) = (*start as usize, *end as usize);
            let valid = start < end
                && end <= text.len()
                && text.is_char_boundary(start)
                && text.is_char_boundary(end);
            valid.then_some((start, end))
        })
        .collect();
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in ranges {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    let mut segments = Vec::new();
    let mut cursor = 0;
    for (start, end) in merged {
        if start > cursor {
            segments.push(Segment { text: text[cursor..start].to_owned(), marked: false });
        }
        segments.push(Segment { text: text[start..end].to_owned(), marked: true });
        cursor = end;
    }
    if cursor < text.len() {
        segments.push(Segment { text: text[cursor..].to_owned(), marked: false });
    }
    segments
}

/// Builds the list request for the current filter and page.
#[must_use]
pub fn list_request(filter: &Filter, cursor: Option<String>) -> HistoryListRequest {
    HistoryListRequest { filter: filter.clone(), cursor, limit: None }
}

/// Builds the search request for the current query and filter. A blank query is not searched.
#[must_use]
pub fn search_request(query: &str, filter: &Filter) -> Option<HistorySearchRequest> {
    let query = query.trim();
    (!query.is_empty()).then(|| HistorySearchRequest {
        query: query.to_owned(),
        filter: filter.clone(),
        limit: None,
    })
}

/// The filter the chips describe at `now_ms`.
#[must_use]
pub fn filter_for(
    agents: &[dirigent_types::AgentId],
    project: Option<&str>,
    date: DateChip,
    now_ms: i64,
) -> Filter {
    HistoryFilter {
        agents: agents.to_vec(),
        project: project.filter(|p| !p.is_empty()).map(str::to_owned),
        models: Vec::new(),
        updated_from_ms: date_from(date, now_ms),
        updated_to_ms: None,
    }
}

/// The relative time shown in a row, such as `5 min ago` or `3 d ago`.
#[must_use]
pub fn relative_time(updated_ms: i64, now_ms: i64) -> String {
    let secs = ((now_ms - updated_ms) / 1_000).max(0);
    match secs {
        0..=59 => "just now".to_owned(),
        60..=3_599 => format!("{} min ago", secs / 60),
        3_600..=86_399 => format!("{} h ago", secs / 3_600),
        _ => format!("{} d ago", secs / 86_400),
    }
}

/// The heading of a row: the title, or the native id when the agent wrote none.
#[must_use]
pub fn row_title(session: &HistorySession) -> String {
    session.title.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| session.native_id.clone())
}

/// The date chip's value in the `<select>`; anything unknown means no date filter.
#[must_use]
pub fn chip_from_value(value: &str) -> DateChip {
    match value.parse::<u32>() {
        Ok(days) if days > 0 => DateChip::Days(days),
        _ => DateChip::Any,
    }
}

/// The status line: indexing progress, a disabled service, or the sources that could not be read.
#[must_use]
pub fn status_line(status: &HistoryStatusResponse) -> String {
    if status.disabled {
        return "History is turned off on this server.".to_owned();
    }
    if let Some(progress) = status.progress {
        return format!("Indexing {} of {} sessions…", progress.done, progress.total);
    }
    if source_problems(status).is_empty() {
        "Up to date".to_owned()
    } else {
        "Some sources could not be read".to_owned()
    }
}

/// The messages of a transcript as plain lines, user first, each with its item index. Tool calls, plans and notices
/// are left out.
#[must_use]
pub fn plain_lines(items: &[TranscriptItem]) -> Vec<(usize, String)> {
    items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| match item {
            TranscriptItem::UserMessage { text, .. } => Some((index, format!("You: {text}"))),
            TranscriptItem::AgentMessage { text, .. } => Some((index, format!("Agent: {text}"))),
            _ => None,
        })
        .collect()
}

/// The item index a search hit scrolls to: the first message at or after `item_index`. `None` when the hit names
/// no item (a title match) or no message follows it.
#[must_use]
pub fn scroll_target(lines: &[(usize, String)], item_index: Option<u32>) -> Option<usize> {
    let wanted = usize::try_from(item_index?).ok()?;
    lines.iter().map(|(index, _)| *index).find(|index| *index >= wanted)
}

/// One line per source that could not read some of its files.
#[must_use]
pub fn source_problems(status: &HistoryStatusResponse) -> Vec<String> {
    status
        .sources
        .iter()
        .filter(|source| source.failed > 0)
        .map(|source| format!("{}: {} files could not be read", source.agent_id, source.failed))
        .collect()
}

/// Current time in milliseconds, from the browser clock.
#[allow(clippy::cast_possible_truncation)] // Date::now is whole milliseconds well inside i64.
fn now_millis() -> i64 {
    web_sys::js_sys::Date::now() as i64
}

/// The history page: a date filter, a debounced search, a virtualised list of sessions grouped by project, the
/// source status, and the read-only transcript of the row that was opened.
#[allow(clippy::too_many_lines)] // One component owns the list, search, refresh and transcript signals.
#[component]
pub fn HistoryPage(ctx: Ctx) -> impl IntoView {
    let rows = RwSignal::new(Vec::<HistorySession>::new());
    let hits = RwSignal::new(Vec::<HistoryHit>::new());
    let status_text = RwSignal::new(String::from("Loading history…"));
    let problems = RwSignal::new(Vec::<String>::new());
    let refreshing = RwSignal::new(false);
    let query = RwSignal::new(String::new());
    let days = RwSignal::new(DateChip::Any);
    let loaded_revision = RwSignal::new(0_u64);
    let debounce = RwSignal::new(Debouncer::default());
    let transcript = RwSignal::new(Option::<HistoryTranscriptResponse>::None);
    // Scroll position and viewport height of the list, for the window maths.
    let scroll_top = RwSignal::new(0.0_f64);
    let viewport = RwSignal::new(DEFAULT_VIEWPORT);
    let list_node = NodeRef::<html::Div>::new();
    let transcript_node = NodeRef::<html::Article>::new();
    // Item index of the transcript message to scroll to after a search hit opens.
    let scroll_to = RwSignal::new(Option::<usize>::None);

    let current_filter = move || filter_for(&[], None, days.get_untracked(), now_millis());

    let load_status = move || {
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move {
            match api::status(&csrf).await {
                Ok(status) => {
                    status_text.set(status_line(&status));
                    problems.set(source_problems(&status));
                }
                Err(err) => status_text.set(err.message),
            }
        });
    };

    let load = move || {
        let csrf = ctx.csrf.get_untracked();
        let revision = ctx.state.with_untracked(|s| s.history.revision);
        let request = list_request(&current_filter(), None);
        spawn_local(async move {
            match api::list(&csrf, &request).await {
                Ok(page) => {
                    loaded_revision.set(revision);
                    rows.set(page.sessions);
                }
                Err(err) => status_text.set(err.message),
            }
        });
    };

    // Queues a rescan of every source (`history/refresh`), then reloads list and status. The rescan itself is
    // queued, not finished: the status line reports the indexing progress the server answers with next.
    let refresh_now = move || {
        if refreshing.get_untracked() {
            return;
        }
        refreshing.set(true);
        status_text.set("Rescanning history sources…".to_owned());
        let csrf = ctx.csrf.get_untracked();
        let request = refresh_request();
        spawn_local(async move {
            match api::refresh(&csrf, &request).await {
                Ok(_) => {
                    load();
                    load_status();
                }
                Err(err) => status_text.set(err.message),
            }
            refreshing.set(false);
        });
    };

    let run_search = move || {
        let csrf = ctx.csrf.get_untracked();
        let Some(request) = search_request(&query.get_untracked(), &current_filter()) else {
            hits.set(Vec::new());
            return;
        };
        spawn_local(async move {
            match api::search(&csrf, &request).await {
                Ok(response) => hits.set(response.hits),
                Err(err) => status_text.set(err.message),
            }
        });
    };

    // Opens a session's transcript. `target` is the item a search hit points at, when there is one.
    let open_transcript = move |key: String, target: Option<u32>| {
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move {
            match api::transcript(&csrf, &key).await {
                Ok(response) => {
                    let lines = plain_lines(&response.items);
                    scroll_to.set(scroll_target(&lines, target));
                    transcript.set(Some(response));
                }
                Err(err) => status_text.set(err.message),
            }
        });
    };

    // Opens the history session as a Dirigent session and shows it in the main pane.
    let open_live = move |key: String| open_as_live(ctx, key, status_text);

    let on_input = move |ev: leptos::ev::Event| {
        query.set(event_target_value(&ev));
        let now = now_millis();
        debounce.update(|d| d.input(now));
        set_timeout(
            move || {
                let mut due = false;
                debounce.update(|d| due = d.take_due(now_millis()));
                if due {
                    run_search();
                }
            },
            Duration::from_millis(u64::try_from(SEARCH_DEBOUNCE_MS).unwrap_or(0)),
        );
    };

    // Refetch the visible page when the index moved past the revision it was loaded at.
    Effect::new(move |_| {
        let revision = ctx.state.with(|s| s.history.revision);
        if refetch_due(loaded_revision.get_untracked(), revision) {
            load();
            load_status();
        }
    });

    // Keep the scroll position and viewport height the window maths needs.
    let on_scroll = move |_| {
        if let Some(el) = list_node.get_untracked() {
            scroll_top.set(f64::from(el.scroll_top()));
            viewport.set(f64::from(el.client_height()));
        }
    };

    scroll_to_hit(scroll_to, transcript_node);
    load();
    load_status();

    let all_rows = Memo::new(move |_| rows.with(|r| flatten_rows(r)));
    let window = Memo::new(move |_| {
        let count = all_rows.with(Vec::len);
        list_window(count, scroll_top.get(), viewport.get())
    });

    view! {
        <section class="history" aria-label="History">
            <h2>"History"</h2>
            <div class="history-controls">
                <label class="history-search">
                    <span class="visually-hidden">"Search history"</span>
                    <input
                        type="search"
                        placeholder="Search past sessions"
                        prop:value=move || query.get()
                        on:input=on_input
                    />
                </label>
                <label>
                    <span class="visually-hidden">"Updated within"</span>
                    <select on:change=move |ev| {
                        days.set(chip_from_value(&event_target_value(&ev)));
                        load();
                    }>
                        <option value="0">"Any date"</option>
                        <option value="7">"Last 7 days"</option>
                        <option value="30">"Last 30 days"</option>
                    </select>
                </label>
                <button
                    type="button"
                    class="history-refresh"
                    disabled=move || refreshing.get()
                    on:click=move |_| refresh_now()
                >
                    {move || if refreshing.get() { "Rescanning…" } else { "Refresh history" }}
                </button>
            </div>
            <p class="history-status" role="status">{move || status_text.get()}</p>
            {move || {
                problems
                    .get()
                    .into_iter()
                    .map(|line| view! { <p class="history-problem">{line}</p> })
                    .collect_view()
            }}
            <ProjectGroups
                all_rows=all_rows
                window=window
                list_node=list_node
                on_scroll=on_scroll
                open=open_transcript
                query=query
                hits=hits
            />
            <TranscriptPane transcript=transcript node=transcript_node open_live=Callback::new(open_live) />
        </section>
    }
}

/// Scrolls the transcript to the message a search hit points at, once the transcript is in the DOM.
fn scroll_to_hit(scroll_to: RwSignal<Option<usize>>, transcript_node: NodeRef<html::Article>) {
    Effect::new(move |_| {
        let Some(index) = scroll_to.get() else { return };
        if let Some(article) = transcript_node.get() {
            let selector = format!("[data-item=\"{index}\"]");
            if let Ok(Some(row)) = article.query_selector(&selector) {
                row.scroll_into_view();
            }
            scroll_to.set(None);
        }
    });
}

/// The list of sessions or, while a query is typed, the search hits. Sessions are virtualised: only the rows in
/// the window are rendered, between two spacers that stand in for the rest.
/// Opens a history session as a Dirigent session and shows it in the main pane. The agent resumes on the first
/// message, so this only creates or finds the stored session.
fn open_as_live(ctx: Ctx, key: String, status_text: RwSignal<String>) {
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        match api::open(&csrf, &key).await {
            Ok(info) => {
                let id = info.id.clone();
                ctx.state.update(|s| {
                    s.sessions.retain(|known| known.id != info.id);
                    s.sessions.insert(0, info);
                    s.open = Some(id.clone());
                    s.panel = Panel::Sessions;
                });
                crate::actions::load_transcript(ctx, id).await;
            }
            Err(err) => status_text.set(err.message),
        }
    });
}

/// The list of sessions or, while a query is typed, the search hits. Sessions are virtualised: only the rows in
/// the window are rendered, between two spacers that stand in for the rest.
#[component]
fn ProjectGroups(
    all_rows: Memo<Vec<ListRow>>,
    window: Memo<Window>,
    list_node: NodeRef<html::Div>,
    on_scroll: impl Fn(leptos::ev::Event) + Copy + Send + Sync + 'static,
    open: impl Fn(String, Option<u32>) + Copy + Send + Sync + 'static,
    query: RwSignal<String>,
    hits: RwSignal<Vec<HistoryHit>>,
) -> impl IntoView {
    move || {
        if query.get().trim().is_empty() {
            let win = window.get();
            let top = win.top_pad;
            let bottom = win.bottom_pad;
            let visible: Vec<ListRow> =
                all_rows.with(|all| all.get(win.range.clone()).map_or_else(Vec::new, <[ListRow]>::to_vec));
            view! {
                <div class="history-groups" node_ref=list_node on:scroll=on_scroll>
                    <div class="history-spacer" style=format!("height: {top}px")></div>
                    {visible
                        .into_iter()
                        .map(|row| match row {
                            ListRow::Header(project) => view! { <h3 class="history-group-head">{project}</h3> }.into_any(),
                            ListRow::Session(session) => session_row(&session, open).into_any(),
                        })
                        .collect_view()}
                    <div class="history-spacer" style=format!("height: {bottom}px")></div>
                </div>
            }
            .into_any()
        } else {
            view! {
                <ul class="history-hits">
                    {hits.get().iter().map(hit_row).collect_view()}
                </ul>
            }
            .into_any()
        }
    }
}

/// One session row in the grouped list. Selecting the title opens its transcript.
fn session_row<F: Fn(String, Option<u32>) + Copy + 'static>(
    session: &HistorySession,
    open: F,
) -> impl IntoView + use<F> {
    let key = session.key.clone();
    let title = row_title(session);
    let when = relative_time(session.updated_at_ms, now_millis());
    let models = session.models.join(", ");
    view! {
        <div class="history-row" style=format!("height: {ROW_HEIGHT}px")>
            <button type="button" class="history-open" on:click=move |_| open(key.clone(), None)>
                {title}
            </button>
            <span class="muted">{when}" · "{models}</span>
        </div>
    }
}

/// One search hit: the title and the excerpt with its highlighted ranges. Selecting it opens the transcript at
/// the matching turn.
fn hit_row(hit: &HistoryHit) -> impl IntoView + use<> {
    let title = row_title(&hit.session);
    let pieces = hit.snippet.as_ref().map_or_else(Vec::new, snippet_segments);
    view! {
        <li class="history-row">
            <span class="history-title">{title}</span>
            <p class="history-snippet">
                {pieces
                    .into_iter()
                    .map(|piece| {
                        if piece.marked {
                            view! { <mark>{piece.text}</mark> }.into_any()
                        } else {
                            view! { <span>{piece.text}</span> }.into_any()
                        }
                    })
                    .collect_view()}
            </p>
        </li>
    }
}

/// The read-only transcript of the opened session, if any. Each message carries its item index as `data-item`,
/// so a search hit can scroll to it.
#[component]
fn TranscriptPane(
    transcript: RwSignal<Option<HistoryTranscriptResponse>>,
    node: NodeRef<html::Article>,
    open_live: Callback<String>,
) -> impl IntoView {
    move || {
        transcript.get().map(|opened| {
            let lines = plain_lines(&opened.items);
            let key = opened.session.key.clone();
            let resumable = opened.session.resumable;
            view! {
                <article class="history-transcript" aria-label="Transcript" node_ref=node>
                    <h3>{row_title(&opened.session)}</h3>
                    {resumable
                        .then(|| {
                            let key = key.clone();
                            view! {
                                <button type="button" class="history-open-live" on:click=move |_| open_live.run(key.clone())>
                                    "Open live session"
                                </button>
                            }
                        })}
                    {lines
                        .into_iter()
                        .map(|(index, line)| {
                            let attr = index.to_string();
                            view! { <p data-item=attr>{line}</p> }
                        })
                        .collect_view()}
                </article>
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use dirigent_protocol::api::HistoryStatusResponse;
    use dirigent_types::{AgentId, HistorySourceStatus};

    use super::*;

    fn snippet(text: &str, highlights: &[[u32; 2]]) -> HistorySnippet {
        HistorySnippet { text: text.into(), highlights: highlights.to_vec() }
    }

    fn marked(segments: &[Segment]) -> Vec<&str> {
        segments.iter().filter(|s| s.marked).map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn highlight_ranges_become_marked_spans_and_text_is_kept_whole() {
        let segments = snippet_segments(&snippet("fix the parser bug", &[[8, 14]]));
        assert_eq!(marked(&segments), vec!["parser"]);
        let joined: String = segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(joined, "fix the parser bug");
    }

    #[test]
    fn ranges_outside_the_text_or_off_a_character_boundary_are_ignored() {
        // "é" is two bytes: byte 1 is inside it.
        let segments = snippet_segments(&snippet("é and more", &[[1, 3], [5, 99], [4, 4]]));
        assert_eq!(marked(&segments), Vec::<&str>::new());
        let joined: String = segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(joined, "é and more");
    }

    #[test]
    fn overlapping_ranges_are_merged() {
        let segments = snippet_segments(&snippet("abcdef", &[[0, 3], [2, 5]]));
        assert_eq!(marked(&segments), vec!["abcde"]);
    }

    #[test]
    fn markup_in_the_text_stays_plain_text() {
        let segments = snippet_segments(&snippet("<script>x</script>", &[[0, 8]]));
        assert_eq!(segments[0], Segment { text: "<script>".into(), marked: true });
        assert_eq!(segments[1], Segment { text: "x</script>".into(), marked: false });
    }

    #[test]
    fn filter_chips_map_to_both_requests_exactly() {
        let filter =
            filter_for(&[AgentId::new("codex")], Some("/home/dev/demo"), DateChip::Days(7), 8 * 86_400_000);
        let list = list_request(&filter, Some("c1".into()));
        let search = search_request("  parser ", &filter).expect("non-blank query");
        assert_eq!(list.filter, filter);
        assert_eq!(search.filter, filter);
        assert_eq!(search.query, "parser");
        assert_eq!(list.cursor.as_deref(), Some("c1"));
        assert_eq!(filter.updated_from_ms, Some(86_400_000));
        assert!(search_request("   ", &filter).is_none());
    }

    fn lines(indexes: &[usize]) -> Vec<(usize, String)> {
        indexes.iter().map(|&i| (i, format!("line {i}"))).collect()
    }

    #[test]
    fn a_hit_scrolls_to_its_turn_or_the_next_message() {
        let transcript = lines(&[0, 2, 5]);
        assert_eq!(scroll_target(&transcript, Some(2)), Some(2));
        // The hit's item is a tool call (index 3); the next message is 5.
        assert_eq!(scroll_target(&transcript, Some(3)), Some(5));
        // A title match names no item: nothing to scroll to.
        assert_eq!(scroll_target(&transcript, None), None);
        // No message after the hit: nothing to scroll to.
        assert_eq!(scroll_target(&transcript, Some(9)), None);
    }

    #[test]
    fn source_problems_name_only_sources_with_unreadable_files() {
        let status = HistoryStatusResponse {
            revision: 3,
            progress: None,
            sources: vec![
                HistorySourceStatus {
                    agent_id: AgentId::new("codex"),
                    roots: vec![],
                    sessions: 4,
                    failed: 2,
                    watching: true,
                    last_scan_ms: None,
                },
                HistorySourceStatus {
                    agent_id: AgentId::new("claude-code"),
                    roots: vec![],
                    sessions: 9,
                    failed: 0,
                    watching: true,
                    last_scan_ms: None,
                },
            ],
            disabled: false,
        };
        assert_eq!(source_problems(&status), vec!["codex: 2 files could not be read".to_owned()]);
        assert_eq!(status_line(&status), "Some sources could not be read");
    }

    #[test]
    fn a_clean_status_says_up_to_date() {
        let status = HistoryStatusResponse { revision: 1, progress: None, sources: vec![], disabled: false };
        assert_eq!(source_problems(&status), Vec::<String>::new());
        assert_eq!(status_line(&status), "Up to date");
    }

    #[test]
    fn relative_time_steps() {
        assert_eq!(relative_time(0, 30_000), "just now");
        assert_eq!(relative_time(0, 5 * 60_000), "5 min ago");
        assert_eq!(relative_time(0, 3 * 3_600_000), "3 h ago");
        assert_eq!(relative_time(0, 3 * 86_400_000), "3 d ago");
    }
}
