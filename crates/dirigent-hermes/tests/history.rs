//! HM-H6 acceptance tests: Hermes history. The remote path (`session.list`, `session.transcript` over a scripted
//! gateway on 127.0.0.1) lives here, `map_stored_transcript` in `history/mapping.rs`, and the local `state.db` reader
//! of `dirigent-history` (HI-H16), checked against the same Hermes projection, in `history/local.rs`. The fixtures
//! are synthetic and were written by Hermes' own persistence code (`scripts/hermes-fixtures/generate.py`); nothing
//! here starts a Hermes.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::missing_panics_doc,
    clippy::cast_possible_truncation,
    clippy::result_large_err
)]

#[path = "history/common.rs"]
mod common;
#[path = "history/local.rs"]
mod local;
#[path = "history/mapping.rs"]
mod mapping;
#[path = "history/server.rs"]
mod server;

use std::time::Instant;

use common::{expected_rows, listing};
use dirigent_hermes::gateway::StoredTranscriptRow;
use dirigent_hermes::history::{self, Lineage, map_stored_transcript};
use dirigent_hermes::{GatewayClient, RpcError};
use dirigent_types::TranscriptItem;
use serde_json::{Value, json};

use server::Script;

async fn connect(url: &str) -> GatewayClient {
    let protocols = vec!["hermes-gateway-v1".to_owned(), "hermes-gateway-ticket.t".to_owned()];
    GatewayClient::connect(url, &protocols).await.expect("connect")
}

fn row(value: Value) -> StoredTranscriptRow {
    serde_json::from_value(value).expect("row")
}

fn items_of(id: &str) -> Vec<TranscriptItem> {
    map_stored_transcript(&expected_rows(id)).items
}

/// 2: the listing over the gateway returns every synthetic session with source, title, times and `resumable`.
#[tokio::test]
async fn listing_returns_every_session_with_the_right_fields() {
    let server =
        server::start(&common::fixtures(), Script { list_page: 4, rows_page: 3, ..Script::default() }).await;
    let client = connect(&server.url).await;
    let listed = history::list_stored_sessions(&client).await.expect("list");
    let expected = listing();
    assert_eq!(listed.len(), 11);
    assert_eq!(listed.len(), expected.len());
    for (summary, entry) in listed.iter().zip(&expected) {
        assert_eq!(summary.id, entry["session_id"].as_str().unwrap());
        assert_eq!(summary.title.as_deref(), entry["title"].as_str().filter(|t| !t.is_empty()));
        assert_eq!(summary.source, entry["source"].as_str().unwrap());
        assert_eq!(summary.started_at, entry["started_at"].as_f64().unwrap());
        assert_eq!(summary.last_activity_at, entry["last_active_at"].as_f64());
        assert_eq!(summary.message_count, entry["message_count"].as_u64().unwrap());
        assert_eq!(summary.cwd.as_deref(), entry["cwd"].as_str());
        assert_eq!(summary.model.as_deref(), entry["model"].as_str());
        // The gateway's listing has no parent, so every remote row is a root; `resumable` follows the source.
        assert_eq!(summary.lineage, Lineage::Root);
        let by_source = ["acp", "cli", "tui"].contains(&summary.source.as_str());
        assert_eq!(summary.resumable, by_source, "{}", summary.id);
    }
    // 11 sessions in pages of 4: three pages, each asked with the cursor of the one before.
    let seen = server.seen.lock().unwrap();
    let asked: Vec<_> = seen.iter().filter(|(m, _)| m == "session.list").collect();
    let cursors: Vec<_> = asked.iter().map(|(_, p)| p["cursor"].clone()).collect();
    assert_eq!(cursors, [Value::Null, json!("4"), json!("8")]);
    assert!(asked.iter().all(|(_, p)| p["scope"] == "stored"));
}

#[test]
fn resumable_follows_the_source_and_sub_agents_are_read_only() {
    for source in ["local", "cli", "tui", "desktop", "acp"] {
        assert!(history::is_resumable(source, Lineage::Root), "{source}");
    }
    for source in ["cron", "telegram", "subagent", ""] {
        assert!(!history::is_resumable(source, Lineage::Root), "{source}");
    }
    assert!(!history::is_resumable("acp", Lineage::Subagent));
}

/// 3 (remote half): over the gateway, in pages of three rows, the transcript equals the mapping of Hermes' own rows.
#[tokio::test]
async fn paged_transcript_equals_the_mapping_of_the_projection() {
    let server =
        server::start(&common::fixtures(), Script { list_page: 5, rows_page: 3, ..Script::default() }).await;
    let client = connect(&server.url).await;
    for entry in listing() {
        let id = entry["session_id"].as_str().unwrap();
        let remote = history::stored_transcript(&client, id).await.expect("transcript");
        assert!(remote.warnings.is_empty(), "{id}: {:?}", remote.warnings);
        assert_eq!(remote.items, items_of(id), "{id}");
    }
}

#[tokio::test]
async fn a_reset_page_starts_the_transcript_again() {
    let script = Script { rows_page: 2, reset_once: true, ..Script::default() };
    let server = server::start(&common::fixtures(), script).await;
    let client = connect(&server.url).await;
    let id = "20260101_000000_aaaa01";
    let remote = history::stored_transcript(&client, id).await.expect("transcript");
    assert_eq!(remote.items, items_of(id), "rows read before the reset are not kept twice");
    assert_eq!(remote.warnings.len(), 1, "{:?}", remote.warnings);
}

#[tokio::test]
async fn a_malformed_page_is_an_error_not_a_panic() {
    let wrong = json!({"session_id": "x", "rows": "not a list", "next_cursor": null});
    let script = Script { list_page: 4, rows_page: 3, transcript_override: Some(wrong), ..Script::default() };
    let server = server::start(&common::fixtures(), script).await;
    let client = connect(&server.url).await;
    let outcome = history::stored_transcript(&client, "x").await;
    assert!(matches!(outcome, Err(RpcError::Decode(_))), "{outcome:?}");
}

/// 8: a 10,000-row session maps (and a 10,000-session listing summarises) in under 500 ms in release mode.
#[test]
fn ten_thousand_rows_map_in_time() {
    let rows: Vec<StoredTranscriptRow> = (0..10_000_i64)
        .map(|n| {
            let (role, text) = if n % 2 == 0 { ("user", "question") } else { ("assistant", "answer") };
            row(json!({"role": role, "row_kind": "message", "text": format!("{text} {n}"), "row_id": n + 1}))
        })
        .collect();
    let started = Instant::now();
    let out = map_stored_transcript(&rows);
    let listed: Vec<_> = (0..10_000)
        .filter_map(|n| {
            history::summarize(&serde_json::from_value(json!({"session_id": format!("s{n}")})).unwrap())
        })
        .collect();
    let took = started.elapsed();
    assert_eq!((out.items.len(), listed.len()), (10_000, 10_000));
    let limit = if cfg!(debug_assertions) { 10_000 } else { 500 };
    assert!(took.as_millis() < limit, "took {took:?}");
}
