//! The task board page (P3, CO10): the columns, the project filter, the draft form and the per-state actions.
//! The logic lives in `state`, `card`, `draft` and `net` (tested natively, or compiled for wasm only); this file and
//! `draft_view` connect them to the DOM. Untrusted text (titles, prompts) reaches the DOM only as text nodes.
//! DOM parts were compiled for wasm32 and NOT executed (no browser on this host).

pub mod card;
pub mod draft;
pub mod draft_view;
pub mod net;
pub mod state;

use dirigent_types::TaskId;
use leptos::prelude::*;
use leptos::task::spawn_local;

use self::card::{TaskAction, card_view};
use self::draft_view::DraftPanel;
use self::state::{KeyGen, Row};
use crate::app::Ctx;

pub use self::state::apply;

/// Viewport height of the board, in CSS pixels.
const VIEWPORT_PX: f64 = 640.0;

/// Rows rendered beyond each edge of the viewport.
const OVERSCAN_ROWS: usize = 8;

/// Title of a column header.
const fn column_title(column: state::Column) -> &'static str {
    match column {
        state::Column::Draft => "Draft",
        state::Column::Queued => "Queued",
        state::Column::Running => "Running",
        state::Column::NeedsInput => "Needs input",
        state::Column::Review => "Review",
        state::Column::Done => "Done",
    }
}

/// Loads the tasks of every configured project into the board (one `GET /api/v1/tasks?project=` per project).
fn load(ctx: Ctx) {
    let projects = ctx.state.with_untracked(|s| {
        state::TaskBoardState::projects_to_load(&s.projects.iter().map(|p| p.id.clone()).collect::<Vec<_>>())
    });
    for project in projects {
        let project = project.clone();
        spawn_local(async move {
            match net::list_tasks(&project).await {
                Ok(tasks) => ctx.state.update(|s| s.tasks.replace_project(&project, tasks)),
                Err(err) => ctx.error.set(Some(err.message)),
            }
        });
    }
}

/// A key seed, random in the browser. The float is in [0, 1), so the scaled value fits a `u64`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // [0, 1) * 1e15 is a non-negative integer.
fn key_seed() -> u64 {
    (web_sys::js_sys::Math::random() * 1e15) as u64
}

/// Runs one action on a task. Diff shows the file count in `info`; approve and reject send one keyed request each.
fn run_action(
    ctx: Ctx,
    keys: StoredValue<KeyGen>,
    info: RwSignal<Option<String>>,
    task: TaskId,
    action: TaskAction,
) {
    let csrf = ctx.csrf.get_untracked();
    if action == TaskAction::Diff {
        spawn_local(async move {
            match net::load_diff(&task).await {
                Ok(diff) => {
                    info.set(Some(format!("{} files, +{} lines", diff.files.len(), diff.total_additions)));
                }
                Err(err) => ctx.error.set(Some(err.message)),
            }
        });
        return;
    }
    let key = keys.try_update_value(KeyGen::next_key).unwrap_or_default();
    spawn_local(async move {
        let result = match action {
            TaskAction::Run => net::run_task(&csrf, &key, &task).await.map(|_| ()),
            TaskAction::Approve => net::approve_task(&csrf, &key, &task).await.map(|_| ()),
            TaskAction::Reject => net::reject_task(&csrf, &key, &task).await,
            TaskAction::Release => net::release_task(&csrf, &key, &task).await,
            TaskAction::Diff | TaskAction::Answer => Ok(()),
        };
        if let Err(err) = result {
            ctx.error.set(Some(err.message));
        }
        load(ctx);
    });
}

/// The task board. Renders only the rows inside the viewport (windowing), so 1,000 tasks stay cheap.
#[component]
pub fn TasksPage(ctx: Ctx) -> impl IntoView {
    let keys = StoredValue::new(KeyGen::new(key_seed()));
    let scroll_top = RwSignal::new(0.0_f64);
    let info = RwSignal::new(None::<String>);
    // (Re)load whenever the configured projects change — the bootstrap may arrive after this page mounted,
    // and a project added later must join the board without a remount.
    let project_ids =
        Memo::new(move |_| ctx.state.with(|s| s.projects.iter().map(|p| p.id.clone()).collect::<Vec<_>>()));
    Effect::new(move |_| {
        let _ = project_ids.get();
        load(ctx);
    });
    let rows_view = move || {
        let (rows, window) = ctx.state.with(|s| s.tasks.window(scroll_top.get(), VIEWPORT_PX, OVERSCAN_ROWS));
        let top = window.top_pad;
        let bottom = window.bottom_pad;
        let items = rows
            .into_iter()
            .map(|row| match row {
                Row::Header(column, count) => {
                    view! { <h4 class="task-column">{column_title(column)} " (" {count} ")"</h4> }.into_any()
                }
                Row::Card(index) => {
                    let task = ctx.state.with(|s| s.tasks.tasks().get(index).cloned());
                    let Some(task) = task else { return ().into_any() };
                    let view_model = card_view(&task, None);
                    let id = task.id.clone();
                    let buttons = view_model
                        .actions
                        .iter()
                        // Answers are given in the question dialog (CO11), not on the card.
                        .filter(|action| **action != TaskAction::Answer)
                        .map(|&action| {
                            let id = id.clone();
                            let label = match action {
                                TaskAction::Run => "Run",
                                TaskAction::Diff => "Diff",
                                TaskAction::Approve => "Approve",
                                TaskAction::Reject => "Reject",
                                TaskAction::Answer => "Answer",
                                TaskAction::Release => "Release",
                            };
                            view! {
                                <button type="button" on:click=move |_| run_action(ctx, keys, info, id.clone(), action)>
                                    {label}
                                </button>
                            }
                        })
                        .collect_view();
                    view! {
                        <article class="task-card">
                            <p class="task-title">{view_model.title}</p>
                            <span class="badge">{view_model.state_label}</span>
                            <span class="muted">{view_model.budget}</span>
                            <div class="task-actions">{buttons}</div>
                        </article>
                    }
                    .into_any()
                }
            })
            .collect_view();
        view! {
            <div style=format!("height:{top}px") aria-hidden="true"></div>
            {items}
            <div style=format!("height:{bottom}px") aria-hidden="true"></div>
        }
    };
    view! {
        <section class="tasks" aria-labelledby="tasks-title">
            <h3 id="tasks-title">"Tasks"</h3>
            <DraftPanel ctx=ctx keys=keys />
            {move || {
                ctx.state.with(|s| {
                    state::TaskBoardState::empty_hint(s.projects.len(), s.tasks.tasks().len())
                        .map(|text| view! { <p class="muted" role="status">{text}</p> }.into_any())
                })
            }}
            {move || info.get().map(|text| view! { <p role="status">{text}</p> })}
            <div class="task-board"
                on:scroll=move |ev| {
                    let top = leptos::prelude::event_target::<web_sys::HtmlElement>(&ev).scroll_top();
                    scroll_top.set(f64::from(top));
                }
                style=format!("height:{VIEWPORT_PX}px;overflow-y:auto")>
                {rows_view}
            </div>
        </section>
    }
}
