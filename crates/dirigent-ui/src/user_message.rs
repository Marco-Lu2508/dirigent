//! A user message in the transcript: the prompt text as Markdown.

use leptos::prelude::*;

use crate::app::Ctx;
use crate::code_block::MarkdownBody;
use crate::message_actions::MessageActions;

/// A user message bubble, with its action row.
#[component]
pub fn UserMessageView(ctx: Ctx, text: String) -> impl IntoView {
    view! {
        <div class="msg msg-user">
            <MarkdownBody ctx=ctx text=text complete=true />
            <MessageActions />
        </div>
    }
}
