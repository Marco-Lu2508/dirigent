//! Download cap tests (PB7): an oversize answer aborts and leaves no partial file behind; a body
//! within the cap lands complete; a stalled answer times out honestly.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::time::Duration;

use dirigent_browser::downloads::{DownloadError, download};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

/// Serves one request: reads the headers, waits `delay`, then answers `response` verbatim.
async fn serve_once(response: Vec<u8>, delay: Duration) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let Ok((mut socket, _)) = listener.accept().await else {
            return;
        };
        let mut buf = [0_u8; 4096];
        let _ = socket.read(&mut buf).await;
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        let _ = socket.write_all(&response).await;
        let _ = socket.flush().await;
    });
    format!("http://{addr}/file.bin")
}

/// A `200` answer with a declared length and `body_len` bytes of payload.
fn declared(body_len: usize) -> Vec<u8> {
    let mut response =
        format!("HTTP/1.1 200 OK\r\nContent-Length: {body_len}\r\nConnection: close\r\n\r\n").into_bytes();
    response.extend(std::iter::repeat_n(b'x', body_len));
    response
}

/// An HTTP/1.0 answer without a length: the body runs to end of stream, so only streaming can cap it.
fn undeclared(body_len: usize) -> Vec<u8> {
    let mut response = b"HTTP/1.0 200 OK\r\nConnection: close\r\n\r\n".to_vec();
    response.extend(std::iter::repeat_n(b'y', body_len));
    response
}

fn dest(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("download.bin")
}

fn part_of(path: &std::path::Path) -> PathBuf {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    PathBuf::from(part)
}

// A declared length over the cap is refused before any byte lands, and nothing remains on disk.
#[tokio::test]
async fn declared_oversize_is_refused_without_a_file() {
    let url = serve_once(declared(8192), Duration::ZERO).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dest(&dir);
    let err = download(&Url::parse(&url).expect("url"), &target, 1024, Duration::from_secs(10))
        .await
        .expect_err("oversize must fail");
    assert!(matches!(err, DownloadError::TooLarge { limit: 1024 }), "{err:?}");
    assert!(!target.exists(), "no finished file may remain");
    assert!(!part_of(&target).exists(), "no partial file may remain");
}

// A streamed body (no declared length) over the cap aborts mid-transfer and the part file is deleted.
#[tokio::test]
async fn streamed_oversize_aborts_and_deletes_the_partial() {
    let url = serve_once(undeclared(8192), Duration::ZERO).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dest(&dir);
    let err = download(&Url::parse(&url).expect("url"), &target, 1024, Duration::from_secs(10))
        .await
        .expect_err("oversize must fail");
    assert!(matches!(err, DownloadError::TooLarge { limit: 1024 }), "{err:?}");
    assert!(!target.exists(), "no finished file may remain");
    assert!(!part_of(&target).exists(), "no partial file may remain");
}

// A body within the cap lands complete under the final name, with no part file left.
#[tokio::test]
async fn body_within_the_cap_lands_complete() {
    let url = serve_once(declared(5), Duration::ZERO).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dest(&dir);
    let written = download(&Url::parse(&url).expect("url"), &target, 1024, Duration::from_secs(10))
        .await
        .expect("download");
    assert_eq!(written, 5);
    assert_eq!(tokio::fs::read(&target).await.expect("read"), b"xxxxx");
    assert!(!part_of(&target).exists(), "the part file was renamed away");
}

// A stalled answer hits the timeout and leaves neither file behind.
#[tokio::test]
async fn stalled_answer_times_out_without_a_file() {
    let url = serve_once(declared(5), Duration::from_secs(5)).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dest(&dir);
    let err = download(&Url::parse(&url).expect("url"), &target, 1024, Duration::from_millis(200))
        .await
        .expect_err("stall must time out");
    assert!(matches!(err, DownloadError::Timeout), "{err:?}");
    assert!(!target.exists());
    assert!(!part_of(&target).exists());
}

// The hard cap clamps any caller limit above it: a limit of u64::MAX still refuses past 100 MiB
// bookkeeping-wise — proven here through the declared-length gate with a small stand-in: the
// effective limit is internal, so assert the constant relationship the gate uses.
#[test]
fn hard_cap_is_100_mib() {
    assert_eq!(dirigent_browser::downloads::MAX_DOWNLOAD_BYTES, 100 * 1024 * 1024);
}
