//! Recorder of the gateway exchanges at the client boundary (test seam, HM-H9). Compiled only with the `test-seams`
//! feature. A process-wide sink collects one JSON object per exchange: the gateway RPC calls and the native HTTP
//! requests, with the request and the decoded response exactly as they crossed the client.

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

/// Receives the exchanges in order.
pub type Sink = Arc<Mutex<Vec<Value>>>;

static SINK: Mutex<Option<Sink>> = Mutex::new(None);

/// Installs (or clears) the process-wide sink.
pub fn set_sink(sink: Option<Sink>) {
    if let Ok(mut slot) = SINK.lock() {
        *slot = sink;
    }
}

/// Appends one exchange to the sink, when one is installed.
pub(crate) fn note(channel: &str, method: &str, request: &Value, response: &Value) {
    let sink = SINK.lock().ok().and_then(|slot| slot.clone());
    if let Some(sink) = sink
        && let Ok(mut all) = sink.lock()
    {
        all.push(json!({ "channel": channel, "method": method, "request": request, "response": response }));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn notes_reach_the_installed_sink_only() {
        let sink: Sink = Arc::new(Mutex::new(Vec::new()));
        set_sink(Some(sink.clone()));
        note("rpc", "session.list", &json!({}), &json!({ "ok": true }));
        set_sink(None);
        note("rpc", "ignored", &json!({}), &json!(null));
        let seen = sink.lock().unwrap().clone();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0]["method"], "session.list");
    }
}
