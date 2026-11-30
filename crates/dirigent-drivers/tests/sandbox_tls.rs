#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Sandbox TLS client configuration: a TCP endpoint with client certificates builds a client without connecting.

#![cfg(feature = "sandbox")]

use dirigent_drivers::sandbox::{BollardEngine, Endpoint, TlsPaths};

/// Writes a self-signed certificate and key (PEM) for a synthetic `localhost` name into `dir`.
fn write_test_pki(dir: &std::path::Path) -> TlsPaths {
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let ca = dir.join("ca.pem");
    let cert = dir.join("cert.pem");
    let key = dir.join("key.pem");
    std::fs::write(&ca, certified.cert.pem()).unwrap();
    std::fs::write(&cert, certified.cert.pem()).unwrap();
    std::fs::write(&key, certified.signing_key.serialize_pem()).unwrap();
    TlsPaths { ca, cert, key }
}

#[test]
fn tcp_endpoint_with_client_certificates_builds_a_client_without_connecting() {
    let dir = tempfile::tempdir().unwrap();
    let tls = write_test_pki(dir.path());
    // Port 9 on 127.0.0.1 is never listened on here; the test would fail if the builder tried to connect.
    let endpoint = Endpoint::Tcp { addr: "127.0.0.1:9".to_owned(), tls: Some(tls) };
    assert!(BollardEngine::connect(&endpoint).is_ok());
}

#[test]
fn tcp_endpoint_with_missing_certificate_files_fails() {
    let dir = tempfile::tempdir().unwrap();
    let missing = TlsPaths {
        ca: dir.path().join("nope-ca.pem"),
        cert: dir.path().join("nope-cert.pem"),
        key: dir.path().join("nope-key.pem"),
    };
    let endpoint = Endpoint::Tcp { addr: "127.0.0.1:9".to_owned(), tls: Some(missing) };
    assert!(BollardEngine::connect(&endpoint).is_err());
}
