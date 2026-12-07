//! Requests of the terminal pane: input, resize, close, attach to the next prompt. Every call goes through the client
//! helpers of `api.rs` (cookies and the CSRF header) or, for `DELETE`, the same header on a `gloo_net` request as in
//! `logs/net.rs`. Not exercised in a browser (no browser on the build host); paths and bodies are in `body.rs`.

use std::collections::HashMap;

use dirigent_protocol::CSRF_HEADER;
use dirigent_protocol::api::TermExtract;
use dirigent_types::{AttachExcerpt, SessionId, TermSize, TerminalEvent, TerminalId};
use gloo_net::http::Request;
use leptos::prelude::*;
use leptos::task::spawn_local;
use web_sys::RequestCredentials;

use super::body::{attach_clear_path, close_path, extract_path, input_body, input_path, resize_path};
use super::extract::{attach_notice, extract_request};
use super::grid::Selection;
use super::queue::{InputQueue, Push, dropped_notice};
use super::tabs::{ClosePlan, close_plan};
use super::wire;
use crate::api::{CommandError, post, post_empty};
use crate::app::Ctx;

/// Input queues of the terminals, one per terminal so a slow terminal does not hold up another.
pub type Queues = HashMap<TerminalId, InputQueue>;

/// Queues bytes for a terminal and starts the request loop when none is running. Input that does not fit the queue is
/// dropped and the notice says so.
pub fn send_bytes(
    ctx: Ctx,
    queues: StoredValue<Queues>,
    notice: RwSignal<String>,
    id: &TerminalId,
    bytes: Vec<u8>,
) {
    let dropped = queues
        .try_update_value(|all| {
            let queue = all.entry(id.clone()).or_default();
            (queue.push(bytes) == Push::Dropped).then(|| queue.take_dropped())
        })
        .flatten();
    if let Some(count) = dropped {
        notice.set(dropped_notice(count));
    }
    pump(ctx, queues, notice, id.clone());
}

/// Sends the next request of the queue of `id`; when it ends the next one follows, so requests never overlap.
fn pump(ctx: Ctx, queues: StoredValue<Queues>, notice: RwSignal<String>, id: TerminalId) {
    let next = queues.try_update_value(|all| all.get_mut(&id).and_then(InputQueue::next)).flatten();
    let Some(body) = next else {
        return;
    };
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        let result = post_empty(&input_path(&id), Some(&csrf), &input_body(&body)).await;
        let lost = queues.try_update_value(|all| {
            let Some(queue) = all.get_mut(&id) else {
                return 0;
            };
            if result.is_err() {
                queue.fail();
            } else {
                queue.complete();
            }
            queue.take_dropped()
        });
        if let Err(err) = &result {
            let later = if lost.unwrap_or(0) > 0 { " Later keystrokes were discarded." } else { "" };
            notice.set(format!("Input was not sent: {}.{later}", err.message));
        }
        pump(ctx, queues, notice, id);
    });
}

/// Tells the server the new size of a terminal, then fetches its snapshot so the grid takes the new size.
pub fn send_resize(ctx: Ctx, id: TerminalId, size: TermSize) {
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        match post_empty(&resize_path(&id), Some(&csrf), &size).await {
            Ok(()) => wire::fetch_snapshot(ctx, id),
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

/// Closes a terminal on the server and drops its tab. The server's own `Closed` event then finds nothing left to do.
/// The tab of a script run is only dropped here: the run's terminal belongs to the server (a close would answer 404)
/// and the run is stopped through the script stop route.
pub fn close_terminal(ctx: Ctx, id: TerminalId) {
    if close_plan(ctx.state.with_untracked(|s| s.terminals.tabs.kind_of(&id))) == ClosePlan::TabOnly {
        ctx.state.update(|s| s.terminals.apply_event(&TerminalEvent::Closed(id)));
        return;
    }
    spawn_local(async move {
        match delete(ctx, &close_path(&id)).await {
            Ok(()) => ctx.state.update(|s| s.terminals.apply_event(&TerminalEvent::Closed(id))),
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

/// Extracts the selected range on the server and stores it as the pending attachment of the terminal's session.
pub fn attach_selection(
    ctx: Ctx,
    id: TerminalId,
    selection: &Selection,
    notice: RwSignal<String>,
    attached: RwSignal<bool>,
) {
    let csrf = ctx.csrf.get_untracked();
    let body: TermExtract = extract_request(selection);
    spawn_local(async move {
        match post::<TermExtract, AttachExcerpt>(&extract_path(&id), Some(&csrf), &body).await {
            Ok(excerpt) => {
                notice.set(attach_notice(&excerpt));
                attached.set(true);
            }
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

/// Clears the pending attachment of a chat session.
pub fn clear_attachment(ctx: Ctx, session: SessionId, notice: RwSignal<String>, attached: RwSignal<bool>) {
    spawn_local(async move {
        match delete(ctx, &attach_clear_path(&session)).await {
            Ok(()) => {
                notice.set("The attached terminal output was removed.".to_owned());
                attached.set(false);
            }
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

/// A `DELETE` with cookies and the CSRF header; the response body is ignored.
async fn delete(ctx: Ctx, path: &str) -> Result<(), CommandError> {
    let token = ctx.csrf.get_untracked();
    let response = Request::delete(path)
        .credentials(RequestCredentials::Include)
        .header(CSRF_HEADER, &token)
        .send()
        .await
        .map_err(|err| CommandError { status: 0, message: format!("Network error: {err}") })?;
    if response.ok() {
        Ok(())
    } else {
        let status = response.status();
        Err(CommandError { status, message: format!("Request failed with HTTP {status}") })
    }
}
