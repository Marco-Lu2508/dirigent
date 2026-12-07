#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

//! P5 PFM4 acceptance tests for the pure dictation logic. The logic module is included by path, as the other browser
//! tests include theirs; DOM and component code is only compiled for wasm32.

#[path = "../src/voice/logic.rs"]
mod logic;

use dirigent_protocol::api::{VoiceProviderStatus, VoiceStatus};
use dirigent_types::{VoiceEvent, VoiceProvider};
use logic::{
    FailReason, RecEvent, RecState, VoiceUi, button_visible, insert_at, is_denial_name, multipart_body,
    pick_boundary, provider_patch, provider_tag, step,
};

fn status_with(available: &[bool]) -> VoiceStatus {
    let kinds = [VoiceProvider::Local, VoiceProvider::OpenAi, VoiceProvider::Groq, VoiceProvider::Deepgram];
    VoiceStatus {
        providers: available
            .iter()
            .enumerate()
            .map(|(index, &ok)| VoiceProviderStatus {
                id: kinds[index % kinds.len()],
                available: ok,
                reason: if ok { None } else { Some("no_key".to_owned()) },
            })
            .collect(),
    }
}

/// Acceptance 1: the transition table, eight rows, plus the events that do nothing in a state.
#[test]
fn transition_table_has_eight_rows() {
    let rows = [
        (RecState::Idle, RecEvent::Press, Some(RecState::Recording)),
        (RecState::Recording, RecEvent::Press, Some(RecState::Uploading)),
        (RecState::Recording, RecEvent::Denied, Some(RecState::Failed(FailReason::MicDenied))),
        (RecState::Recording, RecEvent::RecorderError, Some(RecState::Failed(FailReason::Failed))),
        (RecState::Uploading, RecEvent::Uploaded, Some(RecState::Done)),
        (
            RecState::Uploading,
            RecEvent::UploadFailed(FailReason::Unsupported),
            Some(RecState::Failed(FailReason::Unsupported)),
        ),
        (RecState::Done, RecEvent::Reset, Some(RecState::Idle)),
        (RecState::Failed(FailReason::MicDenied), RecEvent::Reset, Some(RecState::Idle)),
    ];
    for (state, event, expected) in rows {
        assert_eq!(step(state, event), expected, "{state:?} + {event:?}");
    }
}

#[test]
fn events_that_do_nothing_in_a_state_return_none() {
    assert_eq!(step(RecState::Idle, RecEvent::Uploaded), None);
    assert_eq!(step(RecState::Idle, RecEvent::Denied), None);
    assert_eq!(step(RecState::Recording, RecEvent::Reset), None);
    assert_eq!(step(RecState::Uploading, RecEvent::Press), None);
    assert_eq!(step(RecState::Done, RecEvent::Press), None);
}

/// Acceptance 2: insert at the caret, the caret moves past the inserted text.
#[test]
fn insert_at_caret_moves_the_caret() {
    assert_eq!(insert_at("abc", 1, "X"), ("aXbc".to_owned(), 2));
    assert_eq!(insert_at("", 0, "hi"), ("hi".to_owned(), 2));
    assert_eq!(insert_at("abc", 3, "!"), ("abc!".to_owned(), 4));
}

#[test]
fn insert_at_caret_clamps_a_caret_past_the_end() {
    assert_eq!(insert_at("abc", 99, "X"), ("abcX".to_owned(), 4));
}

#[test]
fn insert_at_caret_counts_utf16_units() {
    // "😀" is two UTF-16 units: a caret of 2 sits after it.
    assert_eq!(insert_at("😀b", 2, "X"), ("😀Xb".to_owned(), 3));
}

#[test]
fn transcript_is_inserted_as_plain_text() {
    let markup = "<img src=x onerror=alert(1)>";
    let (text, caret) = insert_at("", 0, markup);
    assert_eq!(text, markup);
    assert_eq!(caret, markup.encode_utf16().count());
}

/// Acceptance 3: the button is visible only when some provider is available, over every combination.
#[test]
fn button_visibility_over_all_status_combinations() {
    assert!(!button_visible(None), "no status: hidden");
    assert!(!button_visible(Some(&VoiceStatus { providers: Vec::new() })), "empty list: hidden");
    for mask in 0u8..16 {
        let flags: Vec<bool> = (0..4).map(|bit| mask & (1 << bit) != 0).collect();
        let expected = flags.iter().any(|&ok| ok);
        assert_eq!(button_visible(Some(&status_with(&flags))), expected, "availability {flags:?}");
    }
}

/// Acceptance 4: a refused microphone maps to the message key `voice.mic_denied`.
#[test]
fn mic_denied_maps_to_the_catalogue_key() {
    assert_eq!(FailReason::MicDenied.message_key(), "voice.mic_denied");
    assert_eq!(FailReason::NoProvider.message_key(), "voice.no_provider");
    assert_eq!(FailReason::Unsupported.message_key(), "voice.unsupported");
    assert_eq!(FailReason::Failed.message_key(), "voice.failed");
}

#[test]
fn browser_denial_names_are_recognised() {
    assert!(is_denial_name("NotAllowedError"));
    assert!(is_denial_name("PermissionDeniedError"));
    assert!(!is_denial_name("NotFoundError"));
    assert!(!is_denial_name(""));
}

#[test]
fn denied_microphone_leads_to_the_message_through_the_machine() {
    let next = step(RecState::Recording, RecEvent::Denied).expect("denial is a transition");
    let RecState::Failed(reason) = next else { panic!("expected Failed, got {next:?}") };
    assert_eq!(reason.message_key(), "voice.mic_denied");
}

#[test]
fn provider_patch_selects_the_provider_by_tag() {
    assert_eq!(provider_tag(VoiceProvider::OpenAi), "openai");
    assert_eq!(provider_patch(VoiceProvider::Groq), serde_json::json!({ "voice": { "provider": "groq" } }));
}

#[test]
fn progress_event_updates_the_download_percent_and_clamps() {
    let mut ui = VoiceUi::default();
    ui.apply(&VoiceEvent::LocalModelProgress { percent: 40 });
    assert_eq!(ui.download_percent, Some(40));
    ui.apply(&VoiceEvent::LocalModelProgress { percent: 250 });
    assert_eq!(ui.download_percent, Some(100));
}

#[test]
fn boundary_never_occurs_in_the_audio() {
    let audio = b"....dirigent-dictation-00000000....dirigent-dictation-00000001".to_vec();
    let boundary = pick_boundary(&audio);
    assert!(!audio.windows(boundary.len()).any(|window| window == boundary.as_bytes()));
    assert_eq!(boundary, "dirigent-dictation-00000002");
}

#[test]
fn multipart_body_carries_the_audio_as_one_webm_file_part() {
    let audio = [0x1au8, 0x45, 0xdf, 0xa3];
    let body = multipart_body("B", &audio);
    let text = String::from_utf8_lossy(&body);
    assert!(text.starts_with("--B\r\n"));
    assert!(text.contains("name=\"file\""));
    assert!(text.contains("Content-Type: audio/webm\r\n\r\n"));
    assert!(body.windows(audio.len()).any(|window| window == audio));
    assert!(text.ends_with("\r\n--B--\r\n"));
}
