//! JSON mapping of GitHub responses (D6). Unknown fields are ignored. A required field that is missing, or a body that
//! does not parse, is [`ForgeError::Malformed`]; optional fields default. Nothing here panics.

use serde::Deserialize;
use serde::de::{DeserializeOwned, IgnoredAny};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::error::ForgeError;
use crate::model::{
    CheckRun, CheckState, IssueSummary, ItemState, MergeMethod, MergeOutcome, PullSummary, bounded_labels,
};

#[derive(Deserialize)]
struct RawUser {
    login: Option<String>,
}

#[derive(Deserialize)]
struct RawLabel {
    name: Option<String>,
}

#[derive(Deserialize)]
struct RawHead {
    sha: Option<String>,
}

/// One issue or pull request as GitHub sends it. Only the fields the adapter maps are named.
#[derive(Deserialize)]
struct RawItem {
    number: Option<u64>,
    title: Option<String>,
    state: Option<String>,
    user: Option<RawUser>,
    updated_at: Option<String>,
    html_url: Option<String>,
    merged_at: Option<String>,
    draft: Option<bool>,
    /// Present on issues that are pull requests; those are dropped from issue lists.
    pull_request: Option<IgnoredAny>,
    head: Option<RawHead>,
    labels: Option<Vec<RawLabel>>,
}

#[derive(Deserialize)]
struct RawCheck {
    name: Option<String>,
    status: Option<String>,
    conclusion: Option<String>,
    details_url: Option<String>,
    html_url: Option<String>,
}

#[derive(Deserialize)]
struct RawChecks {
    check_runs: Option<Vec<RawCheck>>,
}

#[derive(Deserialize)]
struct RawMerge {
    merged: Option<bool>,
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

fn author(user: Option<RawUser>) -> String {
    user.and_then(|u| u.login).unwrap_or_default()
}

/// State of an issue: open or closed. An issue cannot be merged.
fn issue_state(state: Option<&str>) -> Result<ItemState, ForgeError> {
    match required(state, "state")? {
        "open" => Ok(ItemState::Open),
        "closed" => Ok(ItemState::Closed),
        _ => Err(ForgeError::Malformed { field: "state" }),
    }
}

/// State of a pull request. A pull request with `merged_at` set is merged, whatever its `state` says.
fn pull_state(state: Option<&str>, merged_at: Option<&str>) -> Result<ItemState, ForgeError> {
    if merged_at.is_some() {
        return Ok(ItemState::Merged);
    }
    match required(state, "state")? {
        "open" => Ok(ItemState::Open),
        "closed" => Ok(ItemState::Closed),
        _ => Err(ForgeError::Malformed { field: "state" }),
    }
}

fn issue_from(raw: RawItem) -> Result<IssueSummary, ForgeError> {
    Ok(IssueSummary {
        number: required(raw.number, "number")?,
        title: raw.title.unwrap_or_default(),
        state: issue_state(raw.state.as_deref())?,
        author: author(raw.user),
        updated_at_ms: to_ms(raw.updated_at)?,
        url: required(raw.html_url, "html_url")?,
        labels: label_names(raw.labels),
    })
}

/// The label names of an issue, bounded; entries without a name are skipped.
fn label_names(labels: Option<Vec<RawLabel>>) -> Vec<String> {
    bounded_labels(labels.unwrap_or_default().into_iter().filter_map(|label| label.name))
}

fn pull_from(raw: RawItem) -> Result<PullSummary, ForgeError> {
    let state = pull_state(raw.state.as_deref(), raw.merged_at.as_deref())?;
    Ok(PullSummary {
        number: required(raw.number, "number")?,
        title: raw.title.unwrap_or_default(),
        state,
        author: author(raw.user),
        updated_at_ms: to_ms(raw.updated_at)?,
        url: required(raw.html_url, "html_url")?,
        draft: raw.draft.unwrap_or(false),
    })
}

/// Maps the body of `GET /repos/{o}/{r}/issues`, without the entries that are pull requests.
pub fn issues(body: &[u8]) -> Result<Vec<IssueSummary>, ForgeError> {
    parse::<Vec<RawItem>>(body)?
        .into_iter()
        .filter(|raw| raw.pull_request.is_none())
        .map(issue_from)
        .collect()
}

/// Maps the body of `GET /repos/{o}/{r}/pulls`.
pub fn pulls(body: &[u8]) -> Result<Vec<PullSummary>, ForgeError> {
    parse::<Vec<RawItem>>(body)?.into_iter().map(pull_from).collect()
}

/// Maps the body of `GET /repos/{o}/{r}/issues/{n}`.
pub fn issue(body: &[u8]) -> Result<IssueSummary, ForgeError> {
    issue_from(parse::<RawItem>(body)?)
}

/// Maps the body of `GET /repos/{o}/{r}/pulls/{n}`.
pub fn pull(body: &[u8]) -> Result<PullSummary, ForgeError> {
    pull_from(parse::<RawItem>(body)?)
}

/// The head commit SHA of a pull request body, which the check-run URL needs.
pub fn head_sha(body: &[u8]) -> Result<String, ForgeError> {
    let raw: RawItem = parse(body)?;
    raw.head.and_then(|head| head.sha).ok_or(ForgeError::Malformed { field: "head.sha" })
}

/// Maps a GitHub check-run status and conclusion to a [`CheckState`] (D6 table). A run that is not completed, or has
/// no conclusion GitHub knows, is pending.
#[must_use]
pub fn check_state(status: &str, conclusion: Option<&str>) -> CheckState {
    if status != "completed" {
        return CheckState::Pending;
    }
    match conclusion {
        Some("success") => CheckState::Success,
        Some("neutral" | "skipped") => CheckState::Neutral,
        Some("cancelled") => CheckState::Cancelled,
        Some("failure" | "timed_out" | "action_required") => CheckState::Failure,
        _ => CheckState::Pending,
    }
}

fn check_from(raw: RawCheck) -> Result<CheckRun, ForgeError> {
    let status = required(raw.status, "status")?;
    Ok(CheckRun {
        name: raw.name.unwrap_or_default(),
        state: check_state(&status, raw.conclusion.as_deref()),
        url: raw.details_url.or(raw.html_url),
    })
}

/// Maps the body of `GET /repos/{o}/{r}/commits/{sha}/check-runs`.
pub fn checks(body: &[u8]) -> Result<Vec<CheckRun>, ForgeError> {
    let raw: RawChecks = parse(body)?;
    required(raw.check_runs, "check_runs")?.into_iter().map(check_from).collect()
}

/// Maps the body of `PUT /repos/{o}/{r}/pulls/{n}/merge`.
pub fn merge(body: &[u8]) -> Result<MergeOutcome, ForgeError> {
    let raw: RawMerge = parse(body)?;
    Ok(MergeOutcome { merged: required(raw.merged, "merged")?, message: raw.message.unwrap_or_default() })
}

/// The `merge_method` value GitHub expects for a [`MergeMethod`].
#[must_use]
pub const fn merge_method(method: MergeMethod) -> &'static str {
    match method {
        MergeMethod::Merge => "merge",
        MergeMethod::Squash => "squash",
        MergeMethod::Rebase => "rebase",
    }
}
