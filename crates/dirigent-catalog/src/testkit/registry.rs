//! Local npm registry for tests: serves packuments and tarballs on 127.0.0.1 with SRI hashes computed from the bytes it
//! serves. A tampered package serves bytes that differ from the integrity it advertises.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use sha2::{Digest, Sha512};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::testkit::archives::{Entry, build_tar_gz};

/// One package the registry serves.
#[derive(Debug, Clone)]
pub struct FixturePackage {
    /// Package name, unscoped in tests.
    pub name: String,
    /// Exact version.
    pub version: String,
    /// The bin name and the file it points at, if the package has one.
    pub bin: Option<(String, String)>,
    /// A `postinstall` script, if the package has one.
    pub postinstall: Option<String>,
    /// Dependencies with exact versions.
    pub deps: Vec<(String, String)>,
    /// When true, the served tarball differs from the advertised integrity.
    pub tampered: bool,
}

struct Served {
    packument: Vec<u8>,
    tarball: Vec<u8>,
    integrity: String,
}

/// A running local registry. Dropping it aborts the listener.
pub struct FixtureRegistry {
    base: String,
    served: Arc<HashMap<String, Served>>,
    hits: Arc<Mutex<HashMap<String, u64>>>,
    task: JoinHandle<()>,
}

impl FixtureRegistry {
    /// Binds 127.0.0.1 on an ephemeral port and serves `packages`.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the listener cannot be bound.
    pub async fn start(packages: &[FixturePackage]) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let base = format!("http://{}", listener.local_addr()?);
        let served: HashMap<String, Served> =
            packages.iter().map(|p| (p.name.clone(), build(p, &base))).collect();
        let served = Arc::new(served);
        let hits: Arc<Mutex<HashMap<String, u64>>> = Arc::new(Mutex::new(HashMap::new()));
        let task = {
            let served = Arc::clone(&served);
            let hits = Arc::clone(&hits);
            tokio::spawn(async move {
                loop {
                    let Ok((mut socket, _)) = listener.accept().await else { break };
                    let served = Arc::clone(&served);
                    let hits = Arc::clone(&hits);
                    tokio::spawn(async move {
                        let mut buf = [0_u8; 4096];
                        let n = socket.read(&mut buf).await.unwrap_or(0);
                        let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                        let path = head
                            .split_whitespace()
                            .nth(1)
                            .unwrap_or("/")
                            .split('?')
                            .next()
                            .unwrap_or("/")
                            .to_owned();
                        if let Ok(mut map) = hits.lock() {
                            *map.entry(path.clone()).or_insert(0) += 1;
                        }
                        let body = respond(&served, &path);
                        let status = if body.is_some() { "200 OK" } else { "404 Not Found" };
                        let payload = body.unwrap_or_default();
                        let head = format!(
                            "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\n\r\n",
                            payload.len()
                        );
                        let _ = socket.write_all(head.as_bytes()).await;
                        let _ = socket.write_all(&payload).await;
                        let _ = socket.shutdown().await;
                    });
                }
            })
        };
        Ok(Self { base, served, hits, task })
    }

    /// Registry base URL, for example `http://127.0.0.1:PORT`. Pass it as the npm registry.
    #[must_use]
    pub fn base(&self) -> &str {
        &self.base
    }

    /// The SRI `sha512-<base64>` the registry advertises for `name`.
    #[must_use]
    pub fn integrity(&self, name: &str) -> Option<String> {
        self.served.get(name).map(|s| s.integrity.clone())
    }

    /// Requests received for `path` (query string excluded).
    #[must_use]
    pub fn hits(&self, path: &str) -> u64 {
        self.hits.lock().map_or(0, |m| m.get(path).copied().unwrap_or(0))
    }

    /// Total requests received on all paths.
    #[must_use]
    pub fn total_hits(&self) -> u64 {
        self.hits.lock().map_or(0, |m| m.values().sum())
    }
}

impl Drop for FixtureRegistry {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn respond(served: &HashMap<String, Served>, path: &str) -> Option<Vec<u8>> {
    let trimmed = path.trim_start_matches('/');
    if let Some(pkg) = served.get(trimmed) {
        return Some(pkg.packument.clone());
    }
    // `/<name>/-/<name>-<version>.tgz`
    let (name, _) = trimmed.split_once("/-/")?;
    served.get(name).map(|s| s.tarball.clone())
}

fn build(pkg: &FixturePackage, base: &str) -> Served {
    let tarball_bytes = package_tarball(pkg, false);
    let integrity = sri(&tarball_bytes);
    // A tampered package serves a well-formed tarball with different content, so npm reaches its integrity check
    // instead of failing inside gzip.
    let served_bytes = if pkg.tampered { package_tarball(pkg, true) } else { tarball_bytes };
    let tarball_url = format!("{base}/{}/-/{}-{}.tgz", pkg.name, pkg.name, pkg.version);
    let mut dist = serde_json::json!({ "tarball": tarball_url, "integrity": integrity });
    if let Some((bin, _)) = &pkg.bin {
        dist["bin"] = serde_json::json!({ bin: "" });
    }
    let mut version_doc = serde_json::json!({
        "name": pkg.name,
        "version": pkg.version,
        "dependencies": pkg.deps.iter().cloned().collect::<HashMap<_, _>>(),
        "dist": dist,
    });
    if let Some((b, f)) = &pkg.bin {
        version_doc["bin"] = serde_json::json!({ b: f });
    }
    if let Some(s) = &pkg.postinstall {
        version_doc["scripts"] = serde_json::json!({ "postinstall": s });
    }
    let packument = serde_json::json!({
        "name": pkg.name,
        "dist-tags": { "latest": pkg.version },
        "versions": { pkg.version.clone(): version_doc },
    });
    Served { packument: serde_json::to_vec(&packument).unwrap_or_default(), tarball: served_bytes, integrity }
}

/// Builds the package tarball. With `altered`, the bin's contents differ, which changes the bytes and the hash.
fn package_tarball(pkg: &FixturePackage, altered: bool) -> Vec<u8> {
    let mut manifest = serde_json::json!({ "name": pkg.name, "version": pkg.version });
    if let Some((bin, file)) = &pkg.bin {
        manifest["bin"] = serde_json::json!({ bin: file });
    }
    if let Some(script) = &pkg.postinstall {
        manifest["scripts"] = serde_json::json!({ "postinstall": script });
    }
    if !pkg.deps.is_empty() {
        manifest["dependencies"] = serde_json::json!(pkg.deps.iter().cloned().collect::<HashMap<_, _>>());
    }
    let mut entries = vec![Entry::File {
        name: "package/package.json".to_owned(),
        data: manifest.to_string().into_bytes(),
        mode: 0o644,
    }];
    if let Some((_, file)) = &pkg.bin {
        entries.push(Entry::File {
            name: format!("package/{file}"),
            data: if altered {
                b"#!/bin/sh\necho tampered\n".to_vec()
            } else {
                b"#!/bin/sh\necho fixture\n".to_vec()
            },
            mode: 0o755,
        });
    }
    build_tar_gz(&entries)
}

/// The SRI `sha512-<base64>` of `bytes`.
#[must_use]
pub fn sri(bytes: &[u8]) -> String {
    format!("sha512-{}", base64::engine::general_purpose::STANDARD.encode(Sha512::digest(bytes)))
}
