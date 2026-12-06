//! Acceptance tests of a script run on the terminal service (P2 TERM13, server half).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use std::time::{Duration, Instant};

use dirigent_protocol::routes;
use dirigent_types::{Color, ProjectId, ScriptRunId, TermFrame};
use serde_json::{Value, json};
use support::{Client, TestServer};

/// Generous limit: the tests start real process groups.
const LIMIT: Duration = Duration::from_secs(30);

/// A project folder under `root` with the given name, registered through the project route.
async fn add_project(client: &Client, root: &std::path::Path, name: &str) -> String {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).expect("folder");
    let (status, body) =
        client.post_json(routes::PROJECT_ADD, &json!({ "path": dir.to_str().expect("utf-8 path") })).await;
    assert_eq!(status, 200, "add: {body}");
    body["id"].as_str().expect("id").to_owned()
}

/// Saves a run script and returns its id.
async fn save_script(client: &Client, project: &str, name: &str, command: &str) -> String {
    let (status, body) = client
        .post_json(
            routes::SCRIPT_SAVE,
            &json!({ "project_id": project, "kind": "run", "name": name, "command": command }),
        )
        .await;
    assert_eq!(status, 200, "save: {body}");
    let scripts = body["scripts"].as_array().expect("scripts");
    scripts.iter().find(|s| s["name"] == name).expect("saved script")["id"].as_str().expect("id").to_owned()
}

/// Starts a script and returns the run id.
async fn run_script(client: &Client, project: &str, script: &str) -> String {
    let (status, body) =
        client.post_json(routes::SCRIPT_RUN, &json!({ "project_id": project, "script_id": script })).await;
    assert_eq!(status, 200, "run: {body}");
    body["id"].as_str().expect("run id").to_owned()
}

/// Polls the output route until the run is no longer running; returns the run and the text.
async fn wait_ended(client: &Client, run_id: &str) -> (Value, String) {
    let deadline = Instant::now() + LIMIT;
    loop {
        let (_, out) =
            client.post_json(routes::SCRIPT_OUTPUT, &json!({ "run_id": run_id, "since": 0 })).await;
        let status = out["run"]["status"].as_str().unwrap_or_default().to_owned();
        if status != "running" {
            return (out["run"].clone(), out["text"].as_str().unwrap_or_default().to_owned());
        }
        assert!(Instant::now() < deadline, "run {run_id} did not end");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Whether a process still exists (a zombie counts as gone).
fn alive(pid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        stat.rsplit(')').next().and_then(|rest| rest.trim_start().chars().next()) != Some('Z')
    })
}

/// Frames of the terminal of a run, from sequence 0 (the ring keeps the recent ones).
fn frames_of(server: &TestServer, run_id: &str) -> Vec<TermFrame> {
    let run = ScriptRunId::new(run_id);
    let (session, term) =
        server.app.scripts.terminal(&run).expect("run is held").expect("run has a terminal");
    server.app.terminals.manager().frames_since(&session, &term, 0).expect("terminal").unwrap_or_default()
}

/// Test 1: colour escape codes reach the terminal frames: `b` is drawn in palette colour 1.
#[tokio::test]
async fn t01_colour_survives_into_terminal_frames() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let tmp = tempfile::tempdir().expect("tmp");
        let project = add_project(&client, tmp.path(), "colour").await;
        let script = save_script(&client, &project, "colour", "printf 'a\\033[31mb\\033[0m\\n'").await;
        let run_id = run_script(&client, &project, &script).await;
        let (run, _) = wait_ended(&client, &run_id).await;
        assert_eq!(run["status"], "succeeded");

        let red_b = frames_of(&server, &run_id).iter().any(|frame| {
            frame
                .rows
                .iter()
                .any(|row| row.runs.iter().any(|r| r.text.contains('b') && r.fg == Color::Indexed(1)))
        });
        assert!(red_b, "no frame draws b in colour 1");
    })
    .await
    .expect("test within the limit");
}

/// Test 2: a non-zero exit is `Failed` with the exit code.
#[tokio::test]
async fn t02_exit_code_is_recorded() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let tmp = tempfile::tempdir().expect("tmp");
        let project = add_project(&client, tmp.path(), "exit").await;
        let script = save_script(&client, &project, "three", "exit 3").await;
        let run_id = run_script(&client, &project, &script).await;
        let (run, _) = wait_ended(&client, &run_id).await;
        assert_eq!(run["status"], "failed");
        assert_eq!(run["exit_code"], 3);
    })
    .await
    .expect("test within the limit");
}

/// Test 3: stop ends a `sleep 30` run as `Stopped` within 2 s and the shell process is gone.
#[tokio::test]
async fn t03_stop_ends_the_run_and_its_process() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let tmp = tempfile::tempdir().expect("tmp");
        let project = add_project(&client, tmp.path(), "stop").await;
        let script = save_script(&client, &project, "sleeper", "echo pid=$$; sleep 30").await;
        let run_id = run_script(&client, &project, &script).await;
        let shell = loop {
            let (_, out) =
                client.post_json(routes::SCRIPT_OUTPUT, &json!({ "run_id": run_id, "since": 0 })).await;
            let text = out["text"].as_str().unwrap_or_default();
            if let Some(pid) = text.lines().find_map(|line| line.strip_prefix("pid=")) {
                break pid.trim().parse::<i32>().expect("shell pid");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };

        let started = Instant::now();
        let (status, _) = client.post_status(routes::SCRIPT_STOP, &json!({ "run_id": run_id })).await;
        assert!(status.is_success(), "stop: {status}");
        let (run, _) = wait_ended(&client, &run_id).await;
        assert_eq!(run["status"], "stopped");
        assert!(started.elapsed() < Duration::from_secs(2), "stop took {:?}", started.elapsed());
        assert!(!alive(shell), "the shell {shell} is still running");
    })
    .await
    .expect("test within the limit");
}

/// Test 5: a project whose sandbox is off runs its script on the host shell; the terminal is not sandboxed.
#[tokio::test]
async fn t05_sandbox_off_runs_on_host() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let tmp = tempfile::tempdir().expect("tmp");
        let project = add_project(&client, tmp.path(), "host").await;
        let script = save_script(&client, &project, "host", "echo on-host").await;
        let run_id = run_script(&client, &project, &script).await;
        let (run, text) = wait_ended(&client, &run_id).await;
        assert_eq!(run["status"], "succeeded");
        assert!(text.contains("on-host"), "text: {text:?}");
        let (session, term) = server
            .app
            .scripts
            .terminal(&ScriptRunId::new(run_id))
            .expect("run is held")
            .expect("run has a terminal");
        let info = server.app.terminals.manager().info(&session, &term).expect("terminal info");
        assert!(!info.sandbox, "a host run must not be sandboxed");
    })
    .await
    .expect("test within the limit");
}

/// Test 4: `stop_project` ends the background `sleep 31` as well as the foreground one, within 3 s.
#[tokio::test]
async fn t04_stop_project_ends_background_processes() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let tmp = tempfile::tempdir().expect("tmp");
        let project = add_project(&client, tmp.path(), "group").await;
        let script = save_script(&client, &project, "group", "sleep 31 & echo child=$!; sleep 30").await;
        let run_id = run_script(&client, &project, &script).await;
        let child = loop {
            let (_, out) =
                client.post_json(routes::SCRIPT_OUTPUT, &json!({ "run_id": run_id, "since": 0 })).await;
            let text = out["text"].as_str().unwrap_or_default();
            if let Some(pid) = text.lines().find_map(|line| line.strip_prefix("child=")) {
                break pid.trim().parse::<i32>().expect("child pid");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };

        server.app.scripts.stop_project(&ProjectId::new(project.clone()));
        let deadline = Instant::now() + Duration::from_secs(3);
        while alive(child) {
            assert!(Instant::now() < deadline, "background process {child} survived stop_project");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("test within the limit");
}
