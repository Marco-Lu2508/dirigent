//! TERM9 acceptance tests: the log ring, the tracing layer and redaction on entry.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::sync::{Arc, Mutex, OnceLock};

use dirigent_redact::SecretSet;
use dirigent_server::hub::EventHub;
use dirigent_server::logs::{HubSlot, LogLayer, LogRing, SecretsSlot, entry_bytes};
use dirigent_types::{GlobalEvent, LogEntry, LogEvent, LogLevel};
use tracing_subscriber::layer::SubscriberExt;

/// A subscriber with only the log layer, scoped to the calling thread by `with_default`.
fn subscriber(
    ring: &Arc<LogRing>,
    hub: &HubSlot,
    secrets: &SecretsSlot,
) -> impl tracing::Subscriber + Send + Sync {
    tracing_subscriber::registry().with(LogLayer::new(Arc::clone(ring), Arc::clone(hub), Arc::clone(secrets)))
}

/// Fresh ring, empty hub slot and empty secret set.
fn fixture(max_entries: usize, max_bytes: usize) -> (Arc<LogRing>, HubSlot, SecretsSlot) {
    (
        Arc::new(LogRing::new(max_entries, max_bytes)),
        Arc::new(OnceLock::new()),
        Arc::new(Mutex::new(SecretSet::new())),
    )
}

/// A token-shaped string built at run time, so no key-shaped literal lives in the repository.
fn runtime_token() -> String {
    format!("{}{}", "ghp_", "ab12".repeat(9))
}

/// The stored entry with the given sequence number.
fn stored(ring: &LogRing, seq: u64) -> LogEntry {
    ring.since(seq - 1, 1).into_iter().next().expect("entry is stored")
}

#[test]
fn test1_ring_keeps_newest_entries_with_consecutive_sequence_numbers() {
    let (ring, hub, secrets) = fixture(3, usize::MAX);
    tracing::subscriber::with_default(subscriber(&ring, &hub, &secrets), || {
        for i in 0..4 {
            tracing::info!("entry {i}");
        }
    });
    let got = ring.since(0, 10);
    let seqs: Vec<u64> = got.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, vec![2, 3, 4], "three newest entries survive, numbered 2..4");
}

#[test]
fn test2_sensitive_field_and_message_are_redacted_on_entry() {
    let (ring, hub, secrets) = fixture(10, usize::MAX);
    let token = runtime_token();
    tracing::subscriber::with_default(subscriber(&ring, &hub, &secrets), || {
        tracing::info!(token = token.as_str(), "started");
    });
    let entry = stored(&ring, 1);
    assert_eq!(entry.fields["token"], "[redacted]");
    assert!(!entry.message.contains("ghp_"), "message holds no token: {}", entry.message);
    assert!(!format!("{entry:?}").contains(&token), "token is absent from the whole entry");
}

#[test]
fn test3_url_userinfo_is_redacted_in_message() {
    let (ring, hub, secrets) = fixture(10, usize::MAX);
    tracing::subscriber::with_default(subscriber(&ring, &hub, &secrets), || {
        tracing::warn!("url https://user:pw@example.com/x");
    });
    assert_eq!(stored(&ring, 1).message, "url https://***@example.com/x");
}

#[test]
fn test4_ring_stays_within_eight_mib_and_drops_oldest() {
    const MIB: usize = 1024 * 1024;
    let (ring, hub, secrets) = fixture(usize::MAX, 8 * MIB);
    let filler = "x".repeat(1024);
    tracing::subscriber::with_default(subscriber(&ring, &hub, &secrets), || {
        for _ in 0..9_000 {
            tracing::info!("{filler}");
        }
    });
    let kept = ring.since(0, usize::MAX);
    let total: usize = kept.iter().map(entry_bytes).sum();
    assert!(total <= 8 * MIB, "stored bytes {total} within 8 MiB");
    assert!(kept.len() < 9_000, "the oldest entries were dropped");
    assert_eq!(kept.last().map(|e| e.seq), Some(9_000), "the newest entry is kept");
    assert_eq!(kept[0].seq, 9_000 - kept.len() as u64 + 1, "the kept entries are the newest, consecutive");
}

#[test]
fn test5_only_warn_and_error_are_published_on_the_hub() {
    let (ring, hub_slot, secrets) = fixture(10, usize::MAX);
    let hub = Arc::new(EventHub::with_start(0));
    hub_slot.set(Arc::clone(&hub)).expect("hub slot is empty");
    let mut live = hub.subscribe(None).live;
    tracing::subscriber::with_default(subscriber(&ring, &hub_slot, &secrets), || {
        tracing::info!("quiet");
    });
    assert!(live.try_recv().is_err(), "info is not published");
    tracing::subscriber::with_default(subscriber(&ring, &hub_slot, &secrets), || {
        tracing::warn!("loud");
    });
    let (_, envelope) = live.try_recv().expect("warn is published");
    let dirigent_server::hub::Envelope::Global(GlobalEvent::Logs(LogEvent::Appended(entry))) = envelope
    else {
        panic!("published a log event");
    };
    assert_eq!(entry.level, LogLevel::Warn);
    assert_eq!(entry.message, "loud");
}

#[test]
fn test6_password_field_is_redacted_and_never_serialised() {
    let (ring, hub, secrets) = fixture(10, usize::MAX);
    tracing::subscriber::with_default(subscriber(&ring, &hub, &secrets), || {
        tracing::info!(password = "hunter22", "login");
    });
    let entry = stored(&ring, 1);
    assert_eq!(entry.fields["password"], "[redacted]");
    let json = serde_json::to_string(&entry).expect("entry serialises");
    assert!(!json.contains("hunter22"), "the value is absent from the JSON: {json}");
}
