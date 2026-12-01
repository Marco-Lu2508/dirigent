//! Tests 1-4: reload, restart while idle, restart mid-turn, and the command routes.

use dirigent_fake_prime::{FakePrime, Scenario};
use dirigent_protocol::routes;
use dirigent_types::{ExtensionCommand, HeartbeatCommand, ScheduleDelivery, SessionEventKind, SessionState};
use serde_json::json;

use crate::rig::{Api, Node, TEST_LIMIT, handle_of, project, received, truth, turn};
use crate::support::ws::Events;

fn scenario(turns: Vec<Vec<serde_json::Value>>) -> Scenario {
    Scenario { turns, ..Scenario::default() }
}

/// 1. Reload: a new WebSocket with `resume` and a fresh transcript request give the same transcript and extras.
#[tokio::test]
async fn t1_reload_keeps_transcript_and_extras() {
    tokio::time::timeout(TEST_LIMIT, async {
        let fake = FakePrime::start(scenario(vec![turn("hi there", 1000, 0)]));
        let node = Node::start(&fake.socket, None, None).await;
        let api = Api::pair(&node.server).await;
        let cwd = tempfile::tempdir().unwrap();
        let id = api.create(cwd.path()).await;
        api.idle(&id).await;
        assert_eq!(api.prompt(&id, "hello").await, 200);
        api.wait(&id, "the reply", |t| project(t).contains(&"agent:hi there".to_owned())).await;
        // An extra: the heartbeat arrives as `HeartbeatUpdated` and lives only in the folded extras.
        let command = ExtensionCommand::Heartbeat(HeartbeatCommand::Set {
            schedule: "every 30m".into(),
            prompt: "ping".into(),
            delivery: ScheduleDelivery::Steer,
        });
        let (status, _) = api
            .client
            .post_json(routes::SESSION_EXTENSION, &json!({ "session_id": id, "command": command }))
            .await;
        assert_eq!(status, 200);
        let before = api.wait(&id, "the heartbeat extra", |t| t.detail.heartbeat.is_some()).await;
        api.idle(&id).await;
        let mut events = Events::open(&node.server, Some(0)).await;
        let frame = events.next().await;
        assert!(
            frame["type"] == "event" || frame["type"] == "resync" || frame["type"] == "global",
            "{frame}"
        );
        let after = api.transcript(&id).await;
        assert_eq!(project(&after), ["user:hello", "agent:hi there"]);
        assert_eq!(project(&before), project(&after));
        assert_eq!(serde_json::to_value(&before.items).unwrap(), serde_json::to_value(&after.items).unwrap());
        assert_eq!(
            serde_json::to_value(&before.detail).unwrap(),
            serde_json::to_value(&after.detail).unwrap(),
            "extras survive the reload"
        );
        assert_eq!(after.detail.heartbeat.as_ref().map(|job| job.prompt.as_str()), Some("ping"));
        node.stop();
        fake.stop();
    })
    .await
    .expect("timeout");
}

/// 2. Restart while idle: the session is Idle (not Failed) and a new prompt adds no duplicates.
#[tokio::test]
async fn t2_restart_while_idle_reattaches() {
    tokio::time::timeout(TEST_LIMIT, async {
        let fake =
            FakePrime::start(scenario(vec![turn("first answer", 1000, 0), turn("second answer", 2000, 0)]));
        let node = Node::start(&fake.socket, None, None).await;
        let api = Api::pair(&node.server).await;
        let cwd = tempfile::tempdir().unwrap();
        let id = api.create(cwd.path()).await;
        api.idle(&id).await;
        api.prompt(&id, "one").await;
        api.wait(&id, "the first reply", |t| project(t).contains(&"agent:first answer".to_owned())).await;
        api.idle(&id).await;
        let dir = node.stop();

        let node = Node::start(&fake.socket, Some(dir), None).await;
        let api = Api::pair(&node.server).await;
        let restored = api.transcript(&id).await;
        assert_eq!(
            restored.session.state,
            SessionState::Idle,
            "an idle Prime session is not failed by the restart"
        );
        assert_eq!(api.prompt(&id, "two").await, 200, "a command resumes the session on demand");
        let done = api
            .wait(&id, "the second reply", |t| project(t).contains(&"agent:second answer".to_owned()))
            .await;
        api.idle(&id).await;
        assert_eq!(project(&done), ["user:one", "agent:first answer", "user:two", "agent:second answer"]);
        let handle = handle_of(&node.server.data_dir, &id);
        assert_eq!(project(&api.transcript(&id).await), truth(&fake.socket, &handle).await);
        assert_eq!(received(&fake, "create").len(), 1, "re-attached, never created again");
        node.stop();
        fake.stop();
    })
    .await
    .expect("timeout");
}

/// 2b. A session the start-up pass skipped (it was archived) is refused until it is restored (CV-25's rule), and
/// after the restore a prompt re-attaches it on demand.
#[tokio::test]
async fn t2b_command_resumes_a_skipped_session_on_demand() {
    tokio::time::timeout(TEST_LIMIT, async {
        let fake =
            FakePrime::start(scenario(vec![turn("first answer", 1000, 0), turn("second answer", 2000, 0)]));
        let node = Node::start(&fake.socket, None, None).await;
        let api = Api::pair(&node.server).await;
        let cwd = tempfile::tempdir().unwrap();
        let id = api.create(cwd.path()).await;
        api.idle(&id).await;
        api.prompt(&id, "one").await;
        api.wait(&id, "the first reply", |t| project(t).contains(&"agent:first answer".to_owned())).await;
        api.idle(&id).await;
        let (status, _) = api.client.post_json(routes::ARCHIVE_SESSION, &json!({ "session_id": id })).await;
        assert_eq!(status, 200);
        let dir = node.stop();

        let node = Node::start(&fake.socket, Some(dir), None).await;
        let api = Api::pair(&node.server).await;
        // The start-up pass lists active sessions only, so this one has no live handle yet.
        assert_eq!(api.prompt(&id, "two").await, 409, "an archived session must be restored first");
        let (status, _) = api.client.post_json(routes::RESTORE_SESSION, &json!({ "session_id": id })).await;
        assert_eq!(status, 200);
        assert_eq!(
            api.prompt(&id, "two").await,
            200,
            "the prompt re-attaches the restored session on demand"
        );
        let done = api
            .wait(&id, "the second reply", |t| project(t).contains(&"agent:second answer".to_owned()))
            .await;
        assert_eq!(project(&done), ["user:one", "agent:first answer", "user:two", "agent:second answer"]);
        assert_eq!(received(&fake, "create").len(), 1, "re-attached, never created again");
        node.stop();
        fake.stop();
    })
    .await
    .expect("timeout");
}

/// 3. Restart mid-turn: `TurnEnded` arrives after the restart and the transcript equals the fake's.
#[tokio::test]
async fn t3_restart_mid_turn_catches_up() {
    tokio::time::timeout(TEST_LIMIT, async {
        let fake = FakePrime::start(scenario(vec![turn("finished after restart", 1000, 8000)]));
        let node = Node::start(&fake.socket, None, None).await;
        let api = Api::pair(&node.server).await;
        let cwd = tempfile::tempdir().unwrap();
        let id = api.create(cwd.path()).await;
        api.idle(&id).await;
        api.prompt(&id, "work").await;
        api.wait(&id, "the running turn", |t| t.session.state == SessionState::Running).await;
        let dir = node.stop();

        let node = Node::start(&fake.socket, Some(dir), None).await;
        let api = Api::pair(&node.server).await;
        api.wait(&id, "the finished turn", |t| {
            project(t).contains(&"agent:finished after restart".to_owned())
        })
        .await;
        let done = api.idle(&id).await;
        assert_eq!(project(&done), ["user:work", "agent:finished after restart"]);
        let handle = handle_of(&node.server.data_dir, &id);
        assert_eq!(project(&done), truth(&fake.socket, &handle).await);
        let store = dirigent_store::Store::open(&node.server.data_dir.join("dirigent.sqlite3")).unwrap();
        let ended = store
            .load_events(&id)
            .unwrap()
            .iter()
            .filter(|kind| matches!(kind, SessionEventKind::TurnEnded { .. }))
            .count();
        assert_eq!(ended, 1, "exactly one TurnEnded");
        node.stop();
        fake.stop();
    })
    .await
    .expect("timeout");
}

/// 4. Routes: steer, compact, model, reasoning and extension reach the fake as the right command; `Unsupported`
///    and a missing sign-in map to their error codes.
#[tokio::test]
async fn t4_routes_reach_the_fake() {
    tokio::time::timeout(TEST_LIMIT, async {
        let mut scen = scenario(vec![turn("slow reply", 1000, 1500)]);
        scen.unauthenticated_providers = vec!["locked".to_owned()];
        let fake = FakePrime::start(scen);
        let node = Node::start(&fake.socket, None, None).await;
        let api = Api::pair(&node.server).await;
        let cwd = tempfile::tempdir().unwrap();
        let id = api.create(cwd.path()).await;
        api.idle(&id).await;

        // steer needs a running turn
        api.prompt(&id, "go").await;
        api.wait(&id, "the running turn", |t| t.session.state == SessionState::Running).await;
        let (status, _) =
            api.client.post_json(routes::STEER, &json!({ "session_id": id, "text": "look left" })).await;
        assert_eq!(status, 200);
        let steers = received(&fake, "steer");
        assert_eq!(steers.len(), 1);
        assert_eq!(steers[0]["message"], "look left");
        api.wait(&id, "the end of the turn", |t| project(t).contains(&"agent:slow reply".to_owned())).await;
        api.idle(&id).await;

        let (status, _) = api.client.post_json(routes::COMPACT_SESSION, &json!({ "session_id": id })).await;
        assert_eq!(status, 200);
        assert_eq!(received(&fake, "compact").len(), 1, "compact is Prime's own command, not a slash prompt");

        let control = |control_id: &str, value: &str| {
            json!({ "session_id": id, "control_id": control_id, "value": { "select": value } })
        };
        let (status, _) = api.client.post_json(routes::SESSION_CONTROL, &control("model", "anthropic/sonnet-x")).await;
        assert_eq!(status, 200);
        let models = received(&fake, "set_model");
        assert_eq!((models[0]["provider"].as_str(), models[0]["modelId"].as_str()), (Some("anthropic"), Some("sonnet-x")));
        let (status, _) = api.client.post_json(routes::SESSION_CONTROL, &control("reasoning", "high")).await;
        assert_eq!(status, 200);
        assert_eq!(received(&fake, "set_thinking_level")[0]["level"], "high");

        let command = ExtensionCommand::Heartbeat(HeartbeatCommand::Set {
            schedule: "every 5m".into(),
            prompt: "tick".into(),
            delivery: ScheduleDelivery::FollowUp,
        });
        let (status, _) =
            api.client.post_json(routes::SESSION_EXTENSION, &json!({ "session_id": id, "command": command })).await;
        assert_eq!(status, 200);
        let sets = received(&fake, "heartbeat_set");
        assert_eq!((sets[0]["schedule"].as_str(), sets[0]["prompt"].as_str()), (Some("every 5m"), Some("tick")));

        // Prime has no questions: Unsupported has its own code and status (the shared contract, 422).
        let question = json!({ "session_id": id, "request_id": "q1", "answer": serde_json::to_value(dirigent_types::QuestionResolution::Cancelled).unwrap() });
        let (status, code) = api.code(routes::ANSWER_QUESTION, &question).await;
        assert_eq!((status, code.as_deref()), (422, Some("unsupported")));
        // A provider that needs a sign-in
        let (status, code) = api.code(routes::SESSION_CONTROL, &control("model", "locked/any")).await;
        assert_eq!((status, code.as_deref()), (424, Some("agent_auth_required")));
        node.stop();
        fake.stop();
    })
    .await
    .expect("timeout");
}
