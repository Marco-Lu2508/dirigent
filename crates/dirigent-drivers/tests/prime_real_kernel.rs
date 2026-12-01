//! Kernel suite (opt-in): a sub-agent tree from a faux `python_repl` call to `rlm.spawn`, on the real daemon.
//!
//! Runs only with `DIRIGENT_PRIME_KERNEL=1` and `DIRIGENT_PRIME_BIN` set, and needs the kernel venv that
//! `prime-agent --prime-agent-bootstrap` creates (one-time network), so the nightly job sets up both. Without the
//! opt-in it prints a skip notice. It settles open question 5 (`childScript`): the child's script comes from the
//! parent's `rlm.spawn` call, not from a separate seam.
#![cfg(feature = "test-seams")]
#![allow(clippy::expect_used, clippy::unwrap_used, missing_docs)]

#[path = "../../dirigent-prime/tests/support/mod.rs"]
mod support;

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use support::raw_client::RawClient;
use support::real_prime::RealPrime;
use support::scenarios::{attach, create_session, prompt};

/// Environment variable that opts in to the kernel suite.
const KERNEL_ENV: &str = "DIRIGENT_PRIME_KERNEL";
/// How long the tree may take to appear.
const TREE_BUDGET: Duration = Duration::from_secs(60);

/// Scripted turns: the parent calls `python_repl` with an `rlm.spawn`, the child answers once.
fn parent_script() -> Value {
    json!({ "responses": [
        { "text": "delegating", "toolCalls": [
            { "toolCallId": "kernel-1", "toolName": "python_repl",
              "args": { "code": "rlm.spawn('child task', name='child')" },
              "result": "spawned", "delayMs": 100 }
        ] },
        "parent done"
    ] })
}

/// Returns `true` when the kernel suite is opted in and a binary is configured; prints a skip notice otherwise.
fn opted_in() -> bool {
    if std::env::var_os(KERNEL_ENV).as_deref() != Some(std::ffi::OsStr::new("1")) {
        support::skip("DIRIGENT_PRIME_KERNEL=1 is not set");
        return false;
    }
    true
}

/// A faux `python_repl` call to `rlm.spawn` creates one child under the parent in `get_rlm_children`.
#[tokio::test]
#[ignore = "needs DIRIGENT_PRIME_BIN and DIRIGENT_PRIME_KERNEL=1; needs the kernel venv"]
async fn rlm_spawn_creates_a_child() {
    if !opted_in() {
        return;
    }
    let Some(prime) = RealPrime::start().await else {
        support::skip("DIRIGENT_PRIME_BIN is not set");
        return;
    };
    let mut client = RawClient::connect(&prime.socket).await.expect("connect to daemon");
    let id = create_session(&prime, &mut client, "kernel-tree", parent_script()).await;
    attach(&mut client, &id).await;
    prompt(&mut client, &id, "spawn a child").await;

    let started = Instant::now();
    let mut children = Value::Null;
    while started.elapsed() < TREE_BUDGET {
        let resp = client.request(json!({ "type": "get_rlm_children", "activeSessionId": id })).await;
        if resp["data"].as_array().is_some_and(|a| !a.is_empty()) {
            children = resp["data"].clone();
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let list = children.as_array().expect("get_rlm_children returned no child within 60 s");
    assert_eq!(list.len(), 1, "expected one child: {children}");
}
