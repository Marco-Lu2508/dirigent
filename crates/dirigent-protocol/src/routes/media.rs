//! Routes of the desktop (computer use) and voice (dictation, realtime companion) services (P5 PFM0, section 4 of
//! `docs/plans/P5-media.md`). Bodies and responses are in [`crate::api::media`]. Desktop frames are not a route:
//! they arrive as `GlobalEvent::Desktop` on the event socket.

/// `GET`: whether computer use is enabled and sandboxed, and whether a desktop runs. Response:
/// [`crate::api::DesktopStatus`].
pub const DESKTOP_STATUS: &str = "/api/v1/desktop/status";
/// `POST`: start the virtual desktop. Body: [`crate::api::DesktopStartRequest`]. Response:
/// [`crate::api::DesktopStatus`]; `409` with `not_sandboxed` or `disabled` when the gate refuses.
pub const DESKTOP_START: &str = "/api/v1/desktop/start";
/// `POST`: stop the virtual desktop. Body: empty object. Response: 204.
pub const DESKTOP_STOP: &str = "/api/v1/desktop/stop";
/// `POST`: one input event for the desktop. Body: [`crate::api::DesktopInput`]. Response: 204; `429` over 50 per second.
pub const DESKTOP_INPUT: &str = "/api/v1/desktop/input";
/// `POST` (multipart): transcribe one recording. Parts: `audio` (WebM/Opus, at most 25 MiB) and `provider`. Response:
/// [`dirigent_types::TranscriptResult`].
pub const VOICE_TRANSCRIBE: &str = "/api/v1/voice/transcribe";
/// `GET`, upgrades to the realtime companion WebSocket. Client frames: [`dirigent_types::RealtimeClientFrame`];
/// server frames: [`dirigent_types::RealtimeServerFrame`].
pub const VOICE_REALTIME: &str = "/api/v1/voice/realtime";
/// `GET`: availability of each dictation provider. Response: [`crate::api::VoiceStatus`].
pub const VOICE_STATUS: &str = "/api/v1/voice/status";
/// `GET`: whether the configured local model is on disk, and its size; never the path. Response:
/// [`crate::api::LocalModelStatus`].
/// `POST`: download of the local model. Body: [`crate::api::LocalModelRequest`]. Answers `422` `unsupported` until a
/// pinned download entry (URL and SHA-256 of the model file) is registered.
pub const VOICE_LOCAL_MODEL: &str = "/api/v1/voice/local-model";

#[cfg(test)]
mod tests {
    use super::*;

    /// The eight media routes, for the prefix checks.
    const MEDIA: &[&str] = &[
        DESKTOP_STATUS,
        DESKTOP_START,
        DESKTOP_STOP,
        DESKTOP_INPUT,
        VOICE_TRANSCRIBE,
        VOICE_REALTIME,
        VOICE_STATUS,
        VOICE_LOCAL_MODEL,
    ];

    /// Every desktop route starts with `/api/v1/desktop/`, every voice route with `/api/v1/voice/`.
    #[test]
    fn media_routes_have_their_service_prefix() {
        for route in MEDIA {
            let desktop = route.starts_with("/api/v1/desktop/");
            let voice = route.starts_with("/api/v1/voice/");
            assert!(desktop || voice, "route {route} has no service prefix");
        }
        for route in [DESKTOP_STATUS, DESKTOP_START, DESKTOP_STOP, DESKTOP_INPUT] {
            assert!(route.starts_with("/api/v1/desktop/"), "{route}");
        }
        for route in [VOICE_TRANSCRIBE, VOICE_REALTIME, VOICE_STATUS, VOICE_LOCAL_MODEL] {
            assert!(route.starts_with("/api/v1/voice/"), "{route}");
        }
    }
}
