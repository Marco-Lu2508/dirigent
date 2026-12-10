//! The prompt path: every prompt, whatever its origin, goes through [`send_prompt`].
//!
//! Order: make sure the session is live, gate direct prompts, resolve attachments, take the pending fork context,
//! hand the prompt to the driver and wait for its acceptance, then link the attachments and mark the context as
//! delivered.

use dirigent_browser::annotate;
use dirigent_browser::share as page_share;
use dirigent_drivers::SessionCommand;
use dirigent_protocol::api::ErrorCode;
use dirigent_types::{Annotation, AttachmentId, PageShare, PromptInput, SessionId};
use tokio::sync::oneshot;

use crate::app::AppState;
use crate::commands::driver_error;
use crate::error::HttpError;
use crate::{attachments, fork, queue, resume};

/// Where a prompt comes from. Queued and compaction prompts skip the direct-prompt gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptOrigin {
    /// Typed by the user and sent now.
    User,
    /// Released from the queue.
    Queue,
    /// Sent by a compaction.
    Compact,
}

/// One prompt to send into a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptCall {
    /// The text the user typed.
    pub text: String,
    /// Uploaded attachments to send with it.
    pub attachments: Vec<AttachmentId>,
    /// Where the prompt comes from.
    pub origin: PromptOrigin,
}

/// The annotations pending for the agent session `id`, from every browser session. Empty without a browser.
async fn pending_annotations(state: &AppState, id: &SessionId) -> Vec<Annotation> {
    match &state.browser {
        Some(browser) => browser.peek_agent_annotations(id).await,
        None => Vec::new(),
    }
}

/// The page shares pending for the agent session `id`, with their ids. Empty without a browser.
async fn pending_shares(state: &AppState, id: &SessionId) -> Vec<(u64, PageShare)> {
    match &state.browser {
        Some(browser) => browser.peek_agent_shares(id).await,
        None => Vec::new(),
    }
}

/// The text block of a prompt's browser context: the annotation block, then one block per page share. Every value
/// is escaped by the block renderers. Empty when there is neither.
fn browser_blocks(annotations: &[Annotation], shares: &[(u64, PageShare)]) -> String {
    let mut blocks = Vec::new();
    let annotation_block = annotate::render_block(annotations);
    if !annotation_block.is_empty() {
        blocks.push(annotation_block);
    }
    blocks.extend(shares.iter().map(|(_, share)| page_share::render_share(share)));
    blocks.join("\n\n")
}

/// The hidden context of a prompt: the fork replay first, then the browser blocks. `None` when neither exists.
fn join_context(fork: Option<String>, block: &str) -> Option<String> {
    match (fork, block.is_empty()) {
        (None, true) => None,
        (Some(fork), true) => Some(fork),
        (None, false) => Some(block.to_owned()),
        (Some(fork), false) => Some(format!("{fork}\n\n{block}")),
    }
}

/// Sends a prompt into a live session and resolves once the driver accepted it. The turn's events arrive on the
/// session's stream.
///
/// # Errors
///
/// `NotFound` for an unknown session, `Conflict` while it is starting or closed or a turn runs, `Unsupported`
/// (422) for attachments the server cannot send yet, `AgentUnavailable` or `AgentAuthRequired` when the driver
/// refuses.
pub async fn send_prompt(state: &AppState, id: &SessionId, call: PromptCall) -> Result<(), HttpError> {
    resume::ensure_live(state, id).await?;
    if call.origin == PromptOrigin::User {
        queue::gate_direct_prompt(state, id)?;
    }
    let (commands, caps) = state
        .sessions
        .live_commands(id)
        .ok_or_else(|| HttpError::new(ErrorCode::Conflict, "session is still starting"))?;
    let resolved = attachments::resolve(state, &call.attachments, &caps).await?;
    // Snapshot the workspace before the turn runs, so the workbench can roll back
    // what the agent changes. Best-effort: see `checkpoints::CheckpointService::snapshot`.
    if let Ok(Ok(Some(info))) = tokio::task::spawn_blocking({
        let store = std::sync::Arc::clone(&state.store);
        let target = id.clone();
        move || store.get_session(&target)
    })
    .await
    {
        let cwd = std::path::PathBuf::from(&info.cwd);
        state.checkpoints.snapshot(id, &cwd, &call.text).await;
    }
    let fork_context = fork::take_pending_context(state, id);
    let delivers_context = fork_context.is_some();
    let sent_annotations = pending_annotations(state, id).await;
    let sent_shares = pending_shares(state, id).await;
    let context = join_context(fork_context, &browser_blocks(&sent_annotations, &sent_shares));

    let (accepted, outcome) = oneshot::channel();
    let command = if resolved.is_empty() && context.is_none() {
        SessionCommand::Prompt { text: call.text, accepted }
    } else {
        let input = PromptInput { text: call.text, attachments: resolved, context };
        SessionCommand::PromptWith { input, accepted }
    };
    let closed = || HttpError::new(ErrorCode::Conflict, "session is closed");
    commands.send(command).await.map_err(|_| closed())?;
    match outcome.await {
        Ok(Ok(())) => {}
        Ok(Err(err)) => return Err(driver_error(&err)),
        Err(_) => return Err(closed()),
    }

    // Only the annotations that went out with this prompt are cleared; a failed send keeps them all.
    if let Some(browser) = &state.browser {
        let sent: Vec<u64> = sent_annotations.iter().map(|a| a.id).collect();
        browser.clear_agent_annotations(id, &sent).await;
        let sent_share_ids: Vec<u64> = sent_shares.iter().map(|(share_id, _)| *share_id).collect();
        browser.clear_agent_shares(id, &sent_share_ids).await;
    }
    attachments::link_to_session(state, id, &call.attachments)?;
    if delivers_context {
        fork::context_delivered(state, id);
    }
    Ok(())
}
