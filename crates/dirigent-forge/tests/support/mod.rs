//! Shared helpers of the forge client tests: a client wired to a local stub, and a tracing sink.
#![allow(dead_code)] // each test binary uses a different part of the fixtures
#![allow(clippy::expect_used)]

pub mod stub;

use std::io;
use std::sync::{Arc, Mutex};

use dirigent_forge::ForgeToken;
use dirigent_forge::base_url::Resolved;
use dirigent_forge::client::ForgeClient;
use dirigent_forge::clock::{Clock, SystemClock};
use dirigent_types::{ForgeConfig, ForgeId, ForgeKind};
use url::Url;

use stub::Stub;

/// Token-shaped test value, built from plain text (no key prefix in the source).
pub const TOKEN: &str = "test-token-0000";

/// A client for the stub. The `Resolved` address is the stub's, which the validator would refuse on purpose: these
/// tests call `ForgeClient::new` directly, so the loopback stub is reached without the operator exception.
pub fn client_for(stub: &Stub, max_pages: u32) -> ForgeClient {
    client_with_clock(stub, max_pages, SystemClock::shared())
}

/// Like [`client_for`], on the given clock, so a test moves the buckets' time by hand.
pub fn client_with_clock(stub: &Stub, max_pages: u32, clock: Arc<dyn Clock>) -> ForgeClient {
    let port = stub.addr().port();
    let base = format!("http://127.0.0.1:{port}/api/");
    let config = ForgeConfig {
        id: ForgeId::parse("stub").expect("valid forge id"),
        kind: ForgeKind::GitHub,
        base_url: base.clone(),
        allow_private_hosts: Vec::new(),
        allow_insecure_loopback: true,
        max_pages,
        has_token: true,
    };
    let resolved = Resolved { url: Url::parse(&base).expect("valid base url"), addr: stub.addr() };
    ForgeClient::new_with_clock(config, Some(ForgeToken::from(TOKEN)), resolved, clock)
        .expect("client builds")
}

/// The first page URL of a list call against the stub.
pub fn items_url(stub: &Stub) -> Url {
    let port = stub.addr().port();
    Url::parse(&format!("http://127.0.0.1:{port}/api/items?per_page=1")).expect("valid url")
}

/// A writer that appends into a shared buffer, so a test can read what tracing printed.
#[derive(Clone)]
pub struct Sink(pub Arc<Mutex<Vec<u8>>>);

impl io::Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().map_err(|_| io::Error::other("sink lock poisoned"))?.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
