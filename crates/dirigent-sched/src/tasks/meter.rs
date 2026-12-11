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

    /// Charges one finished turn with the cost the driver reported for it (`None` when it reported none).
    /// Meters that cannot take a cost keep the default, which charges the turn without one.
    fn charge_turn_with_cost(&self, run: &TaskRunId, cost_micro: Option<u64>) -> BudgetVerdict {
        let _ = cost_micro;
        self.charge_turn(run)
    }

    /// Charges cost reported mid-turn (a `UsageUpdated` event) without counting a turn, so a cost limit stops
    /// the session before the turn ends. The default counts nothing.
    fn charge_cost(&self, _run: &TaskRunId, _cost_micro: u64) -> BudgetVerdict {
        BudgetVerdict::Ok
    }
}

/// A [`TaskMeter`] over a [`BudgetLedger`]. The cost a turn is charged with is the driver's reported delta
/// since the previous charge (see `watch`); a driver that reports no cost charges `None`, which the ledger
/// records as unknown but does not stop on (a cost limit is a ceiling on reported cost).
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
        self.charge_turn_with_cost(run, None)
    }

    fn charge_turn_with_cost(&self, run: &TaskRunId, cost_micro: Option<u64>) -> BudgetVerdict {
        let mut ledger = self.ledger.lock().unwrap_or_else(PoisonError::into_inner);
        let delta = UsageDelta { turns: 1, cost_micro, elapsed: Duration::ZERO };
        ledger.charge(&RunKey::Task(run.clone()), delta)
    }

    fn charge_cost(&self, run: &TaskRunId, cost_micro: u64) -> BudgetVerdict {
        let mut ledger = self.ledger.lock().unwrap_or_else(PoisonError::into_inner);
        let delta = UsageDelta { turns: 0, cost_micro: Some(cost_micro), elapsed: Duration::ZERO };
        ledger.charge(&RunKey::Task(run.clone()), delta)
    }
}
