//! Decoding of the JSON frames a `DevTools` endpoint sends (P4 PB1).

use serde_json::Value;

use crate::error::BrowserError;

/// An event pushed by the browser: a frame without an `id`.
#[derive(Debug, Clone, PartialEq)]
pub struct CdpEvent {
    /// The event name, for example `Page.loadEventFired`.
    pub method: String,
    /// The event parameters; `Value::Null` when the frame had none.
    pub params: Value,
    /// The session the event belongs to, when the browser sent one.
    pub session_id: Option<String>,
}

/// One decoded frame from the browser.
#[derive(Debug)]
pub enum Incoming {
    /// The answer to the request with this id. `Err` carries the browser's error message.
    Response {
        /// The request id this answer belongs to.
        id: u64,
        /// The `result` value on success, or the error as [`BrowserError::Cdp`].
        result: Result<Value, BrowserError>,
    },
    /// A pushed event.
    Event(CdpEvent),
}

fn malformed() -> BrowserError {
    BrowserError::Cdp("malformed".to_owned())
}

/// Decodes one text frame. Truncated, non-JSON, non-object or shapeless frames yield `Cdp("malformed")`.
///
/// # Errors
///
/// Returns [`BrowserError::Cdp`] with the message `malformed` when the frame is not a usable CDP message.
pub fn parse_frame(text: &str) -> Result<Incoming, BrowserError> {
    let value: Value = serde_json::from_str(text).map_err(|_| malformed())?;
    let obj = value.as_object().ok_or_else(malformed)?;
    if let Some(id_value) = obj.get("id") {
        let id = id_value.as_u64().ok_or_else(malformed)?;
        let result = match obj.get("error") {
            Some(err) => {
                let message = err.get("message").and_then(Value::as_str).unwrap_or("error");
                Err(BrowserError::Cdp(message.to_owned()))
            }
            None => Ok(obj.get("result").cloned().unwrap_or(Value::Null)),
        };
        return Ok(Incoming::Response { id, result });
    }
    let method = obj.get("method").and_then(Value::as_str).ok_or_else(malformed)?;
    Ok(Incoming::Event(CdpEvent {
        method: method.to_owned(),
        params: obj.get("params").cloned().unwrap_or(Value::Null),
        session_id: obj.get("sessionId").and_then(Value::as_str).map(str::to_owned),
    }))
}
