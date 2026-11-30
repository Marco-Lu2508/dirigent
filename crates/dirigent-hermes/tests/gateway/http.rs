//! Acceptance 5: the native HTTP client sends a fresh single-use ticket with every request, never an `Origin`, and
//! `?profile=`; a refused ticket is retried once and then the error surfaces; Hermes' own error text is passed on.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use dirigent_hermes::gateway::SkillRow;
use dirigent_hermes::{HermesError, NativeHttp, Ticket, TicketProvider, TicketPurpose, TicketSource};
use futures::future::BoxFuture;
use reqwest::Method;
use serde_json::{Value, json};

use crate::fake::FakeHome;
use crate::fixtures::SKILL_ROWS;
use crate::stub::HttpStub;

/// Counts every ticket request. Mints real tickets when it wraps a `TicketSource`, synthetic ones otherwise, and
/// hands out the queued bogus values first.
pub struct Tickets {
    inner: Option<Arc<TicketSource>>,
    minted: AtomicUsize,
    bogus: Mutex<VecDeque<String>>,
    failing: bool,
    pub profiles: Mutex<Vec<Option<String>>>,
}

impl Tickets {
    fn build(inner: Option<Arc<TicketSource>>, bogus: VecDeque<String>, failing: bool) -> Arc<Self> {
        Arc::new(Self {
            inner,
            minted: AtomicUsize::new(0),
            bogus: Mutex::new(bogus),
            failing,
            profiles: Mutex::default(),
        })
    }

    pub fn synthetic() -> Arc<Self> {
        Self::build(None, VecDeque::new(), false)
    }

    /// A provider that cannot mint: the gateway is gone, or its ticket server lost it.
    pub fn failing() -> Arc<Self> {
        Self::build(None, VecDeque::new(), true)
    }

    pub async fn over_the_fake(home: &FakeHome, bogus: &[&str]) -> Arc<Self> {
        let source = Arc::new(TicketSource::spawn(&home.config()).await.expect("ticket source"));
        Self::build(Some(source), bogus.iter().map(|value| (*value).to_owned()).collect(), false)
    }

    pub fn minted(&self) -> usize {
        self.minted.load(Ordering::SeqCst)
    }
}

impl TicketProvider for Tickets {
    fn mint_ticket<'a>(
        &'a self,
        purpose: TicketPurpose,
        profile: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Ticket, HermesError>> {
        Box::pin(async move {
            assert_eq!(purpose, TicketPurpose::NativeHttp, "HTTP requests need native-http tickets");
            let number = self.minted.fetch_add(1, Ordering::SeqCst);
            if self.failing {
                return Err(HermesError::Ticket("ticket refused".into()));
            }
            self.profiles.lock().expect("profiles").push(profile.map(str::to_owned));
            if let Some(value) = self.bogus.lock().expect("bogus").pop_front() {
                return Ok(Ticket::new(value));
            }
            match &self.inner {
                Some(source) => source.mint(purpose, profile).await,
                None => Ok(Ticket::new(format!("synthetic-ticket-{number}"))),
            }
        })
    }
}

fn header<'a>(request: &'a str, name: &str) -> Option<&'a str> {
    request.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

async fn stub_client(replies: &[(u16, &str)]) -> (HttpStub, Arc<Tickets>, NativeHttp) {
    let stub =
        HttpStub::start(replies.iter().map(|(status, body)| (*status, (*body).to_owned())).collect()).await;
    let tickets = Tickets::synthetic();
    let http = NativeHttp::new(&stub.base, tickets.clone()).expect("client");
    (stub, tickets, http)
}

/// Every request mints its own ticket; the fake refuses a reused one, so one mint per request and no retry shows
/// that no ticket was reused. The fake also refuses an `Origin` header, so success shows that none is sent.
#[tokio::test]
async fn requests_carry_distinct_single_use_tickets_against_the_fake() {
    let home = FakeHome::new();
    home.start_gateway().await;
    let tickets = Tickets::over_the_fake(&home, &[]).await;
    let base = format!("http://127.0.0.1:{}", home.gateway_port());
    let http = Arc::new(NativeHttp::new(&base, tickets.clone()).expect("client"));
    for _ in 0..5 {
        let body: Value = http.get("/api/skills", "default").await.expect("get");
        assert_eq!(body, json!({"skills": []}));
    }
    let concurrent: Vec<_> = (0..10)
        .map(|_| {
            let http = http.clone();
            tokio::spawn(async move { http.get::<Value>("/api/cron/jobs", "coder").await })
        })
        .collect();
    for call in concurrent {
        call.await.expect("task").expect("concurrent get");
    }
    assert_eq!(tickets.minted(), 15, "one fresh ticket per request and no retry");
    assert_eq!(tickets.profiles.lock().expect("profiles").last(), Some(&Some("coder".to_owned())));
}

/// The request as the gateway sees it: ticket header, no `Origin`, `?profile=` next to an existing query, JSON body.
#[tokio::test]
async fn the_request_has_a_ticket_no_origin_and_the_profile() {
    let (stub, tickets, http) = stub_client(&[(200, r#"{"ok": true}"#)]).await;
    let _: Value = http.get("/api/skills/content?name=plan", "coder").await.expect("get");
    let toggle = json!({"name": "plan", "enabled": false});
    let _: Value = http.send(Method::PUT, "/api/skills/toggle", "coder", &toggle).await.expect("put");
    let _: Value = http.get("/api/skills", "").await.expect("no profile");
    let requests = stub.requests.lock().expect("requests").clone();
    assert!(
        requests[0].starts_with("GET /api/skills/content?name=plan&profile=coder HTTP/1.1"),
        "{}",
        requests[0]
    );
    assert!(requests[1].starts_with("PUT /api/skills/toggle?profile=coder HTTP/1.1"), "{}", requests[1]);
    assert_eq!(header(&requests[1], "content-type"), Some("application/json"));
    let body = requests[1].split_once("\r\n\r\n").map_or("", |(_, body)| body);
    assert_eq!(serde_json::from_str::<Value>(body).expect("a JSON body"), toggle, "{}", requests[1]);
    assert!(requests[2].starts_with("GET /api/skills HTTP/1.1"), "{}", requests[2]);
    let sent: Vec<_> =
        requests.iter().map(|r| header(r, "x-hermes-gateway-ticket").expect("ticket header")).collect();
    assert_eq!(sent, ["synthetic-ticket-0", "synthetic-ticket-1", "synthetic-ticket-2"]);
    assert!(
        requests.iter().all(|request| header(request, "origin").is_none()),
        "no Origin header may be sent"
    );
    assert_eq!(tickets.minted(), 3);
}

/// A refused ticket is retried once with a new ticket; a second refusal surfaces; other errors are not retried.
#[tokio::test]
async fn a_refused_ticket_is_retried_once_then_the_error_surfaces() {
    let home = FakeHome::new();
    home.start_gateway().await;
    let base = format!("http://127.0.0.1:{}", home.gateway_port());

    let tickets = Tickets::over_the_fake(&home, &["not-a-ticket"]).await;
    let http = NativeHttp::new(&base, tickets.clone()).expect("client");
    http.get::<Value>("/api/skills", "default").await.expect("the retry with a new ticket succeeds");
    assert_eq!(tickets.minted(), 2);

    let tickets = Tickets::over_the_fake(&home, &["refused-1-xyz", "refused-2-xyz", "refused-3-xyz"]).await;
    let http = NativeHttp::new(&base, tickets.clone()).expect("client");
    let error = http.get::<Value>("/api/skills", "default").await.expect_err("two refusals");
    assert!(matches!(error, HermesError::Ticket(_)), "{error:?}");
    assert_eq!(tickets.minted(), 2, "exactly one retry");
    let text = format!("{error} {error:?}");
    assert!(
        !text.contains("refused-1-xyz") && !text.contains("refused-2-xyz"),
        "the error repeats a ticket: {text}"
    );

    for (status, expected_mints) in [(401_u16, 2_usize), (403, 2), (500, 1), (404, 1)] {
        let (_stub, tickets, http) = stub_client(&[(status, r#"{"detail": "no"}"#)]).await;
        let error = http.get::<Value>("/api/skills", "default").await.expect_err("error status");
        assert_eq!(tickets.minted(), expected_mints, "HTTP {status}: {error:?}");
        assert_eq!(
            matches!(error, HermesError::Ticket(_)),
            status == 401 || status == 403,
            "HTTP {status}: {error:?}"
        );
    }
    let (_stub, tickets, http) = stub_client(&[(403, "{}"), (200, "[]")]).await;
    let rows = http.get::<Vec<SkillRow>>("/api/skills", "default").await.expect("second attempt");
    assert!(rows.is_empty(), "rows: {rows:?}");
    assert_eq!(tickets.minted(), 2);
}

/// Hermes' own error text reaches the caller; bodies that do not decode, truncated ones included, are errors.
#[tokio::test]
async fn errors_carry_hermes_text_and_bad_bodies_are_errors() {
    let (_stub, _, http) = stub_client(&[(404, r#"{"detail": "Skill 'x' not found."}"#)]).await;
    let error = http.get::<Value>("/api/skills/content?name=x", "default").await.expect_err("404");
    let found = matches!(&error, HermesError::Protocol(text) if text.contains("404") && text.contains("Skill 'x' not found."));
    assert!(found, "{error:?}");
    let (_stub, _, http) =
        stub_client(&[(422, r#"{"detail": [{"loc": ["body"], "msg": "field required"}]}"#)]).await;
    let error =
        http.send::<_, Value>(Method::POST, "/api/skills", "default", &json!({})).await.expect_err("422");
    assert!(matches!(&error, HermesError::Protocol(text) if text.contains("field required")), "{error:?}");

    let (_stub, _, http) = stub_client(&[(200, r#"{"name": "plan", "con"#)]).await;
    let error = http.get::<Value>("/api/skills/content", "default").await.expect_err("truncated body");
    assert!(
        matches!(&error, HermesError::Protocol(text) if text.contains("unexpected HTTP body")),
        "{error:?}"
    );
    let (_stub, _, http) = stub_client(&[(200, SKILL_ROWS)]).await;
    assert_eq!(http.get::<Vec<SkillRow>>("/api/skills", "default").await.expect("typed").len(), 2);
    let (_stub, _, http) = stub_client(&[(200, "")]).await;
    http.send::<_, ()>(Method::DELETE, "/api/learning/node", "default", &json!({"id": "x"}))
        .await
        .expect("empty body");
}

/// A ticket never leaves the gateway: other hosts, other schemes and escaping paths are refused before any ticket is
/// minted, and an unreachable listener is an I/O error that sets the flag for the owner.
#[tokio::test]
async fn requests_stay_on_the_gateway_and_an_unreachable_listener_is_reported() {
    let tickets = Tickets::synthetic();
    for base in ["http://example.com", "https://127.0.0.1:1", "ws://127.0.0.1:1", "not a url"] {
        assert!(NativeHttp::new(base, tickets.clone()).is_err(), "{base} was accepted");
    }
    let (stub, tickets, http) = stub_client(&[(200, "{}")]).await;
    let port = stub.base.rsplit(':').next().expect("a port").to_owned();
    // Each path differs from the gateway in exactly one of host, port and scheme.
    let escapes = [
        format!("//127.0.0.2:{port}/x"),
        "//127.0.0.1:9/x".to_owned(),
        format!("https://127.0.0.1:{port}/x"),
    ];
    for path in escapes {
        let error = http.get::<Value>(&path, "default").await.expect_err("must not leave the gateway");
        assert!(matches!(error, HermesError::Protocol(_)), "{path}: {error:?}");
    }
    assert_eq!(tickets.minted(), 0);

    let dead = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://127.0.0.1:{}", dead.local_addr().expect("address").port());
    drop(dead);
    let flag = Arc::new(AtomicBool::new(false));
    let http =
        NativeHttp::new(&base, Tickets::synthetic()).expect("client").with_unreachable_flag(flag.clone());
    let error = http.get::<Value>("/api/skills", "default").await.expect_err("nothing listens");
    assert!(
        matches!(&error, HermesError::Io(io) if io.kind() == std::io::ErrorKind::ConnectionRefused),
        "{error:?}"
    );
    assert!(flag.load(Ordering::SeqCst));

    // No ticket can be minted: the request fails with that error, makes no HTTP call and flags the gateway as stale.
    let (stub, _, _) = stub_client(&[(200, "{}")]).await;
    let flag = Arc::new(AtomicBool::new(false));
    let http =
        NativeHttp::new(&stub.base, Tickets::failing()).expect("client").with_unreachable_flag(flag.clone());
    let error = http.get::<Value>("/api/skills", "default").await.expect_err("no ticket");
    assert!(matches!(error, HermesError::Ticket(_)), "{error:?}");
    assert!(flag.load(Ordering::SeqCst));
    let requests = stub.requests.lock().expect("requests").clone();
    assert!(requests.is_empty(), "requests: {requests:?}");
}
