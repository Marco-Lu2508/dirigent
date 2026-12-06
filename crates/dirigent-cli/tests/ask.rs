//! `dirigent ask` acceptance tests (PI16 tests 1 to 7), run against the local stub server.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::io::Write;
use std::net::TcpListener;
use std::process::{Command, Output, Stdio};

#[path = "../src/ask.rs"]
mod ask;
#[path = "../src/client.rs"]
mod client;
#[path = "../src/config.rs"]
mod config;
#[path = "../src/exit.rs"]
mod exit;
#[path = "../src/output.rs"]
mod output;
#[path = "../src/token.rs"]
mod token;

mod support;

use dirigent_types::NoticeLevel;
use support::{TOKEN, chunk, notice, permission, start, turn_ended};

/// Runs `dirigent ask <args>` against `url`, with `stdin` piped when given (otherwise stdin is closed).
fn dirigent(url: &str, args: &[&str], stdin: Option<&str>) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_dirigent-cli"))
        .arg("ask")
        .args(args)
        .env("DIRIGENT_URL", url)
        .env("DIRIGENT_TOKEN", TOKEN)
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(text) = stdin {
        child.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
    }
    child.wait_with_output().unwrap()
}

fn code(out: &Output) -> i32 {
    out.status.code().unwrap()
}

// Test 1: two text deltas come out concatenated on stdout, exit 0.
#[test]
fn text_deltas_go_to_stdout_and_exit_zero() {
    let stub =
        start(vec![notice(NoticeLevel::Info, "starting"), chunk("hello"), chunk(" world"), turn_ended()]);
    let out = dirigent(&stub.url, &["-a", "fake", "--", "hi"], None);
    assert_eq!(code(&out), 0, "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.trim_end(), "hello world");
}

// Test 7: progress goes to stderr; stdout holds the answer only.
#[test]
fn progress_goes_to_stderr_not_stdout() {
    let stub = start(vec![notice(NoticeLevel::Info, "starting"), chunk("hello"), turn_ended()]);
    let out = dirigent(&stub.url, &["-a", "fake", "--", "hi"], None);
    assert_eq!(code(&out), 0);
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(!stdout.contains("starting"), "progress on stdout: {stdout}");
    assert!(stderr.contains("[notice] starting"), "stderr: {stderr}");
}

// Test 2: stdin text is sent in the prompt of the ask request.
#[test]
fn stdin_text_is_sent_in_the_prompt() {
    let stub = start(vec![chunk("ok"), turn_ended()]);
    let out = dirigent(&stub.url, &["-a", "fake", "-"], Some("diff body\n"));
    assert_eq!(code(&out), 0, "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let asks = stub.rec.lock().unwrap().asks.clone();
    assert_eq!(asks.len(), 1);
    let body: serde_json::Value = serde_json::from_str(&asks[0]).unwrap();
    assert!(body["prompt"].as_str().unwrap().contains("diff body"), "body: {}", asks[0]);
    assert_eq!(body["agent"], "fake");
}

// Test 2b: a prompt argument with piped stdin appends the piped text after a blank line.
#[test]
fn piped_stdin_is_appended_to_the_prompt_argument() {
    let stub = start(vec![chunk("ok"), turn_ended()]);
    let out = dirigent(&stub.url, &["-a", "fake", "review this"], Some("diff body\n"));
    assert_eq!(code(&out), 0);
    let asks = stub.rec.lock().unwrap().asks.clone();
    let body: serde_json::Value = serde_json::from_str(&asks[0]).unwrap();
    assert_eq!(body["prompt"], "review this\n\ndiff body\n");
}

// Test 3: `--json` prints one NDJSON line per event of the turn; the count equals the events the stub sent.
#[test]
fn json_prints_one_line_per_event() {
    let events = vec![notice(NoticeLevel::Info, "starting"), chunk("hello"), chunk(" world"), turn_ended()];
    let sent = events.len();
    let stub = start(events);
    let out = dirigent(&stub.url, &["-a", "fake", "--json", "--", "hi"], None);
    assert_eq!(code(&out), 0, "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), sent);
    for line in lines {
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(value["type"], "event", "line: {line}");
    }
}

// Test 4: a permission request with the default auto-deny gets a deny answer and exit 4 after the turn ends.
#[test]
fn permission_request_is_denied_with_exit_four() {
    let stub = start(vec![permission(), turn_ended()]);
    let out = dirigent(&stub.url, &["-a", "fake", "--", "hi"], None);
    assert_eq!(code(&out), 4, "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let answers = stub.rec.lock().unwrap().answers.clone();
    assert_eq!(answers.len(), 1);
    let body: serde_json::Value = serde_json::from_str(&answers[0]).unwrap();
    assert_eq!(body["option_id"], "reject");
    assert_eq!(body["request_id"], "perm-1");
}

// Test 5a: an agent error event gives exit 1.
#[test]
fn agent_error_gives_exit_one() {
    let stub = start(vec![notice(NoticeLevel::Error, "agent crashed"), turn_ended()]);
    let out = dirigent(&stub.url, &["-a", "fake", "--", "hi"], None);
    assert_eq!(code(&out), 1);
    assert!(String::from_utf8_lossy(&out.stderr).contains("agent crashed"));
}

// Test 5b: a closed port gives exit 3.
#[test]
fn unreachable_server_gives_exit_three() {
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let out = dirigent(&format!("http://127.0.0.1:{port}"), &["-a", "fake", "--", "hi"], None);
    assert_eq!(code(&out), 3, "stderr: {}", String::from_utf8_lossy(&out.stderr));
}

// Test 6: no prompt with a terminal stdin is a usage error (injected terminal flag).
#[test]
fn no_prompt_on_terminal_is_usage_error() {
    assert_eq!(ask::compose_prompt(None, true, "piped text"), Err(ask::PromptError::Missing));
    assert_eq!(ask::compose_prompt(Some("-"), true, ""), Err(ask::PromptError::Missing));
    assert_eq!(ask::compose_prompt(Some("hi"), false, ""), Ok("hi".to_owned()));
}

// Test 6b: `-` with empty piped stdin is a usage error from the binary too.
#[test]
fn dash_with_empty_stdin_is_usage_error() {
    let stub = start(vec![turn_ended()]);
    let out = dirigent(&stub.url, &["-a", "fake", "-"], Some(""));
    assert_eq!(code(&out), 2);
    assert_eq!(stub.rec.lock().unwrap().asks.len(), 0);
}

// The exit code numbers are the stable D9 values.
#[test]
fn exit_numbers_match_d9() {
    assert_eq!(exit::Exit::Completed as u8, 0);
    assert_eq!(exit::Exit::AgentError as u8, 1);
    assert_eq!(exit::Exit::Usage as u8, 2);
    assert_eq!(exit::Exit::Unreachable as u8, 3);
    assert_eq!(exit::Exit::PermissionDenied as u8, 4);
}
