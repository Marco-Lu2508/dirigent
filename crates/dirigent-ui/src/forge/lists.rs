//! Lists section of the forge pane: the repository picker, the project for new tasks, the state filter, the issue and pull
//! tables with their pagers, the checks under each pull request and the make-a-task button. Item text is rendered as text
//! nodes only. Each table is windowed: only the rows of its viewport (plus overscan) are rendered, between two spacer rows
//! that keep the full height of the page.

use dirigent_types::{ForgeId, ItemState, ProjectId};
use leptos::prelude::*;

use super::logic::{Pager, StateFilter, window};
use super::select::{scroll_px, selected_project, should_update};
use super::state::RepoSelection;
use super::{load_checks, select_repo};
use crate::app::Ctx;
use crate::forge::to_task::{make_task_from_issue, make_task_from_pull};

/// Row height of a list row, in pixels, used by the virtual window.
const ROW_PX: usize = 32;
/// Height of the virtualised list viewport, in pixels.
const VIEWPORT_PX: usize = 480;

/// The text of an item state, shown in the table.
fn state_text(state: ItemState) -> &'static str {
    match state {
        ItemState::Open => "open",
        ItemState::Closed => "closed",
        ItemState::Merged => "merged",
    }
}

/// Rows of the page that are rendered at `scroll` pixels, as absolute bounds `first..end`.
fn rendered(total: usize, pager: Pager, scroll: usize) -> (usize, usize) {
    let (start, end) = pager.bounds(total);
    let w = window(end - start, scroll, ROW_PX, VIEWPORT_PX);
    (start + w.first, start + w.end)
}

/// Height of a spacer row that stands in for `rows` rows that are not rendered.
fn spacer_style(rows: usize) -> String {
    format!("height: {}px", rows * ROW_PX)
}

/// Stores the scroll offset of a table container when it moved by at least one row.
fn on_scroll(scroll: RwSignal<usize>) -> impl Fn(leptos::ev::Event) + 'static {
    move |ev| {
        let top = scroll_px(f64::from(event_target::<web_sys::HtmlElement>(&ev).scroll_top()));
        if should_update(scroll.get_untracked(), top) {
            scroll.set(top);
        }
    }
}

/// Previous and next buttons of a list, with the page number as text. `issues` picks the list.
#[component]
fn PagerControls(ctx: Ctx, issues: bool) -> impl IntoView {
    let total = move || {
        ctx.state
            .with(|s| if issues { s.forge.visible_issues().len() } else { s.forge.visible_pulls().len() })
    };
    let step = move |forward: bool| {
        ctx.state.update(|s| {
            let n = if issues { s.forge.visible_issues().len() } else { s.forge.visible_pulls().len() };
            let pager = if issues { &mut s.forge.issue_pager } else { &mut s.forge.pull_pager };
            if forward {
                pager.next(n);
            } else {
                pager.prev();
            }
        });
    };
    view! {
        <div class="forge-pager">
            <button type="button" on:click=move |_| step(false)>"Previous"</button>
            <span>{move || {
                let page = ctx.state.with(|s| if issues { s.forge.issue_pager.page() } else { s.forge.pull_pager.page() });
                format!("{} / {}", page + 1, Pager::page_count(total()))
            }}</span>
            <button type="button" on:click=move |_| step(true)>"Next"</button>
        </div>
    }
}

/// The lists section: repository picker, project for new tasks, filter, the issue and pull tables.
#[component]
pub fn ListsSection(ctx: Ctx) -> impl IntoView {
    let forge_id = RwSignal::new(String::new());
    let owner = RwSignal::new(String::new());
    let repo = RwSignal::new(String::new());
    let issue_scroll = RwSignal::new(0usize);
    let pull_scroll = RwSignal::new(0usize);
    let open_repo = move |_| {
        let Ok(forge) = ForgeId::parse(&forge_id.get_untracked()) else { return };
        select_repo(ctx, RepoSelection { forge, owner: owner.get_untracked(), repo: repo.get_untracked() });
    };
    view! {
        <div class="forge-lists">
            {move || (!ctx.state.with(|s| s.forge.has_accounts())).then(|| view! {
                <p class="settings-note">"Add a forge account above to list its issues and pulls."</p>
            })}
            <div class="forge-repo">
                <label>"Forge"
                    <select on:change=move |ev| forge_id.set(event_target_value(&ev))>
                        {move || ctx.state.with(|s| s.forge.accounts.iter().map(|a| a.id.to_string()).collect::<Vec<_>>())
                            .into_iter().map(|id| view! { <option value=id.clone()>{id.clone()}</option> }).collect_view()}
                    </select>
                </label>
                <label>"Owner" <input type="text" prop:value=move || owner.get()
                    on:input=move |ev| owner.set(event_target_value(&ev)) /></label>
                <label>"Repository" <input type="text" prop:value=move || repo.get()
                    on:input=move |ev| repo.set(event_target_value(&ev)) /></label>
                <button type="button" on:click=open_repo>"Open"</button>
            </div>
            <ProjectPicker ctx=ctx />
            <div class="forge-filter" role="group" aria-label="State">
                {[StateFilter::Open, StateFilter::Closed, StateFilter::All].into_iter().map(|filter| {
                    let label = match filter { StateFilter::Open => "Open", StateFilter::Closed => "Closed", StateFilter::All => "All" };
                    view! {
                        <button type="button" aria-pressed=move || {
                            (ctx.state.with(|s| s.forge.filter) == filter).to_string()
                        } on:click=move |_| ctx.state.update(|s| s.forge.set_filter(filter))>{label}</button>
                    }
                }).collect_view()}
            </div>
            <IssueTable ctx=ctx scroll=issue_scroll />
            <PullTable ctx=ctx scroll=pull_scroll />
        </div>
    }
}

/// The project "Create task" uses: a `<select>` of the configured projects, the first one by default.
#[component]
fn ProjectPicker(ctx: Ctx) -> impl IntoView {
    let ids = move || ctx.state.with(|s| s.projects.iter().map(|p| p.id.clone()).collect::<Vec<ProjectId>>());
    let chosen = move || ctx.state.with(|s| s.forge.task_project.clone());
    view! {
        <label class="forge-project">"Project for new tasks"
            <select on:change=move |ev| {
                let id = ProjectId::new(event_target_value(&ev));
                ctx.state.update(|s| s.forge.task_project = Some(id));
            }>
                {move || {
                    let all = ids();
                    let current = selected_project(&all, chosen().as_ref());
                    all.into_iter().map(|id| {
                        let selected = current.as_ref() == Some(&id);
                        let text = id.as_str().to_owned();
                        let value = text.clone();
                        view! { <option value=value selected=selected>{text}</option> }
                    }).collect_view()
                }}
            </select>
        </label>
    }
}

/// The issue table: one page, windowed to its scroll container. `scroll` is that container's offset.
#[component]
fn IssueTable(ctx: Ctx, scroll: RwSignal<usize>) -> impl IntoView {
    view! {
        <div class="forge-scroll" on:scroll=on_scroll(scroll)>
            <table class="forge-issues">
                <caption>"Issues"</caption>
                <tbody>
                    {move || {
                        let (all, pager) = ctx.state.with(|s| {
                            (s.forge.visible_issues().into_iter().cloned().collect::<Vec<_>>(), s.forge.issue_pager)
                        });
                        let (first, end) = rendered(all.len(), pager, scroll.get());
                        let rows = all[first..end].iter().map(|issue| {
                            let number = issue.number;
                            view! {
                                <tr>
                                    <td><a href=issue.url.clone() rel="noopener noreferrer">{format!("#{}", issue.number)}</a></td>
                                    <td>{issue.title.clone()}</td>
                                    <td>{state_text(issue.state)}</td>
                                    <td>{issue.author.clone()}</td>
                                    <td>{issue.labels.join(", ")}</td>
                                    <td><button type="button" on:click=move |_| make_task_from_issue(ctx, number)>"Create task"</button></td>
                                </tr>
                            }
                        }).collect_view();
                        view! {
                            <tr class="forge-spacer" style=spacer_style(first)></tr>
                            {rows}
                            <tr class="forge-spacer" style=spacer_style(all.len() - end)></tr>
                        }
                    }}
                </tbody>
            </table>
        </div>
        <PagerControls ctx=ctx issues=true />
    }
}

/// The pull table: one page, windowed to its scroll container. Each row has its checks, merge and task buttons.
#[component]
fn PullTable(ctx: Ctx, scroll: RwSignal<usize>) -> impl IntoView {
    view! {
        <div class="forge-scroll" on:scroll=on_scroll(scroll)>
            <table class="forge-pulls">
                <caption>"Pull requests"</caption>
                <tbody>
                    {move || {
                        let (all, pager) = ctx.state.with(|s| {
                            (s.forge.visible_pulls().into_iter().cloned().collect::<Vec<_>>(), s.forge.pull_pager)
                        });
                        let (first, end) = rendered(all.len(), pager, scroll.get());
                        let rows = all[first..end].iter().map(|pull| {
                            let number = pull.number;
                            let title = pull.title.clone();
                            view! {
                                <tr>
                                    <td><a href=pull.url.clone() rel="noopener noreferrer">{format!("#{}", pull.number)}</a></td>
                                    <td>{pull.title.clone()}</td>
                                    <td>{state_text(pull.state)}</td>
                                    <td>{pull.author.clone()}</td>
                                    <td><button type="button" on:click=move |_| load_checks(ctx, number)>"Checks"</button></td>
                                    <td><button type="button" on:click=move |_| make_task_from_pull(ctx, number)>"Create task"</button></td>
                                    <td><button type="button" on:click=move |_| {
                                        let title = title.clone();
                                        ctx.state.update(|s| {
                                            s.forge.open_merge(number, title);
                                        });
                                    }>"Merge"</button></td>
                                </tr>
                            }
                        }).collect_view();
                        view! {
                            <tr class="forge-spacer" style=spacer_style(first)></tr>
                            {rows}
                            <tr class="forge-spacer" style=spacer_style(all.len() - end)></tr>
                        }
                    }}
                </tbody>
            </table>
        </div>
        <PagerControls ctx=ctx issues=false />
    }
}
