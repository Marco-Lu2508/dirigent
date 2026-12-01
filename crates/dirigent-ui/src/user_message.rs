//! A user message in the transcript: the prompt text as Markdown, then its attachments.

use dirigent_types::{AttachmentKind, AttachmentMeta};
use leptos::prelude::*;

use crate::app::Ctx;
use crate::attach::format_size;
use crate::code_block::MarkdownBody;
use crate::message_actions::{MessageActions, MessageRole};
use dirigent_protocol::api::ForkAnchor;

/// One attachment row in a user message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessagePart {
    /// An image: a thumbnail that opens the full image in a new tab.
    Image {
        /// Path of the full image; also the thumbnail source.
        src: String,
        /// Alternative text, the file name.
        alt: String,
    },
    /// A file, shown as a chip that links to its bytes.
    File {
        /// Path of the file's bytes.
        href: String,
        /// Visible label: name and size.
        label: String,
    },
}

/// The rows of a message's attachments, in order. Images and files differ only in how they render.
#[must_use]
pub fn message_parts(attachments: &[AttachmentMeta]) -> Vec<MessagePart> {
    attachments
        .iter()
        .map(|meta| {
            let href = dirigent_protocol::routes::attachment_path(&meta.id);
            match meta.kind {
                AttachmentKind::Image => MessagePart::Image { src: href, alt: meta.name.clone() },
                AttachmentKind::Text | AttachmentKind::TerminalOutput => {
                    MessagePart::File { href, label: format!("{} ({})", meta.name, format_size(meta.size)) }
                }
            }
        })
        .collect()
}

/// A user message bubble: text, attachment rows, and the action row. `anchor` is where "Edit from here" forks.
#[allow(clippy::needless_pass_by_value)] // Leptos component props are owned values.
#[component]
pub fn UserMessageView(
    ctx: Ctx,
    text: String,
    #[prop(default = Vec::new())] attachments: Vec<AttachmentMeta>,
    /// Where "Edit from here" forks; `None` hides the fork actions.
    #[prop(default = None)]
    anchor: Option<ForkAnchor>,
) -> impl IntoView {
    let parts = message_parts(&attachments);
    let has_parts = !parts.is_empty();
    view! {
        <div class="msg msg-user">
            <MarkdownBody ctx=ctx text=text complete=true />
            <Show when=move || has_parts>
                <div class="message-attachments">
                    {parts.clone().into_iter().map(|part| match part {
                        MessagePart::Image { src, alt } => {
                            let href = src.clone();
                            view! {
                                <a href=href target="_blank" rel="noopener">
                                    <img class="message-thumb" src=src alt=alt width="160" />
                                </a>
                            }
                            .into_any()
                        }
                        MessagePart::File { href, label } => view! {
                            <a class="attachment-chip" href=href>{label}</a>
                        }
                        .into_any(),
                    }).collect_view()}
                </div>
            </Show>
            <MessageActions ctx=ctx role=MessageRole::User anchor=anchor />
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dirigent_types::AttachmentId;

    fn meta(id: &str, name: &str, kind: AttachmentKind, size: u64) -> AttachmentMeta {
        AttachmentMeta { id: AttachmentId::new(id), name: name.into(), mime: "x/y".into(), kind, size }
    }

    #[test]
    fn images_and_files_get_different_rows_in_order() {
        let parts = message_parts(&[
            meta("a1", "shot.png", AttachmentKind::Image, 2048),
            meta("b2", "notes.txt", AttachmentKind::Text, 1536),
        ]);
        assert_eq!(
            parts,
            vec![
                MessagePart::Image { src: "/api/v1/attachments/a1".into(), alt: "shot.png".into() },
                MessagePart::File {
                    href: "/api/v1/attachments/b2".into(),
                    label: "notes.txt (1.5 KiB)".into(),
                },
            ]
        );
    }

    #[test]
    fn terminal_output_is_a_file_row() {
        let parts = message_parts(&[meta("t9", "run.log", AttachmentKind::TerminalOutput, 10)]);
        assert!(matches!(&parts[0], MessagePart::File { href, .. } if href == "/api/v1/attachments/t9"));
    }

    #[test]
    fn no_attachments_gives_no_rows() {
        assert_eq!(message_parts(&[]), Vec::<MessagePart>::new());
    }

    #[test]
    fn broken_check_images_as_files_fails() {
        // Broken-implementation check: a mistaken mapping that turns images into file rows must not pass.
        let parts = message_parts(&[meta("a1", "shot.png", AttachmentKind::Image, 1)]);
        assert!(!matches!(&parts[0], MessagePart::File { .. }));
    }
}
