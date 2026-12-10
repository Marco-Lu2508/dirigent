//! CV-18 acceptance tests: the ACP driver sends prompt input, resumes sessions with their notice, and passes
//! metadata through, run against the merged fake agent binary.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use dirigent_acp::AgentCommand;
use dirigent_drivers::acp::{AcpAgentConfig, AcpDriver};
use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, SessionHandle, StartSession};
use dirigent_types::transcript::{NoticeLevel, TranscriptItem};
use dirigent_types::{
    AgentBinding, AgentId, AgentInfo, AgentProtocol, AttachmentId, AttachmentKind, AttachmentMeta,
    PromptAttachment, PromptInput, SessionEventKind, SessionState,
};
use serde_json::json;
use support::acp::{scenario, within, write_scenario};
use tokio::sync::oneshot;
use tokio::time::timeout;

/// A tiny PNG signature plus filler; only its length matters.
const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3, 4, 5, 6, 7];
/// Silence that ends the collection of events.
const QUIET: Duration = Duration::from_millis(300);
/// Notice texts of the resume contract (event contract item 6).
const RESTORED: &str = "Session restored: the agent resumed its earlier context.";
const FRESH: &str =
    "This agent could not restore its earlier context; the conversation continues with a fresh context.";

/// A driver for the fake agent, with the scenario file when one is given.
fn driver(script: Option<&Path>) -> AcpDriver {
    let mut args = Vec::new();
    if let Some(script) = script {
        args.push("--script".to_owned());
        args.push(script.display().to_string());
    }
    AcpDriver::new(AcpAgentConfig {
        info: AgentInfo {
            id: AgentId::new("fake"),
            name: "Fake agent".to_owned(),
            protocol: AgentProtocol::Acp,
            available: true,
            description: None,
            runtime: None,
        },
        command: AgentCommand {
            program: env!("CARGO_BIN_EXE_dirigent-fake-agent").to_owned(),
            args,
            env: Vec::new(),
            env_remove_prefixes: Vec::new(),
        },
    })
}

/// Starts a session in `cwd`, resuming `resume` when given.
async fn open(script: Option<&Path>, cwd: &Path, resume: Option<&str>) -> SessionHandle {
    let mut params = StartSession::new(cwd);
    params.resume =
        resume.map(|id| AgentBinding { agent_session_id: id.to_owned(), ..AgentBinding::default() });
    driver(script).start_session(params).await.expect("session starts")
}

/// Sends `input` as a prompt with attachments; the answer of the driver.
async fn prompt_with(handle: &SessionHandle, input: PromptInput) -> Result<(), DriverError> {
    let (accepted, answer) = oneshot::channel();
    handle.commands.send(SessionCommand::PromptWith { input, accepted }).await.expect("command is accepted");
    answer.await.expect("driver answers")
}

/// Events until the stream has been quiet for 300 ms.
async fn drain(handle: &mut SessionHandle) -> Vec<SessionEventKind> {
    let mut seen = Vec::new();
    while let Ok(Some(event)) = timeout(QUIET, handle.events.recv()).await {
        seen.push(event);
    }
    seen
}

/// The concatenated text of the agent's message chunks.
fn message_text(events: &[SessionEventKind]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            SessionEventKind::AgentMessageChunk { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// The `(text, attachments)` of the first user message item, if any.
fn user_message(events: &[SessionEventKind]) -> Option<(String, Vec<AttachmentMeta>)> {
    events.iter().find_map(|event| match event {
        SessionEventKind::ItemAdded(TranscriptItem::UserMessage { text, attachments, .. }) => {
            Some((text.clone(), attachments.clone()))
        }
        _ => None,
    })
}

/// The text of a notice item, with its level.
fn notice(event: &SessionEventKind) -> Option<(NoticeLevel, String)> {
    match event {
        SessionEventKind::ItemAdded(TranscriptItem::Notice { level, text }) => Some((*level, text.clone())),
        _ => None,
    }
}

fn attachment(name: &str, mime: &str, kind: AttachmentKind, data: &[u8]) -> PromptAttachment {
    PromptAttachment {
        meta: AttachmentMeta {
            id: AttachmentId::new(format!("id-{name}")),
            name: name.to_owned(),
            mime: mime.to_owned(),
            kind,
            size: data.len() as u64,
        },
        data: Arc::new(data.to_vec()),
    }
}

fn image() -> PromptAttachment {
    attachment("shot.png", "image/png", AttachmentKind::Image, PNG)
}

fn text_file() -> PromptAttachment {
    attachment("notes.txt", "text/plain", AttachmentKind::Text, b"plain notes")
}

/// Scenario with the given capabilities whose reply is the block description.
fn blocks_script(dir: &Path, image: bool) -> std::path::PathBuf {
    write_scenario(
        dir,
        "blocks.json",
        &json!({
            "chunk_delay_ms": 0,
            "capabilities": {"image": image, "embedded_context": true},
            "prompts": [{"steps": [{"message": "{blocks}"}, {"end": "end_turn"}]}]
        }),
    )
}

/// Test 1: the image and the text file become metadata and blocks; the item shows exactly the typed text.
#[tokio::test]
async fn t1_image_and_text_file_metadata() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let mut handle = open(Some(&blocks_script(dir.path(), true)), dir.path(), None).await;
        drain(&mut handle).await;
        let input = PromptInput {
            text: "look at these".to_owned(),
            attachments: vec![image(), text_file()],
            context: None,
        };
        prompt_with(&handle, input).await.unwrap();
        let events = drain(&mut handle).await;

        let (text, attachments) = user_message(&events).expect("user message item");
        assert_eq!(text, "look at these");
        assert_eq!(attachments.len(), 2, "{attachments:?}");
        assert_eq!(attachments[0].kind, AttachmentKind::Image);
        assert_eq!(attachments[0].mime, "image/png");
        assert_eq!(attachments[1].name, "notes.txt");
        // The image is base64 in the block: 15 bytes encode to 20 characters.
        assert_eq!(message_text(&events), "text,image:image/png:20,resource:text/plain");
        handle.commands.send(SessionCommand::Close).await.ok();
    })
    .await;
}

/// Test 2: the hidden context reaches the agent as its own block and never reaches the item.
#[tokio::test]
async fn t2_hidden_context_not_in_item() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let mut handle = open(Some(&blocks_script(dir.path(), true)), dir.path(), None).await;
        drain(&mut handle).await;
        let input = PromptInput {
            text: "hello".to_owned(),
            attachments: Vec::new(),
            context: Some("CTX".to_owned()),
        };
        prompt_with(&handle, input).await.unwrap();
        let events = drain(&mut handle).await;

        assert_eq!(message_text(&events), "text,text", "agent receives context and text blocks");
        let (text, _) = user_message(&events).expect("user message item");
        assert_eq!(text, "hello");
        assert!(!text.contains("CTX"), "{text}");
        handle.commands.send(SessionCommand::Close).await.ok();
    })
    .await;
}

/// Test 3: steering an idle session answers `NoActiveTurn` (the caller then sends a
/// prompt); the capability is true because a side prompt works next to a running turn
/// (wave 6 — a steer during a turn is covered by `pc6_host.rs`).
#[tokio::test]
async fn t3_steer_idle_is_no_active_turn() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let script = scenario("p1_blocks.json");
        let mut handle = open(Some(&script), dir.path(), None).await;
        drain(&mut handle).await;
        assert!(handle.capabilities.steer);

        let (reply, answer) = oneshot::channel();
        let input = PromptInput::text("more");
        handle.commands.send(SessionCommand::Steer { input, reply }).await.expect("command is accepted");
        let result = answer.await.expect("driver answers");
        assert_eq!(result.err(), Some(DriverError::NoActiveTurn));
        handle.commands.send(SessionCommand::Close).await.ok();
    })
    .await;
}

/// Test 4: an image for an agent without image support is refused before anything is emitted.
#[tokio::test]
async fn t4_image_refused_without_ghost_item() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let script = blocks_script(dir.path(), false);
        let mut handle = open(Some(&script), dir.path(), None).await;
        drain(&mut handle).await;
        let input = PromptInput { text: "see".to_owned(), attachments: vec![image()], context: None };
        let result = prompt_with(&handle, input).await;
        assert_eq!(result, Err(DriverError::Unsupported("images".to_owned())));
        let events = drain(&mut handle).await;
        assert!(user_message(&events).is_none(), "no ghost message: {events:?}");
        handle.commands.send(SessionCommand::Close).await.ok();
    })
    .await;
}

/// Test 5: `session/resume` gives Starting, one Info notice, Idle; the next prompt is a normal turn.
#[tokio::test]
async fn t5_resume_with_resume_capability() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let mut handle = open(Some(&scenario("p1_resume.json")), dir.path(), Some("old-1")).await;
        let events = drain(&mut handle).await;

        assert_eq!(events.len(), 3, "{events:?}");
        assert!(matches!(events[0], SessionEventKind::StateChanged(SessionState::Starting)));
        let (level, text) = notice(&events[1]).expect("notice before Idle");
        assert_eq!(level, NoticeLevel::Info);
        assert_eq!(text, RESTORED);
        assert!(matches!(events[2], SessionEventKind::StateChanged(SessionState::Idle)));
        assert_eq!(handle.agent_session_id.as_deref(), Some("old-1"));

        prompt_with(&handle, PromptInput::text("go")).await.unwrap();
        assert_eq!(message_text(&drain(&mut handle).await), "resume:old-1");
        handle.commands.send(SessionCommand::Close).await.ok();
    })
    .await;
}

/// Test 6: with `session/load` only, the replayed history reaches neither items nor chunks.
#[tokio::test]
async fn t6_load_drops_replay() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let script = write_scenario(
            dir.path(),
            "load.json",
            &json!({
                "chunk_delay_ms": 0,
                "capabilities": {"load_session": true},
                "history": [{"role": "user", "text": "earlier question"}, {"role": "agent", "text": "earlier answer"}],
                "prompts": [{"steps": [{"message": "{resumed}"}, {"end": "end_turn"}]}]
            }),
        );
        let mut handle = open(Some(&script), dir.path(), Some("old-2")).await;
        let events = drain(&mut handle).await;

        assert_eq!(events.len(), 3, "replay must not reach the consumer: {events:?}");
        let (level, text) = notice(&events[1]).expect("notice before Idle");
        assert_eq!((level, text.as_str()), (NoticeLevel::Info, RESTORED));
        handle.commands.send(SessionCommand::Close).await.ok();
    })
    .await;
}

/// Test 7: with neither capability, a Warning notice carries the sentence and the reason; a new id runs.
#[tokio::test]
async fn t7_neither_capability_warns() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let script = write_scenario(dir.path(), "none.json", &json!({"chunk_delay_ms": 0, "capabilities": {}, "prompts": [{"steps": [{"message": "{resumed}"}, {"end": "end_turn"}]}]}));
        let mut handle = open(Some(&script), dir.path(), Some("old-3")).await;
        let events = drain(&mut handle).await;

        assert_eq!(events.len(), 3, "{events:?}");
        let (level, text) = notice(&events[1]).expect("notice before Idle");
        assert_eq!(level, NoticeLevel::Warning);
        assert!(text.starts_with(FRESH), "{text}");
        assert!(text.contains("neither session/resume nor session/load"), "{text}");
        let id = handle.agent_session_id.clone().expect("agent session id");
        assert_ne!(id, "old-3");
        assert!(id.starts_with("sess-"), "{id}");
        handle.commands.send(SessionCommand::Close).await.ok();
    })
    .await;
}

/// Test 8: commands, title and usage pass through in order and leave the state alone.
#[tokio::test]
async fn t8_metadata_passes_through() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let script = write_scenario(
            dir.path(),
            "meta.json",
            &json!({
                "chunk_delay_ms": 0,
                "prompts": [{"steps": [
                    {"commands": [{"name": "help", "description": "Show help"}]},
                    {"title": "Renamed"},
                    {"usage": {"used": 10, "size": 100}},
                    {"end": "end_turn"}
                ]}]
            }),
        );
        let mut handle = open(Some(&script), dir.path(), None).await;
        drain(&mut handle).await;
        prompt_with(&handle, PromptInput::text("go")).await.unwrap();
        let events = drain(&mut handle).await;

        let labels: Vec<&str> = events
            .iter()
            .filter_map(|event| match event {
                SessionEventKind::CommandsChanged { .. } => Some("commands"),
                SessionEventKind::TitleChanged { .. } => Some("title"),
                SessionEventKind::UsageUpdated { .. } => Some("usage"),
                _ => None,
            })
            .collect();
        assert_eq!(labels, ["commands", "title", "usage"], "{events:?}");
        let states: Vec<SessionState> = events
            .iter()
            .filter_map(|event| match event {
                SessionEventKind::StateChanged(state) => Some(state.clone()),
                _ => None,
            })
            .collect();
        assert!(matches!(states.as_slice(), [SessionState::Running, SessionState::Idle]), "{states:?}");
        handle.commands.send(SessionCommand::Close).await.ok();
    })
    .await;
}
