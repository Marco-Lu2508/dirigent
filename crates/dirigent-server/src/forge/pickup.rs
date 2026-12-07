//! MA-04 bridge (P4, PI14): turns a forge issue or pull request into a task, and the opt-in auto-pickup of labelled
//! issues. A task made here starts in `draft` and follows the MA-04 flow unchanged: nothing here approves, merges or
//! checks out anything. The item text is untrusted: it is stored verbatim and never used as a command, a path or markup.

use dirigent_protocol::api::ErrorCode;
use dirigent_store::orch::{NewTask, insert_task_with_prompt, task_by_source};
use dirigent_types::{
    Actor, ForgeId, ForgeItemKind, ForgeSource, IssueSummary, PickupRule, ProjectId, TaskId, TaskState,
    UserId,
};
use sha2::{Digest, Sha256};
use std::fmt::Write;
use tracing::{info, warn};

use crate::app::AppState;
use crate::error::HttpError;
use crate::sessions::blocking;

/// Most auto-picked tasks one forge may create in one hour.
pub const MAX_PICKUPS_PER_HOUR: usize = 5;
/// Branch a task made from a forge item is based on: the item names none.
const BASE_BRANCH: &str = "main";
/// Title used when the forge item has an empty title.
const UNTITLED: &str = "(untitled)";
/// The user who asks for a task by hand. The session guard admits one local user.
const LOCAL_USER: &str = "local";

/// The forge item a task is made of, as the forge reported it.
pub struct ItemRef {
    /// The configured forge.
    pub forge: ForgeId,
    /// Issue or pull request.
    pub kind: ForgeItemKind,
    /// Number of the item within its repository.
    pub number: u64,
    /// Web address of the item.
    pub url: String,
    /// Title of the item; stored verbatim.
    pub title: String,
    /// Text of the item. The forge lists answer a summary without a body, so this is empty until an adapter fills it.
    pub body: String,
}

/// Lowercase hex SHA-256 of `text`: the `prompt_hash` of a task made from a forge item.
fn hash_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().fold(String::with_capacity(64), |mut hex, byte| {
        // Writing into a String cannot fail.
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

/// The task already made of a forge item, if any: the de-duplication key is `(forge, kind, number)`.
async fn existing(
    state: &AppState,
    forge: &ForgeId,
    kind: ForgeItemKind,
    number: u64,
) -> Result<Option<TaskId>, HttpError> {
    let store = state.store.clone();
    let forge = forge.clone();
    blocking(move || task_by_source(&store, &forge, kind, number)).await
}

/// Creates the task of a forge item in `project`, or returns the task the item already has. The project must exist.
/// The task is created in `draft`; the caller's actor is recorded in the audit log.
///
/// # Errors
///
/// `NotFound` when the project does not exist, `BadRequest` when the item has no usable address, and the store's
/// error when the row cannot be written.
pub(crate) async fn make_task(
    state: &AppState,
    actor: Actor,
    project: ProjectId,
    item: ItemRef,
) -> Result<TaskId, HttpError> {
    let store = state.store.clone();
    let lookup = project.clone();
    if blocking(move || store.get_project(&lookup)).await?.is_none() {
        return Err(HttpError::new(ErrorCode::NotFound, "project not found"));
    }
    let source = ForgeSource::new(item.forge.clone(), item.kind, item.number, item.url)
        .map_err(|_| HttpError::new(ErrorCode::BadRequest, "the forge item has no usable address"))?;
    if let Some(found) = existing(state, &item.forge, item.kind, item.number).await? {
        return Ok(found);
    }
    let title = if item.title.trim().is_empty() { UNTITLED.to_owned() } else { item.title };
    let prompt = super::task_prompt::build(item.kind, item.number, &title, &item.body);
    let task = NewTask {
        project,
        prompt_hash: hash_hex(&prompt),
        title,
        base_branch: BASE_BRANCH.to_owned(),
        source: source.clone(),
    };
    let store = state.store.clone();
    match blocking(move || insert_task_with_prompt(&store, &actor, &task, TaskState::Draft, &prompt)).await {
        Ok(id) => Ok(id),
        // A concurrent call may have made the task between the lookup and the insert: return that one.
        Err(err) => match existing(state, &source.forge, source.kind, source.number).await? {
            Some(found) => Ok(found),
            None => Err(err),
        },
    }
}

/// The user actor of a hand-made task.
#[must_use]
pub fn user_actor() -> Actor {
    Actor::User(UserId::new(LOCAL_USER))
}

/// Auto-pickup after a poll: every issue that carries the label of an enabled rule of `forge` becomes one draft task of
/// the rule's project. A rule is off unless `enabled` is true; a label off the rule is ignored; each issue makes at most
/// one task; at most [`MAX_PICKUPS_PER_HOUR`] tasks per forge and hour. Nothing here approves a task.
pub(crate) async fn on_issues(state: &AppState, forge: &ForgeId, issues: &[IssueSummary]) {
    let rules: Vec<PickupRule> = {
        let settings = state.settings.get();
        settings.forge.pickup.iter().filter(|rule| rule.enabled && rule.forge == *forge).cloned().collect()
    };
    if rules.is_empty() {
        return;
    }
    for issue in issues {
        let Some(rule) = rules.iter().find(|rule| issue.labels.contains(&rule.label)) else {
            continue;
        };
        if let Err(err) = pick(state, forge, rule, issue).await {
            warn!(forge = %forge, number = issue.number, error = ?err.0.code, "auto-pickup could not create a task");
        }
    }
}

/// Makes the task of one labelled issue, unless the issue already has one or the forge's hourly cap is used up.
async fn pick(
    state: &AppState,
    forge: &ForgeId,
    rule: &PickupRule,
    issue: &IssueSummary,
) -> Result<(), HttpError> {
    if existing(state, forge, ForgeItemKind::Issue, issue.number).await?.is_some() {
        return Ok(());
    }
    let now = state.forge.clock().now();
    if !state.forge.take_pickup_slot(forge, now, MAX_PICKUPS_PER_HOUR) {
        info!(forge = %forge, number = issue.number, skipped = "hourly cap", "auto-pickup skipped");
        return Ok(());
    }
    let item = ItemRef {
        forge: forge.clone(),
        kind: ForgeItemKind::Issue,
        number: issue.number,
        url: issue.url.clone(),
        title: issue.title.clone(),
        body: String::new(),
    };
    make_task(state, Actor::System, rule.project.clone(), item).await?;
    info!(forge = %forge, number = issue.number, "auto-pickup created a task");
    Ok(())
}
