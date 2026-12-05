//! Kernel suite (opt-in): a sub-agent tree from a faux `python_repl` call to `rlm.spawn`, on the real daemon.
//!
//! Runs only with `DIRIGENT_PRIME_KERNEL=1` and `DIRIGENT_PRIME_BIN` set, and needs the kernel venv that
//! `prime-agent --prime-agent-bootstrap` creates (one-time network), so the nightly job sets up both. Without the
//! opt-in it prints a skip notice. It settles open question 5 (`childScript`): the child's script comes from the
//! parent's `rlm.spawn` call, not from a separate seam.
//!
//! The parent is a `{"engine": "faux"}` script: only that engine runs `python_repl` on the kernel. A plain
//! scripted engine replays the canned tool result and never reaches `rlm.spawn`.
#![cfg(feature = "test-seams")]
#![allow(clippy::expect_used, clippy::unwrap_used, missing_docs)]

#[path = "../../dirigent-prime/tests/support/mod.rs"]
mod support;

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use support::raw_client::RawClient;
use support::real_prime::RealPrime;
use support::scenarios::{attach, create_session_with_config, prompt};

/// Environment variable that opts in to the kernel suite.
const KERNEL_ENV: &str = "DIRIGENT_PRIME_KERNEL";
/// Environment variable naming the kernel venv that `prime-agent --prime-agent-bootstrap` created.
const KERNEL_VENV_ENV: &str = "PRIME_AGENT_KERNEL_VENV";
/// How long the tree may take to appear.
const TREE_BUDGET: Duration = Duration::from_secs(60);
/// How long the child stays running, so the roster read sees it while it is still alive.
const CHILD_HOLD_MS: u64 = 20_000;

/// The kernel cell: awaits `rlm.spawn` and prints the child id.
const SPAWN_CELL: &str = r#"handle = await rlm.spawn("run the lane task", name="kid")
print(handle.rlm_child_id)"#;

/// Faux parent script: the first turn runs the spawn cell through the real `python_repl` tool; the next two
/// answer the spawn turn and the child's terminal-notice turn.
fn parent_script() -> Value {
    json!({
        "engine": "faux",
        "responses": [
            { "content": [
                { "type": "toolCall", "name": "python_repl", "arguments": { "code": SPAWN_CELL } },
            ] },
            { "text": "spawn turn done" },
            { "text": "notice seen" },
        ],
    })
}

/// Child script: one held turn, so the child is still running when the roster is read.
fn child_script() -> Value {
    json!({ "responses": [ { "text": "kid done", "delayMs": CHILD_HOLD_MS } ] })
}

/// Returns `true` when the kernel suite is opted in and a binary is configured; prints a skip notice otherwise.
fn opted_in() -> bool {
    if std::env::var_os(KERNEL_ENV).as_deref() != Some(std::ffi::OsStr::new("1")) {
        support::skip("DIRIGENT_PRIME_KERNEL=1 is not set");
        return false;
    }
    true
}

/// Fails fast when the kernel venv is missing. Without it the sub-agent kernel never starts, so no child can
/// appear and the test would only wait out `TREE_BUDGET`. `PRIME_AGENT_KERNEL_VENV` must name the venv that the
/// bootstrap created, and its `bin/python` must exist.
fn require_kernel_venv(binary: &std::path::Path) {
    let bootstrap = format!(
        "PRIME_AGENT_KERNEL_VENV=<venv> PRIME_AGENT_CODING_AGENT_DIR=<dir> {} --prime-agent-bootstrap",
        binary.display()
    );
    let Some(venv) = std::env::var_os(KERNEL_VENV_ENV).filter(|value| !value.is_empty()) else {
        panic!(
            "{KERNEL_VENV_ENV} is not set; the kernel suite needs the venv. Bootstrap it with: {bootstrap}"
        );
    };
    let python = std::path::PathBuf::from(&venv).join("bin").join("python");
    assert!(
        python.exists(),
        "kernel venv has no python at {}; bootstrap it with: {bootstrap}",
        python.display()
    );
}

/// A faux `python_repl` call to `rlm.spawn` creates one child under the parent in `get_rlm_children`.
#[tokio::test]
#[ignore = "needs DIRIGENT_PRIME_BIN and DIRIGENT_PRIME_KERNEL=1; needs the kernel venv"]
async fn rlm_spawn_creates_a_child() {
    if !opted_in() {
        return;
    }
    let Some(binary) = RealPrime::binary() else {
        support::skip("DIRIGENT_PRIME_BIN is not set");
        return;
    };
    require_kernel_venv(&binary);
    let Some(prime) = RealPrime::start().await else {
        support::skip("DIRIGENT_PRIME_BIN is not set");
        return;
    };
    let child_path = prime.script("kernel-child", &child_script());
    let extra = json!({ "childScript": child_path.display().to_string() });

    let mut client = RawClient::connect(&prime.socket).await.expect("connect to daemon");
    let id = create_session_with_config(&prime, &mut client, "kernel-tree", parent_script(), extra).await;
    attach(&mut client, &id).await;
    prompt(&mut client, &id, "spawn a child").await;

    let started = Instant::now();
    let mut roster = Value::Null;
    let mut children: Vec<Value> = Vec::new();
    while started.elapsed() < TREE_BUDGET {
        let resp = client.request(json!({ "type": "get_rlm_children", "activeSessionId": id })).await;
        roster = resp.clone();
        if let Some(list) = resp["data"]["children"].as_array().filter(|a| !a.is_empty()) {
            children = list.clone();
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(
        !children.is_empty(),
        "get_rlm_children returned no child within 60 s. Last roster: {roster}. \
         Daemon and worker logs (last 40 lines each):\n{}",
        prime.log_tail(40)
    );
    assert_eq!(children.len(), 1, "expected exactly one child; roster: {roster}");
}
