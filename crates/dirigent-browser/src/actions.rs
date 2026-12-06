//! Maps a [`BrowserAction`] onto CDP calls of one attached tab (P4 PB5). Validation runs before any call is sent.
//!
//! Navigation is not sent here: [`crate::service::BrowserService`] checks the URL against the host policy first.

use std::time::Duration;

use dirigent_types::{ActionResult, BrowserAction};
use serde_json::{Value, json};

use crate::cdp::SessionHandle;
use crate::error::BrowserError;

/// Longest text accepted by [`BrowserAction::Type`], in characters.
pub const MAX_TYPE_CHARS: usize = 4_000;
/// Longest pause accepted by [`BrowserAction::Wait`], in milliseconds.
pub const MAX_WAIT_MS: u32 = 10_000;
/// Longest key name accepted by [`BrowserAction::Key`], in characters.
const MAX_KEY_CHARS: usize = 32;

/// Checks the limits of an action without touching the browser.
///
/// # Errors
///
/// [`BrowserError::Invalid`] for non-finite coordinates, text over [`MAX_TYPE_CHARS`], a wait over
/// [`MAX_WAIT_MS`], or an empty or over-long key name.
pub fn validate(action: &BrowserAction) -> Result<(), BrowserError> {
    match action {
        BrowserAction::Click { x, y } if !(x.is_finite() && y.is_finite()) => {
            Err(invalid("click coordinates must be finite"))
        }
        BrowserAction::Type { text } if text.chars().count() > MAX_TYPE_CHARS => {
            Err(invalid("text is longer than 4000 characters"))
        }
        BrowserAction::Key { key } if key.is_empty() || key.chars().count() > MAX_KEY_CHARS => {
            Err(invalid("key name must be 1 to 32 characters"))
        }
        BrowserAction::Wait { ms } if *ms > MAX_WAIT_MS => Err(invalid("wait is longer than 10000 ms")),
        _ => Ok(()),
    }
}

/// Runs one action on an attached tab. The caller has validated it.
///
/// # Errors
///
/// [`BrowserError::Cdp`] or [`BrowserError::Timeout`] from the browser; [`BrowserError::Invalid`] for
/// `Navigate`, which the service must send after its policy check.
pub async fn run(cdp: &SessionHandle, action: &BrowserAction) -> Result<(), BrowserError> {
    match action {
        BrowserAction::Click { x, y } => {
            for kind in ["mousePressed", "mouseReleased"] {
                let params = json!({"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1});
                cdp.send("Input.dispatchMouseEvent", params).await?;
            }
        }
        BrowserAction::Type { text } => {
            cdp.send("Input.insertText", json!({"text": text})).await?;
        }
        BrowserAction::Key { key } => {
            for kind in ["keyDown", "keyUp"] {
                cdp.send("Input.dispatchKeyEvent", json!({"type": kind, "key": key})).await?;
            }
        }
        // `dy` is an i32, so the interpolated expression holds only a number, never user text.
        BrowserAction::Scroll { dy } => {
            let expression = format!("window.scrollBy(0, {dy})");
            cdp.send("Runtime.evaluate", json!({"expression": expression})).await?;
        }
        BrowserAction::Navigate { .. } => {
            return Err(invalid("navigation is sent by the service after the policy check"));
        }
        BrowserAction::Wait { ms } => tokio::time::sleep(Duration::from_millis(u64::from(*ms))).await,
    }
    Ok(())
}

/// Reads the tab's URL and title after an action.
///
/// # Errors
///
/// [`BrowserError::Cdp`] when the browser's answer has no string pair; otherwise as for [`run`].
pub async fn read_state(cdp: &SessionHandle) -> Result<ActionResult, BrowserError> {
    let reply = cdp
        .send(
            "Runtime.evaluate",
            json!({"expression": "[location.href, document.title]", "returnByValue": true}),
        )
        .await?;
    let pair = reply
        .pointer("/result/value")
        .and_then(Value::as_array)
        .ok_or_else(|| BrowserError::Cdp("malformed page state".to_owned()))?;
    let url = pair.first().and_then(Value::as_str).unwrap_or_default().to_owned();
    let title = pair.get(1).and_then(Value::as_str).unwrap_or_default().to_owned();
    Ok(ActionResult { ok: true, url, title })
}

fn invalid(reason: &str) -> BrowserError {
    BrowserError::Invalid(reason.to_owned())
}
