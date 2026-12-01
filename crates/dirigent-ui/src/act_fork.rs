//! Fork action: asks the server for a new session from a message, then opens it. The composer is prefilled only for
//! an edit (`BeforeMessage`), with the text the server returns.

use dirigent_protocol::api::{ForkAnchor, ForkRequest, ForkResponse};
use dirigent_protocol::routes;
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::actions::load_transcript;
use crate::api::post;
use crate::app::Ctx;

/// The composer text after a fork. Only an edit fills the composer; a fork from a reply never does.
#[must_use]
pub fn prefill_for(anchor: &ForkAnchor, server_prefill: Option<&str>) -> Option<String> {
    match anchor {
        ForkAnchor::BeforeMessage { .. } => server_prefill.map(str::to_owned),
        ForkAnchor::AfterReply { .. } => None,
    }
}

/// Forks the open session at `anchor`, opens the new session and fills the composer for an edit.
pub fn fork_from_message(ctx: Ctx, anchor: ForkAnchor) {
    let Some(source) = ctx.state.with_untracked(|s| s.open.clone()) else {
        return;
    };
    spawn_local(async move {
        let token = ctx.csrf.get_untracked();
        let body = ForkRequest { session_id: source, anchor: anchor.clone() };
        match post::<_, ForkResponse>(routes::FORK_SESSION, Some(token.as_str()), &body).await {
            Ok(response) => {
                let prefill = prefill_for(&anchor, response.prefill.as_deref());
                let id = response.session.id.clone();
                ctx.state.update(|s| {
                    s.sessions.retain(|known| known.id != response.session.id);
                    s.sessions.insert(0, response.session);
                    s.open = Some(id.clone());
                    if prefill.is_some() {
                        s.prefill = prefill;
                    }
                });
                load_transcript(ctx, id).await;
            }
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

#[cfg(test)]
mod tests {
    use dirigent_types::MessageId;

    use super::*;

    #[test]
    fn edit_fork_takes_the_server_prefill() {
        let anchor = ForkAnchor::BeforeMessage { message_id: MessageId::new("u1") };
        assert_eq!(prefill_for(&anchor, Some("edited prompt")), Some("edited prompt".to_owned()));
    }

    #[test]
    fn edit_fork_without_server_prefill_leaves_composer_alone() {
        let anchor = ForkAnchor::BeforeMessage { message_id: MessageId::new("u1") };
        assert_eq!(prefill_for(&anchor, None), None);
    }

    #[test]
    fn reply_fork_never_prefills() {
        let anchor = ForkAnchor::AfterReply { message_id: MessageId::new("a1") };
        assert_eq!(prefill_for(&anchor, Some("should be ignored")), None);
    }
}
