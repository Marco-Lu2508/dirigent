//! PFM0 acceptance tests: the media contract (P5 `docs/plans/P5-media-tasks-1.md`, section PFM0). Golden files live in
//! `tests/golden_media/`; each one is compared byte for byte with `to_string_pretty` plus a final newline.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fmt::Debug;

use dirigent_types::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;

/// Decodes `text` into `T`, re-serialises it pretty-printed with a final newline and compares the bytes.
fn check<T>(file: &str, text: &str)
where
    T: Serialize + DeserializeOwned + Debug,
{
    let value: T = serde_json::from_str(text).unwrap_or_else(|e| panic!("{file}: {e}"));
    let mut expected = serde_json::to_string_pretty(&value).unwrap();
    expected.push('\n');
    assert_eq!(text, expected, "{file} does not re-serialise byte for byte");
}

/// Serialises `value`, deserialises it back and checks equality.
fn round_trip<T>(value: &T)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let json = serde_json::to_string(value).unwrap();
    let back: T = serde_json::from_str(&json).unwrap();
    assert_eq!(&back, value, "round trip changed {json}");
}

/// Settings with one field changed through the JSON patch path.
fn patched(patch: &serde_json::Value) -> Result<Settings, SettingsError> {
    Settings::default().apply_patch(patch)
}

// Acceptance 1: every new type round-trips through serde_json.

#[test]
fn desktop_event_round_trips() {
    round_trip(&DesktopEvent::Frame { seq: 1, width: 2, height: 2, jpeg_b64: "AAEC".to_owned() });
    round_trip(&DesktopEvent::Stopped { reason: "stopped by user".to_owned() });
}

#[test]
fn desktop_settings_round_trips() {
    round_trip(&DesktopSettings::default());
}

#[test]
fn voice_provider_round_trips() {
    for provider in
        [VoiceProvider::Local, VoiceProvider::OpenAi, VoiceProvider::Groq, VoiceProvider::Deepgram]
    {
        round_trip(&provider);
    }
}

#[test]
fn voice_settings_round_trips() {
    round_trip(&VoiceSettings::default());
}

#[test]
fn transcript_result_round_trips() {
    round_trip(&TranscriptResult {
        text: "open the settings panel".to_owned(),
        language: Some("en".to_owned()),
        provider: VoiceProvider::OpenAi,
    });
}

#[test]
fn realtime_client_frame_round_trips() {
    round_trip(&RealtimeClientFrame::Audio { pcm16_b64: "AAEAAgADAAQ=".to_owned() });
    round_trip(&RealtimeClientFrame::Confirm { call_id: "call-1".to_owned(), ok: true });
    round_trip(&RealtimeClientFrame::Stop);
}

#[test]
fn realtime_server_frame_round_trips() {
    round_trip(&RealtimeServerFrame::Transcript { role: "assistant".to_owned(), text: "hello".to_owned() });
    round_trip(&RealtimeServerFrame::ToolCall {
        call_id: "call-1".to_owned(),
        name: "search_sessions".to_owned(),
        args: json!({ "query": "build" }),
    });
    round_trip(&RealtimeServerFrame::Audio { pcm16_b64: "AAEAAgADAAQ=".to_owned() });
    round_trip(&RealtimeServerFrame::Error { code: "realtime_unavailable".to_owned() });
}

#[test]
fn voice_event_round_trips() {
    round_trip(&VoiceEvent::LocalModelProgress { percent: 42 });
}

// Acceptance 2: golden files, byte for byte.

#[test]
fn desktop_settings_default_matches_golden() {
    check::<DesktopSettings>(
        "desktop_settings_default.json",
        include_str!("golden_media/desktop_settings_default.json"),
    );
    // The golden file must also be what the code defaults to, not just a file that re-serialises to itself.
    let mut from_code = serde_json::to_string_pretty(&DesktopSettings::default()).unwrap();
    from_code.push('\n');
    assert_eq!(
        from_code,
        include_str!("golden_media/desktop_settings_default.json"),
        "DesktopSettings::default() differs from the golden file"
    );
}

#[test]
fn desktop_event_frame_matches_golden() {
    check::<DesktopEvent>("desktop_event_frame.json", include_str!("golden_media/desktop_event_frame.json"));
}

#[test]
fn voice_settings_default_matches_golden() {
    check::<VoiceSettings>(
        "voice_settings_default.json",
        include_str!("golden_media/voice_settings_default.json"),
    );
}

#[test]
fn transcript_result_matches_golden() {
    check::<TranscriptResult>("transcript_result.json", include_str!("golden_media/transcript_result.json"));
}

#[test]
fn realtime_client_frames_match_golden() {
    check::<RealtimeClientFrame>(
        "realtime_client_audio.json",
        include_str!("golden_media/realtime_client_audio.json"),
    );
    check::<RealtimeClientFrame>(
        "realtime_client_confirm.json",
        include_str!("golden_media/realtime_client_confirm.json"),
    );
    check::<RealtimeClientFrame>(
        "realtime_client_stop.json",
        include_str!("golden_media/realtime_client_stop.json"),
    );
}

#[test]
fn realtime_server_frames_match_golden() {
    check::<RealtimeServerFrame>(
        "realtime_server_transcript.json",
        include_str!("golden_media/realtime_server_transcript.json"),
    );
    check::<RealtimeServerFrame>(
        "realtime_server_tool_call.json",
        include_str!("golden_media/realtime_server_tool_call.json"),
    );
    check::<RealtimeServerFrame>(
        "realtime_server_audio.json",
        include_str!("golden_media/realtime_server_audio.json"),
    );
    check::<RealtimeServerFrame>(
        "realtime_server_error.json",
        include_str!("golden_media/realtime_server_error.json"),
    );
}

// Acceptance 3: settings without the new keys decode; the older golden files are covered by their own tests.

#[test]
fn settings_without_media_keys_decode() {
    let settings: Settings = serde_json::from_value(json!({ "general": {} })).unwrap();
    assert_eq!(settings.desktop, DesktopSettings::default());
    assert_eq!(settings.voice, VoiceSettings::default());
}

// Acceptance 4: validation ranges of section 5.

#[test]
fn fps_outside_range_is_refused() {
    assert!(patched(&json!({ "desktop": { "fps": 0 } })).is_err());
    assert!(patched(&json!({ "desktop": { "fps": 16 } })).is_err());
}

#[test]
fn fps_at_the_edges_is_accepted() {
    assert!(patched(&json!({ "desktop": { "fps": 1 } })).is_ok());
    assert!(patched(&json!({ "desktop": { "fps": 15 } })).is_ok());
}

#[test]
fn quality_outside_range_is_refused() {
    assert!(patched(&json!({ "desktop": { "quality": 29 } })).is_err());
    assert!(patched(&json!({ "desktop": { "quality": 91 } })).is_err());
}

#[test]
fn quality_at_the_edges_is_accepted() {
    assert!(patched(&json!({ "desktop": { "quality": 30 } })).is_ok());
    assert!(patched(&json!({ "desktop": { "quality": 90 } })).is_ok());
}

#[test]
fn language_of_seventeen_characters_is_refused() {
    let language = "a".repeat(17);
    assert!(patched(&json!({ "voice": { "language": language } })).is_err());
    let sixteen = "a".repeat(16);
    assert!(patched(&json!({ "voice": { "language": sixteen } })).is_ok());
}

#[test]
fn local_model_with_path_characters_is_refused() {
    assert!(patched(&json!({ "voice": { "local_model": "../x" } })).is_err());
    assert!(patched(&json!({ "voice": { "local_model": "base.en" } })).is_ok());
}

// Desktop computer use is off until the user switches it on (P5 decision D2).

#[test]
fn desktop_off_by_default() {
    assert!(!DesktopSettings::default().enabled);
    assert!(!Settings::default().desktop.enabled);
}

// PFM5: the realtime allow-lists and timeouts are validated; the lists are empty by default.

#[test]
fn realtime_defaults_preset_no_model_or_voice() {
    let realtime = VoiceSettings::default().realtime;
    assert_eq!(realtime.models.len(), 0);
    assert_eq!(realtime.voices.len(), 0);
    assert_eq!((realtime.idle_timeout_secs, realtime.max_session_secs), (600, 1800));
}

#[test]
fn realtime_names_and_timeouts_are_validated() {
    assert!(
        patched(&json!({ "voice": { "realtime": { "models": ["m-1.2:x"], "voices": ["v_a"] } } })).is_ok()
    );
    assert!(patched(&json!({ "voice": { "realtime": { "models": ["a b"] } } })).is_err());
    assert!(patched(&json!({ "voice": { "realtime": { "voices": [""] } } })).is_err());
    let many: Vec<String> = (0..17).map(|n| format!("m{n}")).collect();
    assert!(patched(&json!({ "voice": { "realtime": { "models": many } } })).is_err());
    assert!(patched(&json!({ "voice": { "realtime": { "idle_timeout_secs": 9 } } })).is_err());
    assert!(patched(&json!({ "voice": { "realtime": { "idle_timeout_secs": 3601 } } })).is_err());
    assert!(patched(&json!({ "voice": { "realtime": { "max_session_secs": 29 } } })).is_err());
    assert!(patched(&json!({ "voice": { "realtime": { "max_session_secs": 7200 } } })).is_ok());
    assert!(patched(&json!({ "voice": { "realtime": { "surprise": 1 } } })).is_err());
}

#[test]
fn realtime_start_ready_closed_frames_round_trip() {
    let start = RealtimeClientFrame::Start { model: "m".to_owned(), voice: "v".to_owned() };
    assert_eq!(serde_json::to_value(&start).unwrap(), json!({ "type": "start", "model": "m", "voice": "v" }));
    round_trip(&start);
    assert_eq!(serde_json::to_value(RealtimeServerFrame::Ready).unwrap(), json!({ "type": "ready" }));
    let closed = RealtimeServerFrame::Closed { reason: "stopped".to_owned() };
    assert_eq!(serde_json::to_value(&closed).unwrap(), json!({ "type": "closed", "reason": "stopped" }));
    round_trip(&closed);
}
