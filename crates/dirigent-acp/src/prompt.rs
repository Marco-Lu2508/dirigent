//! Builds the content blocks of a prompt from a [`PromptInput`].

use agent_client_protocol::v1::schema::{
    ContentBlock, EmbeddedResource, EmbeddedResourceResource, ImageContent, TextContent, TextResourceContents,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use dirigent_types::{AgentCapabilities, AttachmentKind, PromptAttachment, PromptInput};

use crate::error::AcpError;

/// The blocks for `input`, in order: the hidden context as a text block, the text block, then each attachment.
///
/// Images become image blocks. Text and terminal output become embedded resources
/// (`dirigent://attachment/<id>/<name>`) when the agent accepts embedded context, otherwise they are appended to the
/// text block between `--- attached file: <name> ---` and `--- end of <name> ---`.
///
/// # Errors
/// [`AcpError::Unsupported`] with `images` when the agent takes no images, and with `binary file` for a text
/// attachment that is not UTF-8.
pub(crate) fn build_blocks(
    input: &PromptInput,
    capabilities: &AgentCapabilities,
) -> Result<Vec<ContentBlock>, AcpError> {
    let mut text = input.text.clone();
    let mut attached = Vec::new();
    for attachment in &input.attachments {
        match attachment.meta.kind {
            AttachmentKind::Image => {
                if !capabilities.image_prompts {
                    return Err(AcpError::Unsupported("images".to_owned()));
                }
                attached.push(image_block(attachment));
            }
            AttachmentKind::Text | AttachmentKind::TerminalOutput => {
                let content = std::str::from_utf8(&attachment.data)
                    .map_err(|_| AcpError::Unsupported("binary file".to_owned()))?;
                if capabilities.embedded_context {
                    attached.push(resource_block(attachment, content));
                } else {
                    let name = &attachment.meta.name;
                    text.push_str("\n\n--- attached file: ");
                    text.push_str(name);
                    text.push_str(" ---\n");
                    text.push_str(content);
                    text.push_str("\n--- end of ");
                    text.push_str(name);
                    text.push_str(" ---");
                }
            }
        }
    }
    let mut blocks = Vec::with_capacity(2 + attached.len());
    if let Some(context) = &input.context {
        blocks.push(ContentBlock::Text(TextContent::new(context.clone())));
    }
    blocks.push(ContentBlock::Text(TextContent::new(text)));
    blocks.extend(attached);
    Ok(blocks)
}

/// An image block with the bytes base64-encoded.
fn image_block(attachment: &PromptAttachment) -> ContentBlock {
    let data = STANDARD.encode(attachment.data.as_slice());
    ContentBlock::Image(ImageContent::new(data, attachment.meta.mime.clone()))
}

/// An embedded text resource for a text attachment.
fn resource_block(attachment: &PromptAttachment, content: &str) -> ContentBlock {
    let meta = &attachment.meta;
    let uri = format!("dirigent://attachment/{}/{}", meta.id, meta.name);
    let mime = if meta.mime.is_empty() { "text/plain" } else { meta.mime.as_str() };
    let mut contents = TextResourceContents::new(content, uri);
    contents.mime_type = Some(mime.to_owned());
    ContentBlock::Resource(EmbeddedResource::new(EmbeddedResourceResource::TextResourceContents(contents)))
}
