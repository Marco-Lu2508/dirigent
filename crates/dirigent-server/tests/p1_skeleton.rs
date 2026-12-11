//! CV-07 acceptance tests: session hooks, the prompt path, the settings service and the bootstrap fields.
//! Tests use a scripted driver (below) or the P0 mock; no real agent and no network beyond 127.0.0.1.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, SessionHandle, StartSession};
use dirigent_protocol::api::ErrorCode;
use dirigent_protocol::routes;
use dirigent_server::app::AppState;
use dirigent_server::config::ServerConfig;
use dirigent_server::hooks::{HookCtx, SessionHook, TurnEnd, TurnTracker};
use dirigent_server::hub::Envelope;
use dirigent_server::prompt::{PromptCall, PromptOrigin, send_prompt};
use dirigent_server::settings::{SETTINGS_KEY, SettingsService};
use dirigent_store::Store;
use dirigent_types::{
    AgentCapabilities, AgentId, AgentInfo, AgentProtocol, AttachmentId, ContextUsage, MessageId,
    SessionEventKind, SessionId, SessionInfo, SessionState, Settings, StopReason, TranscriptItem,
};
use futures::future::BoxFuture;
use serde_json::{Value, json};
use support::{Client, TestServer};
use tokio::sync::mpsc;

/// Agent id of the scripted driver below.
const SCRIPT: &str = "script";

/// A driver whose turns are scripted by the prompt text: `ephemeral` sends a `UsageUpdated` (not stored),
/// `error` ends the turn without `TurnEnded` (the error path), anything else streams a chunk and ends normally.
struct ScriptDriver {
    info: AgentInfo,
}

impl ScriptDriver {
    fn arc() -> Arc<dyn AgentDriver> {
        Arc::new(Self {
            info: AgentInfo {
                id: AgentId::new(SCRIPT),
                name: "Script".to_owned(),
                protocol: AgentProtocol::Acp,
                available: true,
                description: None,
                runtime: None,
            },
        })
    }
}

impl AgentDriver for ScriptDriver {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn start_session(&self, _params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>> {
        Box::pin(async move {
            let (cmd_tx, cmd_rx) = mpsc::channel(32);
            let (evt_tx, evt_rx) = mpsc::channel(256);
            tokio::spawn(run_script(cmd_rx, evt_tx));
            Ok(SessionHandle {
                capabilities: AgentCapabilities::default(),
                agent_session_id: None,
                commands: cmd_tx,
                events: evt_rx,
            })
        })
    }
}

/// The session actor: starts, accepts prompts (each runs as its own scripted turn) and closes.
async fn run_script(mut cmds: mpsc::Receiver<SessionCommand>, events: mpsc::Sender<SessionEventKind>) {
    let _ = events.send(SessionEventKind::StateChanged(SessionState::Starting)).await;
    let _ = events.send(SessionEventKind::StateChanged(SessionState::Idle)).await;
    while let Some(cmd) = cmds.recv().await {
        match cmd {
            SessionCommand::Prompt { text, accepted } => {
                let _ = accepted.send(Ok(()));
                tokio::spawn(script_turn(text, events.clone()));
            }
            SessionCommand::PromptWith { input, accepted } => {
                let _ = accepted.send(Ok(()));
                tokio::spawn(script_turn(input.text, events.clone()));
            }
            SessionCommand::Close => {
                let _ = events.send(SessionEventKind::StateChanged(SessionState::Closed)).await;
                let _ = events.send(SessionEventKind::Closed).await;
                break;
            }
            other => {
                let what = other.name();
                other.refuse(DriverError::Unsupported(what.to_owned()));
            }
        }
    }
}

/// One scripted turn.
async fn script_turn(text: String, events: mpsc::Sender<SessionEventKind>) {
    let _ = events
        .send(SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
            id: MessageId::new(uuid::Uuid::now_v7().to_string()),
            text: text.clone(),
            attachments: Vec::new(),
        }))
        .await;
    let _ = events.send(SessionEventKind::StateChanged(SessionState::Running)).await;
    if text.contains("ephemeral") {
        let usage = ContextUsage { used: 1, size: 10, cost: None, last_turn: None };
        let _ = events.send(SessionEventKind::UsageUpdated(usage)).await;
    }
    let chunk = SessionEventKind::AgentMessageChunk {
        id: MessageId::new(uuid::Uuid::now_v7().to_string()),
        text: "hi".to_owned(),
    };
    let _ = events.send(chunk).await;
    if !text.contains("error") {
        let _ = events.send(SessionEventKind::TurnEnded { stop_reason: StopReason::EndTurn }).await;
    }
    let _ = events.send(SessionEventKind::StateChanged(SessionState::Idle)).await;
}

/// Drops every agent text chunk before it is stored.
struct DropChunks;

impl SessionHook for DropChunks {
    fn filter<'a>(&'a self, _id: &'a SessionId, batch: &'a mut Vec<SessionEventKind>) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            batch.retain(|k| !matches!(k, SessionEventKind::AgentMessageChunk { .. }));
        })
    }
}

/// Records, after each batch, the hook's name and how many events the store holds at that point.
struct Recorder {
    name: &'static str,
    log: Arc<Mutex<Vec<(&'static str, usize)>>>,
}

impl SessionHook for Recorder {
    fn after<'a>(
        &'a self,
        ctx: &'a HookCtx<'a>,
        id: &'a SessionId,
        _batch: &'a [SessionEventKind],
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let stored = ctx.state.store.load_events(id).map_or(0, |events| events.len());
            self.log.lock().unwrap().push((self.name, stored));
        })
    }
}

/// Records the turn end each batch reports.
struct TurnRecorder {
    ends: Arc<Mutex<Vec<Option<TurnEnd>>>>,
}

impl SessionHook for TurnRecorder {
    fn after<'a>(
        &'a self,
        ctx: &'a HookCtx<'a>,
        _id: &'a SessionId,
        _batch: &'a [SessionEventKind],
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            self.ends.lock().unwrap().push(ctx.turn_end.clone());
        })
    }
}

/// A server state over an in-memory store with the scripted driver and the given extra hooks.
fn state_with(hooks: Vec<Arc<dyn SessionHook>>, data_dir: &std::path::Path) -> AppState {
    let config = ServerConfig::new(data_dir.to_path_buf());
    let store = Store::open_in_memory().expect("store");
    AppState::new_with_hooks(config, store, vec![ScriptDriver::arc()], hooks)
}

/// Creates a session on the scripted driver and waits until it is idle.
async fn start_session(state: &AppState, cwd: &std::path::Path) -> SessionInfo {
    let info =
        state.sessions.create(AgentId::new(SCRIPT), Some(cwd.display().to_string())).await.expect("create");
    wait_until("session starts", || idle_count(state, &info.id) >= 1).await;
    info
}

/// Counts the stored `Idle` events of a session: one for the start, one more per finished turn.
fn idle_count(state: &AppState, id: &SessionId) -> usize {
    state
        .store
        .load_events(id)
        .expect("events")
        .iter()
        .filter(|k| matches!(k, SessionEventKind::StateChanged(SessionState::Idle)))
        .count()
}

/// Polls until `ready` holds, failing after ten seconds.
async fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(std::time::Instant::now() < deadline, "timed out waiting for: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Receives the published events of `id` until `idles` `StateChanged(Idle)` events were seen. The store is written
/// before the hub publishes a batch, so a test that saw the stored events must still wait for the published ones.
async fn published_until_idles(
    live: &mut tokio::sync::broadcast::Receiver<(u64, Envelope)>,
    id: &SessionId,
    idles: usize,
) -> Vec<SessionEventKind> {
    let mut published = Vec::new();
    let mut seen = 0;
    while seen < idles {
        let (_, envelope) = tokio::time::timeout(Duration::from_secs(10), live.recv())
            .await
            .unwrap_or_else(|_| panic!("timed out after {seen} of {idles} published Idle events"))
            .expect("hub stream");
        if let Envelope::Session(event) = envelope
            && &event.session_id == id
        {
            if matches!(event.kind, SessionEventKind::StateChanged(SessionState::Idle)) {
                seen += 1;
            }
            published.push(event.kind);
        }
    }
    published
}

/// Test 1: a filtered event is neither stored nor published; the rest of the turn still is.
#[tokio::test]
async fn filtered_event_is_neither_stored_nor_published() {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = state_with(vec![Arc::new(DropChunks)], dir.path());
    let mut live = state.hub.subscribe(None).live;
    let info = start_session(&state, dir.path()).await;

    send_prompt(
        &state,
        &info.id,
        PromptCall { text: "hello".into(), attachments: vec![], origin: PromptOrigin::User },
    )
    .await
    .expect("prompt");
    wait_until("turn ends", || idle_count(&state, &info.id) >= 2).await;

    let stored = state.store.load_events(&info.id).expect("events");
    assert!(!stored.iter().any(|k| matches!(k, SessionEventKind::AgentMessageChunk { .. })));
    let published = published_until_idles(&mut live, &info.id, 2).await;
    assert!(!published.iter().any(|k| matches!(k, SessionEventKind::AgentMessageChunk { .. })));
    assert!(published.iter().any(|k| matches!(k, SessionEventKind::StateChanged(SessionState::Idle))));
}

/// Test 2: an ephemeral event is published and absent from the stored log.
#[tokio::test]
async fn ephemeral_event_is_published_but_not_stored() {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = state_with(vec![], dir.path());
    let mut live = state.hub.subscribe(None).live;
    let info = start_session(&state, dir.path()).await;

    send_prompt(
        &state,
        &info.id,
        PromptCall { text: "ephemeral".into(), attachments: vec![], origin: PromptOrigin::User },
    )
    .await
    .expect("prompt");
    wait_until("turn ends", || idle_count(&state, &info.id) >= 2).await;

    let stored = state.store.load_events(&info.id).expect("events");
    assert!(!stored.iter().any(|k| matches!(k, SessionEventKind::UsageUpdated(_))));
    let published = published_until_idles(&mut live, &info.id, 2).await;
    assert!(published.iter().any(|k| matches!(k, SessionEventKind::UsageUpdated(_))));
}

/// Test 3: `after` hooks run after the publish, once per batch, in registration order.
#[tokio::test]
async fn after_hooks_run_after_store_in_registration_order() {
    let dir = tempfile::tempdir().expect("tempdir");
    let log = Arc::new(Mutex::new(Vec::new()));
    let hooks: Vec<Arc<dyn SessionHook>> = vec![
        Arc::new(Recorder { name: "first", log: Arc::clone(&log) }),
        Arc::new(Recorder { name: "second", log: Arc::clone(&log) }),
    ];
    let state = state_with(hooks, dir.path());
    let info = start_session(&state, dir.path()).await;
    send_prompt(
        &state,
        &info.id,
        PromptCall { text: "hello".into(), attachments: vec![], origin: PromptOrigin::User },
    )
    .await
    .expect("prompt");
    wait_until("turn ends", || idle_count(&state, &info.id) >= 2).await;
    // Batch count depends on how the driver's events are drained, so wait until both hooks have run for every
    // stored batch: the last recorded stored count equals the log length now.
    wait_until("hooks run for the turn", || {
        let entries = log.lock().unwrap();
        let stored_now = state.store.load_events(&info.id).map_or(0, |events| events.len());
        entries.len() >= 2 && entries.len() % 2 == 0 && entries.last().map(|e| e.1) == Some(stored_now)
    })
    .await;

    let entries = log.lock().unwrap().clone();
    assert_eq!(entries.len() % 2, 0, "both hooks run for every batch");
    for pair in entries.chunks(2) {
        assert_eq!(pair[0].0, "first");
        assert_eq!(pair[1].0, "second");
        assert_eq!(pair[0].1, pair[1].1, "both see the same stored state");
        assert!(pair[0].1 > 0, "the batch was stored before the hooks ran");
    }
}

/// Test 4: a user prompt on an idle session is accepted; an unknown attachment answers 422.
#[tokio::test]
async fn user_prompt_on_idle_session_and_unknown_attachment() {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = state_with(vec![], dir.path());
    let info = start_session(&state, dir.path()).await;

    let ok = send_prompt(
        &state,
        &info.id,
        PromptCall { text: "hello".into(), attachments: vec![], origin: PromptOrigin::User },
    )
    .await;
    assert!(ok.is_ok(), "prompt on idle session: {ok:?}");

    let missing = send_prompt(
        &state,
        &info.id,
        PromptCall {
            text: "with file".into(),
            attachments: vec![AttachmentId::new("does-not-exist")],
            origin: PromptOrigin::User,
        },
    )
    .await
    .expect_err("unknown attachment");
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    assert_eq!(missing.0.code, ErrorCode::NotFound);
}

/// Test 5: the bootstrap body carries empty projects and no script runs, and the stored settings rather than the
/// defaults. The stored document is seeded before the server starts.
#[tokio::test]
async fn bootstrap_has_projects_settings_and_runs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = ServerConfig::new(dir.path().to_path_buf());
    {
        let store = Store::open(&config.database_path()).expect("store");
        store.set_setting(SETTINGS_KEY, &json!({"conversation": {"auto_title": false}})).expect("seed");
    }
    let server = TestServer::start_on(Some(dir)).await;
    let client = Client::pair(&server).await;
    let (status, body): (u16, Value) = client.post_json(routes::BOOTSTRAP, &json!({})).await;
    assert_eq!(status, 200);
    assert_eq!(body["projects"], json!([]));
    assert_eq!(body["runs"], json!([]));
    assert_eq!(body["settings"]["conversation"]["auto_title"], json!(false));
}

/// The bootstrap reports browser availability honestly: this binary wires in no browser service, so the
/// payload carries `browser_available: false`, the fixed reason, and an empty session — never a session
/// whose every action would end in 503.
#[tokio::test]
async fn bootstrap_reports_no_browser_when_none_is_wired_in() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, body): (u16, Value) = client.post_json(routes::BOOTSTRAP, &json!({})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["browser_available"], json!(false));
    assert_eq!(body["browser_unavailable_reason"], json!("no headless browser configured"));
    assert_eq!(body["browser_session"], json!(""));
}

/// Test 6a: the settings service starts at the defaults.
#[test]
fn settings_service_defaults() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Arc::new(Store::open(&dir.path().join("s.db")).expect("store"));
    let service = SettingsService::new(store, Arc::new(dirigent_server::hub::EventHub::new()));
    assert_eq!(*service.get(), Settings::default());
}

/// Test 6b: an update persists under the `app` key and survives a restart.
#[test]
fn settings_update_persists_across_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.db");
    {
        let store = Arc::new(Store::open(&path).expect("store"));
        let service =
            SettingsService::new(Arc::clone(&store), Arc::new(dirigent_server::hub::EventHub::new()));
        service.update(&json!({"conversation": {"auto_title": false}})).expect("update");
        assert!(store.get_setting(SETTINGS_KEY).expect("read").is_some());
    }
    let store = Arc::new(Store::open(&path).expect("reopen"));
    let service = SettingsService::new(store, Arc::new(dirigent_server::hub::EventHub::new()));
    assert!(!service.get().conversation.auto_title);
}

/// Test 6c: an invalid patch changes neither the value nor the stored document.
#[test]
fn invalid_settings_patch_changes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Arc::new(Store::open(&dir.path().join("s.db")).expect("store"));
    let service = SettingsService::new(Arc::clone(&store), Arc::new(dirigent_server::hub::EventHub::new()));
    service.update(&json!({"conversation": {"auto_title": false}})).expect("valid");
    let before_mem = service.get();
    let before_store = store.get_setting(SETTINGS_KEY).expect("read");

    assert!(service.update(&json!({"attachments": {"max_per_message": 0}})).is_err());
    assert!(service.update(&json!({"no_such_section": {}})).is_err());

    assert_eq!(*service.get(), *before_mem);
    assert_eq!(store.get_setting(SETTINGS_KEY).expect("read"), before_store);
}

/// Test 6d: two concurrent updates both land. Repeated over fresh services, since a lost update needs the two
/// writers to overlap; a barrier starts both together.
#[test]
fn concurrent_settings_updates_both_land() {
    for round in 0..200 {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let service = SettingsService::new(store, Arc::new(dirigent_server::hub::EventHub::new()));
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                barrier.wait();
                service.update(&json!({"conversation": {"auto_title": false}})).expect("a");
            });
            scope.spawn(|| {
                barrier.wait();
                service.update(&json!({"conversation": {"expand_thoughts": true}})).expect("b");
            });
        });
        let current = service.get();
        assert!(!current.conversation.auto_title, "round {round}: first update lost");
        assert!(current.conversation.expand_thoughts, "round {round}: second update lost");
    }
}

/// Part A: the server state is freed once the server stops. The session manager and its hooks hold only a weak
/// reference to it, so nothing keeps the stores and tasks alive after shutdown.
#[tokio::test]
async fn dropped_server_state_is_freed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = state_with(vec![], dir.path());
    let weak = state.downgrade();
    let info = start_session(&state, dir.path()).await;
    send_prompt(
        &state,
        &info.id,
        PromptCall { text: "hello".into(), attachments: vec![], origin: PromptOrigin::User },
    )
    .await
    .expect("prompt");
    wait_until("turn ends", || idle_count(&state, &info.id) >= 2).await;

    let listener =
        tokio::net::TcpListener::bind(std::net::SocketAddr::from(([127, 0, 0, 1], 0))).await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let app = dirigent_server::app::build_app(state.clone());
    let serve = tokio::spawn(async move {
        let _ =
            axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()).await;
    });
    let health = reqwest::get(format!("http://{addr}/healthz")).await.expect("health");
    assert_eq!(health.status(), 200);
    drop(health);

    serve.abort();
    drop(state);
    wait_until("server state is freed", || weak.upgrade().is_none()).await;
}

/// Test 9a: the turn tracker on synthetic batches.
#[test]
fn turn_tracker_normal_and_cancelled_turns() {
    let msg = || {
        SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
            id: MessageId::new("m"),
            text: "hi".into(),
            attachments: Vec::new(),
        })
    };
    let running = || SessionEventKind::StateChanged(SessionState::Running);
    let idle = || SessionEventKind::StateChanged(SessionState::Idle);

    let mut tracker = TurnTracker::default();
    assert_eq!(tracker.observe(&[SessionEventKind::StateChanged(SessionState::Starting), idle()]), None);
    let normal = [msg(), running(), SessionEventKind::TurnEnded { stop_reason: StopReason::EndTurn }, idle()];
    assert_eq!(tracker.observe(&normal), Some(TurnEnd { stop_reason: Some(StopReason::EndTurn) }));

    let cancelled =
        [msg(), running(), SessionEventKind::TurnEnded { stop_reason: StopReason::Cancelled }, idle()];
    assert_eq!(tracker.observe(&cancelled), Some(TurnEnd { stop_reason: Some(StopReason::Cancelled) }));
}

/// Test 9b: a turn without `TurnEnded` gives `None` as the reason; `TurnEnded` and `Idle` in separate batches still
/// give the reason to the `Idle` batch.
#[test]
fn turn_tracker_error_turn_and_split_batches() {
    let running = || SessionEventKind::StateChanged(SessionState::Running);
    let idle = || SessionEventKind::StateChanged(SessionState::Idle);

    let mut tracker = TurnTracker::default();
    assert_eq!(tracker.observe(&[running(), idle()]), Some(TurnEnd { stop_reason: None }));

    assert_eq!(
        tracker.observe(&[running(), SessionEventKind::TurnEnded { stop_reason: StopReason::EndTurn }]),
        None
    );
    assert_eq!(tracker.observe(&[idle()]), Some(TurnEnd { stop_reason: Some(StopReason::EndTurn) }));
}

/// Test 9c: through the server, a hook sees `Some(None)` for the error turn.
#[tokio::test]
async fn hook_sees_error_turn_through_server() {
    let dir = tempfile::tempdir().expect("tempdir");
    let ends = Arc::new(Mutex::new(Vec::new()));
    let state = state_with(vec![Arc::new(TurnRecorder { ends: Arc::clone(&ends) })], dir.path());
    let info = start_session(&state, dir.path()).await;
    send_prompt(
        &state,
        &info.id,
        PromptCall { text: "error please".into(), attachments: vec![], origin: PromptOrigin::User },
    )
    .await
    .expect("prompt");
    wait_until("error turn ends", || ends.lock().unwrap().contains(&Some(TurnEnd { stop_reason: None })))
        .await;
}
