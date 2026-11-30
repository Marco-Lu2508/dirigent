//! Permission requests from the agent: they are stored until answered, cancelled or the session ends.

use agent_client_protocol::v1::schema::{
    PermissionOptionId, PermissionOptionKind as AcpOptionKind, RequestPermissionOutcome,
    RequestPermissionRequest, RequestPermissionResponse, SelectedPermissionOutcome,
};
use agent_client_protocol::{Responder, V1};
use dirigent_types::{
    PermissionOption, PermissionRequest, PermissionRequestId, PermissionResolution, SessionEventKind,
    ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate, ToolKind, TranscriptItem,
};
use uuid::Uuid;

use crate::error::AcpError;
use crate::shared::{Shared, lock};
use crate::tool_map;

/// A permission request waiting for an answer.
pub(crate) struct Pending {
    /// Sends the outcome back to the agent. Consumed by the single answer.
    responder: Responder<RequestPermissionResponse, V1>,
    /// Option ids the agent offered, each with whether it rejects; only these may be selected.
    options: Vec<(PermissionOptionId, bool)>,
    /// The tool call card this request created because the agent never announced the call. The card is failed when
    /// the request is rejected or cancelled; an approval is completed by the agent's own update.
    materialised: Option<ToolCallId>,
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
    lock(&shared.pending).insert(id.clone(), Pending { responder, options: offered, materialised });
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
    shared.emit(SessionEventKind::ToolCallUpdated(ToolCallUpdate {
        id,
        title: None,
        kind: None,
        status: Some(ToolCallStatus::Failed),
        content: None,
        locations: None,
        raw_input: None,
    }));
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
                .options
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
    let (response, resolution) = match selected.map(|(option, _)| option) {
        Some(option) => (
            RequestPermissionResponse::new(RequestPermissionOutcome::Selected(
                SelectedPermissionOutcome::new(option.clone()),
            )),
            PermissionResolution::Selected { option_id: option.0.to_string() },
        ),
        None => (
            RequestPermissionResponse::new(RequestPermissionOutcome::Cancelled),
            PermissionResolution::Cancelled,
        ),
    };
    let Pending { responder, materialised, .. } = entry;
    responder.respond(response).map_err(|error| AcpError::Protocol(error.to_string()))?;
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
        if let Err(error) =
            entry.responder.respond(RequestPermissionResponse::new(RequestPermissionOutcome::Cancelled))
        {
            tracing::debug!(%error, "could not send cancelled permission outcome; the agent is gone");
        }
        shared.emit(SessionEventKind::PermissionResolved { id, resolution: PermissionResolution::Cancelled });
        if let Some(card) = entry.materialised {
            fail_card(shared, card);
        }
    }
}
