//! Helpers of the realtime relay tests: a server with the fake provider, a manual clock and a stored key.
#![allow(dead_code)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use dirigent_forge::clock::Clock;
use dirigent_voice::realtime::fake::{FakeHandle, FakeProvider};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use super::sim_clock::SimClock;
use super::ws::FRAME_WAIT;
use super::{Client, TestOptions, TestServer};

/// A client socket of the relay.
pub type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// A server with the realtime relay wired to the fake provider.
pub struct Rt {
    pub server: TestServer,
    pub client: Client,
    pub fake: FakeHandle,
    pub sim: Arc<SimClock>,
    /// The provider key stored for the test (built at run time).
    pub key: String,
}

impl Rt {
    /// Starts a server whose allow-lists hold `m1` and `v1` and whose limits are the defaults.
    pub async fn start(wired: bool, stored_key: bool) -> Self {
        Self::start_with(wired, stored_key, json!({})).await
    }

    /// Like [`Rt::start`]; the keys of `limits` (`idle_timeout_secs`, `max_session_secs`) join `voice.realtime`.
    pub async fn start_with(wired: bool, stored_key: bool, limits: Value) -> Self {
        let mut realtime = json!({ "models": ["m1"], "voices": ["v1"] });
        for (key, value) in limits.as_object().expect("object") {
            realtime[key] = value.clone();
        }
        let settings = json!({ "voice": { "realtime": realtime } });
        let server =
            TestServer::start_with(TestOptions { settings: Some(settings), ..TestOptions::default() }).await;
        let client = Client::pair(&server).await;
        let key = format!("rt-{}", uuid::Uuid::new_v4().simple());
        if stored_key {
            let secrets = server.app.forge.secrets().expect("secrets");
            secrets.put("voice", "openai", key.as_bytes()).expect("store key");
        }
        let (provider, fake) = FakeProvider::new();
        if wired {
            server.app.realtime.set_provider(Arc::new(provider));
        }
        let sim = SimClock::new();
        server.app.realtime.set_clock(Arc::clone(&sim) as Arc<dyn Clock>);
        Self { server, client, fake, sim, key }
    }

    /// The relay URL.
    pub fn url(&self) -> String {
        format!("ws://{}{}", self.server.addr, dirigent_protocol::routes::VOICE_REALTIME)
    }

    /// Opens the socket with the paired cookie and `extra` headers.
    pub async fn connect_with(
        &self,
        extra: &[(&'static str, &str)],
    ) -> Result<Ws, tokio_tungstenite::tungstenite::Error> {
        let mut request = self.url().into_client_request().expect("request");
        request.headers_mut().insert("cookie", self.client.cookie.parse().expect("cookie"));
        for (name, value) in extra {
            request.headers_mut().insert(*name, value.parse().expect("header"));
        }
        tokio_tungstenite::connect_async(request).await.map(|(ws, _)| ws)
    }

    /// Opens the socket, sends `start` with the allowed choice and waits for `ready`.
    pub async fn open_ready(&self) -> Ws {
        let mut ws = self.connect_with(&[]).await.expect("connect");
        send(&mut ws, &json!({ "type": "start", "model": "m1", "voice": "v1" })).await;
        let ready = next(&mut ws).await;
        assert_eq!(ready["type"], "ready", "{ready}");
        ws
    }

    /// Waits until the relay is waiting on the clock (it registered a sleep).
    pub async fn settle(&self, since: u64) {
        super::sim_clock::wait_until("the relay to wait on the clock", || self.sim.registered() > since)
            .await;
    }
}

/// Sends one JSON text frame.
pub async fn send(ws: &mut Ws, frame: &Value) {
    ws.send(Message::Text(frame.to_string().into())).await.expect("send");
}

/// The next JSON frame; panics after the frame wait or when the socket closes.
pub async fn next(ws: &mut Ws) -> Value {
    try_next(ws, FRAME_WAIT).await.expect("a frame within the wait")
}

/// The next JSON text frame within `wait`; `None` on timeout or when the socket is closed.
pub async fn try_next(ws: &mut Ws, wait: Duration) -> Option<Value> {
    let read = async {
        loop {
            match ws.next().await? {
                Ok(Message::Text(text)) => return serde_json::from_str(text.as_str()).ok(),
                Ok(Message::Close(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        }
    };
    tokio::time::timeout(wait, read).await.ok().flatten()
}

/// Reads frames until one has `type == kind`; returns it and every frame read before it.
pub async fn until(ws: &mut Ws, kind: &str) -> (Value, Vec<Value>) {
    let mut seen = Vec::new();
    loop {
        let frame = next(ws).await;
        if frame["type"] == kind {
            return (frame, seen);
        }
        seen.push(frame);
    }
}

/// Polls `cond` until it holds (real-time bound of 10 seconds; it only stops a hang).
pub async fn poll(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !cond() {
        assert!(std::time::Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
