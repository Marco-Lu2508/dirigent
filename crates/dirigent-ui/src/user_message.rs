//! A user message in the transcript: the prompt text as Markdown.

use leptos::prelude::*;

use crate::app::Ctx;
use crate::code_block::MarkdownBody;
use dirigent_protocol::api::ForkAnchor;

use crate::message_actions::{MessageActions, MessageRole};

/// A user message bubble, with its action row. `anchor` is where "Edit from here" forks.
#[component]
pub fn UserMessageView(ctx: Ctx, text: String, anchor: Option<ForkAnchor>) -> impl IntoView {
    view! {
        <div class="msg msg-user">
            <MarkdownBody ctx=ctx text=text complete=true />
            <MessageActions ctx=ctx role=MessageRole::User anchor=anchor />
        </div>
    }
}
