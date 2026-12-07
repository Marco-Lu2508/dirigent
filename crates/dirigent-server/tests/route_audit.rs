//! ROUTES2 item C: every route constant of `dirigent_protocol::routes::ALL` has a handler in the real router.
//!
//! A path is served when one of GET, POST, PUT, PATCH or DELETE gets an answer other than the router's own 404 or 405.
//! A 404 with a typed JSON error body (`code` and `message`) is a handler's answer and counts as served. The probe
//! stops at the first served method of a path, so handlers are reached as few times as possible.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::collections::HashMap;

use dirigent_protocol::CSRF_HEADER;
use dirigent_protocol::routes;
use reqwest::Method;
use reqwest::header::CONTENT_TYPE;
use support::{Client, TestServer};

/// Routes of the protocol that have no handler in the server yet: (path as written in the constant, reason).
const KNOWN_UNSERVED: &[(&str, &str)] = &[
    ("/api/v1/desktop/status", "real gap: computer use (PFM1) has no handler yet"),
    ("/api/v1/desktop/start", "real gap: computer use (PFM1) has no handler yet"),
    ("/api/v1/desktop/stop", "real gap: computer use (PFM1) has no handler yet"),
    ("/api/v1/desktop/input", "real gap: computer use (PFM1) has no handler yet"),
    ("/api/v1/voice/realtime", "real gap: realtime companion WebSocket (PFM5) has no handler yet"),
];

/// The methods the audit tries, in order.
const METHODS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE"];

/// What one probe got back: the status and whether the body is a typed JSON error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer {
    /// HTTP status of the answer.
    pub status: u16,
    /// The body is a JSON object with string `code` and `message`.
    pub typed: bool,
}

/// True when the answer comes from a handler (or from an extractor in front of one), not from the router itself.
#[must_use]
pub fn served(answer: Answer) -> bool {
    match answer.status {
        404 => answer.typed,
        405 => false,
        _ => true,
    }
}

/// Replaces every `{name}` path parameter with the dummy value `dummy`.
#[must_use]
pub fn fill(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut in_param = false;
    for c in path.chars() {
        match c {
            '{' => {
                in_param = true;
                out.push_str("dummy");
            }
            '}' => in_param = false,
            _ if !in_param => out.push(c),
            _ => {}
        }
    }
    out
}

/// The paths of `routes` that no method reaches, skipping the paths of `known`. `answer` gives the probe result of
/// one method and one filled path; a method that was never probed should answer 404 untyped.
#[must_use]
pub fn unserved<F>(routes: &[&str], known: &[(&str, &str)], answer: F) -> Vec<String>
where
    F: Fn(&str, &str) -> Answer,
{
    routes
        .iter()
        .filter(|route| !known.iter().any(|(path, _)| path == *route))
        .filter(|route| {
            let path = fill(route);
            !METHODS.iter().any(|method| served(answer(method, &path)))
        })
        .map(|route| (*route).to_owned())
        .collect()
}

/// Sends one request with the session cookie; POST and the other body methods carry the CSRF header and no body.
async fn probe(client: &Client, method: &str, path: &str) -> Answer {
    let verb = Method::from_bytes(method.as_bytes()).expect("method");
    let mut req = client.http.request(verb, format!("{}{path}", client.base));
    if method != "GET" {
        req = req.header(CSRF_HEADER, &client.csrf);
    }
    let resp = req.send().await.expect("probe request");
    let status = resp.status().as_u16();
    let is_json =
        resp.headers().get(CONTENT_TYPE).is_some_and(|v| v.as_bytes().starts_with(b"application/json"));
    let typed = is_json
        && resp
            .json::<serde_json::Value>()
            .await
            .is_ok_and(|body| body["code"].is_string() && body["message"].is_string());
    Answer { status, typed }
}

/// Probes every constant of `routes::ALL` and returns the answers by (method, filled path).
async fn probe_all(client: &Client) -> HashMap<(String, String), Answer> {
    let mut answers = HashMap::new();
    for route in routes::ALL {
        let path = fill(route);
        for method in METHODS {
            let answer = probe(client, method, &path).await;
            let done = served(answer);
            answers.insert(((*method).to_owned(), path.clone()), answer);
            if done {
                break;
            }
        }
    }
    answers
}

/// The real router: every constant of `routes::ALL` is served, or is listed in `KNOWN_UNSERVED` with its reason.
#[tokio::test]
async fn every_protocol_route_has_a_handler_or_a_known_reason() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let answers = probe_all(&client).await;
    let lookup = |method: &str, path: &str| {
        answers
            .get(&(method.to_owned(), path.to_owned()))
            .copied()
            .unwrap_or(Answer { status: 404, typed: false })
    };
    let missing = unserved(routes::ALL, KNOWN_UNSERVED, lookup);
    assert!(
        missing.is_empty(),
        "routes without a handler (add a handler or a KNOWN_UNSERVED entry): {missing:?}"
    );
    for (path, reason) in KNOWN_UNSERVED {
        assert!(!reason.is_empty(), "KNOWN_UNSERVED entry {path} has no reason");
        let still = unserved(&[*path], &[], lookup);
        assert_eq!(still.len(), 1, "KNOWN_UNSERVED entry {path} is served now: remove it from the list");
    }
}

/// The check fails for an unserved path and names it; a served path and a known path are not reported.
#[test]
fn check_reports_an_unserved_path_and_skips_known_and_served_ones() {
    let routes = ["/api/v1/served", "/api/v1/missing", "/api/v1/known", "/api/v1/only-405/{id}"];
    let known = [("/api/v1/known", "fake reason")];
    let answer = |method: &str, path: &str| match (method, path) {
        ("POST", "/api/v1/served") => Answer { status: 422, typed: false },
        (_, "/api/v1/only-405/dummy") => Answer { status: 405, typed: false },
        _ => Answer { status: 404, typed: false },
    };
    let missing = unserved(&routes, &known, answer);
    assert_eq!(missing, vec!["/api/v1/missing".to_owned(), "/api/v1/only-405/{id}".to_owned()]);
}

/// A 404 with a typed error body is a handler answer, so the path counts as served; an untyped 404 does not.
#[test]
fn typed_404_is_served_and_untyped_404_is_not() {
    assert!(served(Answer { status: 404, typed: true }));
    assert!(!served(Answer { status: 404, typed: false }));
    assert!(!served(Answer { status: 405, typed: true }));
    assert_eq!(fill("/api/v1/a/{id}/b/{x}"), "/api/v1/a/dummy/b/dummy");
}
