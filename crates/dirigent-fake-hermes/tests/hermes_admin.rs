//! HM-H7 acceptance tests: the Hermes admin service over `agent_request`, against the fake Hermes gateway in a temp
//! `HERMES_HOME`. The gateway answers reads from the scripted `admin.json` of the home and records every write in
//! `admin-writes.log` (one JSON line per write), which these tests read back.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod driver_support;

use std::sync::{Arc, Mutex, OnceLock};

use dirigent_drivers::hermes::{
    HermesDriver, HermesInstance, HermesInstanceConfig, ProfileFilter, Transport,
};
use dirigent_drivers::{AgentDriver, AgentRequest, AgentResponse, DriverError};
use dirigent_types::{ScheduleAction, ScheduleDraft, ScheduleRunStatus, ScheduleStatus};
use driver_support::Fixture;
use serde_json::{Value, json};

/// Writes the scripted admin answers of the fake gateway into the fixture's home.
fn script(fx: &Fixture, value: &Value) {
    std::fs::write(fx.home.path().join("admin.json"), serde_json::to_vec(value).unwrap()).unwrap();
}

/// Every write the fake gateway recorded, in order.
fn writes(fx: &Fixture) -> Vec<Value> {
    let text = std::fs::read_to_string(fx.home.path().join("admin-writes.log")).unwrap_or_default();
    text.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

async fn ask(fx: &Fixture, request: AgentRequest) -> Result<AgentResponse, DriverError> {
    fx.driver.agent_request(None, request).await
}

/// Test 1: profiles are listed for the instance, `default` first.
#[tokio::test]
async fn hm_h7_1_profiles_are_listed_per_instance() {
    let fx = Fixture::new(&["coder"], false);
    let AgentResponse::Profiles(profiles) = ask(&fx, AgentRequest::Profiles).await.unwrap() else {
        panic!("not a profile list")
    };
    let names: Vec<_> = profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, vec!["default", "coder"]);
}

/// Test 2: skill list, read, save and toggle reach the fake with the right route, `profile` and a fresh ticket.
#[tokio::test]
async fn hm_h7_2_skills_reach_the_fake_with_route_profile_and_ticket() {
    let fx = Fixture::new(&[], false);
    script(
        &fx,
        &json!({
            "skills": [{"name": "alpha", "description": "d", "category": "ops", "enabled": true, "locked": false}],
            "skill_contents": {"alpha": "# Alpha\n"}
        }),
    );
    let AgentResponse::Skills(skills) = ask(&fx, AgentRequest::Skills).await.unwrap() else {
        panic!("not a skill list")
    };
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0].id, "alpha");
    let AgentResponse::Skill(doc) = ask(&fx, AgentRequest::Skill { skill_id: "alpha".into() }).await.unwrap()
    else {
        panic!("not a skill document")
    };
    assert_eq!(doc.content, "# Alpha\n");

    ask(&fx, AgentRequest::SaveSkill { skill_id: "alpha".into(), content: "# New\n".into() }).await.unwrap();
    ask(&fx, AgentRequest::ToggleSkill { skill_id: "alpha".into(), enabled: false }).await.unwrap();

    let logged = writes(&fx);
    assert_eq!(logged.len(), 2, "one write per save and toggle");
    assert_eq!(logged[0]["method"], "PUT");
    assert_eq!(logged[0]["path"], "/api/skills/content");
    assert_eq!(logged[0]["query"], "profile=default");
    assert_eq!(logged[0]["body"], json!({"name": "alpha", "content": "# New\n"}));
    assert_eq!(logged[1]["path"], "/api/skills/toggle");
    assert_eq!(logged[1]["body"], json!({"name": "alpha", "enabled": false}));
    let first = logged[0]["ticket"].as_str().unwrap();
    let second = logged[1]["ticket"].as_str().unwrap();
    assert!(!first.is_empty() && !second.is_empty(), "each write carries a ticket");
    assert_ne!(first, second, "each write uses a fresh ticket");
}

/// Test 3: memory entries come with their node ids; edit and delete work; a stale id is a conflict error.
#[tokio::test]
async fn hm_h7_3_memory_edit_delete_and_stale_id_conflict() {
    let fx = Fixture::new(&[], false);
    script(
        &fx,
        &json!({
            "learning_graph": {
                "nodes": [
                    {"id": "m1", "label": "note", "kind": "memory", "memorySource": "profile"},
                    {"id": "e1", "label": "other", "kind": "edge"}
                ],
                "edges": []
            },
            "memory_nodes": [{"id": "m1", "label": "note", "content": "likes tea"}]
        }),
    );
    let AgentResponse::Memory(snapshot) = ask(&fx, AgentRequest::Memory).await.unwrap() else {
        panic!("not a memory snapshot")
    };
    assert_eq!(snapshot.entries.len(), 1);
    assert_eq!(snapshot.entries[0].id, "m1");
    assert_eq!(snapshot.entries[0].text, "likes tea");

    ask(&fx, AgentRequest::SaveMemory { entry_id: "m1".into(), text: "likes coffee".into() }).await.unwrap();
    ask(&fx, AgentRequest::DeleteMemory { entry_id: "m1".into() }).await.unwrap();
    let stale = ask(&fx, AgentRequest::DeleteMemory { entry_id: "gone".into() }).await;
    assert!(matches!(stale, Err(DriverError::Rejected(ref m)) if m == "delete failed"), "got {stale:?}");

    let logged = writes(&fx);
    assert_eq!(logged.len(), 3);
    assert_eq!(logged[0]["method"], "PUT");
    assert_eq!(logged[0]["body"], json!({"id": "m1", "content": "likes coffee"}));
    assert_eq!(logged[1]["method"], "DELETE");
    assert_eq!(logged[1]["path"], "/api/learning/node");
}

/// Test 4: cron list, create, update, pause, resume, run now, stop, delete and the run list.
#[tokio::test]
async fn hm_h7_4_cron_jobs_and_runs() {
    let fx = Fixture::new(&[], false);
    script(
        &fx,
        &json!({
            "cron_jobs": [{
                "id": "job1", "name": "nightly", "prompt": "summarise", "schedule": {},
                "schedule_display": "0 2 * * *", "enabled": true, "state": "scheduled"
            }],
            "cron_runs": {"job1": [{"id": "run1", "title": "t", "started_at": 1_700_000_000.0,
                "ended_at": 1_700_000_005.0, "is_active": false}]}
        }),
    );
    let AgentResponse::Schedules(jobs) = ask(&fx, AgentRequest::Schedules).await.unwrap() else {
        panic!("not a job list")
    };
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].id, "job1");
    assert_eq!(jobs[0].status, ScheduleStatus::Active);

    let draft = ScheduleDraft {
        id: None,
        name: Some("new".into()),
        schedule: "0 9 * * *".into(),
        prompt: "p".into(),
        delivery: None,
    };
    let AgentResponse::Schedule(created) = ask(&fx, AgentRequest::SaveSchedule(draft)).await.unwrap() else {
        panic!("not a job")
    };
    assert_eq!(created.id, "job-new");

    let update = ScheduleDraft {
        id: Some("job1".into()),
        name: None,
        schedule: "0 3 * * *".into(),
        prompt: "p2".into(),
        delivery: None,
    };
    ask(&fx, AgentRequest::SaveSchedule(update)).await.unwrap();

    for action in
        [ScheduleAction::Pause, ScheduleAction::Resume, ScheduleAction::RunNow, ScheduleAction::Stop]
    {
        let request = AgentRequest::ScheduleAction { job_id: "job1".into(), owner: None, action };
        ask(&fx, request).await.unwrap();
    }
    ask(
        &fx,
        AgentRequest::ScheduleAction { job_id: "job1".into(), owner: None, action: ScheduleAction::Delete },
    )
    .await
    .unwrap();

    let AgentResponse::ScheduleRuns(runs) =
        ask(&fx, AgentRequest::ScheduleRuns { job_id: "job1".into() }).await.unwrap()
    else {
        panic!("not a run list")
    };
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].id, "run1");
    assert_eq!(runs[0].status, ScheduleRunStatus::Other);
    assert_eq!(runs[0].started_at_ms, 1_700_000_000_000);

    let paths: Vec<(String, String)> = writes(&fx)
        .iter()
        .map(|w| (w["method"].as_str().unwrap().to_owned(), w["path"].as_str().unwrap().to_owned()))
        .collect();
    let expected = [
        ("POST", "/api/cron/jobs"),
        ("PUT", "/api/cron/jobs/job1"),
        ("POST", "/api/cron/jobs/job1/pause"),
        ("POST", "/api/cron/jobs/job1/resume"),
        ("POST", "/api/cron/jobs/job1/trigger"),
        ("POST", "/api/cron/jobs/job1/cancel"),
        ("DELETE", "/api/cron/jobs/job1"),
    ];
    let expected: Vec<(String, String)> =
        expected.iter().map(|(m, p)| ((*m).to_owned(), (*p).to_owned())).collect();
    assert_eq!(paths, expected);
}

/// Test 5: the model catalog lists providers and models with their authentication state.
#[tokio::test]
async fn hm_h7_5_model_catalog_lists_providers_with_auth_state() {
    let fx = Fixture::new(&[], false);
    script(
        &fx,
        &json!({
            "model_options": {
                "providers": [
                    {"slug": "openai", "name": "OpenAI", "models": ["gpt-x"], "authenticated": true},
                    {"slug": "local", "name": "Local", "models": [], "authenticated": false}
                ],
                "model": "gpt-x",
                "provider": "openai"
            }
        }),
    );
    let AgentResponse::Models(catalog) = ask(&fx, AgentRequest::Models).await.unwrap() else {
        panic!("not a model catalog")
    };
    assert_eq!(catalog.providers.len(), 2);
    assert_eq!(catalog.providers[0].id, "openai");
    assert!(catalog.providers[0].authenticated);
    assert_eq!(catalog.providers[0].models[0].id, "gpt-x");
    assert!(!catalog.providers[1].authenticated);
}

/// Test 6 (driver part): a gateway that cannot start answers with an error, never with an empty result or
/// `Unsupported`. The HTTP statuses (503 with Hermes' verdict, 401 for an unauthenticated Dirigent request) belong
/// to the server's routes, which are not part of this crate.
#[tokio::test]
async fn hm_h7_6_gateway_down_is_an_error_not_an_answer() {
    let home = tempfile::tempdir().unwrap();
    let cfg = HermesInstanceConfig {
        id: "hermes".to_owned(),
        program: "/nonexistent/dirigent-no-hermes".to_owned(),
        home: Some(home.path().to_path_buf()),
        profiles: ProfileFilter::All,
        transport: Transport::Local,
        warm_spare: false,
    };
    let driver = HermesDriver::new(Arc::new(HermesInstance::new(cfg)), true);
    let error = driver
        .agent_request(None, AgentRequest::Skills)
        .await
        .expect_err("a missing gateway must not answer");
    assert!(!matches!(error, DriverError::Unsupported(_)), "got {error:?}");
}

/// A `Write` sink that keeps everything in memory, so a test can read back the log.
#[derive(Clone, Default)]
struct Sink(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The log of the whole test binary. The subscriber is process-wide, because the driver may log from another thread
/// than the test's: a thread-local subscriber (`set_default`) missed the admin line in most parallel runs.
fn captured_logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let sink = Sink::default();
        let logs = sink.0.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || sink.clone())
            .finish();
        tracing::subscriber::set_global_default(subscriber)
            .expect("no other global subscriber in this test binary");
        logs
    })
}

/// Test 7: the captured log names the operation, and holds no skill, memory or prompt text. Other tests log into the
/// same buffer while this one runs, so the secrets are markers that only this test sends.
#[tokio::test]
async fn hm_h7_7_logs_hold_no_skill_memory_or_prompt_text() {
    let logs = captured_logs();
    let start = logs.lock().unwrap().len();

    let fx = Fixture::new(&[], false);
    script(&fx, &json!({"memory_nodes": [{"id": "m1", "label": "note", "content": "x"}]}));
    ask(&fx, AgentRequest::SaveSkill { skill_id: "alpha".into(), content: "SKILLBODY-7f3a".into() })
        .await
        .unwrap();
    ask(&fx, AgentRequest::SaveMemory { entry_id: "m1".into(), text: "MEMBODY-7f3a".into() }).await.unwrap();
    let draft = ScheduleDraft {
        id: None,
        name: None,
        schedule: "0 9 * * *".into(),
        prompt: "PROMPT-7f3a".into(),
        delivery: None,
    };
    ask(&fx, AgentRequest::SaveSchedule(draft)).await.unwrap();

    let logs = String::from_utf8_lossy(&logs.lock().unwrap()[start..]).into_owned();
    assert!(logs.contains("hermes admin request"), "the operation is logged; captured: {logs}");
    for secret in ["SKILLBODY-7f3a", "MEMBODY-7f3a", "PROMPT-7f3a"] {
        assert!(!logs.contains(secret), "log leaks `{secret}`: {logs}");
    }
}
