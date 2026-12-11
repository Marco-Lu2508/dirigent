//! Connects the ACP client to the agent over the process pipes, performs the handshake and registers the
//! client-side handlers (notifications, permission requests and confined file access).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    AuthCapabilities, ClientCapabilities, ClientSessionCapabilities, CompactionCapabilities,
    FileSystemCapabilities, InitializeRequest, LoadSessionRequest, ReadTextFileRequest, ReadTextFileResponse,
    RequestPermissionRequest, SessionId, SessionNotification, SessionUpdate, WriteTextFileRequest,
    WriteTextFileResponse,
};
use agent_client_protocol::{Agent, Client, ConnectTo};
use dirigent_types::{AgentCapabilities, ControlKind, ControlSource, SessionEventKind};
use tokio::sync::{mpsc, oneshot};

use crate::actor::{self, Command};
use crate::controls;
use crate::error::AcpError;
use crate::fs;
use crate::mapping;
use crate::permissions;
use crate::resume::{ResumeOutcome, restore};
use crate::shared::{Shared, lock};

/// What the agent reported during the handshake.
pub(crate) struct Handshake {
    /// Capabilities mapped to Dirigent's type.
    pub capabilities: AgentCapabilities,
    /// The session created with `session/new`, or the one that was resumed or loaded.
    pub session_id: SessionId,
    /// How a requested resume ended; `None` when none was requested.
    pub resume: Option<ResumeOutcome>,
}

/// Runs the connection until the agent goes away.
///
/// `ready` receives the handshake result exactly once. When the connection ends, `ended` receives the reason; the
/// supervisor closes the session, so that the process exit status and stderr can be part of the reason.
pub(crate) async fn run(
    transport: impl ConnectTo<Client> + 'static,
    shared: Arc<Shared>,
    commands: mpsc::UnboundedReceiver<Command>,
    start: Start,
    ready: oneshot::Sender<Result<Handshake, AcpError>>,
    ended: oneshot::Sender<String>,
) {
    let result = connect(transport, shared, commands, start, ready).await;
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
    start: Start,
    ready: oneshot::Sender<Result<Handshake, AcpError>>,
) -> Result<(), agent_client_protocol::Error> {
    let notify_shared = shared.clone();
    let permission_shared = shared.clone();
    let read_cwd = shared.cwd.clone();
    let read_shared = shared.clone();
    let write_shared = shared.clone();
    Client
        .v1()
        .on_receive_notification(
            async move |notification: SessionNotification, _cx| {
                if notify_shared.muted.load(Ordering::SeqCst) && is_history(&notification.update) {
                    return Ok(());
                }
                let changed = lock(&notify_shared.controls).fold(&notification.update);
                if let Some(snapshot) = changed.filter(|_| !notify_shared.muted.load(Ordering::SeqCst)) {
                    notify_shared.emit(SessionEventKind::ControlsChanged(snapshot));
                }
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
                let host_fs = read_shared.host_fs;
                cx.spawn(async move {
                    // Remote agent (no host file system offered): answer unsupported, never resolve the
                    // far-side path against the local disk.
                    if !host_fs {
                        return responder.respond_with_error(no_host_fs());
                    }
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
                let shared = write_shared.clone();
                cx.spawn(async move {
                    // Remote sessions (`remote_cwd` / no client fs): the `cwd` is a path on the far
                    // side, and host fs calls cannot be resolved here. Answer unsupported honestly
                    // instead of resolving (or writing) locally under a remote path.
                    if !shared.host_fs {
                        return responder.respond_with_error(no_host_fs());
                    }
                    match fs::write_approved(&shared, &request.path, &request.content).await {
                        Ok(()) => responder.respond(WriteTextFileResponse::new()),
                        Err(error) => responder.respond_with_error(error),
                    }
                })?;
                Ok(())
            },
            agent_client_protocol::on_receive_request!(),
        )
        .connect_with(transport, async move |cx: ConnectionTo<Agent>| {
            let handshake = match handshake(&cx, &shared, start).await {
                Ok(handshake) => handshake,
                Err(failure) => {
                    let Failure { error, auth } = *failure;
                    let reported =
                        auth.map_or_else(|| AcpError::Initialize(error.to_string()), AcpError::AuthRequired);
                    let _ = ready.send(Err(reported));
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

/// Why the handshake failed; `auth` holds the announced methods when the agent answered `session/new` or
/// `session/load` with the authentication-required code.
struct Failure {
    error: agent_client_protocol::Error,
    auth: Option<Vec<dirigent_types::AuthMethodView>>,
}

impl From<agent_client_protocol::Error> for Box<Failure> {
    fn from(error: agent_client_protocol::Error) -> Self {
        Box::new(Failure { error, auth: None })
    }
}

/// ACP error code for "authentication required".
pub(crate) const AUTH_REQUIRED_CODE: i32 = -32000;

/// How the session is opened: a fresh one, one loaded with `session/load` (history replayed as events), or one the
/// caller wants restored (resume, else load with the replay muted, else new).
#[derive(Debug, Clone, Default)]
pub(crate) struct Start {
    /// `session/load` this id and keep the replay (HM-H4).
    pub load: Option<String>,
    /// Restore this id without replay events.
    pub resume: Option<String>,
}

/// Whether an update belongs to the replayed conversation (as opposed to state like commands or the title).
fn is_history(update: &SessionUpdate) -> bool {
    matches!(
        update,
        SessionUpdate::UserMessageChunk(_)
            | SessionUpdate::AgentMessageChunk(_)
            | SessionUpdate::AgentThoughtChunk(_)
            | SessionUpdate::ToolCall(_)
            | SessionUpdate::ToolCallUpdate(_)
            | SessionUpdate::Plan(_)
    )
}

/// Sends `initialize` (protocol v1, fs read and write, no terminal) and then opens the session (see [`Start`]).
/// Elicitation is not advertised: an agent that wants an answer falls back to a permission request, which is how
/// Hermes asks its clarifying questions. The client advertises terminal authentication and context compaction.
async fn handshake(
    cx: &ConnectionTo<Agent>,
    shared: &Shared,
    start: Start,
) -> Result<Handshake, Box<Failure>> {
    let client_caps = client_capabilities(shared.host_fs);
    let init = cx
        .send_request(InitializeRequest::new(ProtocolVersion::V1).client_capabilities(client_caps))
        .block_task()
        .await?;
    let fail = |error| Box::new(auth_failure(error, &init.auth_methods));
    let mut resume = None;
    let session_id = if let Some(id) = start.load {
        if !init.agent_capabilities.load_session {
            return Err(agent_client_protocol::Error::invalid_request()
                .data("the agent does not support loading sessions (session/load)")
                .into());
        }
        let id = SessionId::new(id);
        // The agent replays the conversation as updates before it answers; they reach the consumer as events.
        let loaded =
            cx.send_request(LoadSessionRequest::new(id.clone(), shared.cwd.clone())).block_task().await;
        let loaded = loaded.map_err(fail)?;
        controls::remember(shared, loaded.modes, loaded.config_options);
        id
    } else if let Some(wanted) = start.resume {
        let (id, outcome) = restore(cx, shared, &init, wanted).await.map_err(fail)?;
        resume = Some(outcome);
        id
    } else {
        controls::new_session(cx, shared).await.map_err(fail)?
    };
    let mut capabilities = mapping::capabilities(&init.agent_capabilities);
    capabilities.set_model = settable_model(shared);
    Ok(Handshake { capabilities, session_id, resume })
}

/// Whether the agent reports a model Dirigent can change (a config option or the legacy model list).
fn settable_model(shared: &Shared) -> bool {
    let snapshot = lock(&shared.controls).snapshot();
    snapshot.is_some_and(|controls| {
        controls.options.iter().any(|option| {
            option.kind == ControlKind::Model
                && matches!(option.source, ControlSource::ConfigOption | ControlSource::LegacyModel)
        })
    })
}

/// Classifies a `session/new` or `session/load` error: the authentication-required code carries the methods.
fn auth_failure(
    error: agent_client_protocol::Error,
    methods: &[agent_client_protocol::v1::schema::AuthMethod],
) -> Failure {
    let auth = (i32::from(error.code) == AUTH_REQUIRED_CODE).then(|| mapping::auth_methods(methods));
    Failure { error, auth }
}

/// The error a file call to a remote agent gets: host file access was never offered to it, and the far-side
/// path must not be resolved against the local disk instead.
fn no_host_fs() -> agent_client_protocol::Error {
    agent_client_protocol::Error::new(
        agent_client_protocol::ErrorCode::INVALID_PARAMS,
        "host file access is not available for this agent (it runs remotely)",
    )
}

/// What this client announces in `initialize`: fs read and write (only with local host file access), no
/// terminal, terminal authentication and context compaction. For a remotely wrapped agent `host_fs` is
/// false and no file system is advertised at all. Shared with the probe so that both see the same agent
/// behaviour (the probe always runs the agent locally, so it passes `true`).
pub(crate) fn client_capabilities(host_fs: bool) -> ClientCapabilities {
    let fs_caps = FileSystemCapabilities::new().read_text_file(host_fs).write_text_file(host_fs);
    ClientCapabilities::new()
        .fs(fs_caps)
        .terminal(false)
        .auth(AuthCapabilities::new().terminal(true))
        .session(ClientSessionCapabilities::new().compaction(CompactionCapabilities::new()))
}
