//! Wire side of the browser pane (P4 PB11): the messages the server sends on the event socket for the frame stream, and
//! the text messages the UI sends on it. The server's frame stream is not part of `ServerMessage`, so the socket hands
//! these texts to [`parse`] first. Pure and tested natively.

use dirigent_types::{BrowserAction, BrowserFrame, TabId};
use serde_json::{Value, json};

/// A browser message from the server on the event socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserWire {
    /// A screencast frame of a subscribed tab.
    Frame(BrowserFrame),
    /// A refused subscription or input. `code` is a stable code; `message` is server text, shown as text only.
    Error {
        /// Stable code, for example `forbidden`.
        code: String,
        /// Text from the server.
        message: String,
    },
}

/// Parses a text message of the event socket when it is a browser message. `None` for any other message, which the
/// caller parses as an event-stream message.
#[must_use]
pub fn parse(text: &str) -> Option<BrowserWire> {
    let value: Value = serde_json::from_str(text).ok()?;
    match value.get("type")?.as_str()? {
        "browser_frame" => {
            let frame = serde_json::from_value::<BrowserFrame>(value.get("frame")?.clone()).ok()?;
            Some(BrowserWire::Frame(frame))
        }
        "browser_error" => Some(BrowserWire::Error {
            code: value.get("code")?.as_str()?.to_owned(),
            message: value.get("message")?.as_str()?.to_owned(),
        }),
        _ => None,
    }
}

/// The `browser.subscribe` message for a tab.
#[must_use]
pub fn subscribe_text(tab: &TabId) -> String {
    json!({"type": "browser.subscribe", "tab": tab.as_str()}).to_string()
}

/// The `browser.unsubscribe` message for a tab.
#[must_use]
pub fn unsubscribe_text(tab: &TabId) -> String {
    json!({"type": "browser.unsubscribe", "tab": tab.as_str()}).to_string()
}

/// The `browser.input` message: one action in a tab. Only the owner's taken-over browser accepts it.
#[must_use]
pub fn input_text(tab: &TabId, action: &BrowserAction) -> String {
    json!({"type": "browser.input", "tab": tab.as_str(), "action": action}).to_string()
}

/// Fills the `{tab}` of a browser route template. `None` for a tab id that is not a plain token, so no path is built
/// from anything that is not an identifier.
#[must_use]
pub fn tab_path(template: &str, tab: &TabId) -> Option<String> {
    let plain = !tab.as_str().is_empty()
        && tab.as_str().bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    plain.then(|| template.replace("{tab}", tab.as_str()))
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn frame_json() -> Value {
        json!({
            "type": "browser_frame",
            "frame": {"tab": "t1", "seq": 3, "width": 800, "height": 600, "jpeg_base64": "AAAA", "cursor": [10.0, 20.0]}
        })
    }

    #[test]
    fn parses_a_frame() {
        let parsed = parse(&frame_json().to_string()).expect("frame");
        let BrowserWire::Frame(frame) = parsed else { panic!("not a frame") };
        assert_eq!(frame.tab, TabId::new("t1"));
        assert_eq!((frame.width, frame.height, frame.seq), (800, 600, 3));
        assert_eq!(frame.cursor, Some((10.0, 20.0)));
    }

    #[test]
    fn parses_an_error_as_plain_data() {
        let text = r#"{"type":"browser_error","code":"forbidden","message":"no frames for this tab"}"#;
        assert_eq!(
            parse(text),
            Some(BrowserWire::Error { code: "forbidden".into(), message: "no frames for this tab".into() })
        );
    }

    #[test]
    fn other_messages_are_left_to_the_event_parser() {
        assert_eq!(parse(r#"{"type":"pong"}"#), None);
        assert_eq!(parse(r#"{"type":"event","seq":1}"#), None);
        assert_eq!(parse("not json"), None);
        assert_eq!(parse(r#"{"type":"browser_frame"}"#), None);
    }

    #[test]
    fn client_messages_have_the_server_shape() {
        let tab = TabId::new("t1");
        // Compared as values: the key order of the serialised text is not part of the wire contract.
        let subscribe: Value = serde_json::from_str(&subscribe_text(&tab)).expect("json");
        assert_eq!(subscribe, serde_json::json!({ "type": "browser.subscribe", "tab": "t1" }));
        let unsubscribe: Value = serde_json::from_str(&unsubscribe_text(&tab)).expect("json");
        assert_eq!(unsubscribe, serde_json::json!({ "type": "browser.unsubscribe", "tab": "t1" }));
        let text = input_text(&tab, &BrowserAction::Click { x: 1.5, y: 2.0 });
        let value: Value = serde_json::from_str(&text).expect("json");
        assert_eq!(value["type"], "browser.input");
        assert_eq!(value["action"]["kind"], "click");
    }

    #[test]
    fn tab_path_refuses_anything_but_an_identifier() {
        let template = "/api/v1/browser/tabs/{tab}/share";
        assert_eq!(
            tab_path(template, &TabId::new("t-1_a")).as_deref(),
            Some("/api/v1/browser/tabs/t-1_a/share")
        );
        assert_eq!(tab_path(template, &TabId::new("../x")), None);
        assert_eq!(tab_path(template, &TabId::new("")), None);
        assert_eq!(tab_path(template, &TabId::new("a?b")), None);
    }
}
