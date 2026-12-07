//! JSON mapping of GitLab responses (D6). Unknown fields are ignored. A required field that is missing, or a body that
//! does not parse, is [`ForgeError::Malformed`]; optional fields default. Nothing here panics.

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::error::ForgeError;
use crate::model::{
    CheckRun, CheckState, IssueSummary, ItemState, MergeMethod, MergeOutcome, PullSummary, bounded_labels,
};

#[derive(Deserialize)]
struct RawAuthor {
    username: Option<String>,
}

/// One issue or merge request as GitLab sends it. Only the fields the adapter maps are named.
#[derive(Deserialize)]
struct RawItem {
    iid: Option<u64>,
    title: Option<String>,
    state: Option<String>,
    author: Option<RawAuthor>,
    updated_at: Option<String>,
    web_url: Option<String>,
    draft: Option<bool>,
    work_in_progress: Option<bool>,
    /// Head commit of a merge request; the pipeline lookup needs it.
    sha: Option<String>,
    /// Label names; GitLab sends them as plain strings.
    labels: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct RawJob {
    name: Option<String>,
    status: Option<String>,
    web_url: Option<String>,
}

#[derive(Deserialize)]
struct RawPipeline {
    id: Option<u64>,
}

#[derive(Deserialize)]
struct RawMerge {
    state: Option<String>,
    message: Option<String>,
}

/// Parses a body as JSON of type `T`; any failure is `Malformed` on the body.
fn parse<T: DeserializeOwned>(body: &[u8]) -> Result<T, ForgeError> {
    serde_json::from_slice(body).map_err(|_| ForgeError::Malformed { field: "body" })
}

/// A required field: missing is `Malformed` on that field.
fn required<T>(value: Option<T>, field: &'static str) -> Result<T, ForgeError> {
    value.ok_or(ForgeError::Malformed { field })
}

/// Parses an RFC 3339 timestamp into milliseconds since the Unix epoch.
fn to_ms(text: Option<String>) -> Result<i64, ForgeError> {
    let text = required(text, "updated_at")?;
    let parsed =
        OffsetDateTime::parse(&text, &Rfc3339).map_err(|_| ForgeError::Malformed { field: "updated_at" })?;
    i64::try_from(parsed.unix_timestamp_nanos() / 1_000_000)
        .map_err(|_| ForgeError::Malformed { field: "updated_at" })
}

fn author(user: Option<RawAuthor>) -> String {
    user.and_then(|u| u.username).unwrap_or_default()
}

/// State of an issue: `opened` or `closed`. An issue cannot be merged.
fn issue_state(state: Option<&str>) -> Result<ItemState, ForgeError> {
    match required(state, "state")? {
        "opened" => Ok(ItemState::Open),
        "closed" => Ok(ItemState::Closed),
        _ => Err(ForgeError::Malformed { field: "state" }),
    }
}

/// State of a merge request: `opened`, `closed` or `merged`.
fn merge_request_state(state: Option<&str>) -> Result<ItemState, ForgeError> {
    match required(state, "state")? {
        "opened" => Ok(ItemState::Open),
        "closed" => Ok(ItemState::Closed),
        "merged" => Ok(ItemState::Merged),
        _ => Err(ForgeError::Malformed { field: "state" }),
    }
}

fn issue_from(raw: RawItem) -> Result<IssueSummary, ForgeError> {
    Ok(IssueSummary {
        number: required(raw.iid, "iid")?,
        title: raw.title.unwrap_or_default(),
        state: issue_state(raw.state.as_deref())?,
        author: author(raw.author),
        updated_at_ms: to_ms(raw.updated_at)?,
        url: required(raw.web_url, "web_url")?,
        labels: bounded_labels(raw.labels.unwrap_or_default()),
    })
}

fn merge_request_from(raw: RawItem) -> Result<PullSummary, ForgeError> {
    let state = merge_request_state(raw.state.as_deref())?;
    // `draft` is the current field; `work_in_progress` is the older name that some instances still send.
    let draft = raw.draft.or(raw.work_in_progress).unwrap_or(false);
    Ok(PullSummary {
        number: required(raw.iid, "iid")?,
        title: raw.title.unwrap_or_default(),
        state,
        author: author(raw.author),
        updated_at_ms: to_ms(raw.updated_at)?,
        url: required(raw.web_url, "web_url")?,
        draft,
    })
}

/// Maps the body of `GET /projects/{id}/issues`.
pub fn issues(body: &[u8]) -> Result<Vec<IssueSummary>, ForgeError> {
    parse::<Vec<RawItem>>(body)?.into_iter().map(issue_from).collect()
}

/// Maps the body of `GET /projects/{id}/merge_requests`.
pub fn merge_requests(body: &[u8]) -> Result<Vec<PullSummary>, ForgeError> {
    parse::<Vec<RawItem>>(body)?.into_iter().map(merge_request_from).collect()
}

/// Maps the body of `GET /projects/{id}/issues/{iid}`.
pub fn issue(body: &[u8]) -> Result<IssueSummary, ForgeError> {
    issue_from(parse::<RawItem>(body)?)
}

/// Maps the body of `GET /projects/{id}/merge_requests/{iid}`.
pub fn merge_request(body: &[u8]) -> Result<PullSummary, ForgeError> {
    merge_request_from(parse::<RawItem>(body)?)
}

/// The head commit SHA of a merge request body, which the pipeline lookup needs.
pub fn head_sha(body: &[u8]) -> Result<String, ForgeError> {
    let raw: RawItem = parse(body)?;
    required(raw.sha, "sha")
}

/// The id of the first pipeline of a `GET /projects/{id}/pipelines?sha=` body (GitLab lists the newest first), or
/// `None` when the commit has no pipeline.
pub fn first_pipeline_id(body: &[u8]) -> Result<Option<u64>, ForgeError> {
    let pipelines: Vec<RawPipeline> = parse(body)?;
    match pipelines.into_iter().next() {
        Some(pipeline) => Ok(Some(required(pipeline.id, "pipeline.id")?)),
        None => Ok(None),
    }
}

/// Maps a GitLab job status to a [`CheckState`]. `manual`, `created`, `running`, `pending` and any other status are
/// pending.
#[must_use]
pub fn check_state(status: &str) -> CheckState {
    match status {
        "success" => CheckState::Success,
        "failed" => CheckState::Failure,
        "canceled" => CheckState::Cancelled,
        "skipped" => CheckState::Neutral,
        _ => CheckState::Pending,
    }
}

fn check_from(raw: RawJob) -> Result<CheckRun, ForgeError> {
    let status = required(raw.status, "status")?;
    Ok(CheckRun { name: raw.name.unwrap_or_default(), state: check_state(&status), url: raw.web_url })
}

/// Maps one page of `GET /projects/{id}/pipelines/{pid}/jobs`.
pub fn checks(body: &[u8]) -> Result<Vec<CheckRun>, ForgeError> {
    let raw: Vec<RawJob> = parse(body)?;
    raw.into_iter().map(check_from).collect()
}

/// Maps the body of `PUT /projects/{id}/merge_requests/{iid}/merge`. A merged request has `state` `merged`.
pub fn merge(body: &[u8]) -> Result<MergeOutcome, ForgeError> {
    let raw: RawMerge = parse(body)?;
    let state = required(raw.state, "state")?;
    Ok(MergeOutcome { merged: state == "merged", message: raw.message.unwrap_or_default() })
}

/// The JSON body of a merge request. Only `Squash` sets a field (`squash`); the other methods send an empty object.
#[must_use]
pub fn merge_payload(method: MergeMethod) -> Value {
    match method {
        MergeMethod::Squash => json!({ "squash": true }),
        MergeMethod::Merge | MergeMethod::Rebase => json!({}),
    }
}
