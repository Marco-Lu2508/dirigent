//! Permission requests from the agent: they are stored until answered, cancelled or the session ends.

use agent_client_protocol::v1::schema::{
    PermissionOptionId, RequestPermissionOutcome, RequestPermissionRequest, RequestPermissionResponse,
    SelectedPermissionOutcome,
};
use agent_client_protocol::{Responder, V1};
use dirigent_types::{
    PermissionOption, PermissionRequest, PermissionRequestId, PermissionResolution, SessionEventKind,
    ToolCallId, TranscriptItem,
};
use uuid::Uuid;

use crate::error::AcpError;
use crate::shared::{Shared, lock};
use crate::tool_map;

/// A permission request waiting for an answer.
pub(crate) struct Pending {
    /// Sends the outcome back to the agent. Consumed by the single answer.
    responder: Responder<RequestPermissionResponse, V1>,
    /// Option ids the agent offered; only these may be selected.
    options: Vec<PermissionOptionId>,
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
    let offered = request.options.iter().map(|option| option.option_id.clone()).collect();
    // Store before announcing, so an answer that arrives right away always finds the request.
    lock(&shared.pending).insert(id.clone(), Pending { responder, options: offered });
    shared.emit(SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(PermissionRequest {
        id,
        tool_call_id: Some(tool_call_id),
        title,
        options,
        resolution: None,
    })));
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
                .find(|offered| &*offered.0 == option)
                .cloned()
                .ok_or_else(|| AcpError::UnknownPermission(format!("option {option} was not offered")))?,
        ),
        None => None,
    };
    let Some(entry) = pending.remove(id) else {
        return Err(AcpError::UnknownPermission(id.to_string()));
    };
    drop(pending);
    let (response, resolution) = match selected {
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
    entry.responder.respond(response).map_err(|error| AcpError::Protocol(error.to_string()))?;
    shared.emit(SessionEventKind::PermissionResolved { id: id.clone(), resolution });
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
    }
}
