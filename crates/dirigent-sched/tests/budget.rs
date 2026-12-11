//! Acceptance tests of the budget ledger (CO4). The clock is fake: tests move it by hand and never sleep.
#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may panic on setup failures

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dirigent_drivers::sandbox::Clock;
use dirigent_sched::budget::{BudgetLedger, BudgetVerdict, RunKey, RunUsage, UsageDelta, UsageSink};
use dirigent_sched::tasks::state::BudgetDimension;
use dirigent_types::orch::{DelegationId, TaskBudget, TaskRunId};

/// A clock that only moves when a test advances it.
#[derive(Clone)]
struct FakeClock(Arc<Mutex<Instant>>);

impl FakeClock {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }

    fn advance(&self, by: Duration) {
        let mut now = self.0.lock().expect("clock lock");
        *now += by;
    }

    fn set_back(&self, by: Duration) {
        let mut now = self.0.lock().expect("clock lock");
        *now = now.checked_sub(by).expect("test instant is far enough from the epoch");
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        *self.0.lock().expect("clock lock")
    }
}

/// A sink that keeps the counts in memory and can be cloned to share them with a second ledger.
#[derive(Clone, Default)]
struct MemorySink(Arc<Mutex<HashMap<RunKey, RunUsage>>>);

impl UsageSink for MemorySink {
    fn load(&self, run: &RunKey) -> Option<RunUsage> {
        self.0.lock().expect("sink lock").get(run).copied()
    }

    fn save(&self, run: &RunKey, usage: RunUsage) {
        self.0.lock().expect("sink lock").insert(run.clone(), usage);
    }
}

fn run_a() -> RunKey {
    RunKey::Delegation(DelegationId::new("del-a"))
}

fn run_b() -> RunKey {
    RunKey::Task(TaskRunId::new("run-b"))
}

fn turns(n: u32) -> UsageDelta {
    UsageDelta { turns: n, cost_micro: None, elapsed: Duration::ZERO }
}

fn cost(micro: u64) -> UsageDelta {
    UsageDelta { turns: 0, cost_micro: Some(micro), elapsed: Duration::ZERO }
}

fn budget(max_turns: u32, max_runtime_secs: u64, max_cost_micro: Option<u64>) -> TaskBudget {
    TaskBudget { max_runtime_secs, max_turns, max_cost_micro }
}

/// Test 1: forty turns fit, the forty-first does not.
#[test]
fn turns_limit_is_exceeded_after_the_last_allowed_turn() {
    let clock = FakeClock::new();
    let mut ledger = BudgetLedger::new(clock, MemorySink::default());
    ledger.open(run_a(), budget(40, 1800, None));
    assert_eq!(ledger.charge(&run_a(), turns(40)), BudgetVerdict::Ok);
    assert_eq!(ledger.charge(&run_a(), turns(1)), BudgetVerdict::Exceeded(BudgetDimension::Turns));
}

/// Test 2: exactly at the runtime limit counts as exceeded.
#[test]
fn runtime_limit_is_exceeded_exactly_at_the_limit() {
    let clock = FakeClock::new();
    let mut ledger = BudgetLedger::new(clock.clone(), MemorySink::default());
    ledger.open(run_a(), budget(40, 1800, None));
    clock.advance(Duration::from_mins(30));
    assert_eq!(ledger.charge(&run_a(), turns(0)), BudgetVerdict::Exceeded(BudgetDimension::Runtime));
}

/// Test 3: a cost of 999 then 2 against a limit of 1000 is Ok, then Exceeded(Cost).
#[test]
fn cost_limit_is_exceeded_when_the_sum_passes_it() {
    let clock = FakeClock::new();
    let mut ledger = BudgetLedger::new(clock, MemorySink::default());
    ledger.open(run_a(), budget(40, 1800, Some(1000)));
    assert_eq!(ledger.charge(&run_a(), cost(999)), BudgetVerdict::Ok);
    assert_eq!(ledger.charge(&run_a(), cost(2)), BudgetVerdict::Exceeded(BudgetDimension::Cost));
}

/// Test 4: no cost limit and no reported cost: turns are charged, the verdict is Ok, `cost_unknown` is recorded.
#[test]
fn unknown_cost_without_a_cost_limit_is_recorded_not_an_error() {
    let clock = FakeClock::new();
    let mut ledger = BudgetLedger::new(clock, MemorySink::default());
    ledger.open(run_a(), budget(40, 1800, None));
    assert_eq!(ledger.charge(&run_a(), turns(3)), BudgetVerdict::Ok);
    let usage = ledger.usage(&run_a()).expect("run is open");
    assert!(usage.cost_unknown);
    assert_eq!(usage.turns, 3);
}

/// Test 4b (P0 budget semantics): a cost limit is a ceiling on the *reported* cost, not a fail-fast rule.
/// A charge without reported cost does not stop the run (it is recorded as unknown); only a reported
/// cumulative cost above the limit exceeds it. (The old money rule stopped every limited run after turn 1.)
#[test]
fn unknown_cost_with_a_cost_limit_does_not_stop_the_run() {
    let clock = FakeClock::new();
    let mut ledger = BudgetLedger::new(clock, MemorySink::default());
    ledger.open(run_a(), budget(40, 1800, Some(1000)));
    assert_eq!(ledger.charge(&run_a(), turns(1)), BudgetVerdict::Ok);
    let usage = ledger.usage(&run_a()).expect("run is open");
    assert!(usage.cost_unknown, "the unknown cost is still recorded");
    assert_eq!(ledger.charge(&run_a(), cost(1001)), BudgetVerdict::Exceeded(BudgetDimension::Cost));
}

/// Test 5: exhausting run A leaves run B untouched.
#[test]
fn exhausting_one_run_does_not_affect_another() {
    let clock = FakeClock::new();
    let mut ledger = BudgetLedger::new(clock, MemorySink::default());
    ledger.open(run_a(), budget(2, 1800, None));
    ledger.open(run_b(), budget(2, 1800, None));
    assert_eq!(ledger.charge(&run_a(), turns(3)), BudgetVerdict::Exceeded(BudgetDimension::Turns));
    assert_eq!(ledger.charge(&run_b(), turns(1)), BudgetVerdict::Ok);
}

/// Test 6: counts written through to the sink come back after the ledger is dropped and rebuilt.
#[test]
fn counts_are_restored_from_the_store_after_a_rebuild() {
    let sink = MemorySink::default();
    let clock = FakeClock::new();
    {
        let mut ledger = BudgetLedger::new(clock.clone(), sink.clone());
        ledger.open(run_a(), budget(40, 1800, None));
        clock.advance(Duration::from_secs(90));
        assert_eq!(ledger.charge(&run_a(), turns(5)), BudgetVerdict::Ok);
    }
    let mut rebuilt = BudgetLedger::new(clock.clone(), sink);
    rebuilt.open(run_a(), budget(40, 1800, None));
    let usage = rebuilt.usage(&run_a()).expect("run is open");
    assert_eq!(usage.turns, 5);
    assert_eq!(usage.runtime, Duration::from_secs(90));
}

/// Test 7: a clock that reads earlier than the start gives zero elapsed time and no panic.
#[test]
fn clock_before_the_start_counts_zero_elapsed() {
    let clock = FakeClock::new();
    let mut ledger = BudgetLedger::new(clock.clone(), MemorySink::default());
    ledger.open(run_a(), budget(40, 1800, None));
    clock.set_back(Duration::from_secs(5));
    assert_eq!(ledger.charge(&run_a(), turns(1)), BudgetVerdict::Ok);
    assert_eq!(ledger.usage(&run_a()).expect("run is open").runtime, Duration::ZERO);
}
