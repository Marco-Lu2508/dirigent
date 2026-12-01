//! Banner shown at the top of a session forked from another one.

use dirigent_types::{ForkKind, ForkOrigin};
use leptos::prelude::*;

use crate::app::Ctx;

/// Tooltip on the banner: what the fork does and does not carry over.
pub const BANNER_TOOLTIP: &str = "The agent receives the visible conversation as text with your first message. \
File changes are not reverted.";

/// Banner text for a fork's origin: the source title and where the fork took the conversation.
#[must_use]
pub fn banner_text(origin: &ForkOrigin) -> String {
    let place = match origin.kind {
        ForkKind::AfterReply => "at this reply",
        ForkKind::BeforeMessage => "before this message",
    };
    format!("Forked from “{}” {place}", origin.title)
}

/// Banner above the transcript of the open session. Empty for sessions that were not forked.
#[component]
pub fn ForkBanner(ctx: Ctx) -> impl IntoView {
    let origin = move || {
        ctx.state.with(|s| {
            let id = s.open.as_ref()?;
            s.sessions.iter().find(|info| &info.id == id)?.forked_from.clone()
        })
    };
    view! {
        <Show when=move || origin().is_some()>
            <div class="fork-banner" role="status" title=BANNER_TOOLTIP>
                {move || origin().map_or_else(String::new, |o| banner_text(&o))}
            </div>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use dirigent_types::{MessageId, SessionId};

    use super::*;

    fn origin(kind: ForkKind) -> ForkOrigin {
        ForkOrigin {
            session_id: SessionId::new("s1"),
            title: "Parser work".into(),
            anchor: MessageId::new("m1"),
            kind,
        }
    }

    #[test]
    fn reply_fork_banner_names_the_source_and_the_reply() {
        assert_eq!(banner_text(&origin(ForkKind::AfterReply)), "Forked from “Parser work” at this reply");
    }

    #[test]
    fn edit_fork_banner_names_the_source_and_the_message() {
        assert_eq!(
            banner_text(&origin(ForkKind::BeforeMessage)),
            "Forked from “Parser work” before this message"
        );
    }

    #[test]
    fn tooltip_says_what_carries_over() {
        assert!(BANNER_TOOLTIP.contains("visible conversation as text"));
        assert!(BANNER_TOOLTIP.ends_with("File changes are not reverted."));
    }
}
