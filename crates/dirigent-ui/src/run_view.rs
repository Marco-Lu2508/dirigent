//! Script runs in the projects panel: offset merging of the output kept in the state, the run header and the run
//! list. The output of a run is shown in a read-only terminal tab (`terminal::script`), not here.

use std::time::Duration;

use dirigent_types::{ProjectId, ScriptRun, ScriptRunId, ScriptRunStatus};
use leptos::prelude::*;

use crate::act_projects;
use crate::app::Ctx;
use crate::state::RunOutput;
use crate::terminal::script::open_run;

/// Result of merging one chunk of output into what the UI already holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Merge {
    /// The chunk extended the output, fully or after an overlap.
    Applied,
    /// The chunk was already held.
    Duplicate,
    /// The chunk cannot be placed: it starts after bytes never received, or splits a character.
    Gap,
}

/// Merges a chunk at `offset` (a byte offset into the raw output) into `output`.
///
/// A start beyond the held end is accepted only for an output that holds nothing yet: the server dropped older output
/// before the UI asked for it. Anywhere else it is a [`Merge::Gap`] and the output is left unchanged.
pub fn merge_output(output: &mut RunOutput, offset: u64, text: &str) -> Merge {
    let end = offset.saturating_add(u64::try_from(text.len()).unwrap_or(u64::MAX));
    if offset > output.next_offset {
        if output.next_offset == 0 && output.text.is_empty() {
            output.next_offset = offset;
        } else {
            return Merge::Gap;
        }
    }
    if end <= output.next_offset {
        return Merge::Duplicate;
    }
    // The chunk starts at or before the held end: keep only the part beyond what is held.
    let skip = usize::try_from(output.next_offset - offset).unwrap_or(usize::MAX);
    match text.get(skip..) {
        Some(rest) => {
            output.text.push_str(rest);
            output.next_offset = end;
            Merge::Applied
        }
        None => Merge::Gap,
    }
}

/// Header of a run: status, elapsed time and exit code, as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunHeader {
    /// `Running`, `Succeeded`, `Failed` or `Stopped`.
    pub status: String,
    /// Time since the start, `m:ss` or `h:mm:ss`.
    pub elapsed: String,
    /// `exit <code>` or `no exit code`.
    pub exit: String,
}

/// Formats a run's header. A run still going uses `now_ms` as its end.
#[must_use]
pub fn run_header(run: &ScriptRun, now_ms: i64) -> RunHeader {
    let end = run.ended_at_ms.unwrap_or(now_ms);
    let status = match run.status {
        ScriptRunStatus::Running => "Running",
        ScriptRunStatus::Succeeded => "Succeeded",
        ScriptRunStatus::Failed => "Failed",
        ScriptRunStatus::Stopped => "Stopped",
    };
    RunHeader {
        status: status.to_owned(),
        elapsed: format_elapsed(end.saturating_sub(run.started_at_ms)),
        exit: run.exit_code.map_or_else(|| "no exit code".to_owned(), |code| format!("exit {code}")),
    }
}

/// Formats milliseconds as `m:ss`, or `h:mm:ss` from one hour on. Negative values count as zero.
#[must_use]
pub fn format_elapsed(ms: i64) -> String {
    let secs = ms.max(0) / 1000;
    let (hours, minutes, seconds) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

/// Whether a run can be opened in a terminal tab: only a run whose terminal the server created.
#[must_use]
pub fn can_open_in_terminal(run: &ScriptRun) -> bool {
    run.terminal_id.is_some()
}

/// Text of one entry of the run list: the script name, the status and the exit. The name is the user's own text and
/// only ever reaches the page as a text node.
#[must_use]
pub fn run_entry_label(run: &ScriptRun) -> String {
    let header = run_header(run, run.started_at_ms);
    format!("{}: {}, {}", run.name, header.status, header.exit)
}

#[allow(clippy::cast_possible_truncation)] // Milliseconds since 1970 fit in i64 for any real clock.
fn now_ms() -> i64 {
    web_sys::js_sys::Date::now() as i64
}

/// The runs of the project `project`, newest first. Each entry selects the run; "Open in terminal" shows its output in
/// a read-only terminal tab titled with the script name.
#[component]
pub fn RunList(
    ctx: Ctx,
    project: Signal<Option<ProjectId>>,
    run_selected: RwSignal<Option<ScriptRunId>>,
) -> impl IntoView {
    let runs = move || {
        let id = project.get();
        ctx.state.with(|s| {
            s.runs.iter().filter(|r| Some(&r.project_id) == id.as_ref()).cloned().collect::<Vec<_>>()
        })
    };
    view! {
        <ul class="run-list" aria-label="Script runs">
            <For
                each=runs
                key=|r| (r.id.clone(), format!("{:?}", r.status), r.terminal_id.clone())
                children=move |r: ScriptRun| {
                    let select_id = r.id.clone();
                    let pressed_id = r.id.clone();
                    let label = run_entry_label(&r);
                    let openable = can_open_in_terminal(&r);
                    let open_label = format!("Open {} in terminal", r.name);
                    view! {
                        <li>
                            <button
                                type="button"
                                class="run-select"
                                aria-pressed=move || (run_selected.get().as_ref() == Some(&pressed_id)).to_string()
                                on:click=move |_| run_selected.set(Some(select_id.clone()))
                            >
                                {label}
                            </button>
                            <Show when=move || openable>
                                <button
                                    type="button"
                                    class="run-open-terminal"
                                    aria-label=open_label.clone()
                                    on:click={
                                        let run = r.clone();
                                        move |_| {
                                            run_selected.set(Some(run.id.clone()));
                                            open_run(ctx, &run);
                                        }
                                    }
                                >
                                    "Open in terminal"
                                </button>
                            </Show>
                        </li>
                    }
                }
            />
        </ul>
    }
}

/// Header of the selected run (status, elapsed time, exit code) with the actions that open its output in a terminal tab
/// or attach selected text. The output itself is shown by the terminal tab, never here.
#[component]
pub fn RunView(ctx: Ctx, run_id: Signal<Option<ScriptRunId>>) -> impl IntoView {
    // Ticks each second so the elapsed time of a running run advances.
    let tick = RwSignal::new(0u64);
    if let Ok(handle) = set_interval_with_handle(move || tick.update(|t| *t += 1), Duration::from_secs(1)) {
        on_cleanup(move || handle.clear());
    }

    let run = move || {
        let id = run_id.get()?;
        ctx.state.with(|s| s.runs.iter().find(|r| r.id == id).cloned())
    };
    let header = move || {
        let _ = tick.get();
        run().map(|r| run_header(&r, now_ms()))
    };
    let openable = move || run().is_some_and(|r| can_open_in_terminal(&r));

    view! {
        <section class="run-view" aria-label="Run output">
            <Show
                when=move || header().is_some()
                fallback=|| view! { <p class="muted empty">"Select a run to see its status."</p> }
            >
                <header class="run-header">
                    <p class="run-status">
                        {move || header().map_or_else(String::new, |h| h.status)}
                    </p>
                    <p class="visually-hidden" role="status" aria-live="polite">
                        {move || header().map_or_else(String::new, |h| format!("{}, {}", h.status, h.exit))}
                    </p>
                    <p class="run-elapsed">
                        "Elapsed "
                        {move || header().map_or_else(String::new, |h| h.elapsed)}
                    </p>
                    <p class="run-exit">{move || header().map_or_else(String::new, |h| h.exit)}</p>
                    <Show when=openable>
                        <button
                            type="button"
                            class="run-open-terminal"
                            on:click=move |_| {
                                if let Some(r) = run() {
                                    open_run(ctx, &r);
                                }
                            }
                        >
                            "Open in terminal"
                        </button>
                    </Show>
                    <button
                        type="button"
                        class="attach-selection"
                        on:click=move |_| {
                            if let Err(message) = act_projects::attach_selection(ctx) {
                                ctx.error.set(Some(message));
                            }
                        }
                    >
                        "Attach selection to next prompt"
                    </button>
                </header>
            </Show>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dirigent_types::{ProjectId, ScriptId};

    fn out(text: &str, next: u64) -> RunOutput {
        RunOutput { text: text.to_owned(), next_offset: next }
    }

    fn run(status: ScriptRunStatus, ended: Option<i64>, exit: Option<i32>) -> ScriptRun {
        ScriptRun {
            id: ScriptRunId::new("r1"),
            project_id: ProjectId::new("p1"),
            script_id: ScriptId::new("s1"),
            name: "build".to_owned(),
            status,
            started_at_ms: 1_000,
            ended_at_ms: ended,
            exit_code: exit,
            output_len: 0,
            terminal_id: None,
        }
    }

    #[test]
    fn merge_appends_in_order() {
        let mut o = RunOutput::default();
        assert_eq!(merge_output(&mut o, 0, "ab"), Merge::Applied);
        assert_eq!(merge_output(&mut o, 2, "cd"), Merge::Applied);
        assert_eq!((o.text.as_str(), o.next_offset), ("abcd", 4));
    }

    #[test]
    fn merge_reports_a_gap_without_changing_output() {
        let mut o = out("ab", 2);
        assert_eq!(merge_output(&mut o, 5, "xy"), Merge::Gap);
        assert_eq!((o.text.as_str(), o.next_offset), ("ab", 2));
    }

    #[test]
    fn merge_ignores_duplicates_and_keeps_the_new_tail_of_overlaps() {
        let mut o = out("abcd", 4);
        assert_eq!(merge_output(&mut o, 1, "bc"), Merge::Duplicate);
        assert_eq!(merge_output(&mut o, 2, "cdef"), Merge::Applied);
        assert_eq!((o.text.as_str(), o.next_offset), ("abcdef", 6));
    }

    #[test]
    fn merge_accepts_a_truncated_start_only_for_an_empty_output() {
        let mut o = RunOutput::default();
        assert_eq!(merge_output(&mut o, 100, "tail"), Merge::Applied);
        assert_eq!((o.text.as_str(), o.next_offset), ("tail", 104));
        let mut held = out("ab", 2);
        assert_eq!(merge_output(&mut held, 100, "tail"), Merge::Gap);
    }

    #[test]
    fn merge_refuses_an_overlap_that_splits_a_character() {
        let mut o = out("ab", 2);
        assert_eq!(merge_output(&mut o, 0, "xé"), Merge::Gap);
    }

    #[test]
    fn header_formats_status_elapsed_and_exit() {
        let done = run_header(&run(ScriptRunStatus::Succeeded, Some(66_000), Some(0)), 0);
        assert_eq!(
            done,
            RunHeader { status: "Succeeded".into(), elapsed: "1:05".into(), exit: "exit 0".into() }
        );
        let live = run_header(&run(ScriptRunStatus::Running, None, None), 3_601_000);
        assert_eq!(live.status, "Running");
        assert_eq!(live.elapsed, "1:00:00");
        assert_eq!(live.exit, "no exit code");
        assert_eq!(run_header(&run(ScriptRunStatus::Stopped, Some(0), None), 0).status, "Stopped");
    }

    #[test]
    fn only_a_run_with_a_terminal_opens_in_one() {
        let mut r = run(ScriptRunStatus::Running, None, None);
        assert!(!can_open_in_terminal(&r), "no terminal id, no tab");
        r.terminal_id = Some(dirigent_types::TerminalId::new("t1"));
        assert!(can_open_in_terminal(&r));
    }

    #[test]
    fn entry_label_names_the_script_status_and_exit() {
        let r = run(ScriptRunStatus::Failed, Some(2_000), Some(3));
        assert_eq!(run_entry_label(&r), "build: Failed, exit 3");
    }
}
