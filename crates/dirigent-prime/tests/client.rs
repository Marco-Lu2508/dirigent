//! Acceptance tests of P1-PRT4 (endpoint and daemon client) against the fake Prime daemon and a raw stub.
//! Test 3 and 10 (spawning) live in `dirigent-fake-prime/tests/client_spawn.rs`.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::needless_pass_by_value)]

#[path = "client/stub.rs"]
mod stub;

use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::time::{Duration, Instant};

use dirigent_fake_prime::{FakePrime, FakePrimeHandle, Fault, Scenario};
use dirigent_prime::endpoint::resolve_socket;
use dirigent_prime::wire::command::{AttachCommand, CreateCommand, PromptCommand};
use dirigent_prime::wire::{Command, ErrorCode};
use dirigent_prime::{
    AgentFrame, ClientError, ClientOptions, ConnState, Endpoint, PeerCheck, PrimeClient, SessionFrame,
};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

const WAIT: Duration = Duration::from_secs(10);

fn quick() -> ClientOptions {
    ClientOptions {
        request_timeout: Duration::from_millis(300),
        reconnect_min: Duration::from_millis(150),
        reconnect_max: Duration::from_millis(300),
        ..ClientOptions::default()
    }
}

fn endpoint(socket: &std::path::Path) -> Endpoint {
    Endpoint::new(socket.to_path_buf(), "/nonexistent/prime-agent".into())
}

async fn start(scenario: Scenario, options: ClientOptions) -> (FakePrimeHandle, PrimeClient) {
    let fake = FakePrime::start(scenario);
    let client =
        PrimeClient::connect_with(endpoint(&fake.socket), "test-client".into(), options).await.unwrap();
    (fake, client)
}

async fn create(client: &PrimeClient) -> String {
    let command = CreateCommand {
        config: Some(json!({"cwd": "/work"})),
        lifecycle: Some("resident".into()),
        ..CreateCommand::default()
    };
    let data = client.request(Command::Create(command)).await.unwrap();
    data["activeSessionId"].as_str().expect("activeSessionId").to_owned()
}

async fn attach(client: &PrimeClient, id: &str) -> Value {
    let attach = AttachCommand { active_session_id: id.into(), ..AttachCommand::default() };
    client.request(Command::Attach(attach)).await.unwrap()
}

async fn prompt(client: &PrimeClient, id: &str, text: &str) {
    let prompt = PromptCommand {
        active_session_id: id.into(),
        message: text.into(),
        streaming_behavior: Some("followUp".into()),
    };
    client.request(Command::Prompt(prompt)).await.unwrap();
}

async fn next_state(rx: &mut watch::Receiver<ConnState>, want: impl Fn(&ConnState) -> bool) -> ConnState {
    tokio::time::timeout(WAIT, rx.wait_for(want)).await.expect("state change in time").unwrap().to_owned()
}

fn flood(events: usize) -> Scenario {
    let mut turn = vec![json!({"type": "agent_start"})];
    turn.extend((0..events).map(|_| json!({"type": "message_update", "message": {"role": "assistant"}})));
    turn.push(json!({"type": "agent_end", "messages": []}));
    Scenario { turns: vec![turn], ..Scenario::default() }
}

/// 1. Socket resolution: explicit variable, then TMPDIR, then /tmp.
#[test]
fn socket_resolution_order() {
    let explicit = Some("/run/x.sock".into());
    assert_eq!(resolve_socket(explicit, Some("/t".into()), 7), std::path::PathBuf::from("/run/x.sock"));
    assert_eq!(
        resolve_socket(None, Some("/t".into()), 7),
        std::path::PathBuf::from("/t/prime-agent-7/daemon.sock")
    );
    assert_eq!(resolve_socket(None, None, 7), std::path::PathBuf::from("/tmp/prime-agent-7/daemon.sock"));
    assert_eq!(
        resolve_socket(Some("".into()), Some("".into()), 7),
        std::path::PathBuf::from("/tmp/prime-agent-7/daemon.sock")
    );
}

/// 2. The hello is stored; protocol 8 is incompatible; a regular file at the socket path is unreachable.
#[tokio::test]
async fn hello_incompatible_and_not_a_socket() {
    let (fake, client) = start(Scenario::default(), quick()).await;
    let hello = client.hello();
    assert_eq!(hello.protocol.version, 7);
    assert_eq!(hello.app_version.as_deref(), Some("0.10.5"));
    assert!(hello.server_capabilities.iter().any(|c| c == "attach_snapshot"));
    fake.stop();

    let mut scenario = Scenario::default();
    scenario.hello.version = Some(8);
    let fake = FakePrime::start(scenario);
    let error = PrimeClient::connect(endpoint(&fake.socket), "c".into()).await.err().expect("must fail");
    assert!(matches!(&error, ClientError::Incompatible(m) if m.contains("protocol 8")), "{error:?}");
    fake.stop();

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("daemon.sock");
    std::fs::write(&file, b"not a socket").unwrap();
    let mut ep = endpoint(&file);
    ep.spawn = dirigent_prime::SpawnPolicy::IfAbsent;
    let error = PrimeClient::connect(ep, "c".into()).await.err().expect("must fail");
    assert!(matches!(error, ClientError::Unreachable(_)), "{error:?}");
}

/// 4. 200 concurrent requests answered in reverse order are correlated by id.
#[tokio::test]
async fn concurrent_requests_survive_out_of_order_answers() {
    let (_dir, path, listener) = stub::bind();
    tokio::spawn(stub::answer_reversed(listener, 200));
    let client = PrimeClient::connect(endpoint(&path), "c".into()).await.unwrap();
    let tasks: Vec<_> = (0..200)
        .map(|i| {
            let client = client.clone();
            tokio::spawn(async move {
                let data =
                    client.request(Command::GetState { active_session_id: format!("s{i}") }).await.unwrap();
                assert_eq!(data["echo"], format!("s{i}"));
            })
        })
        .collect();
    for task in tasks {
        tokio::time::timeout(WAIT, task).await.unwrap().unwrap();
    }
}

/// 5. A slow reply times out; the late response is dropped and the client keeps working.
#[tokio::test]
async fn slow_reply_times_out_and_late_response_is_dropped() {
    let (fake, client) = start(Scenario::default(), quick()).await;
    fake.fault(Fault::SlowReplies(Duration::from_millis(900))).await;
    let error = client.request(Command::List { all: false }).await.unwrap_err();
    assert_eq!(error, ClientError::Timeout);
    tokio::time::sleep(Duration::from_millis(900)).await; // the late response arrives now
    fake.fault(Fault::SlowReplies(Duration::ZERO)).await;
    let data = client.request(Command::List { all: false }).await.unwrap();
    assert!(data.is_object() || data.is_array());
    fake.stop();
}

/// 6. A connection closed during a request fails it with `ConnectionLost` and is never retried; after a dropped
///    connection or a restart the state goes Lost, then Connected with a new generation.
#[tokio::test]
async fn drop_connections_fails_pending_and_reconnects() {
    let (_dir, path, listener) = stub::bind();
    tokio::spawn(stub::close_on_request(listener));
    let options = ClientOptions { request_timeout: Duration::from_secs(5), ..quick() };
    let client = PrimeClient::connect_with(endpoint(&path), "c".into(), options).await.unwrap();
    let error = client.request(Command::List { all: false }).await.unwrap_err();
    assert_eq!(error, ClientError::ConnectionLost);
    let mut state = client.state();
    assert_eq!(
        next_state(&mut state, |s| matches!(s, ConnState::Connected { generation: 2 })).await,
        ConnState::Connected { generation: 2 }
    );

    let (fake, client) = start(Scenario::default(), quick()).await;
    let mut state = client.state();
    assert_eq!(*state.borrow(), ConnState::Connected { generation: 1 });
    fake.fault(Fault::DropConnections).await;
    next_state(&mut state, |s| matches!(s, ConnState::Lost { .. })).await;
    assert_eq!(
        next_state(&mut state, |s| matches!(s, ConnState::Connected { .. })).await,
        ConnState::Connected { generation: 2 }
    );
    fake.fault(Fault::Restart { new_generation: true }).await;
    next_state(&mut state, |s| matches!(s, ConnState::Lost { .. })).await;
    assert_eq!(
        next_state(&mut state, |s| matches!(s, ConnState::Connected { .. })).await,
        ConnState::Connected { generation: 3 }
    );
    client.request(Command::List { all: false }).await.unwrap();
    fake.stop();
}

fn session_ids(frames: &[SessionFrame]) -> HashSet<String> {
    frames
        .iter()
        .filter_map(|f| match f {
            SessionFrame::Event(e) => Some(e.active_session_id.clone()),
            _ => None,
        })
        .collect()
}

async fn collect_until_agent_end(rx: &mut mpsc::Receiver<SessionFrame>) -> Vec<SessionFrame> {
    let mut out = Vec::new();
    loop {
        let frame =
            tokio::time::timeout(WAIT, rx.recv()).await.expect("frame in time").expect("open channel");
        let done = matches!(&frame, SessionFrame::Event(e) if matches!(e.event, dirigent_prime::wire::EventWire::AgentEnd { .. }));
        out.push(frame);
        if done {
            return out;
        }
    }
}

/// 7. Two interleaved sessions each receive only their own frames. 12. The daemon stop command is never sent.
#[tokio::test]
async fn sessions_get_only_their_own_frames_and_no_stop_is_sent() {
    let (fake, client) = start(Scenario::default(), quick()).await;
    let (a, b) = (create(&client).await, create(&client).await);
    let (mut rx_a, mut rx_b) = (client.session_frames(&a), client.session_frames(&b));
    attach(&client, &a).await;
    attach(&client, &b).await;
    prompt(&client, &a, "alpha").await;
    prompt(&client, &b, "beta").await;
    let (frames_a, frames_b) =
        (collect_until_agent_end(&mut rx_a).await, collect_until_agent_end(&mut rx_b).await);
    assert_eq!(session_ids(&frames_a), HashSet::from([a.clone()]));
    assert_eq!(session_ids(&frames_b), HashSet::from([b.clone()]));
    let seqs: Vec<u64> = frames_a
        .iter()
        .filter_map(|f| if let SessionFrame::Event(e) = f { Some(e.meta.sequence) } else { None })
        .collect();
    assert!(seqs.windows(2).all(|w| w[1] == w[0] + 1), "gap-free sequence: {seqs:?}");
    client.request(Command::RosterSubscribe).await.unwrap();
    client.request(Command::Detach { active_session_id: a }).await.unwrap();
    client.request(Command::Kill { active_session_id: b }).await.unwrap();
    for frame in fake.received() {
        let ty = frame["command"]["type"].as_str().unwrap_or_default().to_owned();
        assert!(
            !["shutdown", "stop", "daemon_stop", "stop_daemon", "quit"].contains(&ty.as_str()),
            "sent {ty}"
        );
    }
    fake.stop();
}

/// 8. A session receiver that never reads delays nobody, and gets exactly one `Lagged`.
#[tokio::test]
async fn unread_session_lags_once_and_does_not_delay_others() {
    let (fake, client) = start(flood(3000), ClientOptions::default()).await;
    let (a, b) = (create(&client).await, create(&client).await);
    let (mut rx_a, mut rx_b) = (client.session_frames(&a), client.session_frames(&b));
    attach(&client, &a).await;
    attach(&client, &b).await;
    prompt(&client, &a, "flood a").await;
    prompt(&client, &b, "flood b").await;
    let started = Instant::now();
    let first = tokio::time::timeout(WAIT, rx_b.recv()).await.unwrap().unwrap();
    assert!(matches!(first, SessionFrame::Event(_)));
    assert!(started.elapsed() < Duration::from_millis(50), "took {:?}", started.elapsed());
    let frames_b = collect_until_agent_end(&mut rx_b).await;
    assert!(frames_b.len() > 2900 && !frames_b.contains(&SessionFrame::Lagged), "b got {}", frames_b.len());
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (mut events, mut lagged) = (0, 0);
    while let Ok(frame) = rx_a.try_recv() {
        match frame {
            SessionFrame::Lagged => lagged += 1,
            SessionFrame::Event(_) => events += 1,
            _ => {}
        }
    }
    assert_eq!(lagged, 1);
    assert_eq!(events, 1024);
    fake.stop();
}

/// 9. A peer uid that differs from the expected one is refused.
#[tokio::test]
async fn peer_uid_mismatch_is_refused() {
    let fake = FakePrime::start(Scenario::default());
    let own = std::fs::metadata(&fake.socket).unwrap().uid();
    let options = ClientOptions { peer_check: PeerCheck::ExpectUid(own + 1), ..quick() };
    let error = PrimeClient::connect_with(endpoint(&fake.socket), "c".into(), options)
        .await
        .err()
        .expect("must fail");
    assert_eq!(error, ClientError::PeerUid { expected: own + 1, found: own });
    fake.stop();
}

fn peak_rss_kib() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

/// 11. A 40 MiB line resets the connection without unbounded memory; the client reconnects.
#[tokio::test]
async fn oversized_line_resets_the_connection() {
    let (_dir, path, listener) = stub::bind();
    tokio::spawn(stub::oversized_once(listener, 40 * 1024 * 1024));
    let before = peak_rss_kib();
    let client = PrimeClient::connect_with(endpoint(&path), "c".into(), quick()).await.unwrap();
    let mut state = client.state();
    next_state(&mut state, |s| matches!(s, ConnState::Lost { .. })).await;
    assert_eq!(
        next_state(&mut state, |s| matches!(s, ConnState::Connected { .. })).await,
        ConnState::Connected { generation: 2 }
    );
    let grown_mib = (peak_rss_kib() - before) / 1024;
    assert!(grown_mib < 120, "peak memory grew by {grown_mib} MiB");
}

/// A refusal keeps its typed info; an unreadable frame does not end the connection.
#[tokio::test]
async fn refusals_are_typed_and_garbage_is_skipped() {
    let scenario = Scenario { unauthenticated_providers: vec!["acme".into()], ..Scenario::default() };
    let (fake, client) = start(scenario, quick()).await;
    let id = create(&client).await;
    let error = client
        .request(Command::SetModel { active_session_id: id, provider: "acme".into(), model_id: "m".into() })
        .await
        .unwrap_err();
    let ClientError::Rejected { info: Some(info), .. } = error else { panic!("expected a typed refusal") };
    assert_eq!(info.kind(), ErrorCode::ModelProviderUnauthenticated);
    fake.fault(Fault::MalformedNextMessage).await;
    let _ = client.request(Command::List { all: false }).await; // its response is the garbled line
    client.request(Command::List { all: false }).await.unwrap();
    assert_eq!(*client.state().borrow(), ConnState::Connected { generation: 1 });
    fake.stop();
}

/// After a reconnect the roster subscription is renewed and `Reconnected` is broadcast; a rebind reaches the
/// session channel and its new id keeps delivering.
#[tokio::test]
async fn roster_is_renewed_and_rebind_is_delivered() {
    let (fake, client) = start(Scenario::default(), quick()).await;
    let mut agent = client.agent_frames();
    client.request(Command::RosterSubscribe).await.unwrap();
    let id = create(&client).await;
    let mut rx = client.session_frames(&id);
    attach(&client, &id).await;
    fake.fault(Fault::Rebind { active_session_id: id.clone() }).await;
    let frame = tokio::time::timeout(WAIT, rx.recv()).await.unwrap().unwrap();
    assert!(matches!(&frame, SessionFrame::Binding(b) if b.active_session_id == format!("{id}r")));
    fake.fault(Fault::DropConnections).await;
    let reconnected = tokio::time::timeout(WAIT, async {
        loop {
            if let AgentFrame::Reconnected { generation } = agent.recv().await.unwrap() {
                return generation;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(reconnected, 2);
    let subscribes = || fake.received().iter().filter(|f| f["command"]["type"] == "roster_subscribe").count();
    for _ in 0..100 {
        if subscribes() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(subscribes(), 2);
    fake.stop();
}
