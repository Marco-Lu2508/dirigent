//! Attachments: files sent with a prompt, and the input a driver receives for a prompt or a steer.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::ids::AttachmentId;

/// What an attachment is, decided by the server from its content, never from the declared type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    /// A PNG, JPEG, GIF or WebP image.
    Image,
    /// A UTF-8 text file.
    Text,
    /// Output of a project script or terminal, attached as text.
    TerminalOutput,
}

/// An uploaded attachment, as transcripts and queues refer to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentMeta {
    /// Identifier; the bytes are served at `routes::attachment_path(id)`.
    pub id: AttachmentId,
    /// File name as uploaded.
    pub name: String,
    /// MIME type the server determined.
    pub mime: String,
    /// What it is.
    pub kind: AttachmentKind,
    /// Size in bytes.
    pub size: u64,
}

/// An attachment with its bytes, resolved by the server for a driver. Never serialised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptAttachment {
    /// The attachment.
    pub meta: AttachmentMeta,
    /// Its bytes, shared rather than copied.
    pub data: Arc<Vec<u8>>,
}

/// What a driver receives for a prompt or a steer. Never serialised.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PromptInput {
    /// The text the user typed. The `UserMessage` item shows exactly this.
    pub text: String,
    /// Resolved attachments, in the order the user added them.
    pub attachments: Vec<PromptAttachment>,
    /// Hidden context sent before the text (the replay of a forked conversation); never shown in the transcript.
    pub context: Option<String>,
}

impl PromptInput {
    /// Input with text only.
    pub fn text(text: impl Into<String>) -> Self {
        Self { text: text.into(), attachments: Vec::new(), context: None }
    }

    /// The metadata of the attachments, for the `UserMessage` item.
    #[must_use]
    pub fn attachment_metas(&self) -> Vec<AttachmentMeta> {
        self.attachments.iter().map(|attachment| attachment.meta.clone()).collect()
    }
}
