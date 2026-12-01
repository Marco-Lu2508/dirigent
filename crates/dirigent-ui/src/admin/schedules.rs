//! The schedules page: the agent's scheduled jobs as a table, a form to create or edit one, pause, resume, run now and
//! delete, and the run list of a selected job.
//!
//! The view models (status labels, form validation, action requests) are pure and tested natively; the component only
//! wires signals to the `admin/schedule*` routes.

use dirigent_protocol::api::{
    Ack, AdminRef, ScheduleActionRequest, ScheduleRunsRequest, ScheduleRunsResponse, ScheduleSaveRequest,
    SchedulesResponse,
};
use dirigent_protocol::routes::{
    ADMIN_SCHEDULE_ACTION, ADMIN_SCHEDULE_RUNS, ADMIN_SCHEDULE_SAVE, ADMIN_SCHEDULES,
};
use dirigent_types::{
    AgentId, ScheduleAction, ScheduleDelivery, ScheduleDraft, ScheduleRun, ScheduleRunStatus, ScheduleStatus,
    ScheduledJob,
};
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::{error_text, send};
use crate::app::Ctx;

/// Label of a job's state.
#[must_use]
pub fn status_label(status: ScheduleStatus) -> &'static str {
    match status {
        ScheduleStatus::Active => "Active",
        ScheduleStatus::Paused => "Paused",
        ScheduleStatus::Completed => "Completed",
        ScheduleStatus::Cancelled => "Cancelled",
        ScheduleStatus::Other => "Unknown",
    }
}

/// The actions the table offers for a job, in button order. A cancelled or completed job can only be deleted.
#[must_use]
pub fn actions_for(status: ScheduleStatus) -> Vec<ScheduleAction> {
    match status {
        ScheduleStatus::Active => {
            vec![ScheduleAction::Pause, ScheduleAction::RunNow, ScheduleAction::Stop, ScheduleAction::Delete]
        }
        ScheduleStatus::Paused => {
            vec![ScheduleAction::Resume, ScheduleAction::RunNow, ScheduleAction::Stop, ScheduleAction::Delete]
        }
        ScheduleStatus::Completed | ScheduleStatus::Cancelled | ScheduleStatus::Other => {
            vec![ScheduleAction::Delete]
        }
    }
}

/// Label of an action button.
#[must_use]
pub fn action_label(action: ScheduleAction) -> &'static str {
    match action {
        ScheduleAction::Pause => "Pause",
        ScheduleAction::Resume => "Resume",
        ScheduleAction::RunNow => "Run now",
        ScheduleAction::Stop => "Stop",
        ScheduleAction::Delete => "Delete",
    }
}

/// Label of a run's state.
#[must_use]
pub fn run_label(status: ScheduleRunStatus) -> &'static str {
    match status {
        ScheduleRunStatus::Running => "Running",
        ScheduleRunStatus::Succeeded => "Succeeded",
        ScheduleRunStatus::Failed => "Failed",
        ScheduleRunStatus::Cancelled => "Cancelled",
        ScheduleRunStatus::Other => "Unknown",
    }
}

/// The text of the form, before it is checked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Form {
    /// Job to update; empty creates one.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Schedule as the agent accepts it, for example `every 30m` or a cron expression.
    pub schedule: String,
    /// The prompt the job sends.
    pub prompt: String,
}

/// Checks the form and builds the save request.
///
/// # Errors
///
/// Returns a message for the user when the schedule or the prompt is blank.
pub fn save_request(agent: &AgentId, form: &Form) -> Result<ScheduleSaveRequest, String> {
    let schedule = form.schedule.trim();
    if schedule.is_empty() {
        return Err("Enter a schedule, for example every 30m.".to_owned());
    }
    if form.prompt.trim().is_empty() {
        return Err("Enter the prompt the job sends.".to_owned());
    }
    let id = form.id.trim();
    let name = form.name.trim();
    Ok(ScheduleSaveRequest {
        agent_id: agent.clone(),
        profile: None,
        job: ScheduleDraft {
            id: (!id.is_empty()).then(|| id.to_owned()),
            name: (!name.is_empty()).then(|| name.to_owned()),
            schedule: schedule.to_owned(),
            prompt: form.prompt.clone(),
            delivery: Some(ScheduleDelivery::NewSession),
        },
    })
}

/// The request for `action` on `job`. The owner is sent for agents that need it (Prime heartbeats).
#[must_use]
pub fn action_request(agent: &AgentId, job: &ScheduledJob, action: ScheduleAction) -> ScheduleActionRequest {
    ScheduleActionRequest {
        agent_id: agent.clone(),
        profile: None,
        job_id: job.id.clone(),
        owner: job.owner.clone(),
        action,
    }
}

/// The request for the run list of `job`.
#[must_use]
pub fn runs_request(agent: &AgentId, job_id: &str) -> ScheduleRunsRequest {
    ScheduleRunsRequest { agent_id: agent.clone(), profile: None, job_id: job_id.to_owned() }
}

/// Text of one run line: its state and how long it ran, `Succeeded · 2 min`.
#[must_use]
pub fn run_line(run: &ScheduleRun) -> String {
    let label = run_label(run.status);
    match run.ended_at_ms {
        Some(end) if end >= run.started_at_ms => {
            let minutes = (end - run.started_at_ms) / 60_000;
            if minutes == 0 {
                format!("{label} · under a minute")
            } else {
                format!("{label} · {minutes} min")
            }
        }
        _ => label.to_owned(),
    }
}

/// The page's list request.
#[must_use]
pub fn list_request(agent: &AgentId) -> AdminRef {
    AdminRef { agent_id: agent.clone(), profile: None }
}

/// Schedules page: the job table, the form and the run list of the selected job.
// Leptos component props must be owned values, so the by-value `agent` is intentional.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn SchedulesPage(ctx: Ctx, agent: AgentId) -> impl IntoView {
    let jobs = RwSignal::new(Vec::<ScheduledJob>::new());
    let runs = RwSignal::new(Vec::<ScheduleRun>::new());
    let selected = RwSignal::new(None::<String>);
    let form = RwSignal::new(Form::default());
    let error = RwSignal::new(None::<String>);

    let agent_list = agent.clone();
    spawn_local(async move {
        match send::<_, SchedulesResponse>(ctx, ADMIN_SCHEDULES, &list_request(&agent_list)).await {
            Ok(response) => jobs.set(response.jobs),
            Err(err) => error.set(Some(error_text(&err))),
        }
    });

    let show_runs = {
        let agent = agent.clone();
        move |job_id: String| {
            let agent = agent.clone();
            selected.set(Some(job_id.clone()));
            spawn_local(async move {
                match send::<_, ScheduleRunsResponse>(
                    ctx,
                    ADMIN_SCHEDULE_RUNS,
                    &runs_request(&agent, &job_id),
                )
                .await
                {
                    Ok(response) => runs.set(response.runs),
                    Err(err) => error.set(Some(error_text(&err))),
                }
            });
        }
    };

    let act = {
        let agent = agent.clone();
        move |job: ScheduledJob, action: ScheduleAction| {
            let agent = agent.clone();
            spawn_local(async move {
                let request = action_request(&agent, &job, action);
                match send::<_, Ack>(ctx, ADMIN_SCHEDULE_ACTION, &request).await {
                    Ok(_) => match send::<_, SchedulesResponse>(ctx, ADMIN_SCHEDULES, &list_request(&agent))
                        .await
                    {
                        Ok(response) => jobs.set(response.jobs),
                        Err(err) => error.set(Some(error_text(&err))),
                    },
                    Err(err) => error.set(Some(error_text(&err))),
                }
            });
        }
    };

    let submit = {
        let agent = agent.clone();
        move |()| {
            let current = form.get_untracked();
            let request = match save_request(&agent, &current) {
                Ok(request) => request,
                Err(message) => {
                    error.set(Some(message));
                    return;
                }
            };
            let agent = agent.clone();
            spawn_local(async move {
                match send::<_, dirigent_types::ScheduledJob>(ctx, ADMIN_SCHEDULE_SAVE, &request).await {
                    Ok(_) => {
                        form.set(Form::default());
                        error.set(None);
                        if let Ok(response) =
                            send::<_, SchedulesResponse>(ctx, ADMIN_SCHEDULES, &list_request(&agent)).await
                        {
                            jobs.set(response.jobs);
                        }
                    }
                    Err(err) => error.set(Some(error_text(&err))),
                }
            });
        }
    };

    view! {
        <div class="admin-schedules">
            {move || error.get().map(|message| view! { <p class="admin-error" role="alert">{message}</p> })}
            <table class="admin-table">
                <caption>"Scheduled jobs"</caption>
                <thead>
                    <tr><th>"Name"</th><th>"Schedule"</th><th>"State"</th><th>"Next run"</th><th>"Actions"</th></tr>
                </thead>
                <tbody>
                    {move || {
                        jobs.get()
                            .into_iter()
                            .map(|job| {
                                let act = act.clone();
                                let state = status_label(job.status);
                                let name = job.name.clone().unwrap_or_else(|| job.id.clone());
                                let job_id = job.id.clone();
                                let buttons = actions_for(job.status)
                                    .into_iter()
                                    .map(|action| {
                                        let act = act.clone();
                                        let job = job.clone();
                                        view! {
                                            <button on:click=move |_| act(job.clone(), action)>
                                                {action_label(action)}
                                            </button>
                                        }
                                    })
                                    .collect_view();
                                let show = show_runs.clone();
                                view! {
                                    <tr>
                                        <td>
                                            <button on:click=move |_| show(job_id.clone())>{name}</button>
                                        </td>
                                        <td>{job.schedule.clone()}</td>
                                        <td>{state}</td>
                                        <td>{job.next_run_at_ms.map_or_else(|| "—".to_owned(), |ms| ms.to_string())}</td>
                                        <td>{buttons}</td>
                                    </tr>
                                }
                            })
                            .collect_view()
                    }}
                </tbody>
            </table>
            <form class="admin-job-form" on:submit={
                let submit = submit.clone();
                move |ev| {
                    ev.prevent_default();
                    submit(());
                }
            }>
                <label>"Name " <input type="text" prop:value=move || form.get().name
                    on:input=move |ev| form.update(|f| f.name = event_target_value(&ev)) /></label>
                <label>"Schedule " <input type="text" prop:value=move || form.get().schedule
                    on:input=move |ev| form.update(|f| f.schedule = event_target_value(&ev)) /></label>
                <label>"Prompt " <textarea prop:value=move || form.get().prompt
                    on:input=move |ev| form.update(|f| f.prompt = event_target_value(&ev))></textarea></label>
                <button type="submit">"Create job"</button>
            </form>
            <ul class="admin-runs" aria-label="Runs">
                {move || {
                    runs.get()
                        .into_iter()
                        .map(|run| view! { <li>{run_line(&run)}</li> })
                        .collect_view()
                }}
            </ul>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: &str, status: ScheduleStatus) -> ScheduledJob {
        ScheduledJob {
            id: id.to_owned(),
            name: None,
            schedule: "every 30m".to_owned(),
            prompt: "check".to_owned(),
            status,
            delivery: None,
            owner: Some("s1".to_owned()),
            next_run_at_ms: None,
            last_run_at_ms: None,
            run_count: 0,
            last_error: None,
        }
    }

    #[test]
    fn active_jobs_offer_pause_and_paused_jobs_offer_resume() {
        assert!(actions_for(ScheduleStatus::Active).contains(&ScheduleAction::Pause));
        assert!(!actions_for(ScheduleStatus::Active).contains(&ScheduleAction::Resume));
        assert!(actions_for(ScheduleStatus::Paused).contains(&ScheduleAction::Resume));
        assert!(!actions_for(ScheduleStatus::Paused).contains(&ScheduleAction::Pause));
    }

    #[test]
    fn finished_jobs_only_offer_delete() {
        assert_eq!(actions_for(ScheduleStatus::Completed), vec![ScheduleAction::Delete]);
        assert_eq!(actions_for(ScheduleStatus::Cancelled), vec![ScheduleAction::Delete]);
    }

    #[test]
    fn save_needs_a_schedule_and_a_prompt() {
        let agent = AgentId::new("hermes");
        let mut form = Form { schedule: " ".into(), prompt: "p".into(), ..Form::default() };
        assert!(save_request(&agent, &form).is_err());
        form.schedule = "every 30m".into();
        form.prompt = "  ".into();
        assert!(save_request(&agent, &form).is_err());
    }

    #[test]
    fn save_builds_a_new_session_draft_and_keeps_the_id_only_for_updates() {
        let agent = AgentId::new("hermes");
        let form = Form { schedule: "every 30m".into(), prompt: "check".into(), ..Form::default() };
        let req = save_request(&agent, &form).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(req.job.id, None);
        assert_eq!(req.job.delivery, Some(ScheduleDelivery::NewSession));
        let update = Form { id: "j1".into(), ..form };
        let req = save_request(&agent, &update).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(req.job.id.as_deref(), Some("j1"));
    }

    #[test]
    fn action_request_carries_the_owner_for_prime_heartbeats() {
        let req = action_request(
            &AgentId::new("hermes"),
            &job("j1", ScheduleStatus::Active),
            ScheduleAction::Pause,
        );
        assert_eq!(req.job_id, "j1");
        assert_eq!(req.owner.as_deref(), Some("s1"));
        assert_eq!(req.action, ScheduleAction::Pause);
    }

    #[test]
    fn run_line_shows_the_state_and_the_duration() {
        let run = ScheduleRun {
            id: "r1".into(),
            job_id: "j1".into(),
            status: ScheduleRunStatus::Succeeded,
            started_at_ms: 1_000,
            ended_at_ms: Some(1_000 + 2 * 60_000),
            agent_session_id: None,
            error: None,
        };
        assert_eq!(run_line(&run), "Succeeded · 2 min");
        let short = ScheduleRun { ended_at_ms: Some(2_000), ..run.clone() };
        assert_eq!(run_line(&short), "Succeeded · under a minute");
        let open = ScheduleRun { ended_at_ms: None, status: ScheduleRunStatus::Running, ..run };
        assert_eq!(run_line(&open), "Running");
    }
}
