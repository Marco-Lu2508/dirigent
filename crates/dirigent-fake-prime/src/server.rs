//! The fake daemon's listener: owner-only socket directory, accept loop and the
//! test handle that injects faults and records commands.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use tokio::net::UnixListener;
use tokio::task::JoinHandle;

use crate::conn;
use crate::faults::Fault;
use crate::scenario::Scenario;
use crate::state::{ConnEvent, Shared, lock};

/// Entry point: [`FakePrime::start`] binds a socket and returns a handle.
pub struct FakePrime;

impl FakePrime {
    /// Starts a fake daemon for `scenario` on a fresh socket in an owner-only temporary directory.
    ///
    /// # Panics
    ///
    /// Panics if the temporary directory or socket cannot be created; the fake is test
    /// infrastructure and a test cannot continue without its socket.
    #[must_use]
    pub fn start(scenario: Scenario) -> FakePrimeHandle {
        let dir = match tempfile::Builder::new().prefix("fake-prime-").tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("fake prime: cannot create temp dir: {error}"),
        };
        if let Err(error) = std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)) {
            panic!("fake prime: cannot restrict temp dir: {error}");
        }
        let socket = dir.path().join("daemon.sock");
        let listener = match UnixListener::bind(&socket) {
            Ok(listener) => listener,
            Err(error) => panic!("fake prime: cannot bind socket: {error}"),
        };
        if let Err(error) = std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)) {
            panic!("fake prime: cannot restrict socket: {error}");
        }
        let shared = Arc::new(Shared::new(scenario, socket.clone()));
        let accept_shared = Arc::clone(&shared);
        let accept = tokio::spawn(async move {
            let mut index = 0_u64;
            while let Ok((stream, _)) = listener.accept().await {
                index += 1;
                tokio::spawn(conn::serve(stream, Arc::clone(&accept_shared), index));
            }
        });
        FakePrimeHandle { socket, shared, accept, _dir: dir }
    }
}

/// A running fake daemon. Dropping it without [`FakePrimeHandle::stop`] leaves the
/// accept loop running until the test process exits; call `stop` in tests.
pub struct FakePrimeHandle {
    /// Path of the Unix socket clients connect to.
    pub socket: PathBuf,
    shared: Arc<Shared>,
    accept: JoinHandle<()>,
    _dir: tempfile::TempDir,
}

impl FakePrimeHandle {
    /// Every command line received so far, in arrival order.
    #[must_use]
    pub fn received(&self) -> Vec<Value> {
        lock(&self.shared.received).clone()
    }

    /// Injects a failure into the running daemon.
    pub async fn fault(&self, fault: Fault) {
        fault.apply(&self.shared).await;
    }

    /// Stops accepting, closes every connection and removes the socket directory.
    pub fn stop(self) {
        self.accept.abort();
        self.shared.broadcast(ConnEvent::Drop);
    }
}
