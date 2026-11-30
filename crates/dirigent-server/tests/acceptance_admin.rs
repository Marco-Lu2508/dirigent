//! XP-SV acceptance: `admin/*` dispatch by agent id, the driver-error mapping, and the agent-event fan-in.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;
mod xpsv_support;

use dirigent_drivers::AgentRequest;
use dirigent_protocol::routes;
use dirigent_types::{
    AgentEvent, AgentEventKind, AgentId, AgentRuntimeStatus, ScheduleAction, ScheduleDraft,
};
use serde_json::{Value, json};
use support::ws::{Events, FRAME_WAIT};
use support::{Client, TestOptions, TestServer};
use xpsv_support::{Probe, XpDriver, code_name, snapshot};

/// A server with the admin agent `xp` and the agent `plain`, which implements no `agent_request`.
async fn start() -> (TestServer, Client, Probe, Probe) {
    let xp = XpDriver::new("xp", true);
    let plain = XpDriver::new("plain", false);
    let (xp_probe, plain_probe) = (xp.probe(), plain.probe());
    let server = TestServer::start_with(TestOptions {
        agents: Some(vec![xp.arc(), plain.arc()]),
        ..TestOptions::default()
    })
    .await;
    let client = Client::pair(&server).await;
    (server, client, xp_probe, plain_probe)
}

/// Test 1: every `admin/*` route reaches the named agent's driver as the matching `AgentRequest`, with the profile.
#[tokio::test]
async fn every_admin_route_dispatches_to_the_named_agent() {
    let (_server, client, xp, plain) = start().await;
    let a = json!({ "agent_id": "xp", "profile": "work" });
    let draft = json!({ "schedule": "every 30m", "prompt": "ping" });
    let cases: Vec<(&str, Value, AgentRequest)> = vec![
        (routes::ADMIN_ROSTER, a.clone(), AgentRequest::Roster),
        (
            routes::ADMIN_SAVED_SESSIONS,
            json!({ "agent_id": "xp", "cwd": "/w", "cursor": "c1" }),
            AgentRequest::SavedSessions { cwd: Some("/w".into()), cursor: Some("c1".into()) },
        ),
        (
            routes::ADMIN_FACTORY,
            json!({ "agent_id": "xp", "handle": "h" }),
            AgentRequest::Factory { handle: "h".into() },
        ),
        (routes::ADMIN_SCHEDULES, a.clone(), AgentRequest::Schedules),
        (
            routes::ADMIN_SCHEDULE_SAVE,
            json!({ "agent_id": "xp", "profile": "work", "job": draft }),
            AgentRequest::SaveSchedule(ScheduleDraft {
                id: None,
                name: None,
                schedule: "every 30m".into(),
                prompt: "ping".into(),
                delivery: None,
            }),
        ),
        (
            routes::ADMIN_SCHEDULE_ACTION,
            json!({ "agent_id": "xp", "profile": "work", "job_id": "j", "owner": "o", "action": "pause" }),
            AgentRequest::ScheduleAction {
                job_id: "j".into(),
                owner: Some("o".into()),
                action: ScheduleAction::Pause,
            },
        ),
        (
            routes::ADMIN_SCHEDULE_RUNS,
            json!({ "agent_id": "xp", "profile": "work", "job_id": "j" }),
            AgentRequest::ScheduleRuns { job_id: "j".into() },
        ),
        (routes::ADMIN_PROFILES, a.clone(), AgentRequest::Profiles),
        (
            routes::ADMIN_PROFILE_SAVE,
            json!({ "agent_id": "xp", "name": "n", "previous_name": "p", "description": "d" }),
            AgentRequest::SaveProfile {
                name: "n".into(),
                previous_name: Some("p".into()),
                description: Some("d".into()),
            },
        ),
        (
            routes::ADMIN_PROFILE_DELETE,
            json!({ "agent_id": "xp", "name": "n" }),
            AgentRequest::DeleteProfile { name: "n".into() },
        ),
        (routes::ADMIN_SKILLS, a.clone(), AgentRequest::Skills),
        (
            routes::ADMIN_SKILL,
            json!({ "agent_id": "xp", "profile": "work", "skill_id": "s" }),
            AgentRequest::Skill { skill_id: "s".into() },
        ),
        (
            routes::ADMIN_SKILL_SAVE,
            json!({ "agent_id": "xp", "profile": "work", "skill_id": "s", "content": "c" }),
            AgentRequest::SaveSkill { skill_id: "s".into(), content: "c".into() },
        ),
        (
            routes::ADMIN_SKILL_TOGGLE,
            json!({ "agent_id": "xp", "profile": "work", "skill_id": "s", "enabled": true }),
            AgentRequest::ToggleSkill { skill_id: "s".into(), enabled: true },
        ),
        (routes::ADMIN_MEMORY, a.clone(), AgentRequest::Memory),
        (
            routes::ADMIN_MEMORY_SAVE,
            json!({ "agent_id": "xp", "profile": "work", "entry_id": "e", "text": "t" }),
            AgentRequest::SaveMemory { entry_id: "e".into(), text: "t".into() },
        ),
        (
            routes::ADMIN_MEMORY_DELETE,
            json!({ "agent_id": "xp", "profile": "work", "entry_id": "e" }),
            AgentRequest::DeleteMemory { entry_id: "e".into() },
        ),
        (routes::ADMIN_MODELS, a, AgentRequest::Models),
    ];
    for (path, body, expected) in &cases {
        let (status, reply) = client.post_json(path, body).await;
        assert_eq!(status, 200, "{path}: {reply}");
        let seen = snapshot(&xp.requests).pop().expect("the driver saw a request");
        assert_eq!(&seen.1, expected, "{path}");
        assert_eq!(
            seen.0.as_deref(),
            body["profile"].as_str(),
            "{path}: the profile travels with the request"
        );
    }
    assert_eq!(snapshot(&xp.requests).len(), cases.len(), "one driver call per route");
    assert!(snapshot(&plain.requests).is_empty(), "another agent's driver is never asked");

    // Payloads come back in the protocol shape.
    let (_, roster) = client.post_json(routes::ADMIN_ROSTER, &json!({ "agent_id": "xp" })).await;
    assert_eq!(roster["entries"][0]["key"], "k1");
    let (_, profiles) = client.post_json(routes::ADMIN_PROFILES, &json!({ "agent_id": "xp" })).await;
    assert_eq!(profiles["profiles"][0]["name"], "default");
    let (_, ack) =
        client.post_json(routes::ADMIN_PROFILE_DELETE, &json!({ "agent_id": "xp", "name": "n" })).await;
    assert_eq!(ack, json!({ "ok": true }));
}

/// Test 2: unknown agent is 404; a driver without `agent_request` is 422 `unsupported`; driver errors map per the
/// contract.
#[tokio::test]
async fn admin_errors_follow_the_contract() {
    let (_server, client, ..) = start().await;
    let (status, error) = client.post_status(routes::ADMIN_ROSTER, &json!({ "agent_id": "nobody" })).await;
    assert_eq!((status.as_u16(), code_name(&error.expect("body"))), (404, "not_found".to_owned()));

    let (status, error) = client.post_status(routes::ADMIN_SKILLS, &json!({ "agent_id": "plain" })).await;
    assert_eq!((status.as_u16(), code_name(&error.expect("body"))), (422, "unsupported".to_owned()));

    for (profile, code, http) in [
        ("down", "agent_unavailable", 502),
        ("busy", "conflict", 409),
        ("closed", "not_found", 404),
        ("reject", "bad_request", 400),
        ("auth", "agent_auth_required", 424),
        ("unsupported", "unsupported", 422),
    ] {
        let (status, error) =
            client.post_status(routes::ADMIN_MODELS, &json!({ "agent_id": "xp", "profile": profile })).await;
        assert_eq!(status.as_u16(), http, "{profile}");
        assert_eq!(code_name(&error.expect("body")), code, "{profile}");
    }
}

fn is_agent(frame: &Value, kind: &str) -> bool {
    frame["type"] == "global"
        && frame["event"]["type"] == "agent"
        && frame["event"]["data"]["kind"]["type"] == kind
}

/// Test 3: a driver's agent event reaches clients as `GlobalEvent::Agent`, stamped with the driver's agent id.
#[tokio::test]
async fn agent_events_reach_clients_as_global_events() {
    let (server, _client, xp, _plain) = start().await;
    let mut events = Events::open(&server, None).await;
    let status = AgentRuntimeStatus { connected: true, ..AgentRuntimeStatus::default() };
    // The driver names another agent; the server stamps its own.
    xp.events
        .send(AgentEvent { agent_id: AgentId::new("someone-else"), kind: AgentEventKind::Status(status) })
        .expect("a subscriber exists");
    let frame = events.wait_for("the status event", |m| is_agent(m, "status"), FRAME_WAIT).await;
    assert_eq!(frame["event"]["data"]["agent_id"], "xp");
    assert_eq!(frame["event"]["data"]["kind"]["data"]["connected"], true);
}

/// Test 4: when the broadcast lags, clients get a resync: the whole roster plus refetch hints, not a guessed delta.
#[tokio::test]
async fn a_lagging_agent_event_stream_resyncs_clients() {
    let (server, _client, xp, _plain) = start().await;
    let mut events = Events::open(&server, None).await;
    // The channel holds 4 events and the test runtime is single-threaded: a burst without an await lags the
    // forwarder for certain.
    for _ in 0..20 {
        xp.events
            .send(AgentEvent { agent_id: AgentId::new("xp"), kind: AgentEventKind::SchedulesChanged })
            .expect("a subscriber exists");
    }
    let frame = events.wait_for("the resync", |m| is_agent(m, "roster_updated"), FRAME_WAIT).await;
    let data = &frame["event"]["data"]["kind"]["data"];
    assert_eq!(data["resync"], true);
    assert_eq!(data["changed"][0]["key"], "k1", "the resync carries the whole roster");
    events.wait_for("the schedules hint", |m| is_agent(m, "schedules_changed"), FRAME_WAIT).await;
    events.wait_for("the models hint", |m| is_agent(m, "model_catalog_changed"), FRAME_WAIT).await;
}
