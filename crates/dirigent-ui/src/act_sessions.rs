//! Session operations (rename, archive, restore, delete, resume) and the archived list, sent to the server.
//!
//! Archive, restore and delete take effect when the server's `ArchivedChanged` and `Deleted` events arrive, so the
//! state changes in one place. Rename updates the local title once the server accepts it.

use dirigent_protocol::api::{Ack, ListSessionsRequest, RenameSessionRequest, SessionRef, SessionsResponse};
use dirigent_protocol::routes;
use dirigent_types::SessionId;
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api::{CommandError, post};
use crate::app::Ctx;

fn csrf(ctx: Ctx) -> String {
    ctx.csrf.get_untracked()
}

fn report(ctx: Ctx, err: &CommandError) {
    ctx.error.set(Some(err.message.clone()));
}

/// Renames a session to `title`. The caller has already validated the title.
pub fn rename(ctx: Ctx, session_id: SessionId, title: String) {
    spawn_local(async move {
        let token = csrf(ctx);
        let body = RenameSessionRequest { session_id: session_id.clone(), title: title.clone() };
        match post::<_, Ack>(routes::RENAME_SESSION, Some(token.as_str()), &body).await {
            Ok(_) => ctx.state.update(|s| {
                let known = s.sessions.iter_mut().chain(s.archived.iter_mut());
                if let Some(info) = known.into_iter().find(|info| info.id == session_id) {
                    info.title.clone_from(&title);
                }
            }),
            Err(err) => report(ctx, &err),
        }
    });
}

/// Archives an idle session. The server stops its agent and sends `ArchivedChanged`.
pub fn archive(ctx: Ctx, session_id: SessionId) {
    session_ref_command(ctx, routes::ARCHIVE_SESSION, session_id);
}

/// Restores an archived session to the active list.
pub fn restore(ctx: Ctx, session_id: SessionId) {
    session_ref_command(ctx, routes::RESTORE_SESSION, session_id);
}

/// Starts a closed or failed session again without sending a message.
pub fn resume(ctx: Ctx, session_id: SessionId) {
    session_ref_command(ctx, routes::RESUME_SESSION, session_id);
}

/// Deletes a session permanently. The server sends `Deleted`, which removes it from the state.
pub fn delete(ctx: Ctx, session_id: SessionId) {
    session_ref_command(ctx, routes::DELETE_SESSION, session_id);
}

/// Loads the archived sessions into the state, replacing the previous list.
pub fn load_archived(ctx: Ctx) {
    spawn_local(async move {
        let token = csrf(ctx);
        let body = ListSessionsRequest { archived: true };
        match post::<_, SessionsResponse>(routes::LIST_SESSIONS, Some(token.as_str()), &body).await {
            Ok(response) => ctx.state.update(|s| {
                s.archived =
                    response.sessions.into_iter().filter(|info| info.archived_at_ms.is_some()).collect();
            }),
            Err(err) => report(ctx, &err),
        }
    });
}

/// Posts a command that only names a session and reports any failure to the banner.
fn session_ref_command(ctx: Ctx, path: &'static str, session_id: SessionId) {
    spawn_local(async move {
        let token = csrf(ctx);
        let body = SessionRef { session_id };
        if let Err(err) = post::<_, Ack>(path, Some(token.as_str()), &body).await {
            report(ctx, &err);
        }
    });
}
