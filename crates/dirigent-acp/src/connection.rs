//! Connects the ACP client to the agent over the process pipes, performs the handshake and registers the
//! client-side handlers (notifications, permission requests and confined file access).

use std::sync::Arc;

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    ClientCapabilities, FileSystemCapabilities, InitializeRequest, LoadSessionRequest, NewSessionRequest,
    ReadTextFileRequest, ReadTextFileResponse, RequestPermissionRequest, SessionId, SessionNotification,
    WriteTextFileRequest, WriteTextFileResponse,
};
use agent_client_protocol::{Agent, Client, ConnectTo};
use dirigent_types::AgentCapabilities;
use tokio::sync::{mpsc, oneshot};

use crate::actor::{self, Command};
use crate::error::AcpError;
use crate::fs;
use crate::mapping;
use crate::permissions;
use crate::shared::{Shared, lock};

/// What the agent reported during the handshake.
pub(crate) struct Handshake {
    /// Capabilities mapped to Dirigent's type.
    pub capabilities: AgentCapabilities,
    /// The session created with `session/new`.
    pub session_id: SessionId,
}

/// Runs the connection until the agent goes away.
///
/// `ready` receives the handshake result exactly once. When the connection ends, `ended` receives the reason; the
/// supervisor closes the session, so that the process exit status and stderr can be part of the reason.
pub(crate) async fn run(
    transport: impl ConnectTo<Client> + 'static,
    shared: Arc<Shared>,
    commands: mpsc::UnboundedReceiver<Command>,
    load_session: Option<String>,
    ready: oneshot::Sender<Result<Handshake, AcpError>>,
    ended: oneshot::Sender<String>,
) {
    let result = connect(transport, shared, commands, load_session, ready).await;
    let reason = match result {
        Ok(()) => "agent connection closed".to_owned(),
        Err(error) => format!("agent connection failed: {error}"),
    };
    let _ = ended.send(reason);
}

/// Builds the client, runs the handshake and serves commands until the connection ends.
async fn connect(
    transport: impl ConnectTo<Client> + 'static,
    shared: Arc<Shared>,
    commands: mpsc::UnboundedReceiver<Command>,
    load_session: Option<String>,
    ready: oneshot::Sender<Result<Handshake, AcpError>>,
) -> Result<(), agent_client_protocol::Error> {
    let notify_shared = shared.clone();
    let permission_shared = shared.clone();
    let read_cwd = shared.cwd.clone();
    let write_cwd = shared.cwd.clone();
    Client
        .v1()
        .on_receive_notification(
            async move |notification: SessionNotification, _cx| {
                let events = lock(&notify_shared.mapper).map_update(notification.update);
                for event in events {
                    notify_shared.emit(event);
                }
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_request(
            async move |request: RequestPermissionRequest, responder, _cx| {
                permissions::register(&permission_shared, &request, responder);
                Ok(())
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |request: ReadTextFileRequest, responder, cx| {
                let cwd = read_cwd.clone();
                cx.spawn(async move {
                    match fs::read_text(&cwd, &request.path, request.line, request.limit).await {
                        Ok(content) => responder.respond(ReadTextFileResponse::new(content)),
                        Err(error) => responder.respond_with_error(error),
                    }
                })?;
                Ok(())
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |request: WriteTextFileRequest, responder, cx| {
                let cwd = write_cwd.clone();
                cx.spawn(async move {
                    match fs::write_text(&cwd, &request.path, &request.content).await {
                        Ok(()) => responder.respond(WriteTextFileResponse::new()),
                        Err(error) => responder.respond_with_error(error),
                    }
                })?;
                Ok(())
            },
            agent_client_protocol::on_receive_request!(),
        )
        .connect_with(transport, async move |cx: ConnectionTo<Agent>| {
            let handshake = match handshake(&cx, &shared, load_session).await {
                Ok(handshake) => handshake,
                Err(error) => {
                    let _ = ready.send(Err(AcpError::Initialize(error.to_string())));
                    return Err(error);
                }
            };
            let session_id = handshake.session_id.clone();
            // The start function may have given up already; the session is then torn down by its drop.
            let _ = ready.send(Ok(handshake));
            actor::serve(cx, shared.clone(), session_id, commands).await;
            Ok(())
        })
        .await
}

/// Sends `initialize` (protocol v1, fs read and write, no terminal) and then `session/new` with the session cwd, or
/// `session/load` for `load_session`. Elicitation is not advertised: an agent that wants an answer falls back to a
/// permission request, which is how Hermes asks its clarifying questions.
async fn handshake(
    cx: &ConnectionTo<Agent>,
    shared: &Shared,
    load_session: Option<String>,
) -> Result<Handshake, agent_client_protocol::Error> {
    let fs_caps = FileSystemCapabilities::new().read_text_file(true).write_text_file(true);
    let client_caps = ClientCapabilities::new().fs(fs_caps).terminal(false);
    let init = cx
        .send_request(InitializeRequest::new(ProtocolVersion::V1).client_capabilities(client_caps))
        .block_task()
        .await?;
    let session_id = match load_session {
        Some(id) => {
            if !init.agent_capabilities.load_session {
                return Err(agent_client_protocol::Error::invalid_request()
                    .data("the agent does not support loading sessions (session/load)"));
            }
            let id = SessionId::new(id);
            // The agent replays the conversation as updates before it answers; they reach the consumer as events.
            cx.send_request(LoadSessionRequest::new(id.clone(), shared.cwd.clone())).block_task().await?;
            id
        }
        None => cx.send_request(NewSessionRequest::new(shared.cwd.clone())).block_task().await?.session_id,
    };
    Ok(Handshake { capabilities: mapping::capabilities(&init.agent_capabilities), session_id })
}
