//! Tests 5-9: export download, roster and daemon events, adopt, P0 unaffected, the token map cap.

use std::time::Duration;

use dirigent_fake_prime::{FakePrime, Scenario};
use dirigent_prime::wire::Command;
use dirigent_prime::wire::command::{CreateCommand, PromptCommand};
use dirigent_protocol::routes;
use dirigent_types::{
    AgentId, ExtensionCommand, HeartbeatCommand, ScheduleDelivery, SessionId, SessionInfo, SessionState,
};
use serde_json::{Value, json};

use crate::rig::{Api, LIMIT, Node, TEST_LIMIT, direct, project, truth, turn};
use crate::support::ws::Events;

const HTML: &str = "<html><body>fake export</body></html>\n";

async fn export(api: &Api, id: &SessionId) -> (u16, Value) {
    api.client.post_json(routes::SESSION_EXPORT, &json!({ "session_id": id, "format": "html" })).await
}

/// 5. The download returns the bytes; the token works once; ids with `..` or `/` are refused.
#[tokio::test]
async fn t5_export_download_is_single_use() {
    tokio::time::timeout(TEST_LIMIT, async {
        let fake = FakePrime::start(Scenario::default());
        let node = Node::start(&fake.socket, None, None).await;
        let api = Api::pair(&node.server).await;
        let cwd = tempfile::tempdir().unwrap();
        let id = api.create(cwd.path()).await;
        api.idle(&id).await;
        let (status, body) = export(&api, &id).await;
        assert_eq!(status, 200, "{body}");
        let url = body["url"].as_str().unwrap().to_owned();
        let (status, bytes) = api.client.get_bytes(&url).await;
        assert_eq!((status, String::from_utf8(bytes).unwrap()), (200, HTML.to_owned()));
        let (status, _) = api.client.get_bytes(&url).await;
        assert_eq!(status, 404, "the token is single-use");
        // The file lives under exports/<session>/<unix-ms>.html
        let files: Vec<_> = std::fs::read_dir(node.server.data_dir.join("exports").join(id.as_str()))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(files.len() == 1 && files[0].to_ascii_lowercase().ends_with(".html"), "{files:?}");
        for bad in ["..", "../x", "a/b", "..%2f..%2fetc"] {
            let (status, _) = export(&api, &SessionId::new(bad.to_owned())).await;
            assert_eq!(status, 404, "session id {bad}");
            let (status, _) = api.client.get_bytes(&format!("/api/v1/exports/{bad}")).await;
            assert_eq!(status, 404, "token {bad}");
        }
        let escaped = node.server.data_dir.join("exports").parent().unwrap().join("x");
        assert!(!escaped.exists(), "nothing was written outside exports/");
        node.stop();
        fake.stop();
    })
    .await
    .expect("timeout");
}

/// 6. The roster route lists the daemon's sessions; daemon-wide events reach the WebSocket; `HeartbeatsChanged`
///    arrives within a second.
#[tokio::test]
async fn t6_roster_and_agent_events() {
    tokio::time::timeout(TEST_LIMIT, async {
        let fake = FakePrime::start(Scenario::default());
        let node = Node::start(&fake.socket, None, None).await;
        let api = Api::pair(&node.server).await;
        let cwd = tempfile::tempdir().unwrap();
        let id = api.create(cwd.path()).await;
        api.idle(&id).await;
        let (status, body) =
            api.client.post_json(routes::ADMIN_ROSTER, &json!({ "agent_id": "prime" })).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["entries"].as_array().unwrap().len(), 1, "{body}");
        let mut events = Events::open(&node.server, None).await;
        // Without `resume` the server waits two seconds before it streams live events.
        let since = events.server_seq;
        events.send(&json!({ "type": "resume", "since": since })).await;
        let command = ExtensionCommand::Heartbeat(HeartbeatCommand::Set {
            schedule: "every 1h".into(),
            prompt: "beat".into(),
            delivery: ScheduleDelivery::Steer,
        });
        let (status, _) = api
            .client
            .post_json(routes::SESSION_EXTENSION, &json!({ "session_id": id, "command": command }))
            .await;
        assert_eq!(status, 200);
        let frame = events
            .wait_for(
                "HeartbeatsChanged (schedules_changed)",
                |f| f["type"] == "global" && f["event"].to_string().contains("schedules_changed"),
                Duration::from_secs(1),
            )
            .await;
        assert_eq!(frame["event"]["data"]["agent_id"], "prime", "{frame}");
        // A session created behind the server's back shows up as a roster update.
        let client = direct(&fake.socket).await;
        let created = client.request(Command::Create(CreateCommand::default())).await.expect("create");
        let prompt = PromptCommand {
            active_session_id: created["activeSessionId"].as_str().unwrap().to_owned(),
            message: "wake".to_owned(),
            streaming_behavior: None,
        };
        client.request(Command::Prompt(prompt)).await.expect("prompt");
        events
            .wait_for(
                "a roster update",
                |f| f["event"].to_string().contains("roster_updated"),
                Duration::from_secs(5),
            )
            .await;
        let (_, body) = api.client.post_json(routes::ADMIN_ROSTER, &json!({ "agent_id": "prime" })).await;
        assert_eq!(body["entries"].as_array().unwrap().len(), 2, "{body}");
        node.stop();
        fake.stop();
    })
    .await
    .expect("timeout");
}

/// 7. Adopting a session created directly on the daemon gives a Dirigent session that shows its history.
#[tokio::test]
async fn t7_adopt_shows_history() {
    tokio::time::timeout(TEST_LIMIT, async {
        let fake = FakePrime::start(Scenario {
            turns: vec![turn("outside answer", 1000, 0)],
            ..Scenario::default()
        });
        let client = direct(&fake.socket).await;
        let work = tempfile::tempdir().unwrap();
        let cwd = work.path().display().to_string();
        let config = Some(json!({ "cwd": cwd }));
        let created = client
            .request(Command::Create(CreateCommand { config, ..CreateCommand::default() }))
            .await
            .unwrap();
        let handle = created["activeSessionId"].as_str().unwrap().to_owned();
        let message = "from outside".to_owned();
        let prompt = PromptCommand { active_session_id: handle.clone(), message, streaming_behavior: None };
        client.request(Command::Prompt(prompt)).await.unwrap();
        let deadline = tokio::time::Instant::now() + LIMIT;
        while truth(&fake.socket, &handle).await.len() < 2 {
            assert!(tokio::time::Instant::now() < deadline, "the fake never finished its turn");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let node = Node::start(&fake.socket, None, None).await;
        let api = Api::pair(&node.server).await;
        let body = json!({
            "agent_id": "prime",
            "cwd": cwd,
            "resume": { "agent_session_id": created["sessionId"], "handle": handle },
        });
        let (status, info) = api.client.post_json(routes::CREATE_SESSION, &body).await;
        assert_eq!(status, 200, "{info}");
        let id = SessionId::new(info["id"].as_str().unwrap().to_owned());
        let shown = api.wait(&id, "the adopted history", |t| project(t).len() == 2).await;
        assert_eq!(project(&shown), ["user:from outside", "agent:outside answer"]);
        api.idle(&id).await;
        node.stop();
        fake.stop();
    })
    .await
    .expect("timeout");
}

fn row(id: &str, agent: &str, state: SessionState) -> SessionInfo {
    SessionInfo {
        id: SessionId::new(id.to_owned()),
        agent_id: AgentId::new(agent),
        title: "t".into(),
        cwd: "/work".into(),
        state,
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

/// 8. A session of an ACP-style agent that was busy at the restart is still failed; a Prime session with no stored
///    binding is not left busy either.
#[tokio::test]
async fn t8_p0_sessions_are_still_recovered() {
    tokio::time::timeout(TEST_LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        {
            let store = dirigent_store::Store::open(&dir.path().join("dirigent.sqlite3")).unwrap();
            store.insert_session(&row("acp-busy", "mock", SessionState::Running)).unwrap();
            store.insert_session(&row("prime-busy", "prime", SessionState::Running)).unwrap();
        }
        let fake = FakePrime::start(Scenario::default());
        let node = Node::start(&fake.socket, Some(dir), None).await;
        // `Node::start` serves only the Prime agent; the mock agent's session is recovered by agent id alone.
        let api = Api::pair(&node.server).await;
        for id in ["acp-busy", "prime-busy"] {
            let id = SessionId::new(id.to_owned());
            let failed =
                api.wait(&id, "Failed", |t| matches!(t.session.state, SessionState::Failed { .. })).await;
            assert!(matches!(failed.session.state, SessionState::Failed { .. }));
        }
        node.stop();
        fake.stop();
    })
    .await
    .expect("timeout");
}

/// 9. After 1100 exports the token map holds at most 1024 live tokens; an expired token is 404.
#[tokio::test]
async fn t9_token_map_is_capped_and_tokens_expire() {
    tokio::time::timeout(TEST_LIMIT, async {
        let fake = FakePrime::start(Scenario::default());
        let node = Node::start(&fake.socket, None, None).await;
        let api = Api::pair(&node.server).await;
        let cwd = tempfile::tempdir().unwrap();
        let id = api.create(cwd.path()).await;
        api.idle(&id).await;
        let mut urls = Vec::new();
        for _ in 0..1100 {
            let (status, body) = export(&api, &id).await;
            assert_eq!(status, 200, "{body}");
            urls.push(body["url"].as_str().unwrap().to_owned());
        }
        assert_eq!(node.server.exports.live_tokens(), 1024, "the map is capped");
        let (status, _) = api.client.get_bytes(&urls[0]).await;
        assert_eq!(status, 404, "the oldest token was evicted");
        let (status, bytes) = api.client.get_bytes(urls.last().unwrap()).await;
        assert_eq!((status, bytes.as_slice()), (200, HTML.as_bytes()));
        node.stop();

        let short = Node::start(&fake.socket, None, Some(Duration::from_millis(200))).await;
        let api = Api::pair(&short.server).await;
        let id = api.create(cwd.path()).await;
        api.idle(&id).await;
        let (_, body) = export(&api, &id).await;
        let url = body["url"].as_str().unwrap().to_owned();
        tokio::time::sleep(Duration::from_millis(500)).await;
        let (status, _) = api.client.get_bytes(&url).await;
        assert_eq!(status, 404, "an expired token");
        short.stop();
        fake.stop();
    })
    .await
    .expect("timeout");
}
