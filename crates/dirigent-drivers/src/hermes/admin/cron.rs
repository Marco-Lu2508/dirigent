//! Scheduled jobs of the admin service: Hermes cron jobs through `/api/cron/*`, mapped onto the `ScheduledJob` shape.

use dirigent_hermes::Method;
use dirigent_hermes::gateway::{CronJob, CronRunPage};
use dirigent_types::{
    ScheduleAction, ScheduleDraft, ScheduleRun, ScheduleRunStatus, ScheduleStatus, ScheduledJob,
};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::Admin;
use crate::{AgentRequest, AgentResponse, DriverError};

impl Admin {
    /// Serves one scheduled-job request; any other request is a caller error.
    pub(super) async fn cron(&self, request: AgentRequest) -> Result<AgentResponse, DriverError> {
        match request {
            AgentRequest::Schedules => self.jobs().await.map(AgentResponse::Schedules),
            AgentRequest::SaveSchedule(draft) => self.save_job(draft).await.map(AgentResponse::Schedule),
            AgentRequest::ScheduleAction { job_id, action, .. } => {
                self.job_action(&job_id, action).await?;
                Ok(AgentResponse::Done)
            }
            AgentRequest::ScheduleRuns { job_id } => {
                self.runs(&job_id).await.map(AgentResponse::ScheduleRuns)
            }
            other => Err(DriverError::Unsupported(other.feature_name().to_owned())),
        }
    }

    async fn jobs(&self) -> Result<Vec<ScheduledJob>, DriverError> {
        let listed: JobList = self.get("/api/cron/jobs").await?;
        Ok(listed.into_jobs().iter().map(job_view).collect())
    }

    /// Creates a job (no id) or updates the job with the draft's id.
    async fn save_job(&self, draft: ScheduleDraft) -> Result<ScheduledJob, DriverError> {
        let job: CronJob = match draft.id.as_deref() {
            None => {
                let body = json!({
                    "schedule": draft.schedule,
                    "prompt": draft.prompt,
                    "name": draft.name.unwrap_or_default(),
                });
                self.send_as(Method::POST, "/api/cron/jobs", &body).await?
            }
            Some(id) => {
                let mut updates = json!({"schedule": draft.schedule, "prompt": draft.prompt});
                if let Some(name) = draft.name {
                    updates["name"] = json!(name);
                }
                let path = format!("/api/cron/jobs/{}", encode_segment(id));
                self.send_as(Method::PUT, &path, &json!({"updates": updates})).await?
            }
        };
        Ok(job_view(&job))
    }

    async fn job_action(&self, job_id: &str, action: ScheduleAction) -> Result<(), DriverError> {
        let base = format!("/api/cron/jobs/{}", encode_segment(job_id));
        let (method, path) = match action {
            ScheduleAction::Pause => (Method::POST, format!("{base}/pause")),
            ScheduleAction::Resume => (Method::POST, format!("{base}/resume")),
            ScheduleAction::RunNow => (Method::POST, format!("{base}/trigger")),
            ScheduleAction::Stop => (Method::POST, format!("{base}/cancel")),
            ScheduleAction::Delete => (Method::DELETE, base),
        };
        self.send(method, &path, Value::Null).await.map(drop)
    }

    async fn runs(&self, job_id: &str) -> Result<Vec<ScheduleRun>, DriverError> {
        let path = format!("/api/cron/jobs/{}/runs", encode_segment(job_id));
        let page: CronRunPage = self.get(&path).await?;
        Ok(page
            .runs
            .iter()
            .enumerate()
            .map(|(index, run)| ScheduleRun {
                id: run.id.clone().unwrap_or_else(|| format!("{job_id}-run-{index}")),
                job_id: job_id.to_owned(),
                status: if run.is_active { ScheduleRunStatus::Running } else { ScheduleRunStatus::Other },
                started_at_ms: run.started_at.map_or(0, seconds_to_ms),
                ended_at_ms: run.ended_at.map(seconds_to_ms),
                agent_session_id: None,
                error: None,
            })
            .collect())
    }
}

/// The answer of `GET /api/cron/jobs`. Hermes 0.23.3 sends a bare JSON array (`_list_cron_jobs_sync` returns a
/// list); an object wrapping it as `{"jobs": [...]}` is accepted as well, as older builds and the fake sent it.
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum JobList {
    /// `[ {job}, ... ]`.
    Bare(Vec<CronJob>),
    /// `{ "jobs": [ {job}, ... ] }`.
    Wrapped {
        #[serde(default)]
        jobs: Vec<CronJob>,
    },
}

impl JobList {
    fn into_jobs(self) -> Vec<CronJob> {
        match self {
            Self::Bare(jobs) | Self::Wrapped { jobs } => jobs,
        }
    }
}

/// The `ScheduledJob` of a Hermes cron job.
fn job_view(job: &CronJob) -> ScheduledJob {
    ScheduledJob {
        id: job.id.clone(),
        name: (!job.name.is_empty()).then(|| job.name.clone()),
        schedule: job.schedule_display.clone(),
        prompt: job.prompt.clone(),
        status: match (job.state.as_str(), job.enabled) {
            ("completed", _) => ScheduleStatus::Completed,
            (_, false) => ScheduleStatus::Paused,
            _ => ScheduleStatus::Active,
        },
        delivery: None,
        owner: None,
        next_run_at_ms: job.next_run_at.as_deref().and_then(rfc3339_ms),
        last_run_at_ms: job.last_run_at.as_deref().and_then(rfc3339_ms),
        run_count: 0,
        last_error: job.last_error.clone(),
    }
}

/// Milliseconds since the Unix epoch of an RFC 3339 time, or `None` when it does not parse.
fn rfc3339_ms(text: &str) -> Option<i64> {
    let parsed = OffsetDateTime::parse(text, &Rfc3339).ok()?;
    i64::try_from(parsed.unix_timestamp_nanos() / 1_000_000).ok()
}

/// Seconds (a float, as Hermes sends run times) to milliseconds since the Unix epoch.
#[allow(clippy::cast_possible_truncation)]
fn seconds_to_ms(seconds: f64) -> i64 {
    (seconds * 1000.0) as i64
}

/// Percent-encodes a path segment so a job id cannot change the route.
fn encode_segment(text: &str) -> String {
    text.bytes()
        .flat_map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                vec![char::from(byte)]
            } else {
                format!("%{byte:02X}").chars().collect()
            }
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The shape of the real answer (Hermes 0.23.3, observed on the contract run): a bare array.
    const BARE: &str = r#"[{"id":"abc123","name":"contract-synthetic-job","prompt":"p","schedule":{"kind":"cron","expr":"0 0 1 1 *","display":"0 0 1 1 *"},"schedule_display":"0 0 1 1 *","enabled":true,"state":"scheduled","next_run_at":"2027-01-01T00:00:00+01:00","deliver":"local"}]"#;

    #[test]
    fn a_bare_array_is_the_list_of_jobs() {
        let jobs = serde_json::from_str::<JobList>(BARE).expect("bare array").into_jobs();
        assert_eq!(jobs.len(), 1);
        assert_eq!(job_view(&jobs[0]).name.as_deref(), Some("contract-synthetic-job"));
    }

    #[test]
    fn an_object_wrapping_the_array_is_accepted_too() {
        let wrapped = format!(r#"{{"jobs":{BARE}}}"#);
        let jobs = serde_json::from_str::<JobList>(&wrapped).expect("wrapped").into_jobs();
        assert_eq!(jobs.len(), 1);
        let empty = serde_json::from_str::<JobList>("{}").expect("empty object").into_jobs();
        assert_eq!(empty.len(), 0);
    }
}
