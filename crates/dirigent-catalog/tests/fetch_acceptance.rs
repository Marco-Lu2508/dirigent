//! Acceptance tests for the download engine (CAT-3 tests 1-7, 11). Every test uses the local fixture server only.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use dirigent_catalog::testkit::{FixtureServer, Route};
use dirigent_catalog::{DownloadPolicy, Downloader, FetchError, FetchRequest, FetchSource, Mirror};
use sha2::{Digest, Sha256};

const PAYLOAD: &[u8] = b"agent-archive-bytes-for-tests";

fn sha(data: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(data).iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn loopback_policy() -> DownloadPolicy {
    DownloadPolicy { allow_insecure_loopback: true, block_private: true, ..DownloadPolicy::default() }
}

fn mirror_http() -> Mirror {
    Mirror { rewrites: Vec::new(), allow_http: true }
}

fn downloader(cache: &std::path::Path, policy: DownloadPolicy, seeds: Vec<PathBuf>) -> Downloader {
    Downloader::new(cache.to_path_buf(), policy, mirror_http(), seeds)
}

fn req(url: String, sha256: Option<String>) -> FetchRequest {
    FetchRequest { url, sha256, label: "fixture".into() }
}

fn no_progress(_: dirigent_catalog::Progress) {}

/// Test 1: a fetch stores `downloads/<sha256>` and the progress values never decrease and end at the total.
#[tokio::test]
async fn t01_fetch_stores_by_hash_with_monotonic_progress() {
    let server = FixtureServer::start(vec![("/a.bin".into(), Route::Body(PAYLOAD.to_vec()))]).await.unwrap();
    let cache = tempfile::tempdir().unwrap();
    let dl = downloader(cache.path(), loopback_policy(), vec![]);
    let seen = Mutex::new(Vec::new());
    let progress = |p: dirigent_catalog::Progress| seen.lock().unwrap().push(p.downloaded);
    let fetched =
        dl.fetch(req(format!("{}/a.bin", server.base()), Some(sha(PAYLOAD))), &progress).await.unwrap();
    assert_eq!(fetched.source, FetchSource::Network);
    assert_eq!(fetched.path, cache.path().join("downloads").join(sha(PAYLOAD)));
    assert_eq!(std::fs::read(&fetched.path).unwrap(), PAYLOAD);
    let values = seen.into_inner().unwrap();
    assert!(values.windows(2).all(|w| w[0] <= w[1]), "progress decreased: {values:?}");
    assert_eq!(*values.last().unwrap(), PAYLOAD.len() as u64);
}

/// Test 2: a second fetch of the same hash is served from the cache with zero requests; a file found only in a seed
/// directory is used with zero requests.
#[tokio::test]
async fn t02_cache_and_seed_hits_make_no_request() {
    let server = FixtureServer::start(vec![("/a.bin".into(), Route::Body(PAYLOAD.to_vec()))]).await.unwrap();
    let cache = tempfile::tempdir().unwrap();
    let dl = downloader(cache.path(), loopback_policy(), vec![]);
    let url = format!("{}/a.bin", server.base());
    dl.fetch(req(url.clone(), Some(sha(PAYLOAD))), &no_progress).await.unwrap();
    assert_eq!(server.hits("/a.bin"), 1);
    let again = dl.fetch(req(url, Some(sha(PAYLOAD))), &no_progress).await.unwrap();
    assert_eq!(again.source, FetchSource::Cache);
    assert_eq!(server.hits("/a.bin"), 1, "cache hit made a request");

    let seed = tempfile::tempdir().unwrap();
    let seeded = b"seed-only-content";
    std::fs::write(seed.path().join(sha(seeded)), seeded).unwrap();
    let cold = tempfile::tempdir().unwrap();
    let dl2 = downloader(cold.path(), loopback_policy(), vec![seed.path().to_path_buf()]);
    let before = server.total_hits();
    let got = dl2
        .fetch(req(format!("{}/never.bin", server.base()), Some(sha(seeded))), &no_progress)
        .await
        .unwrap();
    assert_eq!(got.source, FetchSource::Seed);
    assert_eq!(server.total_hits(), before, "seed hit made a request");
}

/// Test 3: a hash mismatch gives `ChecksumMismatch`, leaves no `.part` file and no cache file.
#[tokio::test]
async fn t03_checksum_mismatch_leaves_nothing() {
    let server = FixtureServer::start(vec![("/a.bin".into(), Route::Body(PAYLOAD.to_vec()))]).await.unwrap();
    let cache = tempfile::tempdir().unwrap();
    let dl = downloader(cache.path(), loopback_policy(), vec![]);
    let wrong = "0".repeat(64);
    let err = dl
        .fetch(req(format!("{}/a.bin", server.base()), Some(wrong.clone())), &no_progress)
        .await
        .unwrap_err();
    match err {
        FetchError::ChecksumMismatch { expected, actual } => {
            assert_eq!(expected, wrong);
            assert_eq!(actual, sha(PAYLOAD));
        }
        other => panic!("expected ChecksumMismatch, got {other:?}"),
    }
    let downloads = cache.path().join("downloads");
    let leftovers: Vec<_> =
        std::fs::read_dir(&downloads).map_or_else(|_| Vec::new(), |d| d.flatten().collect());
    assert!(leftovers.is_empty(), "files left behind: {leftovers:?}");
}

/// Test 4: two redirect hops work, six give `TooManyRedirects`, a hop to `file://` gives `BlockedUrl`.
#[tokio::test]
async fn t04_redirects_are_capped_and_schemes_checked() {
    let two = vec![
        ("/r1".into(), Route::Redirect("/r2".into())),
        ("/r2".into(), Route::Redirect("/final".into())),
        ("/final".into(), Route::Body(PAYLOAD.to_vec())),
    ];
    let server = FixtureServer::start(two).await.unwrap();
    let cache = tempfile::tempdir().unwrap();
    let dl = downloader(cache.path(), loopback_policy(), vec![]);
    dl.fetch(req(format!("{}/r1", server.base()), None), &no_progress).await.unwrap();

    let mut chain: Vec<(String, Route)> =
        (0..6).map(|i| (format!("/h{i}"), Route::Redirect(format!("/h{}", i + 1)))).collect();
    chain.push(("/h6".into(), Route::Body(PAYLOAD.to_vec())));
    let server = FixtureServer::start(chain).await.unwrap();
    let err = dl.fetch(req(format!("{}/h0", server.base()), None), &no_progress).await.unwrap_err();
    assert!(matches!(err, FetchError::TooManyRedirects(5)), "got {err:?}");

    let bad = FixtureServer::start(vec![("/f".into(), Route::Redirect("file:///etc/hostname".into()))])
        .await
        .unwrap();
    let err = dl.fetch(req(format!("{}/f", bad.base()), None), &no_progress).await.unwrap_err();
    assert!(matches!(err, FetchError::BlockedUrl(_)), "got {err:?}");
}

/// Test 5: over `max_bytes` gives `TooLarge`; a truncated body gives `Incomplete`; a stalled body gives `Timeout`.
#[tokio::test]
async fn t05_size_truncation_and_stall_limits() {
    let server = FixtureServer::start(vec![
        ("/big".into(), Route::Body(vec![7_u8; 4096])),
        ("/cut".into(), Route::Truncate { body: vec![1_u8; 4096], sent: 1000 }),
        ("/slow".into(), Route::Stall { body: PAYLOAD.to_vec(), delay: Duration::from_secs(2) }),
    ])
    .await
    .unwrap();
    let cache = tempfile::tempdir().unwrap();

    let small = DownloadPolicy { max_bytes: 1024, ..loopback_policy() };
    let dl = downloader(cache.path(), small, vec![]);
    let err = dl.fetch(req(format!("{}/big", server.base()), None), &no_progress).await.unwrap_err();
    assert!(matches!(err, FetchError::TooLarge(1024)), "got {err:?}");

    let dl = downloader(cache.path(), loopback_policy(), vec![]);
    let err = dl.fetch(req(format!("{}/cut", server.base()), None), &no_progress).await.unwrap_err();
    assert!(matches!(err, FetchError::Incomplete), "got {err:?}");

    let fast = DownloadPolicy { stall_timeout: Duration::from_millis(200), ..loopback_policy() };
    let dl = downloader(cache.path(), fast, vec![]);
    let err = dl.fetch(req(format!("{}/slow", server.base()), None), &no_progress).await.unwrap_err();
    assert!(matches!(err, FetchError::Timeout), "got {err:?}");
}

/// Test 6: the default policy refuses loopback and the cloud metadata address before any connection is made; the
/// loopback flag lets the fixture through.
#[tokio::test]
async fn t06_default_policy_blocks_private_addresses() {
    let server = FixtureServer::start(vec![("/a.bin".into(), Route::Body(PAYLOAD.to_vec()))]).await.unwrap();
    let cache = tempfile::tempdir().unwrap();
    let dl = downloader(cache.path(), DownloadPolicy::default(), vec![]);
    let err = dl.fetch(req(format!("{}/a.bin", server.base()), None), &no_progress).await.unwrap_err();
    assert!(matches!(err, FetchError::BlockedAddress(ip) if ip.is_loopback()), "got {err:?}");
    assert_eq!(server.total_hits(), 0, "blocked address was contacted");

    let meta = dl
        .fetch(req("http://169.254.169.254/latest/meta-data".into(), None), &no_progress)
        .await
        .unwrap_err();
    assert!(matches!(meta, FetchError::BlockedAddress(_)), "got {meta:?}");

    let allowed = downloader(cache.path(), loopback_policy(), vec![]);
    allowed.fetch(req(format!("{}/a.bin", server.base()), None), &no_progress).await.unwrap();
    assert_eq!(server.total_hits(), 1);
}

/// Test 7: a mirror rewrite changes the URL, the hash is still checked after it, and an error never carries a
/// query string (tokens live there).
/// Plain http to a loopback fixture downloads only with `allow_http` (the mirror flag); off, it is `BlockedUrl`.
#[tokio::test]
async fn t08_plain_http_loopback_needs_the_mirror_flag() {
    let server = FixtureServer::start(vec![("/a.bin".into(), Route::Body(PAYLOAD.to_vec()))]).await.unwrap();
    let url = format!("{}/a.bin", server.base());

    let on = tempfile::tempdir().unwrap();
    let dl = Downloader::new(on.path().to_path_buf(), loopback_policy(), mirror_http(), vec![]);
    let ok = dl.fetch(req(url.clone(), Some(sha(PAYLOAD))), &no_progress).await.unwrap();
    assert_eq!(ok.sha256, sha(PAYLOAD));
    assert_eq!(server.hits("/a.bin"), 1, "the flag on: the fixture was fetched");

    let off = tempfile::tempdir().unwrap();
    let no_flag = Mirror { rewrites: Vec::new(), allow_http: false };
    let dl = Downloader::new(off.path().to_path_buf(), loopback_policy(), no_flag, vec![]);
    let err = dl.fetch(req(url, Some(sha(PAYLOAD))), &no_progress).await.unwrap_err();
    assert!(
        matches!(err, FetchError::BlockedUrl(_)),
        "the flag off: refused before any request, got {err:?}"
    );
    assert_eq!(server.hits("/a.bin"), 1, "the flag off made no request");
}

#[tokio::test]
async fn t07_mirror_rewrite_keeps_hash_check_and_hides_query() {
    let server = FixtureServer::start(vec![("/a.bin".into(), Route::Body(PAYLOAD.to_vec()))]).await.unwrap();
    let mirror = Mirror {
        rewrites: vec![("https://upstream.invalid/".into(), format!("{}/", server.base()))],
        allow_http: true,
    };
    let cache = tempfile::tempdir().unwrap();
    let dl = Downloader::new(cache.path().to_path_buf(), loopback_policy(), mirror.clone(), vec![]);
    let ok = dl
        .fetch(req("https://upstream.invalid/a.bin".into(), Some(sha(PAYLOAD))), &no_progress)
        .await
        .unwrap();
    assert_eq!(ok.sha256, sha(PAYLOAD));
    assert_eq!(server.hits("/a.bin"), 1, "rewrite did not reach the mirror");

    let cold = tempfile::tempdir().unwrap();
    let dl = Downloader::new(cold.path().to_path_buf(), loopback_policy(), mirror, vec![]);
    let wrong = "1".repeat(64);
    let err =
        dl.fetch(req("https://upstream.invalid/a.bin".into(), Some(wrong)), &no_progress).await.unwrap_err();
    assert!(matches!(err, FetchError::ChecksumMismatch { .. }), "got {err:?}");

    let secret = "https://upstream.invalid/missing?token=SECRETVALUE42";
    let err = dl.fetch(req(secret.into(), None), &no_progress).await.unwrap_err();
    let text = err.to_string();
    assert!(!text.contains("token="), "query leaked: {text}");
    assert!(!text.contains("SECRETVALUE42"), "query leaked: {text}");
}
