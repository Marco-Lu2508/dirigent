//! Permission requests from the agent: they are stored until answered, cancelled or the session ends.

use agent_client_protocol::v1::schema::{
    PermissionOptionId, PermissionOptionKind as AcpOptionKind, RequestPermissionOutcome,
    RequestPermissionRequest, RequestPermissionResponse, SelectedPermissionOutcome,
};
use agent_client_protocol::{Error, ErrorCode, Responder, V1};
use dirigent_types::{
    PermissionOption, PermissionOptionKind, PermissionRequest, PermissionRequestId, PermissionResolution,
    SessionEventKind, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate as DirigentUpdate, ToolContent,
    ToolKind, ToolLocation, TranscriptItem,
};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::error::AcpError;
use crate::shared::{Shared, lock};
use crate::tool_map;

/// A permission request waiting for an answer.
///
/// `Agent` is a real `session/request_permission` from the agent; the answer goes back
/// through the SDK responder. `HostWrite` is a host-synthesised approval for an
/// `fs/write_text_file` call (see [`ask_write`]); there is no agent request to answer,
/// so the answer resolves the waiting write task instead. Both share the same pending
/// map, the same approval UI and the same `answer`/`cancel_all` paths.
pub(crate) enum Pending {
    /// An agent permission request.
    Agent {
        /// Sends the outcome back to the agent. Consumed by the single answer.
        responder: Responder<RequestPermissionResponse, V1>,
        /// Option ids the agent offered, each with whether it rejects; only these may be selected.
        options: Vec<(PermissionOptionId, bool)>,
        /// The tool call card this request created because the agent never announced the call. The card is
        /// failed when the request is rejected or cancelled; an approval is completed by the agent's update.
        materialised: Option<ToolCallId>,
    },
    /// A host write approval: the write task awaits the `oneshot` receiver.
    HostWrite {
        /// Paths the user allowed for the rest of this session (`allow_always`).
        sender: oneshot::Sender<Result<(), Error>>,
        /// Option ids offered, each with whether it rejects.
        options: Vec<(PermissionOptionId, bool)>,
        /// The card created for this write; failed on reject/cancel.
        materialised: ToolCallId,
        /// Target path, recorded in `shared.allowed_writes` on `allow_always`.
        path: std::path::PathBuf,
    },
}

impl Pending {
    /// The option ids offered, each with whether it rejects.
    fn options(&self) -> &[(PermissionOptionId, bool)] {
        match self {
            Self::Agent { options, .. } | Self::HostWrite { options, .. } => options,
        }
    }

    /// The card this request created, if any.
    fn materialised(&self) -> Option<ToolCallId> {
        match self {
            Self::Agent { materialised, .. } => materialised.clone(),
            Self::HostWrite { materialised, .. } => Some(materialised.clone()),
        }
    }
}

/// Stores an incoming permission request and announces it to the consumer.
pub(crate) fn register(
    shared: &Shared,
    request: &RequestPermissionRequest,
    responder: Responder<RequestPermissionResponse, V1>,
) {
    let id = PermissionRequestId::new(Uuid::now_v7().to_string());
    let tool_call_id = ToolCallId::new(request.tool_call.tool_call_id.0.to_string());
    let title = request.tool_call.fields.title.clone().unwrap_or_default();
    let options: Vec<PermissionOption> = request.options.iter().map(tool_map::permission_option).collect();
    let offered =
        request.options.iter().map(|option| (option.option_id.clone(), is_reject(option.kind))).collect();
    // A request about a call the agent never announced (Hermes: `perm-check-N`, `edit-approval-N`, `clarify-*`)
    // gets its card first; otherwise the agent's later update for the call would create a bare "Tool call" card.
    let unannounced = lock(&shared.mapper).first_sight_of_tool(&request.tool_call.tool_call_id.0);
    let materialised = unannounced.then(|| tool_call_id.clone());
    if unannounced {
        shared.emit(SessionEventKind::ItemAdded(TranscriptItem::ToolCall(card(request, &tool_call_id))));
    }
    // Store before announcing, so an answer that arrives right away always finds the request.
    lock(&shared.pending).insert(id.clone(), Pending::Agent { responder, options: offered, materialised });
    shared.emit(SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(PermissionRequest {
        id,
        tool_call_id: Some(tool_call_id),
        title,
        options,
        resolution: None,
    })));
}

/// The card for a call that only a permission request mentions: what the request says, pending.
fn card(request: &RequestPermissionRequest, id: &ToolCallId) -> ToolCall {
    let update = tool_map::tool_call_update(request.tool_call.clone());
    ToolCall {
        id: id.clone(),
        title: update.title.unwrap_or_else(|| "Tool call".to_owned()),
        kind: update.kind.unwrap_or(ToolKind::Other),
        status: update.status.unwrap_or(ToolCallStatus::Pending),
        content: update.content.unwrap_or_default(),
        locations: update.locations.unwrap_or_default(),
        raw_input: update.raw_input,
    }
}

fn is_reject(kind: AcpOptionKind) -> bool {
    matches!(kind, AcpOptionKind::RejectOnce | AcpOptionKind::RejectAlways)
}

/// Marks the card a request created as failed: nobody ran the call.
fn fail_card(shared: &Shared, id: ToolCallId) {
    shared.emit(SessionEventKind::ToolCallUpdated(DirigentUpdate {
        id,
        title: None,
        kind: None,
        status: Some(ToolCallStatus::Failed),
        content: None,
        locations: None,
        raw_input: None,
    }));
}

/// Asks the user before the host writes a file for the agent (`fs/write_text_file`).
///
/// The request goes through the ordinary permission path — but synthesised by the host,
/// not by the agent — so the user sees the same approval card as for agent tool calls.
/// The title names the exact path; the options are allow/reject once plus allow always/
/// reject always. `allow always` is remembered for this session only: later writes to
/// the same path run without asking (`shared.allowed_writes`). A rejected or cancelled
/// write never touches the file system.
///
/// The answer is resolved by [`answer`] or by [`cancel_all`] like any other request:
/// the waiting write task is woken with the outcome through the sender stored in the
/// pending entry.
///
/// # Errors
/// Resolves with an [`Error`] of code `PERMISSION_DENIED` (SDK `Other(-32001)`) when the
/// answer is a reject or a cancel, so the agent sees a real error response.
pub(crate) async fn ask_write(shared: &Shared, path: &std::path::Path) -> Result<(), Error> {
    if lock(&shared.allowed_writes).contains(&path.to_path_buf()) {
        return Ok(());
    }
    let id = PermissionRequestId::new(Uuid::now_v7().to_string());
    let tool_call_id = ToolCallId::new(format!("host-write-{}", id.as_str()));
    let title = format!("Write {}", path.display());
    let options = vec![
        PermissionOption {
            id: "allow".to_owned(),
            name: "Allow".to_owned(),
            kind: PermissionOptionKind::AllowOnce,
        },
        PermissionOption {
            id: "allow_always".to_owned(),
            name: "Allow always".to_owned(),
            kind: PermissionOptionKind::AllowAlways,
        },
        PermissionOption {
            id: "reject".to_owned(),
            name: "Reject".to_owned(),
            kind: PermissionOptionKind::RejectOnce,
        },
        PermissionOption {
            id: "reject_always".to_owned(),
            name: "Reject always".to_owned(),
            kind: PermissionOptionKind::RejectAlways,
        },
    ];
    let card = ToolCall {
        id: tool_call_id.clone(),
        title: title.clone(),
        kind: ToolKind::Edit,
        status: ToolCallStatus::Pending,
        content: vec![ToolContent::Text { text: title.clone() }],
        locations: vec![ToolLocation { path: path.display().to_string(), line: None }],
        raw_input: Some(serde_json::json!({ "path": path.display().to_string() })),
    };
    shared.emit(SessionEventKind::ItemAdded(TranscriptItem::ToolCall(card)));
    let (tx, rx) = oneshot::channel::<Result<(), Error>>();
    let pending_options: Vec<(PermissionOptionId, bool)> = options
        .iter()
        .map(|option| {
            (
                PermissionOptionId::new(option.id.clone()),
                matches!(option.kind, PermissionOptionKind::RejectOnce | PermissionOptionKind::RejectAlways),
            )
        })
        .collect();
    // Store before announcing, so an answer that arrives right away always finds the
    // request (same rule as `register`).
    lock(&shared.pending).insert(
        id.clone(),
        Pending::HostWrite {
            sender: tx,
            options: pending_options,
            materialised: tool_call_id.clone(),
            path: path.to_path_buf(),
        },
    );
    shared.emit(SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(PermissionRequest {
        id: id.clone(),
        tool_call_id: Some(tool_call_id.clone()),
        title,
        options,
        resolution: None,
    })));
    match rx.await {
        Ok(result) => result,
        Err(_) => Err(denied()),
    }
}

/// The JSON-RPC error a denied host write answers with.
fn denied() -> Error {
    Error::new(ErrorCode::new(-32001), "the user rejected the write")
}

/// Answers a pending request with an offered option, or with "cancelled" for `None`.
///
/// An option the agent did not offer is rejected and the request stays pending.
///
/// # Errors
/// Returns [`AcpError::UnknownPermission`] for an unknown id or an option that was not offered, and
/// [`AcpError::Protocol`] if the answer cannot be sent.
pub(crate) fn answer(
    shared: &Shared,
    id: &PermissionRequestId,
    option_id: Option<&str>,
) -> Result<(), AcpError> {
    let mut pending = lock(&shared.pending);
    let entry = pending.get(id).ok_or_else(|| AcpError::UnknownPermission(id.to_string()))?;
    let selected = match option_id {
        Some(option) => Some(
            entry
                .options()
                .iter()
                .find(|(offered, _)| &*offered.0 == option)
                .cloned()
                .ok_or_else(|| AcpError::UnknownPermission(format!("option {option} was not offered")))?,
        ),
        None => None,
    };
    let Some(entry) = pending.remove(id) else {
        return Err(AcpError::UnknownPermission(id.to_string()));
    };
    drop(pending);
    let rejected = selected.as_ref().is_some_and(|(_, rejects)| *rejects);
    let resolution = match selected.map(|(option, _)| option) {
        Some(option) => PermissionResolution::Selected { option_id: option.0.to_string() },
        None => PermissionResolution::Cancelled,
    };
    let materialised = entry.materialised();
    match entry {
        Pending::Agent { responder, .. } => {
            let response = match &resolution {
                PermissionResolution::Selected { option_id } => {
                    RequestPermissionResponse::new(RequestPermissionOutcome::Selected(
                        SelectedPermissionOutcome::new(PermissionOptionId::new(option_id.clone())),
                    ))
                }
                PermissionResolution::Cancelled => {
                    RequestPermissionResponse::new(RequestPermissionOutcome::Cancelled)
                }
            };
            responder.respond(response).map_err(|error| AcpError::Protocol(error.to_string()))?;
        }
        Pending::HostWrite { sender, path, .. } => {
            let outcome = if rejected || option_id.is_none() {
                Err(denied())
            } else {
                if option_id == Some("allow_always") {
                    lock(&shared.allowed_writes).insert(path.clone());
                }
                Ok(())
            };
            // The write task may already be gone (cancelled); nothing to wake then.
            let _ = sender.send(outcome);
        }
    }
    shared.emit(SessionEventKind::PermissionResolved { id: id.clone(), resolution });
    if let Some(card) = materialised.filter(|_| rejected || option_id.is_none()) {
        fail_card(shared, card);
    }
    Ok(())
}

/// Resolves every pending request as cancelled. Used by `session/cancel`, at the end of a turn and when the agent
/// goes away.
pub(crate) fn cancel_all(shared: &Shared) {
    let drained: Vec<(PermissionRequestId, Pending)> = lock(&shared.pending).drain().collect();
    for (id, entry) in drained {
        let materialised = entry.materialised();
        match entry {
            Pending::Agent { responder, .. } => {
                if let Err(error) =
                    responder.respond(RequestPermissionResponse::new(RequestPermissionOutcome::Cancelled))
                {
                    tracing::debug!(%error, "could not send cancelled permission outcome; the agent is gone");
                }
            }
            Pending::HostWrite { sender, .. } => {
                let _ = sender.send(Err(denied()));
            }
        }
        shared.emit(SessionEventKind::PermissionResolved { id, resolution: PermissionResolution::Cancelled });
        if let Some(card) = materialised {
            fail_card(shared, card);
        }
    }
}
