//! Shared rig of the catalog service tests: a temporary data directory, a file-backed store, a service with a search
//! path that holds only the rig's `bin/`, and helpers over the event hub. No network, no real agents.
#![allow(dead_code, clippy::expect_used, clippy::unwrap_used)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use dirigent_protocol::api::AddAgentRequest;
use dirigent_server::catalog::events::Clock;
use dirigent_server::catalog::secrets::ServerSecrets;
use dirigent_server::catalog::{CatalogOptions, CatalogService};
use dirigent_server::config::ServerConfig;
use dirigent_server::hub::{Envelope, EventHub};
use dirigent_store::Store;
use dirigent_types::{AgentId, AgentSource, CatalogEvent, GlobalEvent};

pub struct Rig {
    pub dir: tempfile::TempDir,
    pub config: ServerConfig,
    pub hub: Arc<EventHub>,
    pub bin: PathBuf,
}

impl Rig {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).expect("bin");
        let config = ServerConfig::new(dir.path().to_path_buf());
        Self { dir, config, hub: Arc::new(EventHub::new()), bin }
    }

    pub fn store(&self) -> Arc<Store> {
        Arc::new(Store::open(&self.config.database_path()).expect("store"))
    }

    pub fn secrets(&self) -> Arc<ServerSecrets> {
        Arc::new(ServerSecrets::with_env(&self.config.data_dir, |_| None))
    }

    pub fn options(&self) -> CatalogOptions {
        CatalogOptions {
            search_path: Some(self.bin.clone().into_os_string()),
            secrets: Some(self.secrets()),
            ..CatalogOptions::default()
        }
    }

    pub fn service(&self) -> Arc<CatalogService> {
        CatalogService::with_options(&self.config, self.store(), Arc::clone(&self.hub), self.options())
    }

    /// An executable shell script `bin/<name>` that exits at once.
    pub fn script(&self, name: &str) -> PathBuf {
        let path = self.bin.join(name);
        std::fs::write(&path, "#!/bin/sh\nexit 0\n").expect("write script");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        path
    }
}

pub fn command_request(id: &str, program: &Path) -> AddAgentRequest {
    AddAgentRequest::Command {
        id: AgentId::new(id),
        name: format!("Fixture {id}"),
        command_line: program.to_string_lossy().into_owned(),
        env: std::collections::BTreeMap::new(),
        path_map: None,
        client_fs: None,
    }
}

/// The catalog events the hub published after sequence `since`.
pub fn catalog_events(hub: &EventHub, since: u64) -> Vec<CatalogEvent> {
    hub.replay_since(since)
        .expect("ring holds the events")
        .into_iter()
        .filter_map(|(_, envelope)| match envelope {
            Envelope::Global(GlobalEvent::Catalog(event)) => Some(event),
            _ => None,
        })
        .collect()
}

/// A clock that moves only when the test says so.
#[derive(Default)]
pub struct FakeClock(AtomicU64);

impl FakeClock {
    pub fn set_ms(&self, ms: u64) {
        self.0.store(ms, Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn elapsed(&self) -> Duration {
        Duration::from_millis(self.0.load(Ordering::SeqCst))
    }
}

/// Plants an installed npm agent `npmish` and returns a local server that counts the requests it gets.
pub async fn npm_agent_and_counting_registry(rig: &Rig) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let spec: dirigent_types::AgentSpec = serde_json::from_value(serde_json::json!({
        "id": "npmish", "name": "Npmish", "protocol": "acp", "source": "distribution",
        "links": { "docs": "https://example.invalid/docs" }, "trust": "community",
        "install": [{ "method": "npm", "package": "fixture-pkg", "version": "1.0.0",
                     "integrity": "sha512-fake", "bin": "fixture", "node": ">=22" }],
        "launch": { "args": [] }
    }))
    .expect("spec");
    let now = 5;
    rig.store()
        .put_agent_def(&dirigent_store::AgentDefRow {
            id: AgentId::new("npmish"),
            source: AgentSource::Distribution,
            spec,
            created_at_ms: now,
            updated_at_ms: now,
        })
        .expect("def");
    let platform = dirigent_catalog::PlatformKey::host().expect("host").as_str().to_owned();
    let layout = dirigent_catalog::Layout::new(rig.config.data_dir.clone());
    let dir = layout.install_dir(&AgentId::new("npmish"), "1.0.0", &platform);
    std::fs::create_dir_all(&dir).expect("install dir");
    let record = serde_json::json!({
        "agent_id": "npmish", "version": "1.0.0", "platform": platform, "method": "npm", "program": "fixture",
        "spec_digest": "digest", "checksum": "none", "size_bytes": 0, "installed_at_ms": 0
    });
    std::fs::write(dir.join(dirigent_catalog::layout::RECORD_FILE), record.to_string()).expect("record");
    std::fs::write(
        layout.active_file(&AgentId::new("npmish")),
        serde_json::json!({"version": "1.0.0", "platform": platform}).to_string(),
    )
    .expect("active");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&hits);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            counter.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0_u8; 1024];
            let _ = socket.read(&mut buf).await;
            let _ = socket
                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
        }
    });
    (url, hits)
}
