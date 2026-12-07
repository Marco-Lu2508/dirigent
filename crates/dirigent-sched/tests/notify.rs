//! CS12 acceptance tests: subscriptions, the SSRF guard, the notifier fan-out, VAPID keys and the payload limit.
//! No real network: the sender records calls, and the resolver is a table of fixtures.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use dirigent_sched::SchedError;
use dirigent_sched::notify::{
    MAX_PAYLOAD, Notifier, NotifyEvent, PushError, PushSender, Resolver, Subscription, SubscriptionStore,
    ensure_vapid,
};
use dirigent_store::SecretStore;
use futures::future::BoxFuture;

/// A public address for fixture names; the recording sender never connects to it.
const PUBLIC: IpAddr = IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34));

struct Fixtures(HashMap<String, Vec<SocketAddr>>);

impl Resolver for Fixtures {
    fn resolve(&self, host: &str, port: u16) -> std::io::Result<Vec<SocketAddr>> {
        match self.0.get(host) {
            Some(addrs) => Ok(addrs.iter().map(|a| SocketAddr::new(a.ip(), port)).collect()),
            None => Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no fixture")),
        }
    }
}

fn resolver() -> Arc<dyn Resolver> {
    let mut map = HashMap::new();
    map.insert("push.example.test".to_owned(), vec![SocketAddr::new(PUBLIC, 443)]);
    Arc::new(Fixtures(map))
}

/// Records every call and answers with a status chosen per endpoint (default 201).
#[derive(Default)]
struct Recording {
    calls: Mutex<Vec<(String, Vec<u8>)>>,
    status: HashMap<String, u16>,
}

impl PushSender for Recording {
    fn send<'a>(&'a self, sub: &'a Subscription, payload: &'a [u8]) -> BoxFuture<'a, Result<(), PushError>> {
        Box::pin(async move {
            self.calls.lock().expect("lock").push((sub.endpoint.clone(), payload.to_vec()));
            match self.status.get(&sub.endpoint).copied().unwrap_or(201) {
                200..=299 => Ok(()),
                other => Err(PushError::Status(other)),
            }
        })
    }
}

fn notifier(dir: &tempfile::TempDir, sender: Arc<dyn PushSender>) -> Notifier {
    let db = dir.path().join("t.sqlite3");
    let store = SubscriptionStore::open(&db).expect("store");
    let secrets = SecretStore::open(dir.path(), None).expect("secrets");
    let vapid = ensure_vapid(&secrets).expect("vapid");
    Notifier::with_parts(store, vapid, sender, resolver())
}

/// Base64url of 65 bytes starting with 0x04 (shape only; the recording sender does not decrypt).
const UA_KEY: &str =
    "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";

/// Test 1: two subscriptions get one send each; the payload has exactly the keys title, body, session, and the body
/// does not contain the prompt text.
#[tokio::test]
async fn turn_end_reaches_every_subscription_without_prompt_text() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sender = Arc::new(Recording::default());
    let n = notifier(&dir, sender.clone());
    n.add_subscription("https://push.example.test/a", UA_KEY, AUTH).await.expect("a");
    n.add_subscription("https://push.example.test/b", UA_KEY, AUTH).await.expect("b");

    n.on_event(&NotifyEvent::TurnEnd { session_id: "s1".into(), title: "Build".into() }).await;

    let calls = sender.calls.lock().expect("lock");
    assert_eq!(calls.len(), 2, "one send per subscription");
    for (_, payload) in calls.iter() {
        let json: serde_json::Value = serde_json::from_slice(payload).expect("json");
        let mut keys: Vec<&str> = json.as_object().expect("object").keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["body", "session", "title"]);
        assert_eq!(json["session"], "s1");
        assert_eq!(json["title"], "Build");
        assert!(!json["body"].as_str().expect("body").contains("SECRET-PROMPT"));
    }
}

/// Test 2: http, a private IPv4 literal, and a host without a dot are all refused, and nothing is stored.
#[tokio::test]
async fn unsafe_endpoints_are_refused_and_not_stored() {
    let dir = tempfile::tempdir().expect("tempdir");
    let n = notifier(&dir, Arc::new(Recording::default()));
    for endpoint in [
        "http://push.example.test/c",
        "https://10.0.0.5/d",
        "https://localhost/e",
        "https://169.254.169.254/latest",
        "https://[::ffff:127.0.0.1]/f",
        "https://user:pw@push.example.test/g",
        "https://2130706433/h",
    ] {
        let result = n.add_subscription(endpoint, UA_KEY, AUTH).await;
        assert!(
            matches!(result, Err(SchedError::UnsafeEndpoint(_))),
            "{endpoint} must be refused: {result:?}"
        );
    }
    assert!(n.subscriptions().await.expect("list").is_empty(), "nothing is stored");
}

/// Test 3: a 410 from the push service deletes that subscription and keeps the other one.
#[tokio::test]
async fn gone_subscription_is_deleted_and_others_stay() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut status = HashMap::new();
    status.insert("https://push.example.test/a".to_owned(), 410);
    let n = notifier(&dir, Arc::new(Recording { status, ..Recording::default() }));
    n.add_subscription("https://push.example.test/a", UA_KEY, AUTH).await.expect("a");
    n.add_subscription("https://push.example.test/b", UA_KEY, AUTH).await.expect("b");

    n.on_event(&NotifyEvent::NeedsInput { session_id: "s2".into(), title: "Ask".into() }).await;

    let left: Vec<String> = n.subscriptions().await.expect("list").into_iter().map(|s| s.endpoint).collect();
    assert_eq!(left, vec!["https://push.example.test/b".to_owned()]);
}

/// Test 4: `ensure_vapid` twice on one store gives the same public key, and `Debug` shows no private scalar.
#[test]
fn vapid_key_is_stable_and_private_stays_out_of_debug() {
    let dir = tempfile::tempdir().expect("tempdir");
    let secrets = SecretStore::open(dir.path(), None).expect("secrets");
    let first = ensure_vapid(&secrets).expect("first");
    let second = ensure_vapid(&secrets).expect("second");
    assert_eq!(first.public_key(), second.public_key());
    let stored = secrets.get("push", "vapid_private").expect("stored");
    let debug = format!("{first:?} {second:?}");
    assert!(!debug.contains(&format!("{:?}", &stored[..4])));
    assert!(debug.contains("VapidKeys"));
}

/// Test 5: a 4,097-byte payload is refused before any send.
#[tokio::test]
async fn oversized_payload_is_refused_before_send() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sender = Arc::new(Recording::default());
    let n = notifier(&dir, sender.clone());
    n.add_subscription("https://push.example.test/a", UA_KEY, AUTH).await.expect("a");
    let big = vec![b'x'; MAX_PAYLOAD + 1];
    assert_eq!(n.broadcast(&big).await, Err(PushError::PayloadTooLarge));
    assert!(sender.calls.lock().expect("lock").is_empty(), "no send happened");
}
