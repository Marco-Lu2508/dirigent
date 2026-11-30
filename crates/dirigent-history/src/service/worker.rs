//! The worker thread: the only writer of the catalog and the index.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Instant;

use dirigent_types::AgentId;

use super::dirigent::{self, Fed};
use super::notifier::Notifier;
use super::watch::Watcher;
use super::{Core, Job, ServicePhase, indexing};
use crate::error::HistoryError;
use crate::registry::{KnownStamps, ScanDiff};

/// Starts the worker thread `dirigent-history`.
pub(super) fn spawn(core: Arc<Core>, rx: Receiver<Job>, tx: Sender<Job>) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new().name("dirigent-history".to_owned()).spawn(move || run(&core, &rx, &tx))
}

/// Everything that arrived since the worker last looked, merged into one round of work.
#[derive(Default)]
struct Work {
    paths: BTreeSet<PathBuf>,
    agents: Vec<AgentId>,
    all: bool,
    fed: Vec<Fed>,
    jobs: usize,
    stop: bool,
}

impl Work {
    fn add(&mut self, job: Job) {
        match job {
            Job::Paths(paths) => self.paths.extend(paths),
            Job::Refresh(None) => self.all = true,
            Job::Refresh(Some(agent)) => {
                if !self.agents.contains(&agent) {
                    self.agents.push(agent);
                }
            }
            Job::Dirigent { meta, transcript, dirigent_session } => {
                self.fed.push(Fed { meta, transcript, dirigent_session });
            }
            Job::Stop => {
                self.stop = true;
                return;
            }
        }
        self.jobs += 1;
    }
}

fn run(core: &Arc<Core>, rx: &Receiver<Job>, tx: &Sender<Job>) {
    let mut watcher = Watcher::start(core, tx);
    core.shared.set_polled(watcher.polled_agents());
    let mut notifier = Notifier::new(core);
    let config = &core.config;
    let mut next_rescan = Instant::now() + config.rescan_every;
    let mut next_poll = Instant::now() + config.poll_every;
    loop {
        let mut wait = next_rescan.min(next_poll).saturating_duration_since(Instant::now());
        if let Some(due) = notifier.wait() {
            wait = wait.min(due);
        }
        let mut work = Work::default();
        match rx.recv_timeout(wait) {
            Ok(job) => work.add(job),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        while let Ok(job) = rx.try_recv() {
            work.add(job);
        }
        if work.stop || core.is_stopping() {
            break;
        }
        let now = Instant::now();
        if now >= next_rescan {
            work.all = true;
            next_rescan = now + config.rescan_every;
        }
        if now >= next_poll {
            next_poll = now + config.poll_every;
            let polled = watcher.polled_agents();
            watcher.retry();
            core.shared.set_polled(watcher.polled_agents());
            for agent in polled {
                if !work.agents.contains(&agent) {
                    work.agents.push(agent);
                }
            }
        }
        // A wake-up for the notifier or a timer that brought no work must not flip the phase to Scanning: a caller
        // that just saw Idle would see the service busy again with nothing to do.
        let has_work = work.all || !work.paths.is_empty() || !work.agents.is_empty() || !work.fed.is_empty();
        if has_work {
            process(core, &work.paths, &work.agents, work.all, work.fed, &mut notifier);
        }
        notifier.fire_if_due(core);
        core.shared.job_finished(work.jobs);
    }
}

/// One round: find changes, apply them, bring the index up to date, then take in Dirigent's own sessions.
fn process(
    core: &Core,
    paths: &BTreeSet<PathBuf>,
    agents: &[AgentId],
    all: bool,
    fed: Vec<Fed>,
    notifier: &mut Notifier,
) {
    core.shared.set_phase(ServicePhase::Scanning);
    if all {
        refresh_all(core);
    } else {
        refresh_some(core, paths, agents);
    }
    indexing::flush(core, notifier);
    for session in fed {
        if core.is_stopping() {
            break;
        }
        if let Err(err) = dirigent::upsert(core, session, notifier) {
            report(core, "recording a Dirigent session", &err);
        }
    }
    core.shared.set_phase(ServicePhase::Scanning);
}

/// The stamps the catalog holds for `agent`, without the pseudo-locations of Dirigent-only sessions (they
/// belong to no store, so a scan must never report them as removed).
fn known(core: &Core, agent: &AgentId) -> KnownStamps {
    let mut known = core.catalog.known_stamps(agent).unwrap_or_else(|err| {
        report(core, "reading the stamps", &err);
        KnownStamps::new()
    });
    known.retain(|location, _| !dirigent::is_dirigent_location(location));
    known
}

fn refresh_all(core: &Core) {
    let known: HashMap<AgentId, KnownStamps> =
        core.registry.agent_ids().into_iter().map(|agent| (agent.clone(), known(core, &agent))).collect();
    for (agent, result) in core.registry.refresh_all(&known, core.config.load_threads) {
        apply(core, &agent, result);
    }
}

fn refresh_some(core: &Core, paths: &BTreeSet<PathBuf>, agents: &[AgentId]) {
    let mut by_agent: Vec<(AgentId, Vec<PathBuf>)> = Vec::new();
    for path in paths {
        for agent in core.registry.agents_watching(path) {
            if agents.contains(&agent) {
                continue;
            }
            match by_agent.iter_mut().find(|(known, _)| *known == agent) {
                Some((_, list)) => list.push(path.clone()),
                None => by_agent.push((agent, vec![path.clone()])),
            }
        }
    }
    for (agent, list) in by_agent {
        if core.is_stopping() {
            return;
        }
        let result = core.registry.refresh_paths(&agent, &list, &known(core, &agent));
        apply(core, &agent, result);
    }
    for agent in agents {
        if core.is_stopping() {
            return;
        }
        apply(core, agent, core.registry.refresh(agent, &known(core, agent)));
    }
}

fn apply(core: &Core, agent: &AgentId, result: Result<ScanDiff, HistoryError>) {
    match result.and_then(|diff| core.catalog.apply(agent, &diff)) {
        Ok(()) => core.shared.set_scanned(agent),
        Err(err) => report(core, &format!("refreshing {agent}"), &err),
    }
}

/// Logs a problem and keeps it for the status.
pub(super) fn report(core: &Core, what: &str, err: &HistoryError) {
    tracing::warn!(%err, "history: {what} failed");
    core.shared.set_error(format!("{what}: {err}"));
}
