//! The budget meter of task runs (CO6): the seam between the run watcher and the CO4 ledger.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use dirigent_drivers::sandbox::Clock;
use dirigent_types::orch::{TaskBudget, TaskRunId};

use crate::budget::{BudgetLedger, BudgetVerdict, RunKey, UsageDelta, UsageSink};

/// Counts the usage of task runs against their budget.
pub trait TaskMeter: Send + Sync + 'static {
    /// Starts counting `run` against `budget`.
    fn open(&self, run: &TaskRunId, budget: TaskBudget);

    /// Charges one finished agent turn to `run` and says whether a limit is reached.
    fn charge_turn(&self, run: &TaskRunId) -> BudgetVerdict;
}

/// A [`TaskMeter`] over a [`BudgetLedger`]. The driver reports no cost per turn, so a run with a cost limit is stopped
/// at its first turn (the money rule of the ledger).
pub struct LedgerMeter<C: Clock, S: UsageSink + Send + 'static> {
    ledger: Mutex<BudgetLedger<C, S>>,
}

impl<C: Clock, S: UsageSink + Send + 'static> LedgerMeter<C, S> {
    /// A meter whose ledger reads time from `clock` and persists to `sink`.
    pub fn new(clock: C, sink: S) -> Self {
        Self { ledger: Mutex::new(BudgetLedger::new(clock, sink)) }
    }
}

impl<C: Clock, S: UsageSink + Send + 'static> TaskMeter for LedgerMeter<C, S> {
    fn open(&self, run: &TaskRunId, budget: TaskBudget) {
        let mut ledger = self.ledger.lock().unwrap_or_else(PoisonError::into_inner);
        ledger.open(RunKey::Task(run.clone()), budget);
    }

    fn charge_turn(&self, run: &TaskRunId) -> BudgetVerdict {
        let mut ledger = self.ledger.lock().unwrap_or_else(PoisonError::into_inner);
        let delta = UsageDelta { turns: 1, cost_micro: None, elapsed: Duration::ZERO };
        ledger.charge(&RunKey::Task(run.clone()), delta)
    }
}
