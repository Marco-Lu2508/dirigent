//! Run history of one automation (P3 CS13a): the rows with their state chips and the cursor paging. The rows and the chip
//! text are pure; the component only compiles for the browser.

use dirigent_protocol::api::{AutomationRun, AutomationRunsResponse};
use dirigent_protocol::routes;
use leptos::prelude::*;

use super::logic::run_chip;

/// One run as shown in the history table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunView {
    /// Chip text: `running`, `succeeded`, `failed`, `interrupted` or `skipped`.
    pub chip: &'static str,
    /// The scheduled instant the run belongs to (RFC 3339 UTC).
    pub fire_at: String,
    /// Error text of a failed run, when there is one.
    pub error: Option<String>,
}

/// Builds the view of one run.
#[must_use]
pub fn run_view(run: &AutomationRun) -> RunView {
    RunView { chip: run_chip(run.state), fire_at: run.fire_at_utc.clone(), error: run.error.clone() }
}

/// URL of one page of run history. `cursor` is the fire instant in Unix milliseconds of the page before, or `None`
/// for the first page.
#[must_use]
pub fn runs_url(automation_id: &str, cursor: Option<i64>) -> String {
    let base = routes::AUTOMATION_RUNS.replace("{id}", &super::automation_form::encode_query(automation_id));
    match cursor {
        Some(c) => format!("{base}?cursor={c}"),
        None => base,
    }
}

/// Paging state of a run history: the rows shown so far and the cursor of the next page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunsPage {
    /// Rows shown so far, newest first.
    pub rows: Vec<RunView>,
    /// Cursor of the next page; `None` when the history is exhausted.
    pub next: Option<i64>,
}

impl RunsPage {
    /// Appends one server page to the rows shown.
    pub fn append(&mut self, response: &AutomationRunsResponse) {
        self.rows.extend(response.items.iter().map(run_view));
        self.next = response.next_cursor;
    }
}

/// The run history table. Every cell is text; the state is shown as a chip with text.
// Leptos component props are passed by value; the id is only read, never consumed.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn RunHistory(automation_id: String) -> impl IntoView {
    let page = RwSignal::new(RunsPage::default());
    let load = {
        let automation_id = automation_id.clone();
        move |cursor: Option<i64>| {
            let url = runs_url(&automation_id, cursor);
            leptos::task::spawn_local(async move {
                let response = gloo_net::http::Request::get(&url)
                    .credentials(web_sys::RequestCredentials::Include)
                    .send()
                    .await;
                let Ok(response) = response else { return };
                let Ok(body) = response.json::<AutomationRunsResponse>().await else { return };
                page.update(|p| p.append(&body));
            });
        }
    };
    load(None);
    view! {
        <section aria-label="Run history">
            <table>
                <thead><tr><th scope="col">"Fire time"</th><th scope="col">"State"</th><th scope="col">"Error"</th></tr></thead>
                <tbody>
                    {move || page.get().rows.into_iter().map(|row| view! {
                        <tr>
                            <td>{row.fire_at}</td>
                            <td><span class="chip">{row.chip}</span></td>
                            <td>{row.error.unwrap_or_default()}</td>
                        </tr>
                    }).collect_view()}
                </tbody>
            </table>
            <button type="button" disabled=move || page.with(|p| p.next.is_none())
                on:click=move |_| load(page.with_untracked(|p| p.next))>
                "Load more runs"
            </button>
        </section>
    }
}
