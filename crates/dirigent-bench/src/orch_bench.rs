//! Orchestration benchmarks (CO12): `dispatch` and `progress_path`.
//!
//! Both run the real [`DelegationService`] and its [`ChannelSink`] in-process. The child agent is a fake spawner that
//! creates the child row and hands the bench the child's event sender; no agent binary, no network.
//!
//! - `dispatch`: request to `spawn` returned, per `DelegationService::start` call (p50/p95, milliseconds).
//! - `progress_path`: from the bench's child `send` of a status change to the `DelegationProgress` event received on
//!   the parent's sink channel (p50/p95, milliseconds). Sequential: one change in flight at a time.
//!
//! The regression rule ([`check`]) is pure: an absolute target and a 10 % limit against a baseline recorded on the
//! reference machine. A baseline that was never measured yields a note, not a failure.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Context;
use dirigent_drivers::ask::SystemClock;
use dirigent_sched::delegation::{ChannelSink, DelegationService, HaltCheck, Published};
use dirigent_sched::spawn::{CHILD_EVENT_CAPACITY, SessionSpawner, SessionSpec, SpawnError, StopReason};
use dirigent_store::Store;
use dirigent_types::{
    AgentId, AgentRef, AskPolicy, DelegationId, DelegationRequest, OrchEvent, SandboxPolicy,
    SessionEventKind, SessionId, SessionInfo, SessionState, TaskBudget,
};
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::budget::is_regression;
use crate::report::OrchRow;
use crate::stats;

/// Dispatch target: p95 of `start` must stay below this (ARCHITECTURE / P3-orch section 8).
pub const DISPATCH_TARGET_MS: f64 = 150.0;
/// Progress target: p95 from child send to card event must stay below this.
pub const PROGRESS_TARGET_MS: f64 = 16.0;
/// Starts in a full `dispatch` run.
pub const DISPATCH_STARTS: usize = 200;
/// Status changes in a full `progress_path` run.
pub const PROGRESS_EVENTS: usize = 500;
/// Seconds the bench waits for one progress event before the run fails.
const RECV_TIMEOUT: Duration = Duration::from_secs(10);
/// Capacity of the sink channel; the sequential bench never fills it.
const SINK_CAPACITY: usize = 1024;

/// The committed baseline. `measured: false` with null values means no reference run has been recorded yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrchBaseline {
    /// True once a reference run on the reference machine wrote the values.
    pub measured: bool,
    /// Baseline p95 of `dispatch`, milliseconds.
    pub dispatch_p95_ms: Option<f64>,
    /// Baseline p95 of `progress_path`, milliseconds.
    pub progress_p95_ms: Option<f64>,
}

/// The verdict of [`check`]: failures make the run exit 1, notes are printed only.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CheckResult {
    /// One line per failed rule.
    pub failures: Vec<String>,
    /// One line per skipped rule (no baseline recorded).
    pub notes: Vec<String>,
}

impl CheckResult {
    /// True when no rule failed.
    #[must_use]
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }
}

/// Milliseconds between two instants (zero when `to` is before `from`).
#[must_use]
pub fn elapsed_ms(from: Instant, to: Instant) -> f64 {
    to.saturating_duration_since(from).as_secs_f64() * 1000.0
}

/// One progress sample: from the child's send (`sent`) to the event observed on the parent's channel (`observed`).
#[must_use]
pub fn progress_sample_ms(sent: Instant, observed: Instant) -> f64 {
    elapsed_ms(sent, observed)
}

/// Applies the CI rule to the measured rows: each p95 must stay below its absolute target and, against a recorded
/// baseline, at most 10 % above it.
#[must_use]
pub fn check(rows: &[OrchRow], baseline: &OrchBaseline) -> CheckResult {
    let mut out = CheckResult::default();
    let cases = [
        ("dispatch", DISPATCH_TARGET_MS, baseline.dispatch_p95_ms),
        ("progress_path", PROGRESS_TARGET_MS, baseline.progress_p95_ms),
    ];
    for (name, target, base) in cases {
        let Some(row) = rows.iter().find(|r| r.name == name) else {
            out.failures.push(format!("{name}: not measured"));
            continue;
        };
        if !row.p95_ms.is_finite() {
            out.failures.push(format!("{name}: no samples"));
            continue;
        }
        if row.p95_ms >= target {
            out.failures
                .push(format!("{name} p95 {:.3} ms is at or above the target {target} ms", row.p95_ms));
        }
        match (baseline.measured, base) {
            (true, Some(before)) => {
                if is_regression(before, row.p95_ms) {
                    let pct = (row.p95_ms - before) / before * 100.0;
                    out.failures.push(format!(
                        "{name} p95 {:.3} ms is {pct:+.1} % above the baseline {before:.3} ms (limit +10 %)",
                        row.p95_ms
                    ));
                }
            }
            _ => out.notes.push(format!("{name}: no baseline recorded; regression check skipped")),
        }
    }
    out
}

/// Runs both benchmarks. `iterations` sets the starts of `dispatch` and the status changes of `progress_path`;
/// `None` uses the full sizes.
///
/// # Errors
///
/// Fails if the store, the service or the channel cannot be driven, or no progress event arrives in time.
pub async fn run_all(iterations: Option<usize>, spawn_delay: Duration) -> anyhow::Result<Vec<OrchRow>> {
    let dispatch = dispatch(iterations.unwrap_or(DISPATCH_STARTS), spawn_delay).await?;
    let progress = progress_path(iterations.unwrap_or(PROGRESS_EVENTS)).await?;
    Ok(vec![dispatch, progress])
}

/// `DelegationService::start` called `starts` times with a fake spawner that waits `spawn_delay` in `spawn`.
///
/// # Errors
///
/// Fails if the store cannot be opened or a start is refused.
pub async fn dispatch(starts: usize, spawn_delay: Duration) -> anyhow::Result<OrchRow> {
    let rig = Rig::new(spawn_delay)?;
    let mut samples = Vec::with_capacity(starts);
    for _ in 0..starts {
        let started = Instant::now();
        rig.service.start(request(&rig.parent)).await.map_err(|e| anyhow::anyhow!("start refused: {e}"))?;
        samples.push(elapsed_ms(started, Instant::now()));
    }
    Ok(row("dispatch", samples))
}

/// A child emits `events` status changes; each one is timed from the child's send to the progress event observed on
/// the parent's sink channel.
///
/// # Errors
///
/// Fails if the child cannot be started or an event does not reach the parent within ten seconds.
pub async fn progress_path(events: usize) -> anyhow::Result<OrchRow> {
    let mut rig = Rig::new(Duration::ZERO)?;
    let id =
        rig.service.start(request(&rig.parent)).await.map_err(|e| anyhow::anyhow!("start refused: {e}"))?;
    let child = lock(&rig.agent.senders).last().cloned().context("the fake spawner kept no child sender")?;
    let mut samples = Vec::with_capacity(events);
    for n in 0..events {
        let state = if n % 2 == 0 { SessionState::Running } else { SessionState::AwaitingInput };
        let send = async {
            child.send(SessionEventKind::StateChanged(state)).await.context("the child channel closed")
        };
        samples.push(time_progress(send, &mut rig.published, &id).await?);
    }
    Ok(row("progress_path", samples))
}

/// One `progress_path` sample in milliseconds: the clock starts before the child's `send` and stops when the progress
/// event of `id` is observed on the parent's channel.
async fn time_progress(
    send: impl std::future::Future<Output = anyhow::Result<()>>,
    rx: &mut mpsc::Receiver<Published>,
    id: &DelegationId,
) -> anyhow::Result<f64> {
    let start = Instant::now();
    send.await?;
    let received = next_progress(rx, id).await?;
    Ok(progress_sample_ms(start, received))
}

/// Waits for the next progress event of delegation `id` and returns the instant it was received.
async fn next_progress(rx: &mut mpsc::Receiver<Published>, id: &DelegationId) -> anyhow::Result<Instant> {
    loop {
        let msg = tokio::time::timeout(RECV_TIMEOUT, rx.recv())
            .await
            .context("no progress event within 10 s")?
            .context("the sink channel closed")?;
        if let Published::Progress(_, OrchEvent::DelegationProgress { delegation, .. }) = msg
            && &delegation == id
        {
            return Ok(Instant::now());
        }
    }
}

/// Builds a row from raw samples (milliseconds). Empty samples give NaN percentiles, which the check rejects.
fn row(name: &'static str, mut samples: Vec<f64>) -> OrchRow {
    let p50_ms = stats::percentile(&mut samples, 50.0).unwrap_or(f64::NAN);
    let p95_ms = stats::percentile(&mut samples, 95.0).unwrap_or(f64::NAN);
    OrchRow { name, p50_ms, p95_ms, samples: samples.len() }
}

/// Reads the baseline file. A missing file is the unmeasured baseline.
///
/// # Errors
///
/// Fails if the file exists but is not a valid baseline.
pub fn read_baseline(path: &Path) -> anyhow::Result<OrchBaseline> {
    if !path.exists() {
        return Ok(OrchBaseline { measured: false, dispatch_p95_ms: None, progress_p95_ms: None });
    }
    let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    serde_json::from_str(&text)
        .with_context(|| format!("{} is not a valid orchestration baseline", path.display()))
}

/// Writes the rows of a reference run as the baseline (`measured: true`).
///
/// # Errors
///
/// Fails if the file cannot be written.
pub fn write_baseline(path: &Path, rows: &[OrchRow]) -> anyhow::Result<()> {
    let p95 = |name: &str| rows.iter().find(|r| r.name == name).map(|r| r.p95_ms);
    let baseline = OrchBaseline {
        measured: true,
        dispatch_p95_ms: p95("dispatch"),
        progress_p95_ms: p95("progress_path"),
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("cannot create {}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(&baseline).context("cannot serialise the baseline")?;
    std::fs::write(path, json + "\n").with_context(|| format!("cannot write {}", path.display()))
}

/// Halt is never engaged in the benches.
struct NeverHalted;

impl HaltCheck for NeverHalted {
    fn is_engaged(&self) -> bool {
        false
    }
}

/// In-process spawner: writes the child row, keeps the child's event sender for the bench and waits `delay` in `spawn`.
#[derive(Clone)]
struct FakeAgent {
    store: Arc<Store>,
    delay: Duration,
    next: Arc<AtomicUsize>,
    senders: Arc<Mutex<Vec<mpsc::Sender<SessionEventKind>>>>,
    receivers: Arc<Mutex<HashMap<SessionId, mpsc::Receiver<SessionEventKind>>>>,
}

impl SessionSpawner for FakeAgent {
    fn spawn(&self, spec: SessionSpec) -> BoxFuture<'_, Result<SessionId, SpawnError>> {
        Box::pin(async move {
            if !self.delay.is_zero() {
                tokio::time::sleep(self.delay).await;
            }
            let n = self.next.fetch_add(1, Ordering::SeqCst);
            let id = SessionId::new(format!("bench-child-{n}"));
            self.store
                .insert_session(&session_info(id.as_str(), spec.target.agent.as_str()))
                .map_err(|e| SpawnError::Failed(e.to_string()))?;
            let (tx, rx) = mpsc::channel(CHILD_EVENT_CAPACITY);
            lock(&self.senders).push(tx);
            lock(&self.receivers).insert(id.clone(), rx);
            Ok(id)
        })
    }

    fn stop(&self, _id: SessionId, _reason: StopReason) -> BoxFuture<'_, Result<(), SpawnError>> {
        Box::pin(async { Ok::<(), SpawnError>(()) })
    }

    fn subscribe(
        &self,
        id: SessionId,
    ) -> BoxFuture<'_, Result<mpsc::Receiver<SessionEventKind>, SpawnError>> {
        Box::pin(async move { lock(&self.receivers).remove(&id).ok_or(SpawnError::NotFound) })
    }

    fn answer(
        &self,
        _id: SessionId,
        _request: dirigent_types::QuestionId,
        _resolution: dirigent_types::QuestionResolution,
    ) -> BoxFuture<'_, Result<(), SpawnError>> {
        Box::pin(async { Err(SpawnError::Failed("not used by the orchestration benches".to_owned())) })
    }
}

/// The service under test with one parent session.
struct Rig {
    service: DelegationService<FakeAgent, SystemClock>,
    agent: FakeAgent,
    parent: SessionId,
    published: mpsc::Receiver<Published>,
}

impl Rig {
    fn new(spawn_delay: Duration) -> anyhow::Result<Self> {
        let store = Arc::new(Store::open_in_memory().context("cannot open the in-memory store")?);
        let parent = SessionId::new("bench-parent");
        store
            .insert_session(&session_info(parent.as_str(), "bench"))
            .context("cannot write the parent session")?;
        let agent = FakeAgent {
            store: Arc::clone(&store),
            delay: spawn_delay,
            next: Arc::new(AtomicUsize::new(0)),
            senders: Arc::new(Mutex::new(Vec::new())),
            receivers: Arc::new(Mutex::new(HashMap::new())),
        };
        let (sink, published) = ChannelSink::new(SINK_CAPACITY);
        let service =
            DelegationService::new(store, agent.clone(), Arc::new(NeverHalted), Arc::new(sink), SystemClock);
        Ok(Self { service, agent, parent, published })
    }
}

fn request(parent: &SessionId) -> DelegationRequest {
    DelegationRequest {
        parent: parent.clone(),
        target: AgentRef { agent: AgentId::new("bench"), profile: None },
        prompt: "bench prompt".to_owned(),
        budget: TaskBudget::default(),
        ask: AskPolicy::FailClosed,
        sandbox: SandboxPolicy::default(),
    }
}

fn session_info(id: &str, agent: &str) -> SessionInfo {
    SessionInfo {
        id: SessionId::new(id),
        agent_id: AgentId::new(agent),
        title: id.to_owned(),
        cwd: "/tmp/bench".to_owned(),
        state: SessionState::Idle,
        created_at_ms: 1,
        updated_at_ms: 1,
        project_id: None,
        archived_at_ms: None,
        forked_from: None,
        activity: None,
        agent_session_id: None,
        profile: None,
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    fn rows(dispatch: f64, progress: f64) -> Vec<OrchRow> {
        vec![
            OrchRow { name: "dispatch", p50_ms: 1.0, p95_ms: dispatch, samples: 10 },
            OrchRow { name: "progress_path", p50_ms: 1.0, p95_ms: progress, samples: 10 },
        ]
    }

    fn baseline(dispatch: f64, progress: f64) -> OrchBaseline {
        OrchBaseline { measured: true, dispatch_p95_ms: Some(dispatch), progress_p95_ms: Some(progress) }
    }

    #[test]
    fn progress_is_measured_from_the_child_send() {
        // Break check: a sample taken at the parent's receive would read 0 here, not the 40 ms delay.
        let sent = Instant::now();
        let observed = sent + Duration::from_millis(40);
        let ms = progress_sample_ms(sent, observed);
        assert!((ms - 40.0).abs() < 0.001, "reported {ms} ms");
    }

    #[tokio::test]
    async fn time_progress_reports_the_delay_from_the_child_send() {
        // The event reaches the parent's channel 40 ms after the child's send; the sample must read at least 40 ms.
        // Timed from the parent's receive it would read about 0 ms.
        let id = DelegationId::new("d1");
        let (tx, mut rx) = mpsc::channel(4);
        let progress = OrchEvent::DelegationProgress {
            delegation: id.clone(),
            progress: dirigent_types::DelegationProgress {
                status: SessionState::Running,
                turns: 0,
                last_message_excerpt: None,
                updated_at_ms: 1,
            },
        };
        let send = async move {
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(40)).await;
                let _ = tx.send(Published::Progress(SessionId::new("parent"), progress)).await;
            });
            Ok(())
        };
        let ms = time_progress(send, &mut rx, &id).await.unwrap();
        assert!((40.0..2000.0).contains(&ms), "reported {ms} ms, expected the 40 ms delay");
    }

    #[test]
    fn twelve_percent_slower_fails_and_names_the_benchmark() {
        let result = check(&rows(11.2, 1.0), &baseline(10.0, 1.0));
        assert!(!result.passed());
        let line = result.failures.iter().find(|f| f.contains("dispatch")).expect("named");
        assert!(line.contains("+12.0 %"), "{line}");
    }

    #[test]
    fn eight_percent_slower_passes() {
        let result = check(&rows(10.8, 1.08), &baseline(10.0, 1.0));
        assert!(result.passed(), "{:?}", result.failures);
    }

    #[test]
    fn absolute_target_fails_even_without_a_baseline() {
        let unrecorded = OrchBaseline { measured: false, dispatch_p95_ms: None, progress_p95_ms: None };
        let result = check(&rows(200.0, 1.0), &unrecorded);
        assert!(!result.passed());
        assert!(result.failures[0].contains("150"));
    }

    #[test]
    fn missing_baseline_passes_with_a_note() {
        let unrecorded = OrchBaseline { measured: false, dispatch_p95_ms: None, progress_p95_ms: None };
        let result = check(&rows(10.0, 1.0), &unrecorded);
        assert!(result.passed());
        assert_eq!(result.notes.len(), 2);
    }

    #[test]
    fn row_from_samples_has_nearest_rank_percentiles() {
        let r = row("dispatch", (1..=100).map(f64::from).collect());
        assert_eq!(r.p50_ms, 50.0);
        assert_eq!(r.p95_ms, 95.0);
        assert_eq!(r.samples, 100);
    }
}
