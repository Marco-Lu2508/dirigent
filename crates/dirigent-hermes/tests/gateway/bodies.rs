//! Acceptance 6: every typed body decodes from a fixture that carries extra fields, truncated bodies are errors and
//! never panics, and a wrong-shaped answer is `Decode` over the WebSocket.

use std::collections::HashMap;
use std::fmt::Debug;

use dirigent_hermes::gateway::{
    CronJob, CronRunPage, LearningGraph, MemoryNode, ModelOptions, ProfileList, RuntimeDescription,
    SessionListPage, SkillContent, SkillRow, StoredTranscriptPage, SubagentList,
};
use dirigent_hermes::{GatewayClient, RpcError};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::fixtures::*;
use crate::protocols;
use crate::stub::{Mode, Spec, Stub};

/// Decodes `text`, and checks that every proper prefix of it (a truncated body) is an error, not a panic.
fn decodes<T: DeserializeOwned + Debug>(name: &str, text: &str) -> T {
    let body = text.trim();
    let value =
        serde_json::from_str::<T>(body).unwrap_or_else(|error| panic!("{name} does not decode: {error}"));
    for cut in (0..body.len()).filter(|cut| body.is_char_boundary(*cut)) {
        assert!(serde_json::from_str::<T>(&body[..cut]).is_err(), "{name} cut at {cut} decoded");
    }
    value
}

#[test]
fn every_typed_body_decodes_with_extra_fields_and_truncation_is_an_error() {
    let runtime: RuntimeDescription = decodes("runtime.describe", RUNTIME_DESCRIBE);
    assert!(runtime.has_capability("session-transcript-v1") && !runtime.has_capability("absent"));
    assert_eq!((runtime.profile_id.as_str(), runtime.authority_epoch), ("default", 7));
    assert_eq!(runtime.session_create.sources, ["acp", "tui"]);

    let profiles: ProfileList = decodes("profiles.list", PROFILES_LIST);
    assert_eq!(profiles.profiles.len(), 2);
    assert_eq!((profiles.profiles[0].is_default, profiles.profiles[0].skill_count), (true, 3));
    assert_eq!(profiles.profiles[0].model.as_deref(), Some("model-a"));
    assert_eq!(
        (profiles.profiles[1].display_name.as_str(), profiles.profiles[1].model.as_deref()),
        ("Coder", None)
    );

    let sessions: SessionListPage = decodes("session.list", SESSION_LIST);
    assert_eq!(sessions.sessions[0].started_at, Some(1_767_225_600.5));
    assert_eq!(sessions.next_cursor.as_deref(), Some("20260102_000000_bbbbbb"));
    assert_eq!((sessions.sessions[1].running, sessions.sessions[1].source.as_deref()), (true, None));

    let page: StoredTranscriptPage = decodes("session.transcript", TRANSCRIPT_PAGE);
    assert_eq!(page.rows.len(), 4);
    assert_eq!((page.rows[2].row_kind.as_str(), page.rows[2].compacted_messages), ("compaction", Some(12)));
    assert_eq!(page.rows[1].reasoning.as_deref(), Some("thinking"));
    assert_eq!(page.rows[3].args, Some(json!({"cmd": "ls"})));

    let subagents: SubagentList = decodes("subagent.list", SUBAGENT_LIST);
    assert_eq!(subagents.subagents[0].accepting_steer, Some(true));
    assert_eq!(subagents.subagents[1].parent_id.as_deref(), Some("sa-1"));
    assert_eq!(subagents.subagents[1].status.as_deref(), Some("something-new"));

    let models: ModelOptions = decodes("model.options", MODEL_OPTIONS);
    assert_eq!(
        (models.providers[0].authenticated, models.providers[1].authenticated),
        (Some(true), Some(false))
    );
    assert_eq!(models.providers[1].auth_type.as_deref(), Some("oauth"));
    assert_eq!(models.providers[0].models, ["model-a", "model-b"]);

    let skills: Vec<SkillRow> = decodes("skills", SKILL_ROWS);
    assert_eq!(
        (skills[0].enabled, skills[0].locked, skills[1].enabled, skills[1].locked),
        (true, false, false, true)
    );
    assert_eq!(skills[0].provenance.as_deref(), Some("bundled"));
    let content: SkillContent = decodes("skills/content", SKILL_CONTENT);
    assert!(content.content.starts_with("---\nname: plan"));

    let graph: LearningGraph = decodes("learning/graph", LEARNING_GRAPH);
    assert_eq!(graph.nodes[1].memory_source.as_deref(), Some("memory"));
    assert_eq!(graph.edges[0].target, "plan");
    assert_eq!(graph.memory[0].fingerprint, "0123456789ab");
    let node: MemoryNode = decodes("learning/node", MEMORY_NODE);
    assert!(node.ok && node.content == "Prefers short answers." && node.id.starts_with("memory:memory:0:"));

    let jobs: Vec<CronJob> = decodes("cron/jobs", CRON_JOBS);
    assert_eq!(
        (jobs[0].schedule_display.as_str(), jobs[0].skills.as_slice()),
        ("0 8 * * *", ["plan".to_owned()].as_slice())
    );
    assert_eq!((jobs[0].enabled, jobs[1].enabled, jobs[1].state.as_str()), (true, false, "paused"));
    let runs: CronRunPage = decodes("cron/runs", CRON_RUNS);
    assert_eq!((runs.runs[0].message_count, runs.limit), (Some(3), 20));
}

#[test]
fn a_missing_field_decodes_to_its_default_and_a_wrong_type_is_an_error() {
    assert!(
        serde_json::from_str::<SkillRow>(r#"{"name": "x"}"#).expect("name only").enabled,
        "enabled defaults to true"
    );
    assert!(serde_json::from_str::<CronJob>(r#"{"id": "j"}"#).expect("id only").enabled);
    assert_eq!(
        serde_json::from_str::<RuntimeDescription>("{}").expect("empty"),
        RuntimeDescription::default()
    );
    // (serde reads a struct from an array too, so `[]` is not in this list: it decodes to the empty defaults.)
    for wrong in [r#"{"sessions": 5}"#, r#"{"sessions": [5]}"#, "null", r#""text""#, "7"] {
        assert!(serde_json::from_str::<SessionListPage>(wrong).is_err(), "{wrong} decoded");
    }
}

/// A result decodes over the socket; the wrong shape, or parameters that cannot be encoded, are `Decode`.
#[tokio::test]
async fn results_decode_over_the_socket_and_a_wrong_shape_is_a_decode_error() {
    let good: Value = serde_json::from_str(SESSION_LIST).expect("fixture");
    let stub = Stub::start(Spec::new(Mode::Fixed(good))).await;
    let client = GatewayClient::connect(&stub.url, &protocols("t")).await.expect("connect");
    let page: SessionListPage =
        client.call("session.list", json!({"scope": "stored"})).await.expect("typed result");
    assert_eq!(page.sessions.len(), 2);

    let stub = Stub::start(Spec::new(Mode::Fixed(json!({"sessions": 5})))).await;
    let client = GatewayClient::connect(&stub.url, &protocols("t")).await.expect("connect");
    let error = client.call::<_, SessionListPage>("session.list", ()).await.expect_err("wrong shape");
    assert!(matches!(error, RpcError::Decode(_)), "{error:?}");
    let unencodable: HashMap<(i32, i32), i32> = HashMap::from([((1, 2), 3)]);
    let error = client.call::<_, Value>("session.list", unencodable).await.expect_err("keys must be strings");
    assert!(matches!(error, RpcError::Decode(_)), "{error:?}");
}
