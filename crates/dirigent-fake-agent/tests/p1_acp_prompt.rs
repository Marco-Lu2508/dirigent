//! CV-11 acceptance tests: prompt blocks (context, text, images, resources) reach the fake agent as specified.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::sync::Arc;

use dirigent_acp::{AcpError, AcpSession};
use dirigent_types::{
    AttachmentId, AttachmentKind, AttachmentMeta, PromptAttachment, PromptInput, StopReason,
};
use serde_json::json;
use support::acp::{drain, fake_agent_config, message_text, scenario, within, write_scenario};

/// A tiny PNG signature plus filler; only its length matters.
const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3, 4, 5, 6, 7];

fn attachment(name: &str, mime: &str, kind: AttachmentKind, data: &[u8]) -> PromptAttachment {
    PromptAttachment {
        meta: AttachmentMeta {
            id: AttachmentId::new("a1"),
            name: name.to_owned(),
            mime: mime.to_owned(),
            kind,
            size: data.len() as u64,
        },
        data: Arc::new(data.to_vec()),
    }
}

/// Scenario that reports the block kinds and the delivered text; the capabilities are switched per test.
fn script(dir: &std::path::Path, image: bool, embedded: bool) -> std::path::PathBuf {
    write_scenario(
        dir,
        "blocks.json",
        &json!({
            "chunk_delay_ms": 0,
            "capabilities": {"image": image, "embedded_context": embedded},
            "prompts": [{"steps": [{"message": "{blocks}|{prompt}"}, {"end": "end_turn"}]}]
        }),
    )
}

async fn send(script: &std::path::Path, input: PromptInput) -> Result<String, AcpError> {
    let dir = tempfile::tempdir().unwrap();
    let (session, mut rx) = AcpSession::start(fake_agent_config(dir.path(), Some(script))).await.unwrap();
    drain(&mut rx).await;
    let result = session.prompt_input(input).await;
    let text = message_text(&drain(&mut rx).await);
    session.shutdown().await;
    result.map(|stop| {
        assert_eq!(stop, StopReason::EndTurn);
        text
    })
}

/// Test 1: the P0 prompt path is unchanged (the plain text prompt still works next to `prompt_input`).
#[tokio::test]
async fn t1_plain_prompt_unchanged() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let (session, mut rx) =
            AcpSession::start(fake_agent_config(dir.path(), Some(&scenario("p1_blocks.json"))))
                .await
                .unwrap();
        session.prompt("hello".to_owned()).await.unwrap();
        assert_eq!(message_text(&drain(&mut rx).await), "text");
        session.shutdown().await;
    })
    .await;
}

/// Test 2: an image becomes an image block whose data is the base64 of the bytes.
#[tokio::test]
async fn t2_image_block() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let input = PromptInput {
            text: "look".to_owned(),
            attachments: vec![attachment("a.png", "image/png", AttachmentKind::Image, PNG)],
            context: None,
        };
        let text = send(&script(dir.path(), true, false), input).await.unwrap();
        let encoded = PNG.len().div_ceil(3) * 4;
        assert_eq!(text, format!("text,image:image/png:{encoded}|look"));
    })
    .await;
}

/// Test 3: a text file is an embedded resource with `embedded_context`, else fenced in the text.
#[tokio::test]
async fn t3_text_file_embedded_or_fenced() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let file = || attachment("notes.txt", "text/plain", AttachmentKind::Text, b"line one");
        let input = || PromptInput { text: "read".to_owned(), attachments: vec![file()], context: None };
        let embedded = send(&script(dir.path(), false, true), input()).await.unwrap();
        assert_eq!(embedded, "text,resource:text/plain|read");
        let fenced = send(&script(dir.path(), false, false), input()).await.unwrap();
        assert_eq!(
            fenced,
            "text|read\n\n--- attached file: notes.txt ---\nline one\n--- end of notes.txt ---"
        );
    })
    .await;
}

/// Test 4: the hidden context is a text block in front of the text block.
#[tokio::test]
async fn t4_context_first() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let input =
            PromptInput { text: "question".to_owned(), attachments: vec![], context: Some("CTX".to_owned()) };
        let text = send(&script(dir.path(), false, false), input).await.unwrap();
        assert_eq!(text, "text,text|CTXquestion");
    })
    .await;
}

/// Test 5: an image without the capability and a binary text file are `Unsupported`; the agent gets nothing.
#[tokio::test]
async fn t5_unsupported_sends_nothing() {
    within(async {
        let dir = tempfile::tempdir().unwrap();
        let path = script(dir.path(), false, true);
        let (session, mut rx) = AcpSession::start(fake_agent_config(dir.path(), Some(&path))).await.unwrap();
        drain(&mut rx).await;
        let image = PromptInput {
            text: "x".to_owned(),
            attachments: vec![attachment("a.png", "image/png", AttachmentKind::Image, PNG)],
            context: None,
        };
        let binary = PromptInput {
            text: "x".to_owned(),
            attachments: vec![attachment("b.txt", "text/plain", AttachmentKind::Text, &[0xff, 0xfe, 0x00])],
            context: None,
        };
        let first = session.prompt_input(image).await;
        assert!(matches!(first, Err(AcpError::Unsupported(ref what)) if what == "images"), "{first:?}");
        let second = session.prompt_input(binary).await;
        assert!(
            matches!(second, Err(AcpError::Unsupported(ref what)) if what == "binary file"),
            "{second:?}"
        );
        assert!(drain(&mut rx).await.is_empty(), "nothing may reach the agent");
        // The session is not stuck busy and the agent saw no prompt so far.
        session.prompt_input(PromptInput::text("ok")).await.unwrap();
        assert_eq!(message_text(&drain(&mut rx).await), "text|ok");
        session.shutdown().await;
    })
    .await;
}
