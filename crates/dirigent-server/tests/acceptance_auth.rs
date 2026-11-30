//! Acceptance tests 1-5: health, authentication, pairing rate limit, CSRF and Origin checks.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, clippy::needless_continue)]
mod support;

use std::time::Duration;

use dirigent_protocol::{CSRF_HEADER, routes};
use support::{Client, TOKEN, TestServer};

const LIMIT: Duration = Duration::from_secs(10);

/// Argon2 verifications on a loaded CI machine need more than the default limit; this test performs six of them.
const PAIR_RATE_LIMIT_WAIT: Duration = Duration::from_secs(30);

/// Test 1: liveness answers 200 without authentication.
#[tokio::test]
async fn t01_healthz_is_public() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let resp = reqwest::get(server.url(routes::HEALTH)).await.expect("get");
        assert_eq!(resp.status(), 200);
        assert_eq!(resp.text().await.expect("body"), "ok");
    })
    .await
    .expect("timeout");
}

/// Test 2: every /api/v1 route except pair answers 401 without a cookie; the WebSocket upgrade is refused.
#[tokio::test]
async fn t02_api_requires_cookie() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let http = reqwest::Client::new();
        let routes_to_check = [
            routes::LOGOUT,
            routes::BOOTSTRAP,
            routes::LIST_AGENTS,
            routes::LIST_SESSIONS,
            routes::CREATE_SESSION,
            routes::GET_TRANSCRIPT,
            routes::PROMPT,
            routes::CANCEL,
            routes::ANSWER_PERMISSION,
            routes::RENAME_SESSION,
            routes::CLOSE_SESSION,
        ];
        for path in routes_to_check {
            let resp = http.post(server.url(path)).json(&serde_json::json!({})).send().await.expect("post");
            assert_eq!(resp.status(), 401, "{path} must require a cookie");
        }
        let ws = tokio_tungstenite::connect_async(server.ws_url()).await;
        assert!(ws.is_err(), "WebSocket upgrade without a cookie must be refused");
    })
    .await
    .expect("timeout");
}

/// Test 3: pairing. Wrong token 401; the sixth attempt within a minute 429, even with the right token.
#[tokio::test]
async fn t03_pairing_rate_limit() {
    tokio::time::timeout(PAIR_RATE_LIMIT_WAIT, async {
        let server = TestServer::start().await;
        let http = reqwest::Client::builder().cookie_store(true).build().expect("client");
        let pair_url = server.url(routes::PAIR);
        for attempt in 1..=5 {
            let resp = http
                .post(&pair_url)
                .json(&serde_json::json!({ "token": "wrong" }))
                .send()
                .await
                .expect("post");
            assert_eq!(resp.status(), 401, "wrong token, attempt {attempt}");
        }
        let sixth =
            http.post(&pair_url).json(&serde_json::json!({ "token": TOKEN })).send().await.expect("post");
        assert_eq!(sixth.status(), 429, "sixth attempt within a minute must be rate limited");
    })
    .await
    .expect("timeout");
}

/// Test 3b: the right token sets the cookie with the required attributes, and bootstrap returns a CSRF token.
#[tokio::test]
async fn t03b_pair_sets_cookie_and_bootstrap_works() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let http = reqwest::Client::new();
        let resp = http
            .post(server.url(routes::PAIR))
            .json(&serde_json::json!({ "token": TOKEN }))
            .send()
            .await
            .expect("post");
        assert_eq!(resp.status(), 200);
        let cookie = resp
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find(|v| v.starts_with("dirigent_session="))
            .map(str::to_owned)
            .expect("session cookie");
        assert!(cookie.contains("HttpOnly"), "cookie must be HttpOnly: {cookie}");
        assert!(cookie.contains("SameSite=Strict"), "cookie must be SameSite=Strict: {cookie}");
        assert!(cookie.contains("Path=/"), "{cookie}");
        assert!(!cookie.contains("Secure"), "Secure is off by default: {cookie}");
        let client = Client::pair(&server).await;
        assert_ne!(client.csrf, "");
    })
    .await
    .expect("timeout");
}

/// Test 4: state-changing POST without or with a wrong CSRF header is 403; with the right one it succeeds.
#[tokio::test]
async fn t04_csrf_header_required_on_post() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let body = serde_json::json!({});
        let none = client
            .http
            .post(client.base.clone() + routes::LIST_SESSIONS)
            .json(&body)
            .send()
            .await
            .expect("post");
        assert_eq!(none.status(), 403, "POST without CSRF header");
        let wrong = client
            .http
            .post(client.base.clone() + routes::LIST_SESSIONS)
            .header(CSRF_HEADER, "not-the-token")
            .json(&body)
            .send()
            .await
            .expect("post");
        assert_eq!(wrong.status(), 403, "POST with a wrong CSRF header");
        let (status, _) = client.post_json(routes::LIST_SESSIONS, &body).await;
        assert_eq!(status, 200, "POST with the right CSRF header");
    })
    .await
    .expect("timeout");
}

/// Test 5: a POST with a foreign Origin is 403.
#[tokio::test]
async fn t05_foreign_origin_rejected() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let resp = client
            .http
            .post(client.base.clone() + routes::LIST_SESSIONS)
            .header(CSRF_HEADER, &client.csrf)
            .header("origin", "https://evil.example")
            .json(&serde_json::json!({}))
            .send()
            .await
            .expect("post");
        assert_eq!(resp.status(), 403, "foreign Origin must be refused");
    })
    .await
    .expect("timeout");
}
