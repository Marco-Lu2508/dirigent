//! Budget ledger of delegations and task runs (CO4). Counts turns, runtime and cost per run and reports which
//! dimension a charge exceeded. Every change is written through to a [`UsageSink`]; a ledger opened again on the same
//! sink restores the counts. Time comes from the injected [`Clock`], never from `Instant::now()` in this module.
//!
//! Cost semantics: a cost limit is a ceiling on the *reported* cost, not a target the run must fail at. A charge
//! without a reported cost records `cost_unknown = true` but does not stop the run: only a reported cumulative cost
//! above the limit exceeds it. (Stopping on unknown cost made every run with a cost limit fail after its first
//! turn on drivers that report no per-turn cost.)

use std::collections::HashMap;
use std::time::{Duration, Instant};

use dirigent_drivers::sandbox::Clock;
use dirigent_types::orch::{DelegationId, TaskBudget, TaskRunId};

use crate::tasks::state::BudgetDimension;

/// A budgeted run: a delegation's child session, or one run of a task.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RunKey {
    /// The child session of a delegation.
    Delegation(DelegationId),
    /// One run of a task.
    Task(TaskRunId),
}

/// What one agent step consumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageDelta {
    /// Agent turns used by this step.
    pub turns: u32,
    /// Cost of this step in micro-units; `None` when the driver reported no cost.
    pub cost_micro: Option<u64>,
    /// Runtime of this step as reported by the driver. The ledger counts the larger of this and the clock's time.
    pub elapsed: Duration,
}

/// The result of a charge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetVerdict {
    /// Every limit still holds.
    Ok,
    /// A limit was reached or passed; the run must stop.
    Exceeded(BudgetDimension),
}

/// The counts of one run, as stored by a [`UsageSink`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunUsage {
    /// Agent turns used so far.
    pub turns: u32,
    /// Cost used so far in micro-units (saturating sum of the reported costs).
    pub cost_micro: u64,
    /// `true` once a charge arrived without a reported cost.
    pub cost_unknown: bool,
    /// Runtime used so far.
    pub runtime: Duration,
}

/// Where the ledger writes its state. The server implements it on the store (the task and delegation rows).
pub trait UsageSink {
    /// The stored counts of a run, or `None` if the run has none yet.
    fn load(&self, run: &RunKey) -> Option<RunUsage>;
    /// Stores the counts of a run after every change.
    fn save(&self, run: &RunKey, usage: RunUsage);
}

/// A run the ledger is counting.
struct OpenRun {
    budget: TaskBudget,
    usage: RunUsage,
    /// Clock reading at the last charge (or at open), the start of the next measured interval.
    mark: Instant,
}

/// Counts the usage of open runs against their [`TaskBudget`].
pub struct BudgetLedger<C: Clock, S: UsageSink> {
    clock: C,
    sink: S,
    runs: HashMap<RunKey, OpenRun>,
}

impl<C: Clock, S: UsageSink> BudgetLedger<C, S> {
    /// An empty ledger that reads time from `clock` and persists to `sink`.
    pub fn new(clock: C, sink: S) -> Self {
        Self { clock, sink, runs: HashMap::new() }
    }

    /// Starts counting `run` against `budget`. Counts already in the sink are restored; the runtime clock starts now.
    pub fn open(&mut self, run: RunKey, budget: TaskBudget) {
        let usage = self.sink.load(&run).unwrap_or_default();
        let mark = self.clock.now();
        self.runs.insert(run, OpenRun { budget, usage, mark });
    }

    /// The counts of an open run, or `None` if the run was never opened.
    #[must_use]
    pub fn usage(&self, run: &RunKey) -> Option<RunUsage> {
        self.runs.get(run).map(|open| open.usage)
    }

    /// Adds `delta` to `run` and returns whether a limit is now reached or passed.
    ///
    /// A charge for a run that was never opened returns `Exceeded(Runtime)`: an unknown run is stopped, not allowed.
    pub fn charge(&mut self, run: &RunKey, delta: UsageDelta) -> BudgetVerdict {
        let now = self.clock.now();
        let Some(open) = self.runs.get_mut(run) else {
            return BudgetVerdict::Exceeded(BudgetDimension::Runtime);
        };
        let clock_elapsed = now.saturating_duration_since(open.mark);
        open.mark = now;
        let measured = clock_elapsed.max(delta.elapsed);
        open.usage.runtime = open.usage.runtime.saturating_add(measured);
        open.usage.turns = open.usage.turns.saturating_add(delta.turns);
        match delta.cost_micro {
            Some(cost) => open.usage.cost_micro = open.usage.cost_micro.saturating_add(cost),
            None => open.usage.cost_unknown = true,
        }
        let verdict = verdict_of(&open.budget, &open.usage);
        self.sink.save(run, open.usage);
        verdict
    }
}

/// The first limit that the counts have reached (runtime) or passed (turns, cost).
fn verdict_of(budget: &TaskBudget, usage: &RunUsage) -> BudgetVerdict {
    if usage.runtime >= Duration::from_secs(budget.max_runtime_secs) {
        return BudgetVerdict::Exceeded(BudgetDimension::Runtime);
    }
    if usage.turns > budget.max_turns {
        return BudgetVerdict::Exceeded(BudgetDimension::Turns);
    }
    // The cost limit is a ceiling on reported cost only. Unknown cost (a driver that reports none) is recorded
    // in `cost_unknown` but never exceeds: failing every limited run after turn one made the limit unusable.
    match budget.max_cost_micro {
        Some(limit) if usage.cost_micro > limit => BudgetVerdict::Exceeded(BudgetDimension::Cost),
        _ => BudgetVerdict::Ok,
    }
}
