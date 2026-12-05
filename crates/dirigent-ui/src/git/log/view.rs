//! Components of the Log tab: filters, the windowed commit list, the commit's files with a read-only diff, and the
//! reset menu. Every action goes through the async functions of `log.rs`.

use dirigent_protocol::api::ResetMode;
use dirigent_types::{CommitInfo, FileDiff};
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;

use super::vm::{self, RefKind};
use super::{LogState, PendingReset, load_page, preview_reset, run_reset, select_commit, show_file};
use crate::app::Ctx;
use crate::git::confirm::ConfirmDialog;
use crate::git::diff_view::DiffView;

/// Log tab: filters, the commit list, the selected commit's files and diff, and the reset menu.
#[component]
pub fn LogTab(ctx: Ctx) -> impl IntoView {
    // `DiffView` reads `Ctx` from context and nothing else provides it, so the tab provides it for its children.
    provide_context(ctx);
    let state = LogState::new();
    // First page on mount and whenever the repository changes.
    let repo = Memo::new(move |_| ctx.state.with(|s| s.git.repo.clone()));
    Effect::new(move |_| {
        if repo.get().is_some() {
            spawn_local(load_page(ctx, state, false));
        }
    });
    view! {
        <section class="git-log" aria-label="Commit log">
            <Filters ctx=ctx state=state />
            <CommitList ctx=ctx state=state />
            <Show when=move || state.error.with(Option::is_some)>
                <p class="composer-error" role="alert">
                    {move || state.error.get().unwrap_or_default()}
                </p>
            </Show>
            <Show when=move || state.selected.with(Option::is_some)>
                <CommitDetail ctx=ctx state=state />
            </Show>
            <Show when=move || state.reset.with(Option::is_some)>
                <ResetDialog ctx=ctx state=state />
            </Show>
        </section>
    }
}

/// Author and path filter inputs. Each edit restarts a 300 ms timer; the list reloads only when the timer ends with no
/// later edit.
#[component]
fn Filters(ctx: Ctx, state: LogState) -> impl IntoView {
    let edited = move || {
        let generation = state.generation.get_untracked() + 1;
        state.generation.set(generation);
        debounce(move || {
            if state.generation.get_untracked() == generation {
                spawn_local(load_page(ctx, state, false));
            }
        });
    };
    view! {
        <div class="git-log-filters">
            <label>
                <span>"Author"</span>
                <input
                    type="text"
                    prop:value=move || state.author.get()
                    on:input=move |ev| {
                        state.author.set(event_target_value(&ev));
                        edited();
                    }
                />
            </label>
            <label>
                <span>"Path"</span>
                <input
                    type="text"
                    prop:value=move || state.path.get()
                    on:input=move |ev| {
                        state.path.set(event_target_value(&ev));
                        edited();
                    }
                />
            </label>
        </div>
    }
}

/// Runs `action` after 300 ms in the browser. Native builds have no timer, so the action runs at once there.
fn debounce(action: impl Fn() + 'static) {
    #[cfg(target_arch = "wasm32")]
    leptos::prelude::set_timeout(action, std::time::Duration::from_millis(300));
    #[cfg(not(target_arch = "wasm32"))]
    action();
}

/// The windowed list of loaded commits, with "Load more" when the server reported more.
#[component]
fn CommitList(ctx: Ctx, state: LogState) -> impl IntoView {
    let scroll = RwSignal::new(0.0_f64);
    let viewport = RwSignal::new(vm::ROW_PX * 30.0);
    let rows = move || {
        let commits = state.commits.get();
        let (first, end) = vm::window(commits.len(), scroll.get(), viewport.get());
        #[allow(clippy::cast_precision_loss)] // row counts stay far below 2^53
        let (top, bottom) = (first as f64 * vm::ROW_PX, (commits.len() - end) as f64 * vm::ROW_PX);
        // The rows take their commit by value: the view must not borrow the list it was built from.
        let views = commits
            .into_iter()
            .skip(first)
            .take(end - first)
            .map(|c| commit_row(ctx, state, c))
            .collect_view();
        (top, bottom, views)
    };
    view! {
        <div
            class="git-log-scroll"
            role="region"
            aria-label="Commits"
            on:scroll=move |ev| {
                if let Some(el) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok()) {
                    scroll.set(f64::from(el.scroll_top()));
                    viewport.set(f64::from(el.client_height()));
                }
            }
        >
            {move || {
                let (top, bottom, views) = rows();
                view! {
                    <div class="git-log-spacer" style=format!("height:{top}px")></div>
                    <ul class="git-list">{views}</ul>
                    <div class="git-log-spacer" style=format!("height:{bottom}px")></div>
                }
            }}
        </div>
        <Show when=move || state.has_more.get()>
            <button
                type="button"
                class="git-button"
                on:click=move |_| {
                    spawn_local(load_page(ctx, state, true));
                }
            >
                "Load more"
            </button>
        </Show>
    }
}

/// One row: short oid, subject, author, relative time, ref chips and the merge/commit hint. The row is a button, so
/// the commit is reachable from the keyboard.
// Taken by value on purpose: the row must not borrow the list it came from (see `CommitList`).
#[allow(clippy::needless_pass_by_value)]
fn commit_row(ctx: Ctx, state: LogState, c: CommitInfo) -> impl IntoView {
    let rev = c.oid.clone();
    let when = vm::relative(c.time_s, now_s());
    let hint = vm::graph_hint(&c);
    let chips = vm::refs_label(&c.refs)
        .into_iter()
        .map(|chip| {
            let class = match chip.kind {
                RefKind::Branch => "ref-chip branch",
                RefKind::Tag => "ref-chip tag",
                RefKind::Head => "ref-chip head",
            };
            view! { <span class=class>{chip.text}</span> }
        })
        .collect_view();
    let oid = vm::short(&c.oid).to_owned();
    let subject = c.subject.clone();
    let author = c.author_name.clone();
    view! {
        <li class="git-log-row" style=format!("height:{}px", vm::ROW_PX)>
            <button
                type="button"
                class="git-log-pick"
                on:click=move |_| {
                    spawn_local(select_commit(ctx, state, rev.clone()));
                }
            >
                <code>{oid}</code>
                " "
                <span class="git-log-subject">{subject}</span>
                " "
                <span class="muted">{author}</span>
                " "
                <time class="muted">{when}</time>
                " "
                <span class="muted">{hint}</span>
                {chips}
            </button>
        </li>
    }
}

/// Current time in seconds since the Unix epoch.
fn now_s() -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        // Milliseconds since the epoch fit i64 for any date the UI shows; the floor keeps whole seconds.
        #[allow(clippy::cast_possible_truncation)]
        let seconds = (web_sys::js_sys::Date::now() / 1000.0).floor() as i64;
        seconds
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
    }
}

/// Files of the selected commit, the read-only diff of the clicked file, and the reset menu.
#[component]
fn CommitDetail(ctx: Ctx, state: LogState) -> impl IntoView {
    let rev = move || state.selected.get().unwrap_or_default();
    let files = move || {
        state.files.get().map(|list| {
            list.files
                .into_iter()
                .map(|entry| {
                    let path = entry.path.clone();
                    let rev = rev();
                    let label = format!("{} +{} -{}", entry.path, entry.additions, entry.deletions);
                    view! {
                        <li>
                            <button
                                type="button"
                                class="git-button"
                                on:click=move |_| {
                                    spawn_local(show_file(ctx, state, rev.clone(), path.clone()));
                                }
                            >
                                {label}
                            </button>
                        </li>
                    }
                })
                .collect_view()
        })
    };
    let diff = move || {
        state.diff.get().map(|file: FileDiff| {
            let mode = Signal::derive(move || ctx.state.with(|s| s.settings.git.view));
            view! { <DiffView file=Signal::derive(move || file.clone()) mode=mode actions=None /> }
        })
    };
    view! {
        <div class="git-log-detail">
            <h3>"Commit " <code>{move || vm::short(&rev()).to_owned()}</code></h3>
            <ul class="git-list">{files}</ul>
            {diff}
            <ResetMenu ctx=ctx state=state />
        </div>
    }
}

/// The "Reset to here…" entry: Soft, Mixed and Hard. Each mode asks the server for a preview first.
#[component]
fn ResetMenu(ctx: Ctx, state: LogState) -> impl IntoView {
    let modes = [(ResetMode::Soft, "Soft"), (ResetMode::Mixed, "Mixed"), (ResetMode::Hard, "Hard")];
    view! {
        <div class="git-log-reset" role="group" aria-label="Reset to here">
            <span>"Reset to here…"</span>
            {modes
                .into_iter()
                .map(|(mode, label)| {
                    view! {
                        <button
                            type="button"
                            class="git-button"
                            on:click=move |_| {
                                // Every mode goes through the dialog, so the user sees the commits that would leave.
                                if let (Some(rev), true) = (state.selected.get_untracked(), vm::needs_dialog(mode)) {
                                    spawn_local(preview_reset(ctx, state, rev, mode));
                                }
                            }
                        >
                            {label}
                        </button>
                    }
                })
                .collect_view()}
        </div>
    }
}

/// The confirmation dialog of a pending reset. Its confirm button is the only place `confirm: true` is sent.
#[component]
fn ResetDialog(ctx: Ctx, state: LogState) -> impl IntoView {
    let pending = move || state.reset.get();
    let title = move || match pending().map(|p| p.mode) {
        Some(ResetMode::Soft) => "Soft reset: commits leave the branch".to_owned(),
        Some(ResetMode::Mixed) => "Mixed reset: commits leave the branch".to_owned(),
        _ => "Hard reset: commits and changes are lost".to_owned(),
    };
    let items = move || pending().map_or_else(Vec::new, |p: PendingReset| p.items);
    view! {
        <ConfirmDialog
            title=title()
            items=items()
            confirm_label="Reset".to_owned()
            on_confirm=Callback::new(move |()| {
                if let Some(p) = state.reset.get_untracked() {
                    spawn_local(run_reset(ctx, state, p));
                }
            })
            on_cancel=Callback::new(move |()| state.reset.set(None))
        />
    }
}
