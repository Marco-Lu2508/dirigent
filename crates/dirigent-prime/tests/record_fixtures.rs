//! Records the protocol fixtures from the real Prime binary. `#[ignore]`: run with
//! `DIRIGENT_PRIME_BIN=<path> cargo test -p dirigent-prime --test record_fixtures -- --ignored --test-threads=1`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use support::raw_client::{Direction, RawClient};
use support::real_prime::RealPrime;
use support::scenarios::{self};
use support::scenarios_b::{self, finish};

/// Starts a real daemon and a client, or prints `skipped` and returns `None`.
async fn setup() -> Option<(RealPrime, RawClient)> {
    let Some(prime) = RealPrime::start().await else {
        support::skip("DIRIGENT_PRIME_BIN is not set");
        return None;
    };
    let client = RawClient::connect(&prime.socket).await.expect("connect to daemon");
    Some((prime, client))
}

/// Writes the client's recorded frames for scenario `name`.
fn record(name: &str, prime: &RealPrime, client: &mut RawClient) {
    let log = client.take_log();
    assert!(!log.is_empty(), "scenario {name} recorded no frames");
    finish(name, prime, &log);
}

#[tokio::test]
#[ignore = "needs DIRIGENT_PRIME_BIN; records fixtures"]
async fn record_s1_basics() {
    let Some((prime, mut client)) = setup().await else { return };
    scenarios::s1_basics(&prime, &mut client).await;
    record("s1-basics", &prime, &mut client);
}

#[tokio::test]
#[ignore = "needs DIRIGENT_PRIME_BIN; records fixtures"]
async fn record_s2_heartbeats() {
    let Some((prime, mut client)) = setup().await else { return };
    scenarios::s2_heartbeats(&prime, &mut client).await;
    record("s2-heartbeats", &prime, &mut client);
}

#[tokio::test]
#[ignore = "needs DIRIGENT_PRIME_BIN; records fixtures"]
async fn record_s3_compaction() {
    let Some((prime, mut client)) = setup().await else { return };
    scenarios::s3_compaction(&prime, &mut client).await;
    record("s3-compaction", &prime, &mut client);
}

#[tokio::test]
#[ignore = "needs DIRIGENT_PRIME_BIN; records fixtures"]
async fn record_s4_faux() {
    let Some((prime, mut client)) = setup().await else { return };
    scenarios_b::s4_faux(&prime, &mut client).await;
    record("s4-faux", &prime, &mut client);
}

#[tokio::test]
#[ignore = "needs DIRIGENT_PRIME_BIN; records fixtures"]
async fn record_s5_export_resume() {
    let Some((prime, mut client)) = setup().await else { return };
    scenarios_b::s5_export_resume(&prime, &mut client).await;
    record("s5-export-resume", &prime, &mut client);
}

#[tokio::test]
#[ignore = "needs DIRIGENT_PRIME_BIN; records fixtures"]
async fn record_s6_crash() {
    let Some((mut prime, mut client)) = setup().await else { return };
    let mut log = scenarios_b::s6_crash(&mut prime, &mut client).await;
    log.extend(client.take_log());
    assert!(log.iter().any(|(d, _)| *d == Direction::In), "no frames recorded");
    finish("s6-crash", &prime, &log);
}

#[tokio::test]
#[ignore = "needs DIRIGENT_PRIME_BIN; records fixtures"]
async fn record_s7_kill() {
    let Some((prime, mut client)) = setup().await else { return };
    scenarios_b::s7_kill(&prime, &mut client).await;
    record("s7-kill", &prime, &mut client);
}
