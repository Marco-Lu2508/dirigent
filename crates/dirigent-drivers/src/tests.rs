use dirigent_types::{
    AgentCapabilities, AgentId, AgentProtocol, ControlValue, PromptInput, QuestionId, QuestionResolution,
};
use tokio::sync::oneshot;

use super::*;

/// A driver written against the P0 trait: only `info` and `start_session`.
struct P0Driver(AgentInfo);

impl AgentDriver for P0Driver {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn start_session(&self, _params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>> {
        Box::pin(async { Err(DriverError::Spawn("not in this test".into())) })
    }
}

fn p0_driver() -> P0Driver {
    P0Driver(AgentInfo {
        id: AgentId::new("p0"),
        name: "P0".into(),
        protocol: AgentProtocol::Acp,
        available: true,
        description: None,
        runtime: None,
    })
}

#[tokio::test]
async fn a_p0_driver_gets_unsupported_defaults() {
    let driver = p0_driver();
    assert!(driver.agent_events().is_none());
    let error = driver.agent_request(None, AgentRequest::Roster).await.unwrap_err();
    assert_eq!(error, DriverError::Unsupported("a session roster".into()));
    let error = driver.agent_request(Some("work".into()), AgentRequest::Memory).await.unwrap_err();
    assert_eq!(error, DriverError::Unsupported("memory".into()));
}

#[tokio::test]
async fn refuse_answers_commands_that_wait_for_a_reply() {
    let (tx, rx) = oneshot::channel();
    let command = SessionCommand::SetControl {
        control_id: "model".into(),
        value: ControlValue::Select("m".into()),
        reply: tx,
    };
    assert_eq!(command.name(), "session controls");
    command.refuse(DriverError::Unsupported("session controls".into()));
    assert_eq!(rx.await.unwrap(), Err(DriverError::Unsupported("session controls".into())));

    let (tx, rx) = oneshot::channel();
    SessionCommand::Steer { input: PromptInput::text("x"), reply: tx }.refuse(DriverError::NoActiveTurn);
    assert_eq!(rx.await.unwrap(), Err(DriverError::NoActiveTurn));

    let (tx, rx) = oneshot::channel();
    let command = SessionCommand::AnswerQuestion {
        request_id: QuestionId::new("q"),
        answer: QuestionResolution::Declined,
        reply: tx,
    };
    command.refuse(DriverError::Rejected("stale".into()));
    assert_eq!(rx.await.unwrap(), Err(DriverError::Rejected("stale".into())));

    // Cancel carries a reply channel now, and refuse answers through it like every other command.
    let (tx, rx) = tokio::sync::oneshot::channel();
    SessionCommand::Cancel { reply: tx }.refuse(DriverError::Closed);
    assert_eq!(rx.await.unwrap(), Err(DriverError::Closed));
}

#[test]
fn start_session_defaults_to_a_fresh_session() {
    let params = StartSession::new("/w");
    assert_eq!(params.cwd, std::path::PathBuf::from("/w"));
    assert!(params.env.is_empty() && params.resume.is_none() && params.profile.is_none(), "{params:?}");
}

#[test]
fn driver_errors_read_well() {
    assert_eq!(DriverError::NoActiveTurn.to_string(), "no turn is running");
    assert_eq!(DriverError::AuthRequired { methods: vec![], provider: None }.to_string(), "sign-in required");
    assert_eq!(DriverError::Unsupported("steering".into()).to_string(), "not supported: steering");
    let _ = AgentCapabilities::default();
}
