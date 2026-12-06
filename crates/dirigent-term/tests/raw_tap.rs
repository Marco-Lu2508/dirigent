//! The raw output tap of a terminal (P2 TERM13): `create_tapped` delivers the child's bytes on its own receiver.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;
use std::time::Duration;

use dirigent_term::manager::{CreateRequest, ManagerConfig, TerminalManager};
use dirigent_types::SessionId;

/// Tap test: the bytes the child prints arrive on the raw receiver, before and without any frame consumer.
#[tokio::test]
async fn raw_tap_delivers_the_child_bytes() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("term-raw-tap");
    std::fs::create_dir_all(&dir).expect("dir");
    let root = dir.canonicalize().expect("canonical");
    let manager = TerminalManager::new(ManagerConfig::default());
    let session = SessionId::new("raw-tap-session");
    let req = CreateRequest {
        session: session.clone(),
        project: None,
        root,
        cwd_rel: PathBuf::new(),
        program: "/bin/sh".to_owned(),
        args: vec!["-c".to_owned(), "printf raw-tap-ok".to_owned()],
        sandbox: false,
        title: "sh".to_owned(),
        size: None,
    };
    let (info, mut raw) = manager.create_tapped(req, &[]).expect("create");

    let mut collected = Vec::new();
    let read = tokio::time::timeout(Duration::from_secs(5), async {
        while !String::from_utf8_lossy(&collected).contains("raw-tap-ok") {
            match raw.recv().await {
                Ok(chunk) => collected.extend_from_slice(&chunk),
                Err(err) => panic!("raw receiver failed: {err}"),
            }
        }
    })
    .await;
    assert!(read.is_ok(), "raw bytes not seen: {:?}", String::from_utf8_lossy(&collected));
    manager.close(&session, &info.id).await.expect("close");
}
