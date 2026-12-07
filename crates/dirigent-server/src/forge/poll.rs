//! Polling of the forges (PI12): one task per configured forge, started and stopped with the server. Each tick reads the
//! first page of every watched repository with conditional requests, diffs it against the last snapshot and publishes
//! `ForgeEvent::Updated` only when the data changed. A `304` is no change. Errors back off exponentially with jitter; a
//! rate limit waits for the forge's `Retry-After`, capped. No token and no response body reaches a log or an event.

use std::collections::HashMap;
use std::sync::Weak;
use std::time::Duration;

use dirigent_forge::ForgeError;
use dirigent_forge::client::ForgeClient;
use dirigent_forge::conditional::{Polled, Validators};
use dirigent_forge::github::GithubForge;
use dirigent_forge::gitlab::GitlabForge;
use dirigent_types::{ForgeEvent, ForgeId, ForgeKind, GlobalEvent, IssueSummary, PullSummary};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::routes::open_client;
use crate::app::{AppParts, AppState};

/// Smallest poll interval the loop uses, whatever the settings say (the settings validation already enforces 60 s).
const MIN_INTERVAL_SECS: u64 = 60;
/// Base delay of the error backoff, in milliseconds.
const BACKOFF_BASE_MS: u64 = 30_000;
/// Longest error backoff, in seconds.
const BACKOFF_CAP_SECS: u64 = 3_600;

/// Handle of one running poll task. [`PollHandle::stop`] cancels it and waits until it has ended.
pub struct PollHandle {
    cancel: CancellationToken,
    task: JoinHandle<()>,
}

impl PollHandle {
    /// Cancels the task and waits for it to end. After this returns no request of the task can go out.
    pub async fn stop(self) {
        self.cancel.cancel();
        let _ = self.task.await;
    }
}

/// Last snapshot and validators of one watched repository.
#[derive(Default)]
struct RepoMemory {
    issues: Option<Vec<IssueSummary>>,
    issue_validators: Option<Validators>,
    pulls: Option<Vec<PullSummary>>,
    pull_validators: Option<Validators>,
}

/// Why a tick failed. The loop picks the next delay from it.
enum TickError {
    /// The forge asked to wait this many seconds (`Retry-After`); `None` when it did not say.
    RateLimited(Option<u64>),
    /// Any other failure: exponential backoff with jitter.
    Failed,
}

/// Starts the poll task of a forge, first stopping and awaiting any task the forge already had.
pub async fn restart(state: &AppState, id: ForgeId) {
    if let Some(old) = state.forge.take_poll(&id) {
        old.stop().await;
    }
    let cancel = CancellationToken::new();
    let task = tokio::spawn(run(id.clone(), state.downgrade(), cancel.clone()));
    state.forge.put_poll(id, PollHandle { cancel, task });
}

/// At start-up, starts one poll task per configured forge. The starter holds only a weak reference to the state.
pub(crate) fn spawn_startup(state: &AppState) {
    let weak = state.downgrade();
    tokio::spawn(async move {
        let Some(parts) = weak.upgrade() else { return };
        let app = AppState::from_parts(parts);
        let store = app.store.clone();
        let accounts = tokio::task::spawn_blocking(move || store.forge_accounts().list()).await;
        let Ok(Ok(accounts)) = accounts else {
            tracing::error!("could not read forge accounts to start polling");
            return;
        };
        for account in accounts {
            restart(&app, account.id).await;
        }
    });
}

/// The loop of one forge: wait the interval, run a tick, pause after a failure, repeat until cancelled or the state is
/// gone. The state is held only while a tick or a check runs, never across a wait.
async fn run(id: ForgeId, state: Weak<AppParts>, cancel: CancellationToken) {
    let mut memory: HashMap<(String, String), RepoMemory> = HashMap::new();
    let mut failures = 0_u32;
    let Some(clock) = state.upgrade().map(|parts| AppState::from_parts(parts).forge.clock()) else {
        return;
    };
    // Fixed cadence: the next tick is due one interval after the previous due time, not after the previous tick ends,
    // so a tick that waits on the poll budget does not push every later tick back.
    let mut next = clock.now() + interval_of(&state);
    loop {
        tokio::select! {
            () = cancel.cancelled() => return,
            () = clock.sleep(next.saturating_sub(clock.now())) => {}
        }
        let Some(parts) = state.upgrade() else { return };
        let app = AppState::from_parts(parts);
        let interval = interval_of(&state);
        // A tick may wait on the poll budget; cancellation drops it, so removal never waits for a budget refill.
        let outcome = tokio::select! {
            () = cancel.cancelled() => return,
            outcome = tick(&app, &id, &cancel, &mut memory) => outcome,
        };
        drop(app);
        let now = clock.now();
        next = match outcome {
            Ok(()) => {
                failures = 0;
                (next + interval).max(now)
            }
            Err(TickError::RateLimited(secs)) => {
                let pause = Duration::from_secs(secs.unwrap_or(BACKOFF_CAP_SECS).min(BACKOFF_CAP_SECS));
                now + pause + interval
            }
            Err(TickError::Failed) => {
                failures = failures.saturating_add(1);
                now + backoff(failures) + interval
            }
        };
    }
}

/// The poll interval of the settings, never below [`MIN_INTERVAL_SECS`].
fn interval_of(state: &Weak<AppParts>) -> Duration {
    let secs = state.upgrade().map_or(MIN_INTERVAL_SECS, |parts| {
        AppState::from_parts(parts).settings.get().forge.poll_interval_secs
    });
    Duration::from_secs(secs.max(MIN_INTERVAL_SECS))
}

/// One tick: builds the forge client on the forge's poll budget, polls every watched repository, and publishes one
/// `Updated` event when any data changed.
async fn tick(
    app: &AppState,
    id: &ForgeId,
    cancel: &CancellationToken,
    memory: &mut HashMap<(String, String), RepoMemory>,
) -> Result<(), TickError> {
    let watched = app.forge.watched(id);
    if watched.is_empty() {
        return Ok(());
    }
    // Budget priority (PI12): a tick whose poll budget would not refill within one interval is skipped and logged. The
    // user bucket is separate, so a skipped tick never delays a user request.
    let interval = Duration::from_secs(app.settings.get().forge.poll_interval_secs.max(MIN_INTERVAL_SECS));
    if app.forge.poll_budget(id).wait_hint().await > interval {
        tracing::info!(forge = %id.as_str(), skipped = "budget", "poll skipped");
        return Ok(());
    }
    let client = open_client(app, id).await.map_err(|_| TickError::Failed)?;
    let client = client.with_poll_bucket(app.forge.poll_budget(id));
    // Gitea and Forgejo adapters are not built yet (PI6, PI7): their forges make no request.
    let Some(adapter) = Adapter::of(client) else { return Ok(()) };
    let mut changed_any = false;
    for (owner, repo) in watched {
        if cancel.is_cancelled() {
            return Ok(());
        }
        let repo_memory = memory.entry((owner.clone(), repo.clone())).or_default();
        match poll_repo(&adapter, &owner, &repo, repo_memory).await {
            Ok(changed) => {
                changed_any |= changed;
                let issues = repo_memory.issues.clone().unwrap_or_default();
                super::pickup::on_issues(app, id, &issues).await;
            }
            Err(ForgeError::RateLimited { retry_after_secs }) => {
                return Err(TickError::RateLimited(retry_after_secs));
            }
            Err(err) => {
                tracing::warn!(forge = %id.as_str(), error = %err, "poll failed");
                return Err(TickError::Failed);
            }
        }
    }
    if changed_any {
        app.hub.publish_global(GlobalEvent::Forge(ForgeEvent::Updated { forge: id.clone() }));
    }
    Ok(())
}

/// The adapter of a forge kind that has one, owning its client for the tick.
enum Adapter {
    GitHub(GithubForge),
    GitLab(GitlabForge),
}

impl Adapter {
    /// The adapter for the client's kind; `None` for kinds without an adapter yet.
    fn of(client: ForgeClient) -> Option<Self> {
        match client.kind() {
            ForgeKind::GitHub => Some(Self::GitHub(GithubForge::new(client))),
            ForgeKind::GitLab => Some(Self::GitLab(GitlabForge::new(client))),
            ForgeKind::Gitea | ForgeKind::Forgejo => None,
        }
    }
}

/// Polls the issues and pulls of one repository and folds both answers into the memory. Returns whether data changed.
async fn poll_repo(
    adapter: &Adapter,
    owner: &str,
    repo: &str,
    memory: &mut RepoMemory,
) -> Result<bool, ForgeError> {
    let (issues, pulls) = match adapter {
        Adapter::GitHub(forge) => (
            forge.poll_issues(owner, repo, memory.issue_validators.as_ref()).await?,
            forge.poll_pulls(owner, repo, memory.pull_validators.as_ref()).await?,
        ),
        Adapter::GitLab(forge) => (
            forge.poll_issues(owner, repo, memory.issue_validators.as_ref()).await?,
            forge.poll_pulls(owner, repo, memory.pull_validators.as_ref()).await?,
        ),
    };
    let issues_changed = fold(&mut memory.issues, &mut memory.issue_validators, issues);
    let pulls_changed = fold(&mut memory.pulls, &mut memory.pull_validators, pulls);
    Ok(issues_changed || pulls_changed)
}

/// Stores the validators and the snapshot of one answer. `true` only when a previous snapshot existed and differs: the
/// first answer sets the baseline, a `304` changes nothing.
fn fold<T: PartialEq>(
    snapshot: &mut Option<Vec<T>>,
    stored: &mut Option<Validators>,
    polled: Polled<T>,
) -> bool {
    match polled {
        Polled::NotModified => false,
        Polled::Fresh { items, validators } => {
            *stored = Some(validators);
            let changed = snapshot.as_ref().is_some_and(|previous| *previous != items);
            *snapshot = Some(items);
            changed
        }
    }
}

/// Exponential backoff with jitter: the base doubles per failure up to the cap, plus up to a quarter of the delay at
/// random so forges are not polled in step.
fn backoff(failures: u32) -> Duration {
    let exp = failures.saturating_sub(1).min(16);
    let base_ms = BACKOFF_BASE_MS.saturating_mul(1_u64 << exp).min(BACKOFF_CAP_SECS * 1_000);
    let jitter = rand::random_range(0..=base_ms / 4);
    Duration::from_millis(base_ms + jitter)
}

/// Stops the poll task of a forge, if one runs, and waits until it has ended. Used before a forge is removed.
pub async fn stop_poll(state: &AppState, id: &ForgeId) {
    if let Some(handle) = state.forge.take_poll(id) {
        handle.stop().await;
    }
}
