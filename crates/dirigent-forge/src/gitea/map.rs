//! JSON mapping of Gitea responses (D6), shared with the Forgejo adapter. Unknown fields are ignored. A required field
//! that is missing, or a body that does not parse, is [`ForgeError::Malformed`]; optional fields default. Nothing here
//! panics.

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

/// One issue or pull request as Gitea sends it. Only the fields the adapter maps are named.
#[derive(Deserialize)]
struct RawItem {
    number: Option<u64>,
    title: Option<String>,
    state: Option<String>,
    user: Option<RawUser>,
    updated_at: Option<String>,
    html_url: Option<String>,
    merged: Option<bool>,
    draft: Option<bool>,
    /// Null on plain issues, an object on pull requests; those are dropped from issue lists.
    pull_request: Option<IgnoredAny>,
    head: Option<RawHead>,
    labels: Option<Vec<RawLabel>>,
}

/// One commit status as Gitea sends it.
#[derive(Deserialize)]
struct RawStatus {
    context: Option<String>,
    status: Option<String>,
    target_url: Option<String>,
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

/// State of a pull request. A pull request with `merged: true` is merged, whatever its `state` says.
fn pull_state(state: Option<&str>, merged: Option<bool>) -> Result<ItemState, ForgeError> {
    if merged == Some(true) {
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
    let state = pull_state(raw.state.as_deref(), raw.merged)?;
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

/// Maps one page of `GET /repos/{o}/{r}/issues`, without the entries that are pull requests.
///
/// # Errors
/// [`ForgeError::Malformed`] when the body does not parse or a required field is missing.
pub fn issues(body: &[u8]) -> Result<Vec<IssueSummary>, ForgeError> {
    parse::<Vec<RawItem>>(body)?
        .into_iter()
        .filter(|raw| raw.pull_request.is_none())
        .map(issue_from)
        .collect()
}

/// Maps one page of `GET /repos/{o}/{r}/pulls`.
///
/// # Errors
/// [`ForgeError::Malformed`] when the body does not parse or a required field is missing.
pub fn pulls(body: &[u8]) -> Result<Vec<PullSummary>, ForgeError> {
    parse::<Vec<RawItem>>(body)?.into_iter().map(pull_from).collect()
}

/// Maps the body of `GET /repos/{o}/{r}/issues/{n}`.
///
/// # Errors
/// [`ForgeError::Malformed`] when the body does not parse or a required field is missing.
pub fn issue(body: &[u8]) -> Result<IssueSummary, ForgeError> {
    issue_from(parse::<RawItem>(body)?)
}

/// Maps the body of `GET /repos/{o}/{r}/pulls/{n}`.
///
/// # Errors
/// [`ForgeError::Malformed`] when the body does not parse or a required field is missing.
pub fn pull(body: &[u8]) -> Result<PullSummary, ForgeError> {
    pull_from(parse::<RawItem>(body)?)
}

/// The head commit SHA of a pull request body, which the commit-status URL needs.
///
/// # Errors
/// [`ForgeError::Malformed`] when the body does not parse or `head.sha` is missing.
pub fn head_sha(body: &[u8]) -> Result<String, ForgeError> {
    let raw: RawItem = parse(body)?;
    raw.head.and_then(|head| head.sha).ok_or(ForgeError::Malformed { field: "head.sha" })
}

/// Maps a Gitea commit-status state to a [`CheckState`]: `success` is success, `failure` and `error` are failure,
/// `warning` is neutral, and `pending` or any other value is pending.
#[must_use]
pub fn check_state(status: &str) -> CheckState {
    match status {
        "success" => CheckState::Success,
        "failure" | "error" => CheckState::Failure,
        "warning" => CheckState::Neutral,
        _ => CheckState::Pending,
    }
}

fn check_from(raw: RawStatus) -> Result<CheckRun, ForgeError> {
    let status = required(raw.status, "status")?;
    Ok(CheckRun { name: raw.context.unwrap_or_default(), state: check_state(&status), url: raw.target_url })
}

/// Maps one page of `GET /repos/{o}/{r}/commits/{sha}/statuses`.
///
/// # Errors
/// [`ForgeError::Malformed`] when the body does not parse or a status field is missing.
pub fn checks(body: &[u8]) -> Result<Vec<CheckRun>, ForgeError> {
    let raw: Vec<RawStatus> = parse(body)?;
    raw.into_iter().map(check_from).collect()
}

/// Maps the body of `POST /repos/{o}/{r}/pulls/{n}/merge` on success.
///
/// # Errors
/// [`ForgeError::Malformed`] when the body does not parse or `merged` is missing.
pub fn merge(body: &[u8]) -> Result<MergeOutcome, ForgeError> {
    let raw: RawMerge = parse(body)?;
    Ok(MergeOutcome { merged: required(raw.merged, "merged")?, message: raw.message.unwrap_or_default() })
}

/// The `Do` value Gitea expects for a [`MergeMethod`].
#[must_use]
pub const fn merge_method(method: MergeMethod) -> &'static str {
    match method {
        MergeMethod::Merge => "merge",
        MergeMethod::Squash => "squash",
        MergeMethod::Rebase => "rebase",
    }
}
