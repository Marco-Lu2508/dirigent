//! The merged schedule list: Dirigent automations, Hermes cron jobs and Prime heartbeats in one order.
//!
//! This module only merges rows that the caller already holds. Hermes rows come from `AgentRequest::Schedules` and
//! Prime rows from `HeartbeatsList`; neither is copied into the store (D1). The driver calls are wired in CS7.

pub mod commands;

use std::cmp::Ordering;

use chrono::{DateTime, SecondsFormat, Utc};
use dirigent_drivers::{AgentDriver, AgentRequest, AgentResponse, DriverError};
use dirigent_types::{
    AgentProtocol, AgentRef, Automation, ScheduleRow, ScheduleSource, ScheduleStatus, ScheduledJob,
};

/// Label shown for an automation without a cron expression.
const ON_DEMAND: &str = "on demand";

/// Merges the three sources into one list.
///
/// Rows are sorted by `next_run_utc` ascending, rows without a next run last, then by `label`. Times that do not
/// parse as RFC 3339 count as no next run. Equal keys keep their input order (automations, then Hermes, then Prime).
pub fn merged_rows(
    automations: &[Automation],
    hermes: &[ScheduleRow],
    prime: &[ScheduleRow],
) -> Vec<ScheduleRow> {
    let rows =
        automations.iter().map(automation_row).chain(hermes.iter().cloned()).chain(prime.iter().cloned());
    let mut keyed: Vec<(Option<DateTime<Utc>>, ScheduleRow)> =
        rows.map(|row| (parse_utc(row.next_run_utc.as_deref()), row)).collect();
    keyed.sort_by(|(a_next, a), (b_next, b)| cmp_next(*a_next, *b_next).then_with(|| a.label.cmp(&b.label)));
    keyed.into_iter().map(|(_, row)| row).collect()
}

/// The schedule row of one automation.
fn automation_row(automation: &Automation) -> ScheduleRow {
    ScheduleRow {
        source: ScheduleSource::Automation,
        id: automation.id.clone(),
        label: automation.name.clone(),
        schedule: automation.cron.clone().unwrap_or_else(|| ON_DEMAND.to_owned()),
        next_run_utc: automation.next_run_utc.clone(),
        paused: !automation.enabled,
    }
}

/// Parses an RFC 3339 instant and converts it to UTC.
fn parse_utc(text: Option<&str>) -> Option<DateTime<Utc>> {
    text.and_then(|value| DateTime::parse_from_rfc3339(value).ok()).map(|at| at.with_timezone(&Utc))
}

/// Orders next runs ascending with `None` after every instant.
fn cmp_next(a: Option<DateTime<Utc>>, b: Option<DateTime<Utc>>) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// The rows read from one agent, and the sources that failed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SourceRead {
    /// Rows of the sources that answered, in the order the driver returned them.
    pub rows: Vec<ScheduleRow>,
    /// One entry per source that failed; the other rows are still present.
    pub errors: Vec<SourceError>,
}

/// A source that could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceError {
    /// The source that failed.
    pub source: ScheduleSource,
    /// Text safe to show to the user.
    pub message: String,
}

/// One agent whose scheduled jobs are read: its driver, its binding and whether it has heartbeats.
pub struct ReadSource<'a> {
    /// The driver of the agent.
    pub driver: &'a dyn AgentDriver,
    /// The agent and profile to read.
    pub agent: &'a AgentRef,
    /// The agent's `AgentCapabilities.heartbeats`; when false the driver is not asked.
    pub heartbeats: bool,
}

/// Reads the scheduled jobs of every source for the merged list.
///
/// `AgentRequest::Schedules` is sent only to sources with `heartbeats` set. Each job becomes a row tagged `Prime` when
/// the driver speaks the Prime protocol and `Hermes` otherwise. A failing request is recorded in `errors` and does
/// not fail the read; `Unsupported` means the agent has no such list, so it is neither a row nor an error.
pub async fn read_sources(sources: &[ReadSource<'_>]) -> SourceRead {
    let mut read = SourceRead::default();
    for source in sources.iter().filter(|s| s.heartbeats) {
        let tag = source_of(source.driver);
        match source.driver.agent_request(source.agent.profile.clone(), AgentRequest::Schedules).await {
            Ok(AgentResponse::Schedules(jobs)) => {
                read.rows.extend(jobs.into_iter().map(|job| job_row(tag, job)));
            }
            Ok(_) => read
                .errors
                .push(SourceError { source: tag, message: "unexpected response to schedules".to_owned() }),
            Err(DriverError::Unsupported(_)) => {}
            Err(error) => read.errors.push(SourceError { source: tag, message: error.to_string() }),
        }
    }
    read
}

/// The source tag of a driver's rows: Prime for the Prime protocol, Hermes otherwise.
fn source_of(driver: &dyn AgentDriver) -> ScheduleSource {
    match driver.info().protocol {
        AgentProtocol::Prime => ScheduleSource::Prime,
        _ => ScheduleSource::Hermes,
    }
}

/// The schedule row of one job. Times stay UTC; Dirigent does not convert them (the row's zone is not stored).
fn job_row(source: ScheduleSource, job: ScheduledJob) -> ScheduleRow {
    ScheduleRow {
        source,
        label: job.name.clone().unwrap_or_else(|| job.id.clone()),
        id: job.id,
        schedule: job.schedule,
        next_run_utc: job.next_run_at_ms.and_then(ms_to_rfc3339),
        paused: job.status == ScheduleStatus::Paused,
    }
}

/// Milliseconds since the Unix epoch as RFC 3339 UTC, or `None` when out of range.
fn ms_to_rfc3339(ms: i64) -> Option<String> {
    DateTime::<Utc>::from_timestamp_millis(ms).map(|at| at.to_rfc3339_opts(SecondsFormat::Millis, true))
}
