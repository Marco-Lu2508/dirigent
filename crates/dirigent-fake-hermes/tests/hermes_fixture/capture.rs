//! Captures one test's raw ACP frames (through the frame tap of `dirigent-acp`) and its gateway exchanges (through
//! the client tap of `dirigent-hermes`), as JSON steps ready for the recorder.

use std::sync::{Arc, Mutex};

use dirigent_acp::tap::{self, Direction, Observer};
use dirigent_hermes::exchange_tap::{self, Sink};
use serde_json::{Value, json};
use tokio::sync::MutexGuard;

/// The taps are process-wide: one capture at a time.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Holds the taps installed; they are removed when it is dropped.
pub struct Capture {
    acp: Observer,
    exchanges: Sink,
    _serial: MutexGuard<'static, ()>,
}

impl Capture {
    /// Installs both taps, waiting for any other capture in this process to end.
    pub async fn begin() -> Self {
        let serial = SERIAL.lock().await;
        let acp: Observer = Arc::new(Mutex::new(Vec::new()));
        let exchanges: Sink = Arc::new(Mutex::new(Vec::new()));
        tap::set_global_observer(Some(acp.clone()));
        exchange_tap::set_sink(Some(exchanges.clone()));
        Self { acp, exchanges, _serial: serial }
    }

    /// The captured steps: the ACP frames in wire order, then the gateway exchanges in call order.
    pub fn steps(&self) -> Vec<Value> {
        let mut steps = Vec::new();
        for frame in self.acp.lock().expect("acp tap").iter() {
            let direction = match frame.direction {
                Direction::Outgoing => "outgoing",
                Direction::Incoming => "incoming",
            };
            let parsed =
                serde_json::from_str::<Value>(&frame.text).unwrap_or_else(|_| json!({ "raw": frame.text }));
            steps.push(json!({ "channel": "acp", "direction": direction, "frame": parsed }));
        }
        steps.extend(self.exchanges.lock().expect("gateway tap").iter().cloned());
        steps
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        tap::set_global_observer(None);
        exchange_tap::set_sink(None);
    }
}
