//! Acceptance tests 10 to 12 of CO9 (the task source seam) plus the guards of the pickup driver. Test 13 is a mutation
//! and was NOT run: fast mode skips mutations.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "support/fake_merge.rs"]
mod fake_merge;
#[path = "support/fake_spawner.rs"]
mod fake_spawner;
#[path = "support/task_world.rs"]
mod task_world;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use dirigent_sched::runner::Scheduler;
use dirigent_sched::source::{
    ManualSource, PickupPolicy, SourceError, TaskPickup, TaskSource, Watermark, stored_watermark,
};
use dirigent_sched::store::AutomationStore;
use dirigent_types::{ProjectId, TaskDraft, TaskState, UserId};
use fake_merge::review_service;
use task_world::World;

/// A source that counts its calls, remembers the watermarks it was given and returns fixed drafts.
struct FakeSource {
    calls: AtomicUsize,
    seen: Mutex<Vec<Watermark>>,
    drafts: Vec<TaskDraft>,
    next: Watermark,
    fail: bool,
}

impl FakeSource {
    fn new(drafts: Vec<TaskDraft>, next: u64) -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            seen: Mutex::new(Vec::new()),
            drafts,
            next: Watermark(next),
            fail: false,
        })
    }
}

impl TaskSource for FakeSource {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn pickup(&self, since: Watermark) -> Result<Vec<TaskDraft>, SourceError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.seen.lock().expect("seen lock").push(since);
        if self.fail {
            return Err(SourceError::Unavailable);
        }
        Ok(if since < self.next { self.drafts.clone() } else { Vec::new() })
    }

    fn watermark_after(&self, _since: Watermark) -> Watermark {
        self.next
    }
}

struct Rig {
    world: World,
    scheduler: Scheduler,
}

fn build_rig(make: impl FnOnce(&World) -> Arc<FakeSource>) -> (Rig, Arc<FakeSource>) {
    let world = World::new();
    let source = make(&world);
    let (service, _) = review_service(&world, None);
    let pickup = TaskPickup::new(
        Arc::new(service),
        Arc::clone(&world.store),
        Arc::clone(&source) as Arc<dyn TaskSource>,
        UserId::new("u1"),
    );
    let automations = AutomationStore::open(&world.db).expect("automation store");
    let scheduler = Scheduler::new(automations, Vec::new(), "test", Duration::from_secs(30))
        .with_pickup(Arc::new(pickup));
    (Rig { world, scheduler }, source)
}

fn drafts_of(world: &World) -> usize {
    world.store.orch().task_ids_in_state(TaskState::Draft).expect("drafts").len()
}

/// 10: with the policy off (the default) the scheduler tick never calls the source.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn off_policy_never_calls_the_source() {
    let (rig, source) = build_rig(|world| FakeSource::new(vec![world.draft("a"), world.draft("b")], 5));
    assert_eq!(PickupPolicy::load(&rig.world.store, &rig.world.project), PickupPolicy::Off);
    for _ in 0..2 {
        let report = rig.scheduler.tick(Utc::now()).await;
        assert_eq!(report.pickup.expect("pickup ran").asked, 0);
    }
    assert_eq!(source.calls.load(Ordering::SeqCst), 0);
    assert_eq!(drafts_of(&rig.world), 0);
}

/// 11: with the opt-in, one tick creates both drafts in `draft` and stores the source's watermark; the next tick asks
/// from that watermark and creates nothing more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opt_in_creates_drafts_and_advances_the_watermark() {
    let (rig, source) = build_rig(|world| FakeSource::new(vec![world.draft("a"), world.draft("b")], 7));
    PickupPolicy::OptIn.save(&rig.world.store, &rig.world.project).expect("opt in");
    let report = rig.scheduler.tick(Utc::now()).await.pickup.expect("pickup ran");
    assert_eq!((report.asked, report.created.len(), report.skipped), (1, 2, 0));
    assert_eq!(report.errors, Vec::<String>::new());
    assert_eq!(drafts_of(&rig.world), 2);
    for id in &report.created {
        assert_eq!(rig.world.state(id), TaskState::Draft);
    }
    assert_eq!(stored_watermark(&rig.world.store, "fake", &rig.world.project), Watermark(7));
    let again = rig.scheduler.tick(Utc::now()).await.pickup.expect("pickup ran");
    assert_eq!(again.created.len(), 0);
    assert_eq!(drafts_of(&rig.world), 2);
    assert_eq!(*source.seen.lock().expect("seen"), vec![Watermark(0), Watermark(7)]);
    let audit = rig.world.audit();
    assert!(audit.iter().filter(|row| row.0 == "created").all(|row| row.1 == "user" && row.2 == "u1"));
}

/// 12: the manual source has nothing to pick up and keeps the watermark.
#[test]
fn manual_source_is_empty() {
    let source = ManualSource;
    assert_eq!(source.pickup(Watermark(0)), Ok(Vec::new()));
    assert_eq!(source.watermark_after(Watermark(9)), Watermark(9));
    assert_eq!(source.name(), "manual");
}

/// A draft of another project is dropped, and a failing source leaves the watermark where it was.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn foreign_drafts_are_dropped_and_failures_keep_the_watermark() {
    let (rig, source) = build_rig(|world| {
        let mut foreign = world.draft("foreign");
        foreign.project = ProjectId::new("not-this-project");
        FakeSource::new(vec![foreign, world.draft("mine")], 3)
    });
    PickupPolicy::OptIn.save(&rig.world.store, &rig.world.project).expect("opt in");
    let report = rig.scheduler.tick(Utc::now()).await.pickup.expect("pickup ran");
    assert_eq!((report.created.len(), report.skipped), (1, 1));
    assert_eq!(drafts_of(&rig.world), 1);
    drop(source);
    let (failing, source) = build_rig(|_| {
        Arc::new(FakeSource {
            calls: AtomicUsize::new(0),
            seen: Mutex::new(Vec::new()),
            drafts: Vec::new(),
            next: Watermark(4),
            fail: true,
        })
    });
    PickupPolicy::OptIn.save(&failing.world.store, &failing.world.project).expect("opt in");
    let report = failing.scheduler.tick(Utc::now()).await.pickup.expect("pickup ran");
    assert_eq!(report.errors.len(), 1);
    assert_eq!(source.calls.load(Ordering::SeqCst), 1);
    assert_eq!(stored_watermark(&failing.world.store, "fake", &failing.world.project), Watermark(0));
}
