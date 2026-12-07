#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Acceptance tests 1-7 of PI3: token bucket pacing, rate-limit and 5xx retries, redirects, pagination in two link
//! styles, and token secrecy in errors and in tracing output.

mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use dirigent_forge::bucket::{Bucket, DEFAULT_BURST, DEFAULT_RATE_PER_SEC};
use dirigent_forge::client::{Endpoint, MAX_REQUEST_BODY_BYTES};
use dirigent_forge::clock::ManualClock;
use dirigent_forge::error::ForgeError;
use dirigent_forge::paging::{self, next_from_link_header, next_from_x_next_page};
use reqwest::{Method, Response};
use support::stub::{Canned, Stub};
use support::{Sink, TOKEN, client_for, client_with_clock, items_url};
use url::Url;

/// Test 1: a burst of ten takes is immediate, the eleventh waits for one refill (200 ms at 5 per second).
#[tokio::test(start_paused = true)]
async fn bucket_allows_burst_then_paces() {
    let bucket = Bucket::new(DEFAULT_RATE_PER_SEC, DEFAULT_BURST);
    let start = tokio::time::Instant::now();
    for _ in 0..10 {
        bucket.take().await;
    }
    assert_eq!(start.elapsed(), Duration::ZERO, "burst must not wait");
    bucket.take().await;
    let waited = start.elapsed();
    assert!(
        waited >= Duration::from_millis(190) && waited <= Duration::from_millis(210),
        "eleventh take waited {waited:?}"
    );
}

/// Test 1 (client level): the client itself takes from the bucket. Ten requests go through at once, the eleventh does
/// not reach the stub until the clock has moved one refill (200 ms), asserted by the stub's request count.
#[tokio::test]
async fn client_requests_wait_for_the_bucket() {
    let clock = Arc::new(ManualClock::new(0));
    let stub = Stub::start(vec![Canned::new(200, &[], "[]")]).await;
    let client = client_with_clock(&stub, 10, clock.clone());
    for _ in 0..10 {
        client.send(Method::GET, Endpoint::ListIssues, items_url(&stub)).await.expect("within the burst");
    }
    assert_eq!(stub.request_count(), 10);
    let mut eleventh = Box::pin(client.send(Method::GET, Endpoint::ListIssues, items_url(&stub)));
    tokio::select! {
        _ = &mut eleventh => panic!("the eleventh request must wait for a refill"),
        () = tokio::time::sleep(Duration::from_millis(300)) => {}
    }
    assert_eq!(stub.request_count(), 10, "the eleventh request must not reach the forge before the refill");
    clock.advance(Duration::from_millis(250));
    eleventh.await.expect("the eleventh request goes out after the refill");
    assert_eq!(stub.request_count(), 11);
}

/// Test 2: a 429 with `Retry-After: 1` is retried once, and the second answer is returned.
#[tokio::test]
async fn rate_limit_then_success_retries_once() {
    let stub =
        Stub::start(vec![Canned::new(429, &[("Retry-After", "1")], ""), Canned::new(200, &[], "[]")]).await;
    let client = client_for(&stub, 10);
    let response =
        client.send(Method::GET, Endpoint::ListIssues, items_url(&stub)).await.expect("the retry succeeds");
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(stub.request_count(), 2);
}

/// Test 3: three 429 answers in a row give `RateLimited` after exactly three requests (one try and two retries).
#[tokio::test]
async fn persistent_rate_limit_gives_up_after_two_retries() {
    let stub = Stub::start(vec![Canned::new(429, &[("Retry-After", "1")], "")]).await;
    let client = client_for(&stub, 10);
    let result = client.send(Method::GET, Endpoint::ListIssues, items_url(&stub)).await;
    assert_eq!(result.err(), Some(ForgeError::RateLimited { retry_after_secs: Some(1) }));
    assert_eq!(stub.request_count(), 3);
}

/// Test 4: a redirect is not followed. The 302 is the answer, and the stub saw one request.
#[tokio::test]
async fn redirect_is_not_followed() {
    let stub = Stub::start(vec![Canned::new(302, &[("Location", "http://127.0.0.1:9/elsewhere")], "")]).await;
    let client = client_for(&stub, 10);
    let result = client.send(Method::GET, Endpoint::ListIssues, items_url(&stub)).await;
    assert_eq!(result.err(), Some(ForgeError::Unexpected { status: 302 }));
    assert_eq!(stub.request_count(), 1);
}

/// Test 5 helper: the next-page reader of one link style.
fn reader(style: &str) -> fn(&Response) -> Option<Url> {
    match style {
        "x-next-page" => next_from_x_next_page,
        _ => next_from_link_header,
    }
}

/// Test 5 helper: three pages of one number each, linked in the given style.
fn three_pages(style: &str) -> Vec<Canned> {
    let link = |body: &'static str, header: &'static str| match style {
        "x-next-page" => {
            let next = header;
            Canned::new(200, &[("X-Next-Page", next)], body)
        }
        _ => Canned::new(200, &[("Link", header)], body),
    };
    match style {
        "x-next-page" => vec![link("[1]", "2"), link("[2]", "3"), link("[3]", "")],
        _ => vec![
            link(
                "[1]",
                "</api/items?per_page=1&page=2>; rel=\"next\", </api/items?per_page=1&page=3>; rel=\"last\"",
            ),
            link("[2]", "</api/items?per_page=1&page=3>; rel=\"next\""),
            Canned::new(200, &[], "[3]"),
        ],
    }
}

fn parse_numbers(body: &[u8]) -> Result<Vec<u32>, ForgeError> {
    serde_json::from_slice(body).map_err(|_| ForgeError::Malformed { field: "items" })
}

/// Test 5: both link styles collect all three pages, and `max_pages = 2` truncates after two pages.
#[tokio::test]
async fn pagination_collects_and_truncates_in_both_styles() {
    for style in ["x-next-page", "link"] {
        let stub = Stub::start(three_pages(style)).await;
        let client = client_for(&stub, 10);
        let page = paging::collect(
            &client,
            Endpoint::ListIssues,
            items_url(&stub),
            10,
            false,
            reader(style),
            parse_numbers,
        )
        .await
        .expect("collect all pages");
        assert_eq!(page.items, vec![1, 2, 3], "style {style}");
        assert!(!page.truncated, "style {style}");
        assert_eq!(stub.request_count(), 3, "style {style}");

        let stub = Stub::start(three_pages(style)).await;
        let client = client_for(&stub, 2);
        let page = paging::collect(
            &client,
            Endpoint::ListIssues,
            items_url(&stub),
            2,
            false,
            reader(style),
            parse_numbers,
        )
        .await
        .expect("collect two pages");
        assert_eq!(page.items, vec![1, 2], "style {style}");
        assert!(page.truncated, "style {style}");
        assert_eq!(stub.request_count(), 2, "style {style}");
    }
}

/// Test 6: a 401 whose body echoes the token gives `Unauthorized`, and the Debug text does not contain the token.
#[tokio::test]
async fn unauthorized_error_hides_the_token() {
    let body = format!("{{\"message\":\"bad token {TOKEN}\"}}");
    let stub = Stub::start(vec![Canned::new(401, &[], &body)]).await;
    let client = client_for(&stub, 10);
    let err = client
        .send(Method::GET, Endpoint::ListIssues, items_url(&stub))
        .await
        .expect_err("a 401 is an error");
    assert_eq!(err, ForgeError::Unauthorized);
    assert!(!format!("{err:?}").contains(TOKEN));
    assert!(!format!("{err}").contains(TOKEN));
}

/// Test 7: the stub receives the token in `Authorization`, and the tracing output of the whole run has no token.
#[tokio::test]
async fn token_reaches_the_forge_and_never_the_logs() {
    let buffer = Arc::new(Mutex::new(Vec::new()));
    let sink = Sink(Arc::clone(&buffer));
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || sink.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::INFO)
        .finish();
    tracing::subscriber::set_global_default(subscriber).expect("no other subscriber in this test binary");

    let stub = Stub::start(vec![Canned::new(200, &[], "[]")]).await;
    let client = client_for(&stub, 10);
    client.send(Method::GET, Endpoint::ListIssues, items_url(&stub)).await.expect("200 is success");

    let heads = stub.requests();
    let head = heads.first().expect("one request").to_ascii_lowercase();
    let expected = format!("authorization: bearer {TOKEN}");
    assert!(head.contains(&expected), "request head: {head}");

    let logged = String::from_utf8_lossy(&buffer.lock().expect("sink lock")).into_owned();
    assert!(logged.contains("forge answered"), "no event was captured: {logged}");
    assert!(!logged.contains(TOKEN), "token leaked into tracing: {logged}");
}

/// Test A of the `send_json` follow-up: the JSON body arrives intact on the first request and on the retried request after a 503.
#[tokio::test]
async fn json_body_is_resent_intact_on_retry() {
    let stub = Stub::start(vec![Canned::new(503, &[], ""), Canned::new(200, &[], "{}")]).await;
    let client = client_for(&stub, 10);
    let value = serde_json::json!({ "merge_method": "squash", "commit_title": "title" });
    let expected = serde_json::to_vec(&value).expect("serialize expected body");
    let url = items_url(&stub);
    client.send_json(Method::PUT, Endpoint::MergePull, url, Some(value)).await.expect("the retry succeeds");

    assert_eq!(stub.request_count(), 2);
    let bodies = stub.bodies();
    assert_eq!(bodies[0], expected, "first request body");
    assert_eq!(bodies[1], expected, "retried request body");
    for head in stub.requests() {
        assert!(head.to_ascii_lowercase().contains("content-type: application/json"), "head: {head}");
    }
}

/// Test B of the `send_json` follow-up: without a body, no body is sent and no `Content-Type` header is set.
#[tokio::test]
async fn no_body_means_no_content_type() {
    let stub = Stub::start(vec![Canned::new(200, &[], "[]")]).await;
    let client = client_for(&stub, 10);
    client
        .send_json(Method::GET, Endpoint::ListIssues, items_url(&stub), None)
        .await
        .expect("200 is success");

    assert_eq!(stub.request_count(), 1);
    let head = stub.requests().remove(0).to_ascii_lowercase();
    assert!(!head.contains("content-type"), "head: {head}");
    assert_eq!(stub.bodies(), vec![Vec::<u8>::new()]);
}

/// Test C of the `send_json` follow-up: a body over the 64 KiB limit is refused as malformed before any connection is opened.
#[tokio::test]
async fn oversize_body_is_refused_before_connecting() {
    let stub = Stub::start(vec![Canned::new(200, &[], "{}")]).await;
    let client = client_for(&stub, 10);
    let big = "x".repeat(MAX_REQUEST_BODY_BYTES);
    let value = serde_json::json!({ "commit_message": big });
    let result = client.send_json(Method::POST, Endpoint::CreateComment, items_url(&stub), Some(value)).await;
    assert_eq!(result.err(), Some(ForgeError::Malformed { field: "body" }));
    assert_eq!(stub.request_count(), 0, "no connection may be opened");
}

/// Test D of the `send_json` follow-up: the token is sent to the configured host only. A URL on another origin is refused before any request,
/// so the token never leaves for it.
#[tokio::test]
async fn token_is_sent_only_to_the_configured_host() {
    let stub = Stub::start(vec![Canned::new(200, &[], "{}")]).await;
    let client = client_for(&stub, 10);
    let value = serde_json::json!({ "body": "hello" });
    client
        .send_json(Method::POST, Endpoint::CreateComment, items_url(&stub), Some(value.clone()))
        .await
        .expect("configured host answers");
    let head = stub.requests().remove(0).to_ascii_lowercase();
    assert!(head.contains(&format!("authorization: bearer {TOKEN}")), "head: {head}");

    let other = Url::parse("http://127.0.0.2:9/api/items").expect("valid url");
    let result = client.send_json(Method::POST, Endpoint::CreateComment, other, Some(value)).await;
    assert_eq!(result.err(), Some(ForgeError::Malformed { field: "url" }));
    assert_eq!(stub.request_count(), 1, "no request may reach another origin");
}
