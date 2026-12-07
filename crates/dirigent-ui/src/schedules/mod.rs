//! The schedules screen (P3 CS13a): one merged list of automations, Hermes cron jobs and Prime heartbeats, with a source
//! badge, the next fire in the Automation's zone, pause/resume and run-now. Pure view logic lives in `logic`, the form
//! in `automation_form`, the run history in `runs`, and the IANA zone list in `zones`.

pub mod automation_form;
pub mod logic;
pub mod runs;
pub mod zones;

use dirigent_protocol::api::ScheduleListResponse;
use dirigent_protocol::routes;
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api::post_empty;
use crate::app::Ctx;
use automation_form::{AutomationForm, PreviewState};
use dirigent_types::AgentBinding;
use logic::{FormDraft, badge, row_view, sort_rows, source_error_banner};
use runs::RunHistory;

/// Loads the merged schedule list. Source errors are shown as banners; the other rows stay visible.
pub fn load(list: RwSignal<Option<ScheduleListResponse>>) {
    spawn_local(async move {
        let response = gloo_net::http::Request::get(routes::SCHEDULES)
            .credentials(web_sys::RequestCredentials::Include)
            .send()
            .await;
        let Ok(response) = response else { return };
        let Ok(mut body) = response.json::<ScheduleListResponse>().await else { return };
        sort_rows(&mut body.rows);
        list.set(Some(body));
    });
}

/// Sends a pause, resume or run-now request for one automation, then reloads the list.
pub fn act(ctx: Ctx, id: &str, action: &'static str, list: RwSignal<Option<ScheduleListResponse>>) {
    let path = match action {
        "pause" => routes::AUTOMATION_PAUSE,
        "resume" => routes::AUTOMATION_RESUME,
        _ => routes::AUTOMATION_RUN,
    }
    .replace("{id}", &automation_form::encode_query(id));
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        let _ = post_empty(&path, Some(csrf.as_str()), &serde_json::json!({})).await;
        load(list);
    });
}

/// The merged schedules table. The source badge and the paused marker are text; the list is a `<table>`.
#[component]
pub fn SchedulesPanel(ctx: Ctx) -> impl IntoView {
    let list = RwSignal::new(None::<ScheduleListResponse>);
    let selected = RwSignal::new(None::<String>);
    let preview = RwSignal::new(PreviewState::default());
    let draft = RwSignal::new(FormDraft {
        id: None,
        name: String::new(),
        prompt: String::new(),
        agent: AgentBinding::default(),
        cwd: String::new(),
        zone: "UTC".to_owned(),
        cron: String::new(),
        enabled: true,
    });
    load(list);
    view! {
        <section class="schedules" aria-labelledby="schedules-title">
            <h2 id="schedules-title">"Schedules"</h2>
            {move || list.get().map(|body| {
                let banners = body.errors.iter().map(|e| {
                    view! { <p role="alert">{source_error_banner(e.source)}</p> }
                }).collect_view();
                view! {
                    {banners}
                    <table>
                        <thead><tr>
                            <th scope="col">"Source"</th>
                            <th scope="col">"Name"</th>
                            <th scope="col">"Schedule"</th>
                            <th scope="col">"Next run"</th>
                            <th scope="col">"Status"</th>
                            <th scope="col">"Actions"</th>
                        </tr></thead>
                        <tbody>
                            {body.rows.iter().map(|row| {
                                let view = row_view(row);
                                let id = row.id.clone();
                                let is_automation = row.source == dirigent_types::ScheduleSource::Automation;
                                let toggle = if row.paused { "resume" } else { "pause" };
                                let id_toggle = id.clone();
                                let id_run = id.clone();
                                let id_hist = id.clone();
                                view! {
                                    <tr>
                                        <td><span class="badge">{badge(row.source)}</span></td>
                                        <td>{view.label}</td>
                                        <td>{view.schedule}</td>
                                        <td>{view.next_run}</td>
                                        <td>{view.status.unwrap_or("")}</td>
                                        <td>
                                            <Show when=move || is_automation>
                                                <button type="button" on:click={
                                                    let target = id_hist.clone();
                                                    move |_| selected.set(Some(target.clone()))
                                                }>
                                                    "Run history"
                                                </button>
                                                <button type="button" on:click={
                                                    let target = id_toggle.clone();
                                                    move |_| act(ctx, &target, toggle, list)
                                                }>
                                                    {if toggle == "pause" { "Pause" } else { "Resume" }}
                                                </button>
                                                <button type="button" on:click={
                                                    let target = id_run.clone();
                                                    move |_| act(ctx, &target, "run", list)
                                                }>
                                                    "Run now"
                                                </button>
                                            </Show>
                                        </td>
                                    </tr>
                                }
                            }).collect_view()}
                        </tbody>
                    </table>
                }
            })}
            <AutomationForm ctx=ctx draft=draft preview=preview />
            {move || selected.get().map(|id| view! { <RunHistory automation_id=id /> })}
        </section>
    }
}
