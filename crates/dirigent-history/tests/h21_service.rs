//! Acceptance tests of the history service (docs/plans/P1-history-tasks.md, task H21), over copies of the Claude
//! fixtures in temporary directories. Waits are on channels and condition variables with a bounded patience.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod h21_support;
mod support;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use dirigent_history::{
    HistoryError, HistoryService, SearchFilter, ServicePhase, SessionKey, SourceRegistry,
};
use dirigent_types::{MessageId, StopReason, Transcript, TranscriptItem};
use h21_support::{
    PATIENCE, Probe, SlowSource, append, claude, config, eventually, found, listed, registry, revisions,
    user_record,
};
use support::{BASIC, EDGE, MINIMAL, session_file};

struct Fixture {
    data: tempfile::TempDir,
    _store: tempfile::TempDir,
    projects: std::path::PathBuf,
    probe: Arc<Probe>,
}

fn fixture() -> Fixture {
    let (store, projects) = support::claude_fixtures_copy();
    let probe = Probe::new(&projects);
    Fixture { data: tempfile::tempdir().unwrap(), _store: store, projects, probe }
}

fn start(fixture: &Fixture) -> HistoryService {
    let service = HistoryService::start(config(fixture.data.path()), registry(&fixture.probe)).unwrap();
    assert!(service.wait_idle(PATIENCE), "the initial index did not finish: {:?}", service.status());
    service
}

fn basic_key() -> SessionKey {
    SessionKey::new("claude-code", BASIC)
}

#[test]
fn h21_1_starting_over_the_fixtures_reaches_idle_with_three_sessions() {
    let fixture = fixture();
    let service = start(&fixture);
    let status = service.status();
    assert_eq!((status.phase, status.sessions, status.pending, status.failed), (ServicePhase::Idle, 3, 0, 0));
    assert!(status.revision > 0 && status.polled.is_empty(), "{status:?}");
    let results = service.search(&dirigent_history::SearchQuery::new("README")).unwrap();
    let first = results.first().expect("a hit for README");
    assert_eq!(first.entry.meta.key, basic_key());
    assert!(first.entry.meta.title.as_deref().is_some_and(|title| title.contains("Demo README")));
    assert_eq!(first.entry.project.as_deref(), Some("/home/dev/demo"));
    assert!(first.hit.snippet.is_some());
    let loaded = service.load(&basic_key()).unwrap();
    assert_ne!(loaded.transcript.items.len(), 0);
    assert!(matches!(service.load(&SessionKey::new("claude-code", "nope")), Err(HistoryError::NotFound(_))));
}

#[test]
fn h21_2_an_appended_record_becomes_searchable_through_the_watcher() {
    let fixture = fixture();
    let service = start(&fixture);
    let rx = revisions(&service);
    let before = service.status().revision;
    assert_eq!(found(&service, "zanzibar").len(), 0);
    append(&session_file(&fixture.projects, BASIC), &user_record(BASIC, "u-new", "zanzibar quokka"));
    let revision =
        eventually(&rx, "the appended words are searchable", || found(&service, "zanzibar") == [BASIC]);
    assert!(revision > before, "the callback reported revision {revision}, not above {before}");
}

#[test]
fn h21_3_a_deleted_session_file_leaves_the_list_and_the_search() {
    let fixture = fixture();
    let service = start(&fixture);
    let rx = revisions(&service);
    assert_eq!(found(&service, "README"), [BASIC]);
    std::fs::remove_file(session_file(&fixture.projects, BASIC)).unwrap();
    eventually(&rx, "the deleted session is gone", || {
        !listed(&service).contains(&BASIC.to_owned()) && found(&service, "README").is_empty()
    });
    assert_eq!(listed(&service).len(), 2);
}

#[test]
fn h21_4_a_store_directory_created_after_start_is_picked_up_by_polling() {
    let (store, fixtures) = support::claude_fixtures_copy();
    let projects = store.path().join("created-later");
    let probe = Probe::new(&projects);
    let data = tempfile::tempdir().unwrap();
    let service = HistoryService::start(config(data.path()), registry(&probe)).unwrap();
    assert!(service.wait_idle(PATIENCE));
    assert_eq!(service.status().polled, [claude()], "a missing root is polled");
    assert_eq!(listed(&service).len(), 0);
    let rx = revisions(&service);
    support::copy_dir(&fixtures, &projects);
    eventually(&rx, "the new store is listed", || listed(&service).len() == 3);
    assert!(service.wait_idle(PATIENCE));
    assert!(service.status().polled.is_empty(), "the root is watched once it exists");
    // From now on the watcher carries it.
    append(&session_file(&projects, BASIC), &user_record(BASIC, "u-new", "zanzibar quokka"));
    eventually(&rx, "an append in the new store is searchable", || found(&service, "zanzibar") == [BASIC]);
}

#[test]
fn h21_5_stopping_and_starting_again_reads_no_session() {
    let fixture = fixture();
    start(&fixture).stop();
    assert_eq!(fixture.probe.reads(), (3 + 1, 3), "first start: meta of four files, three transcripts");
    let again = Probe::new(&fixture.projects);
    let service = HistoryService::start(config(fixture.data.path()), registry(&again)).unwrap();
    assert!(service.wait_idle(PATIENCE));
    assert_eq!(again.reads(), (0, 0), "an unchanged store costs no read_meta and no load");
    assert_eq!(service.status().sessions, 3);
    assert_eq!(found(&service, "README"), [BASIC], "the index survived the restart");
}

fn fed_meta(service: &HistoryService, native: &str) -> dirigent_history::SessionMeta {
    let mut meta = service.list(&SearchFilter::default(), None, 10).unwrap().entries.remove(0).meta;
    meta.key = SessionKey::new("claude-code", native);
    meta.title = Some("Fed by Dirigent".into());
    meta
}

#[test]
fn h21_6_dirigent_sessions_keep_the_files_record_and_add_the_link() {
    let fixture = fixture();
    let service = start(&fixture);
    let transcript = Transcript {
        items: vec![
            TranscriptItem::UserMessage {
                id: MessageId::new("u"),
                text: "walrus question".into(),
                attachments: Vec::new(),
            },
            TranscriptItem::AgentMessage { id: MessageId::new("a"), text: "walrus answer".into() },
            TranscriptItem::TurnEnded { stop_reason: StopReason::EndTurn },
        ],
    };
    let file_title = service
        .list(&SearchFilter::default(), None, 10)
        .unwrap()
        .entries
        .iter()
        .find(|entry| entry.meta.key == basic_key())
        .unwrap()
        .meta
        .title
        .clone();
    service.upsert_dirigent(fed_meta(&service, BASIC), transcript.clone(), "dirigent-1".into());
    service.upsert_dirigent(fed_meta(&service, "only-dirigent"), transcript, "dirigent-2".into());
    assert!(service.wait_idle(PATIENCE));
    let entries = service.list(&SearchFilter::default(), None, 10).unwrap().entries;
    assert_eq!(entries.len(), 4, "the Claude file's session is listed once");
    let basic = entries.iter().find(|entry| entry.meta.key == basic_key()).unwrap();
    assert_eq!(basic.dirigent_session.as_deref(), Some("dirigent-1"));
    assert_eq!(basic.meta.title, file_title, "the record from the agent's store wins");
    assert_ne!(service.load(&basic_key()).unwrap().transcript.items.len(), 0);
    let only = entries.iter().find(|entry| entry.meta.key.native_id == "only-dirigent").unwrap();
    assert_eq!(
        (only.dirigent_session.as_deref(), only.meta.title.as_deref()),
        (Some("dirigent-2"), Some("Fed by Dirigent"))
    );
    assert_eq!(found(&service, "walrus").len(), 1, "only the Dirigent-only session carries the words");
    assert!(matches!(service.load(&only.meta.key), Err(HistoryError::NotFound(_))));
    // A rescan neither removes the Dirigent-only session nor loses the link.
    service.refresh(None);
    assert!(service.wait_idle(PATIENCE));
    assert_eq!(listed(&service).len(), 4);
    assert_eq!(found(&service, "walrus").len(), 1);
}

#[test]
fn h21_7_one_failing_location_is_counted_and_the_others_are_indexed() {
    let fixture = fixture();
    *fixture.probe.fail_meta_of.lock().unwrap() = Some(session_file(&fixture.projects, EDGE));
    let service = start(&fixture);
    let status = service.status();
    assert_eq!((status.failed, status.sessions), (1, 2), "{status:?}");
    // The failure is attributed to its agent, and the scan that met it still completed.
    let claude = dirigent_types::AgentId::new("claude-code");
    assert_eq!(status.failed_by_agent, [(claude.clone(), 1)], "{status:?}");
    let scanned = status.scanned_ms.iter().find(|(agent, _)| *agent == claude).map(|(_, at)| *at);
    assert!(scanned.is_some_and(|at| at > 1_700_000_000_000), "{status:?}");
    let mut listed = listed(&service);
    listed.sort();
    assert_eq!(listed, [BASIC, MINIMAL]);
    assert_eq!(found(&service, "README"), [BASIC]);
}

#[test]
fn h21_8_a_burst_of_appends_calls_the_callback_at_most_twice() {
    let fixture = fixture();
    let mut config = config(fixture.data.path());
    config.notify_interval = Duration::from_secs(2);
    config.debounce = Duration::from_millis(20);
    let service = HistoryService::start(config, registry(&fixture.probe)).unwrap();
    assert!(service.wait_idle(PATIENCE));
    let (tx, rx) = channel();
    service.on_change(Box::new(move |revision| {
        let _ = tx.send(revision);
    }));
    let file = session_file(&fixture.projects, BASIC);
    for n in 0..100 {
        append(&file, &user_record(BASIC, &format!("u-{n}"), &format!("burst{n}")));
        // The burst spreads over many debounce windows, so an unthrottled service would call back many times.
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut calls = 0;
    let deadline = Instant::now() + PATIENCE;
    while found(&service, "burst99") != [BASIC] {
        let left = deadline.saturating_duration_since(Instant::now());
        rx.recv_timeout(left).expect("the last append never became searchable");
        calls += 1;
    }
    calls += rx.try_iter().count();
    assert!((1..=2).contains(&calls), "{calls} callbacks for one burst");
}

#[test]
fn h21_9_stop_returns_within_two_seconds_during_a_large_first_index() {
    let (source, first_load) = SlowSource::new(2_000);
    let mut registry = SourceRegistry::new();
    registry.register(Arc::clone(&source) as Arc<dyn dirigent_history::HistorySource>).unwrap();
    let data = tempfile::tempdir().unwrap();
    let mut config = config(data.path());
    config.commit_every = 10_000;
    config.commit_interval = Duration::from_millis(300);
    config.notify_interval = Duration::from_millis(1);
    let service = HistoryService::start(config, registry).unwrap();
    let revisions = revisions(&service);
    first_load.recv_timeout(PATIENCE).expect("indexing never started");
    // Stop only after results have appeared, so that a commit and a half-finished index are both behind us.
    for _ in 0..2 {
        revisions.recv_timeout(PATIENCE).expect("no index commit was announced");
    }
    assert_eq!(service.status().phase, ServicePhase::Indexing);
    let started = Instant::now();
    service.stop();
    let took = started.elapsed();
    assert!(took < Duration::from_secs(2), "stop took {took:?}");
    let loads = source.loads.load(Ordering::SeqCst);
    assert!(loads < 2_000, "the index was finished ({loads} loads), nothing was interrupted");
    // What was committed stays: the next start resumes with the rest.
    let again = HistoryService::start(h21_support::config(data.path()), SourceRegistry::new()).unwrap();
    assert!(again.wait_idle(PATIENCE));
    let status = again.status();
    assert!(status.sessions > 0 && status.pending > 0, "{status:?}");
}

#[test]
fn h21_10_a_requested_refresh_finds_changes_without_the_watcher() {
    let fixture = fixture();
    let mut config = config(fixture.data.path());
    config.debounce = Duration::from_secs(3600);
    let service = HistoryService::start(config, registry(&fixture.probe)).unwrap();
    assert!(service.wait_idle(PATIENCE));
    append(&session_file(&fixture.projects, BASIC), &user_record(BASIC, "u-new", "zanzibar quokka"));
    service.refresh(Some(claude()));
    assert!(service.wait_idle(PATIENCE));
    assert_eq!(found(&service, "zanzibar"), [BASIC]);
    service.refresh(Some(dirigent_types::AgentId::new("no-such-agent")));
    assert!(service.wait_idle(PATIENCE));
    assert!(service.status().last_error.is_some_and(|error| error.contains("no-such-agent")));
}
