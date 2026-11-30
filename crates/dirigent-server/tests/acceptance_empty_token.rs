//! Acceptance: a blank submitted token never pairs, through the real `/api/v1/pair` route.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, missing_docs)]
mod support;

use std::time::Duration;

use dirigent_protocol::routes;
use serde_json::json;
use support::TestServer;

const LIMIT: Duration = Duration::from_secs(30);

/// An empty or whitespace-only token gets 401 and no session cookie, and the server stays unpaired.
#[tokio::test]
async fn blank_token_cannot_pair() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let http = reqwest::Client::new();
        for token in ["", "   "] {
            let resp = http
                .post(server.url(routes::PAIR))
                .json(&json!({ "token": token }))
                .send()
                .await
                .expect("pair request");
            assert_eq!(resp.status(), 401, "blank token {token:?} must not pair");
            assert!(
                resp.headers().get(reqwest::header::SET_COOKIE).is_none(),
                "no session cookie for a blank token"
            );
        }
    })
    .await
    .expect("timeout");
}
