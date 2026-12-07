use dirigent_types::{
    AgentBinding, AgentId, ControlValue, ExportFormat, ExtensionCommand, GoalCommand, HistoryFilter,
    MessageId, QuestionId, QuestionResolution, ScheduleAction, ScheduleDraft, SessionId, SteerMode,
    SubagentAction,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::*;

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) {
    let json = serde_json::to_string(value).unwrap();
    let back: T = serde_json::from_str(&json).unwrap_or_else(|e| panic!("{json}: {e}"));
    assert_eq!(&back, value, "{json}");
}

fn sid() -> SessionId {
    SessionId::new("s1")
}

#[test]
fn optional_fields_are_omitted() {
    let body = CreateSessionRequest::new("fake");
    assert_eq!(serde_json::to_string(&body).unwrap(), r#"{"agent_id":"fake"}"#);
    let parsed: PermissionAnswerRequest =
        serde_json::from_str(r#"{"session_id":"s","request_id":"p"}"#).unwrap();
    assert_eq!(parsed.option_id, None);
}

#[test]
fn p0_bodies_still_decode() {
    let create: CreateSessionRequest = serde_json::from_str(r#"{"agent_id":"fake","cwd":"/w"}"#).unwrap();
    assert_eq!(create, CreateSessionRequest { cwd: Some("/w".into()), ..CreateSessionRequest::new("fake") });
    let prompt: PromptRequest = serde_json::from_str(r#"{"session_id":"s1","text":"hi"}"#).unwrap();
    assert!(prompt.attachments.is_empty(), "{prompt:?}");
    let compact: CompactRequest = serde_json::from_str(r#"{"session_id":"s1"}"#).unwrap();
    assert_eq!(compact.instructions, None);
    let list: ListSessionsRequest = serde_json::from_str("{}").unwrap();
    assert!(!list.archived);
    let session = r#"{"id":"s1","agent_id":"fake","title":"t","cwd":"/w","state":{"state":"idle"},"created_at_ms":1,"updated_at_ms":2}"#;
    let transcript: TranscriptResponse =
        serde_json::from_str(&format!(r#"{{"session":{session},"items":[],"event_seq":5}}"#)).unwrap();
    assert_eq!(transcript.detail, SessionDetail::default());
    let bootstrap: BootstrapResponse = serde_json::from_str(&format!(
        r#"{{"server_version":"0.0.1","protocol_version":1,"csrf_token":"c","agents":[],"sessions":[{session}],"event_seq":5}}"#
    ))
    .unwrap();
    assert_eq!(bootstrap.settings, Settings::default());
    assert!(bootstrap.projects.is_empty() && bootstrap.runs.is_empty(), "{bootstrap:?}");
}

#[test]
fn error_codes_have_their_strings_and_statuses() {
    let cases = [
        (ErrorCode::Unauthorized, "unauthorized", 401),
        (ErrorCode::Forbidden, "forbidden", 403),
        (ErrorCode::NotFound, "not_found", 404),
        (ErrorCode::BadRequest, "bad_request", 400),
        (ErrorCode::Conflict, "conflict", 409),
        (ErrorCode::RateLimited, "rate_limited", 429),
        (ErrorCode::AgentUnavailable, "agent_unavailable", 502),
        (ErrorCode::Internal, "internal", 500),
        (ErrorCode::Unsupported, "unsupported", 422),
        (ErrorCode::AgentAuthRequired, "agent_auth_required", 424),
    ];
    for (code, text, status) in cases {
        assert_eq!(serde_json::to_value(code).unwrap(), serde_json::json!(text));
        assert_eq!(code.http_status(), status, "{code:?}");
        round_trip(&ApiError { code, message: "m".into() });
    }
}

#[test]
fn conversation_bodies_round_trip() {
    round_trip(&CreateSessionRequest {
        cwd: Some("/w".into()),
        project_id: Some(ProjectId::new("p1")),
        sandbox: Some(true),
        profile: Some("coder".into()),
        resume: Some(AgentBinding::new("native-1")),
        ..CreateSessionRequest::new("hermes")
    });
    round_trip(&PromptRequest {
        session_id: sid(),
        text: "hi".into(),
        attachments: vec![AttachmentId::new("a1")],
    });
    round_trip(&CompactRequest { session_id: sid(), instructions: Some("keep the API".into()) });
    round_trip(&SteerRequest { session_id: sid(), text: "also".into(), attachments: vec![] });
    round_trip(&SteerResponse { mode: SteerMode::SentAsPrompt });
    round_trip(&QueueAddRequest { session_id: sid(), text: "next".into(), attachments: vec![] });
    round_trip(&QueueUpdateRequest { session_id: sid(), item_id: "q1".into(), text: "edited".into() });
    round_trip(&QueueItemRef { session_id: sid(), item_id: "q1".into() });
    round_trip(&QueueReorderRequest { session_id: sid(), order: vec!["q2".into(), "q1".into()] });
    round_trip(&QueueResponse { queue: dirigent_types::QueueState::default() });
    let anchor = ForkAnchor::BeforeMessage { message_id: MessageId::new("u3") };
    assert_eq!(
        serde_json::to_value(&anchor).unwrap(),
        serde_json::json!({"kind": "before_message", "message_id": "u3"})
    );
    round_trip(&ForkRequest { session_id: sid(), anchor });
    round_trip(&ActivityClearRequest { session_ids: vec![sid()] });
    round_trip(&ProjectAddRequest { path: "/w".into(), name: None });
    round_trip(&ProjectUpdateRequest {
        project_id: ProjectId::new("p1"),
        name: Some(String::new()),
        color: Some("#336699".into()),
        default_agent: None,
        sort_order: Some(2),
    });
    round_trip(&ProjectRef { project_id: ProjectId::new("p1") });
    round_trip(&ScriptSaveRequest {
        project_id: ProjectId::new("p1"),
        script_id: None,
        kind: dirigent_types::ScriptKind::Run,
        name: "test".into(),
        command: "just test".into(),
    });
    round_trip(&ScriptRef { project_id: ProjectId::new("p1"), script_id: "sc1".into() });
    round_trip(&ScriptRunRef { run_id: "r1".into() });
    let run = |terminal_id: Option<dirigent_types::TerminalId>| dirigent_types::ScriptRun {
        id: "r1".into(),
        project_id: ProjectId::new("p1"),
        script_id: "sc1".into(),
        name: "test".into(),
        status: dirigent_types::ScriptRunStatus::Running,
        started_at_ms: 1,
        ended_at_ms: None,
        exit_code: None,
        output_len: 0,
        terminal_id,
    };
    let with_terminal = ScriptOutputResponse {
        run: run(Some(dirigent_types::TerminalId::new("t1"))),
        offset: 0,
        text: String::new(),
    };
    round_trip(&with_terminal);
    assert!(serde_json::to_string(&with_terminal).unwrap().contains(r#""terminal_id":"t1""#));
    let without = ScriptOutputResponse { run: run(None), offset: 0, text: String::new() };
    assert!(!serde_json::to_string(&without).unwrap().contains("terminal_id"));
    round_trip(&ScriptOutputRequest { run_id: "r1".into(), since: 40 });
    round_trip(&SettingsUpdateRequest { patch: serde_json::json!({"appearance": {"theme": "dark"}}) });
    round_trip(&SetControlRequest {
        session_id: sid(),
        control_id: "model".into(),
        value: ControlValue::Select("m".into()),
    });
    round_trip(&QuestionAnswerRequest {
        session_id: sid(),
        request_id: QuestionId::new("q1"),
        answer: QuestionResolution::Answered { answers: vec!["yes".into()] },
    });
    round_trip(&SubagentActionRequest {
        session_id: sid(),
        subagent_id: "c1".into(),
        action: SubagentAction::Cancel,
    });
    round_trip(&ExtensionRequest {
        session_id: sid(),
        command: ExtensionCommand::Goal(GoalCommand::Set {
            objective: "ship".into(),
            token_budget: Some(5_000),
        }),
    });
    round_trip(&ExportRequest { session_id: sid(), format: ExportFormat::Html });
    round_trip(&ExportResponse { url: crate::routes::export_path("t") });
}

#[test]
fn history_and_admin_bodies_round_trip() {
    round_trip(&HistoryListRequest {
        filter: HistoryFilter::default(),
        cursor: Some("c".into()),
        limit: Some(10),
    });
    round_trip(&HistorySearchRequest {
        query: "readme".into(),
        filter: HistoryFilter::default(),
        limit: None,
    });
    round_trip(&HistoryRef { key: "claude-code:abc".into() });
    round_trip(&HistoryStatusResponse {
        revision: 3,
        progress: Some(HistoryProgress { done: 1, total: 2 }),
        sources: vec![],
        disabled: false,
    });
    round_trip(&HistoryRefreshRequest { agent_id: Some(AgentId::new("codex")) });
    round_trip(&AdminRef { agent_id: AgentId::new("hermes"), profile: Some("coder".into()) });
    round_trip(&SavedSessionsRequest { agent_id: AgentId::new("prime-agent"), cwd: None, cursor: None });
    round_trip(&FactoryRequest { agent_id: AgentId::new("prime-agent"), handle: "h1".into() });
    round_trip(&ScheduleSaveRequest {
        agent_id: AgentId::new("hermes"),
        profile: None,
        job: ScheduleDraft {
            id: None,
            name: None,
            schedule: "every 30m".into(),
            prompt: "check".into(),
            delivery: None,
        },
    });
    round_trip(&ScheduleActionRequest {
        agent_id: AgentId::new("prime-agent"),
        profile: None,
        job_id: "j1".into(),
        owner: Some("h1".into()),
        action: ScheduleAction::RunNow,
    });
    round_trip(&ScheduleRunsRequest { agent_id: AgentId::new("hermes"), profile: None, job_id: "j1".into() });
    round_trip(&ProfileSaveRequest {
        agent_id: AgentId::new("hermes"),
        name: "b".into(),
        previous_name: Some("a".into()),
        description: None,
    });
    round_trip(&ProfileDeleteRequest { agent_id: AgentId::new("hermes"), name: "b".into() });
    round_trip(&SkillRef { agent_id: AgentId::new("hermes"), profile: None, skill_id: "dev/rust".into() });
    round_trip(&SkillSaveRequest {
        agent_id: AgentId::new("hermes"),
        profile: None,
        skill_id: "dev/rust".into(),
        content: "# x".into(),
    });
    round_trip(&SkillToggleRequest {
        agent_id: AgentId::new("hermes"),
        profile: None,
        skill_id: "dev/rust".into(),
        enabled: false,
    });
    round_trip(&MemorySaveRequest {
        agent_id: AgentId::new("hermes"),
        profile: None,
        entry_id: "m1".into(),
        text: "t".into(),
    });
    round_trip(&MemoryDeleteRequest {
        agent_id: AgentId::new("hermes"),
        profile: None,
        entry_id: "m1".into(),
    });
}
