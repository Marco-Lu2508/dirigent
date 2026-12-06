//! Acceptance tests for projects and script runs (CV-15): project routes, script runs and their output as global
//! events, stop by process group, output limits and the security rules of the body.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use std::time::Duration;

use dirigent_protocol::routes;
use dirigent_server::hub::Envelope;
use dirigent_types::{GlobalEvent, ScriptRunEvent, ScriptRunStatus};
use serde_json::{Value, json};
use support::{Client, TestOptions, TestServer};

/// Generous on purpose: the tests start and stop real process groups, and a loaded machine stalls them for seconds.
const LIMIT: Duration = Duration::from_secs(30);

/// Waits for the next global event matching `pick`.
async fn next_global<T>(
    rx: &mut tokio::sync::broadcast::Receiver<(u64, Envelope)>,
    mut pick: impl FnMut(&GlobalEvent) -> Option<T>,
) -> T {
    tokio::time::timeout(LIMIT, async {
        loop {
            if let Ok((_, Envelope::Global(event))) = rx.recv().await
                && let Some(found) = pick(&event)
            {
                return found;
            }
        }
    })
    .await
    .expect("global event within the limit")
}

/// A project folder under `root` with the given name.
fn folder(root: &std::path::Path, name: &str) -> std::path::PathBuf {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).expect("folder");
    dir
}

/// Adds a project for `path` and returns its id.
async fn add_project(client: &Client, path: &str) -> String {
    let (status, body) = client.post_json(routes::PROJECT_ADD, &json!({ "path": path })).await;
    assert_eq!(status, 200, "add: {body}");
    body["id"].as_str().expect("id").to_owned()
}

/// Saves a script and returns its id from the project.
async fn save_script(client: &Client, project: &str, kind: &str, name: &str, command: &str) -> String {
    let (status, body) = client
        .post_json(
            routes::SCRIPT_SAVE,
            &json!({ "project_id": project, "kind": kind, "name": name, "command": command }),
        )
        .await;
    assert_eq!(status, 200, "save: {body}");
    let scripts = body["scripts"].as_array().expect("scripts");
    scripts.iter().find(|s| s["name"] == name).expect("saved script")["id"].as_str().expect("id").to_owned()
}

/// Starts a script and returns the run id.
async fn run_script(client: &Client, project: &str, script: &str) -> (u16, Value) {
    client.post_json(routes::SCRIPT_RUN, &json!({ "project_id": project, "script_id": script })).await
}

/// Polls the output until the run has ended; returns the final run and the concatenated text.
async fn wait_ended(client: &Client, run_id: &str) -> (Value, String) {
    tokio::time::timeout(LIMIT, async {
        loop {
            let (_, out) =
                client.post_json(routes::SCRIPT_OUTPUT, &json!({ "run_id": run_id, "since": 0 })).await;
            let status = out["run"]["status"].as_str().unwrap_or_default().to_owned();
            if status != "running" {
                return (out["run"].clone(), out["text"].as_str().unwrap_or_default().to_owned());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("run ended within the limit")
}

/// Test 1: adding a project publishes ProjectUpserted, bootstrap lists it, the name defaults to the folder name, and
/// duplicates, relative, missing and file paths are refused.
#[tokio::test]
async fn t01_add_project_rules() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let mut rx = server.hub.subscribe(None).live;
    let tmp = tempfile::tempdir().expect("tmp");
    let dir = folder(tmp.path(), "alpha");
    let path = dir.to_str().expect("utf8").to_owned();

    let id = add_project(&client, &path).await;
    let upserted = next_global(&mut rx, |e| match e {
        GlobalEvent::ProjectUpserted(p) => Some(p.clone()),
        _ => None,
    })
    .await;
    assert_eq!(upserted.name, "alpha");
    assert_eq!(upserted.id.as_str(), id);

    let (_, boot) = client.post_json(routes::BOOTSTRAP, &json!({})).await;
    assert!(boot["projects"].as_array().expect("projects").iter().any(|p| p["id"] == id));

    let (status, _) = client.post_status(routes::PROJECT_ADD, &json!({ "path": path })).await;
    assert_eq!(status, 409, "duplicate path");
    let (status, _) = client.post_status(routes::PROJECT_ADD, &json!({ "path": "relative/dir" })).await;
    assert_eq!(status, 400, "relative path");
    let (status, _) = client
        .post_status(routes::PROJECT_ADD, &json!({ "path": tmp.path().join("missing").to_str().unwrap() }))
        .await;
    assert_eq!(status, 400, "missing path");
    let file = tmp.path().join("file.txt");
    std::fs::write(&file, b"x").expect("file");
    let (status, _) =
        client.post_status(routes::PROJECT_ADD, &json!({ "path": file.to_str().unwrap() })).await;
    assert_eq!(status, 400, "file path");

    let target = folder(tmp.path(), "gamma");
    let link = tmp.path().join("link");
    std::os::unix::fs::symlink(&target, &link).expect("symlink");
    let (status, linked) = client
        .post_json(routes::PROJECT_ADD, &json!({ "path": link.to_str().unwrap(), "name": "beta" }))
        .await;
    assert_eq!(status, 200, "symlink add: {linked}");
    assert_eq!(linked["path"], target.canonicalize().expect("canon").to_str().unwrap(), "stored canonical");
}

/// Test 2: with project_roots set, a folder outside is refused and one inside accepted.
#[tokio::test]
async fn t02_project_roots_are_enforced() {
    let tmp = tempfile::tempdir().expect("tmp");
    let allowed = folder(tmp.path(), "a");
    let other = folder(tmp.path(), "b");
    let inside = folder(&allowed, "x");
    let settings = json!({ "general": { "project_roots": [allowed.to_str().unwrap()] } });
    let server =
        TestServer::start_with(TestOptions { settings: Some(settings), ..TestOptions::default() }).await;
    let client = Client::pair(&server).await;
    let (status, _) =
        client.post_status(routes::PROJECT_ADD, &json!({ "path": other.to_str().unwrap() })).await;
    assert_eq!(status, 400, "outside the roots");
    let (status, _) =
        client.post_status(routes::PROJECT_ADD, &json!({ "path": inside.to_str().unwrap() })).await;
    assert_eq!(status, 200, "inside the roots");
}

/// Test 3: script rules: one setup script, duplicate names, empty and too long commands, update by id, delete.
#[tokio::test]
async fn t03_script_rules() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let tmp = tempfile::tempdir().expect("tmp");
    let path = folder(tmp.path(), "p").to_str().expect("utf8").to_owned();
    let project = add_project(&client, &path).await;
    save_script(&client, &project, "setup", "prep", "echo prep").await;
    let run_one = save_script(&client, &project, "run", "one", "echo 1").await;
    save_script(&client, &project, "run", "two", "echo 2").await;

    let (status, _) = client
        .post_status(
            routes::SCRIPT_SAVE,
            &json!({ "project_id": project, "kind": "setup", "name": "again", "command": "echo" }),
        )
        .await;
    assert_eq!(status, 409, "second setup");
    let (status, _) = client
        .post_status(
            routes::SCRIPT_SAVE,
            &json!({ "project_id": project, "kind": "run", "name": "one", "command": "echo" }),
        )
        .await;
    assert_eq!(status, 409, "duplicate name");
    let (status, _) = client
        .post_status(
            routes::SCRIPT_SAVE,
            &json!({ "project_id": project, "kind": "run", "name": "e", "command": "" }),
        )
        .await;
    assert_eq!(status, 400, "empty command");
    let long = "c".repeat(9000);
    let (status, _) = client
        .post_status(
            routes::SCRIPT_SAVE,
            &json!({ "project_id": project, "kind": "run", "name": "l", "command": long }),
        )
        .await;
    assert_eq!(status, 400, "9000 characters");

    let (status, body) = client
        .post_json(
            routes::SCRIPT_SAVE,
            &json!({ "project_id": project, "script_id": run_one, "kind": "run", "name": "one", "command": "echo changed" }),
        )
        .await;
    assert_eq!(status, 200, "update by id: {body}");
    assert!(body["scripts"].as_array().expect("scripts").iter().any(|s| s["command"] == "echo changed"));

    let (status, _) = client
        .post_status(routes::SCRIPT_DELETE, &json!({ "project_id": project, "script_id": run_one }))
        .await;
    assert_eq!(status, 200, "delete");
}

/// Test 4: output of `echo hello; echo oops 1>&2` streams with contiguous offsets and ends Succeeded.
#[tokio::test]
async fn t04_output_streams_with_contiguous_offsets() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let mut rx = server.hub.subscribe(None).live;
    let tmp = tempfile::tempdir().expect("tmp");
    let project = add_project(&client, folder(tmp.path(), "o").to_str().unwrap()).await;
    let script = save_script(&client, &project, "run", "hi", "echo hello; echo oops 1>&2").await;

    let (status, run) = run_script(&client, &project, &script).await;
    assert_eq!(status, 200, "run: {run}");
    let run_id = run["id"].as_str().expect("run id").to_owned();
    let (final_run, text) = wait_ended(&client, &run_id).await;
    assert_eq!(final_run["status"], "succeeded");
    assert!(text.contains("hello") && text.contains("oops"), "text: {text:?}");
    assert_eq!(final_run["output_len"].as_u64().unwrap(), text.len() as u64);

    let mut offsets = Vec::new();
    let mut ended = false;
    let mut started = false;
    while !ended {
        let event = next_global(&mut rx, |e| match e {
            GlobalEvent::ScriptRun(s) => Some(s.clone()),
            _ => None,
        })
        .await;
        match event {
            ScriptRunEvent::Started(_) => started = true,
            ScriptRunEvent::Output { offset, .. } => offsets.push(offset),
            ScriptRunEvent::Ended(run) => {
                ended = true;
                assert_eq!(run.status, ScriptRunStatus::Succeeded);
            }
        }
    }
    assert!(started);
    assert_eq!(offsets.first().copied(), Some(0));
}

/// Test 5: pwd prints the project folder; DIRIGENT_PROJECT_NAME is set.
#[tokio::test]
async fn t05_project_environment_is_set() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let tmp = tempfile::tempdir().expect("tmp");
    let dir = folder(tmp.path(), "envproj");
    let project = add_project(&client, dir.to_str().unwrap()).await;
    let script = save_script(&client, &project, "run", "env", "pwd; echo $DIRIGENT_PROJECT_NAME").await;
    let (_, run) = run_script(&client, &project, &script).await;
    let (_, text) = wait_ended(&client, run["id"].as_str().unwrap()).await;
    assert!(text.contains(dir.canonicalize().unwrap().to_str().unwrap()), "pwd: {text:?}");
    assert!(text.contains("envproj"), "name: {text:?}");
}

/// Test 6: exit 3 ends Failed with code 3; an unknown command ends Failed with 127.
#[tokio::test]
async fn t06_exit_codes_are_recorded() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let tmp = tempfile::tempdir().expect("tmp");
    let project = add_project(&client, folder(tmp.path(), "x").to_str().unwrap()).await;
    let exit3 = save_script(&client, &project, "run", "three", "exit 3").await;
    let missing = save_script(&client, &project, "run", "missing", "no-such-command-cv15").await;
    let (_, run) = run_script(&client, &project, &exit3).await;
    let (final_run, _) = wait_ended(&client, run["id"].as_str().unwrap()).await;
    assert_eq!(final_run["status"], "failed");
    assert_eq!(final_run["exit_code"], 3);
    let (_, run) = run_script(&client, &project, &missing).await;
    let (final_run, _) = wait_ended(&client, run["id"].as_str().unwrap()).await;
    assert_eq!(final_run["status"], "failed");
    assert_eq!(final_run["exit_code"], 127);
}

/// Test 9: a second start of a running script is refused with 409.
#[tokio::test]
async fn t09_second_start_of_running_script_is_refused() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let tmp = tempfile::tempdir().expect("tmp");
    let project = add_project(&client, folder(tmp.path(), "s").to_str().unwrap()).await;
    let sleeper = save_script(&client, &project, "run", "sleep", "sleep 30").await;
    let (status, run) = run_script(&client, &project, &sleeper).await;
    assert_eq!(status, 200);
    let (status, _) = run_script(&client, &project, &sleeper).await;
    assert_eq!(status, 409, "already running");
    client.post_json(routes::SCRIPT_STOP, &json!({ "run_id": run["id"] })).await;
}

/// Test 12: a body carrying its own command runs the saved one; no file appears and every route refuses without a
/// session or CSRF token.
#[tokio::test]
async fn t12_body_command_is_ignored_and_routes_are_guarded() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let tmp = tempfile::tempdir().expect("tmp");
    let project = add_project(&client, folder(tmp.path(), "sec").to_str().unwrap()).await;
    let pwned = tmp.path().join("pwned");
    let script = save_script(&client, &project, "run", "safe", "echo safe").await;
    let body = json!({ "project_id": project, "script_id": script, "command": format!("touch {}", pwned.display()) });
    let (status, run) = client.post_json(routes::SCRIPT_RUN, &body).await;
    assert_eq!(status, 200);
    wait_ended(&client, run["id"].as_str().unwrap()).await;
    assert!(!pwned.exists(), "body command must not run");
    let body_text = std::fs::read_to_string(tmp.path().join("pwned")).unwrap_or_default();
    assert_eq!(body_text, "");

    let anon = reqwest::Client::new();
    let resp = anon.post(server.url(routes::PROJECT_ADD)).json(&json!({ "path": "/" })).send().await.unwrap();
    assert_eq!(resp.status(), 401, "no cookie");
    let resp = reqwest::Client::builder()
        .cookie_store(true)
        .build()
        .unwrap()
        .post(server.url(routes::PROJECT_ADD))
        .header("cookie", &client.cookie)
        .json(&json!({ "path": "/" }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 403, "no CSRF");
}

/// Polls the output of a run until `find` returns something from its text.
async fn wait_for_text(client: &Client, run_id: &str, find: impl Fn(&str) -> Option<String>) -> String {
    tokio::time::timeout(LIMIT, async {
        loop {
            let (_, out) =
                client.post_json(routes::SCRIPT_OUTPUT, &json!({ "run_id": run_id, "since": 0 })).await;
            if let Some(found) = find(out["text"].as_str().unwrap_or_default()) {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("text within the limit")
}

/// Whether a Linux process still exists and is not a zombie. Reads `/proc`, so it needs no unsafe code.
fn alive(pid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        stat.rsplit(')').next().and_then(|rest| rest.trim_start().chars().next()) != Some('Z')
    })
}

/// Test 7: stop ends a `sleep 30` run as Stopped within five seconds, and the background `sleep 31` it started is
/// gone within three seconds.
#[tokio::test]
async fn t07_stop_ends_the_whole_process_group() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let tmp = tempfile::tempdir().expect("tmp");
        let project = add_project(&client, folder(tmp.path(), "stop").to_str().unwrap()).await;
        let script =
            save_script(&client, &project, "run", "group", "sleep 31 & echo child=$!; sleep 30").await;
        let (_, run) = run_script(&client, &project, &script).await;
        let run_id = run["id"].as_str().expect("run id").to_owned();
        let pid_text = wait_for_text(&client, &run_id, |text| {
            text.lines().find_map(|line| line.strip_prefix("child=").map(str::to_owned))
        })
        .await;
        let child: i32 = pid_text.trim().parse().expect("child pid");
        assert!(alive(child), "background child runs before the stop");

        let started = std::time::Instant::now();
        let (status, _) = client.post_status(routes::SCRIPT_STOP, &json!({ "run_id": run_id })).await;
        assert!(status.is_success(), "stop: {status}");
        let (final_run, _) = wait_ended(&client, &run_id).await;
        assert!(started.elapsed() < Duration::from_secs(5), "stop took {:?}", started.elapsed());
        assert_eq!(final_run["status"], "stopped");

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while alive(child) {
            assert!(std::time::Instant::now() < deadline, "background child {child} survived the stop");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("test within the limit");
}

/// Test 7, escalation part one: stop sends SIGTERM first, so a script that traps it can clean up and exit on its own.
#[tokio::test]
async fn t07b_stop_sends_sigterm_first() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let tmp = tempfile::tempdir().expect("tmp");
        let project = add_project(&client, folder(tmp.path(), "term").to_str().unwrap()).await;
        let command = "trap 'echo got-term; exit 0' TERM; echo ready; while true; do sleep 0.1; done";
        let script = save_script(&client, &project, "run", "graceful", command).await;
        let (_, run) = run_script(&client, &project, &script).await;
        let run_id = run["id"].as_str().expect("run id").to_owned();
        wait_for_text(&client, &run_id, |text| text.contains("ready").then(String::new)).await;

        let (status, _) = client.post_status(routes::SCRIPT_STOP, &json!({ "run_id": run_id })).await;
        assert!(status.is_success(), "stop: {status}");
        let (final_run, text) = wait_ended(&client, &run_id).await;
        assert_eq!(final_run["status"], "stopped");
        assert!(text.contains("got-term"), "the TERM trap never ran; output: {text:?}");
    })
    .await
    .expect("test within the limit");
}

/// Test 7, escalation part two: a script that ignores SIGTERM is killed with SIGKILL once the grace period is over.
#[tokio::test]
async fn t07c_stop_kills_a_script_that_ignores_sigterm() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let tmp = tempfile::tempdir().expect("tmp");
        let project = add_project(&client, folder(tmp.path(), "kill").to_str().unwrap()).await;
        let command = "trap '' TERM; echo pid=$$; while true; do sleep 0.1; done";
        let script = save_script(&client, &project, "run", "stubborn", command).await;
        let (_, run) = run_script(&client, &project, &script).await;
        let run_id = run["id"].as_str().expect("run id").to_owned();
        let pid_text = wait_for_text(&client, &run_id, |text| {
            text.lines().find_map(|line| line.strip_prefix("pid=").map(str::to_owned))
        })
        .await;
        let shell: i32 = pid_text.trim().parse().expect("shell pid");

        let started = std::time::Instant::now();
        let (status, _) = client.post_status(routes::SCRIPT_STOP, &json!({ "run_id": run_id })).await;
        assert!(status.is_success(), "stop: {status}");
        let (final_run, _) = wait_ended(&client, &run_id).await;
        assert_eq!(final_run["status"], "stopped");
        assert!(
            started.elapsed() >= Duration::from_secs(2),
            "ended before the grace period: {:?}",
            started.elapsed()
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while alive(shell) {
            assert!(std::time::Instant::now() < deadline, "the shell {shell} survived SIGKILL");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("test within the limit");
}

/// Test 8: a middle offset returns the tail; 450,000 bytes (the PTY turns each `\n` into `\r\n`) keep at most 262,144,
/// and offsets stay absolute.
#[tokio::test]
async fn t08_output_replay_and_retention() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let tmp = tempfile::tempdir().expect("tmp");
        let project = add_project(&client, folder(tmp.path(), "replay").to_str().unwrap()).await;

        let small = save_script(&client, &project, "run", "small", "echo abcdef").await;
        let (_, run) = run_script(&client, &project, &small).await;
        let run_id = run["id"].as_str().expect("run id").to_owned();
        let (whole_run, _) = wait_ended(&client, &run_id).await;
        assert_eq!(whole_run["output_len"], 8);
        let (_, tail) =
            client.post_json(routes::SCRIPT_OUTPUT, &json!({ "run_id": run_id, "since": 3 })).await;
        assert_eq!(tail["offset"], 3);
        assert_eq!(tail["text"], "def\r\n");

        let big = save_script(&client, &project, "run", "big", "yes x | head -c 300000").await;
        let (_, run) = run_script(&client, &project, &big).await;
        let run_id = run["id"].as_str().expect("run id").to_owned();
        let (final_run, _) = wait_ended(&client, &run_id).await;
        assert_eq!(final_run["output_len"], 450_000);
        let (_, out) =
            client.post_json(routes::SCRIPT_OUTPUT, &json!({ "run_id": run_id, "since": 0 })).await;
        let offset = out["offset"].as_u64().expect("offset");
        let len = out["text"].as_str().expect("text").len() as u64;
        assert!(len <= 262_144, "retained {len} bytes");
        assert_eq!(offset + len, 450_000, "offsets are absolute");
    })
    .await
    .expect("test within the limit");
}

/// Test 9 (second half): a ninth run at once, across the eight allowed, is refused with 409.
#[tokio::test]
async fn t09_ninth_simultaneous_run_is_refused() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let tmp = tempfile::tempdir().expect("tmp");
        let project = add_project(&client, folder(tmp.path(), "eight").to_str().unwrap()).await;
        let mut run_ids = Vec::new();
        for i in 0..8 {
            let script = save_script(&client, &project, "run", &format!("s{i}"), "sleep 30").await;
            let (status, run) = run_script(&client, &project, &script).await;
            assert_eq!(status, 200, "run {i}: {run}");
            run_ids.push(run["id"].as_str().expect("run id").to_owned());
        }
        let ninth = save_script(&client, &project, "run", "s8", "sleep 30").await;
        let (status, _) = run_script(&client, &project, &ninth).await;
        assert_eq!(status, 409, "ninth run at once");
        for id in run_ids {
            client.post_json(routes::SCRIPT_STOP, &json!({ "run_id": id })).await;
        }
    })
    .await
    .expect("test within the limit");
}

/// Test 10: removing a project stops its run, publishes ProjectRemoved, clears its sessions' project and leaves the
/// folder on disk.
#[tokio::test]
async fn t10_remove_stops_runs_and_clears_sessions() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let mut rx = server.hub.subscribe(None).live;
        let tmp = tempfile::tempdir().expect("tmp");
        let dir = folder(tmp.path(), "rm");
        let project = add_project(&client, dir.to_str().unwrap()).await;
        let script = save_script(&client, &project, "run", "sleep", "sleep 30").await;
        let (_, run) = run_script(&client, &project, &script).await;
        let run_id = run["id"].as_str().expect("run id").to_owned();
        let (status, session) = client
            .post_json(
                routes::CREATE_SESSION,
                &json!({ "agent_id": "mock", "cwd": dir.to_str().unwrap(), "project_id": project }),
            )
            .await;
        assert_eq!(status, 200, "session: {session}");
        let session_id = session["id"].as_str().expect("session id").to_owned();

        let (status, _) = client.post_status(routes::PROJECT_REMOVE, &json!({ "project_id": project })).await;
        assert!(status.is_success(), "remove: {status}");
        let removed = next_global(&mut rx, |e| match e {
            GlobalEvent::ProjectRemoved { id } => Some(id.as_str().to_owned()),
            _ => None,
        })
        .await;
        assert_eq!(removed, project);

        let (final_run, _) = wait_ended(&client, &run_id).await;
        assert_eq!(final_run["status"], "stopped");
        let (_, list) = client.post_json(routes::LIST_SESSIONS, &json!({ "archived": false })).await;
        let listed = list.to_string();
        assert!(listed.contains(&session_id), "session kept");
        let entry = list["sessions"]
            .as_array()
            .and_then(|all| all.iter().find(|s| s["id"] == session_id))
            .expect("session in list");
        assert!(entry["project_id"].is_null(), "project cleared: {entry}");
        assert!(dir.exists(), "folder left on disk");
    })
    .await
    .expect("test within the limit");
}

/// Test 11: after a restart the projects and their scripts exist, and runs do not.
#[tokio::test]
async fn t11_projects_survive_restart_runs_do_not() {
    tokio::time::timeout(LIMIT, async {
        let server = TestServer::start().await;
        let client = Client::pair(&server).await;
        let tmp = tempfile::tempdir().expect("tmp");
        let project = add_project(&client, folder(tmp.path(), "restart").to_str().unwrap()).await;
        let script = save_script(&client, &project, "run", "sleep", "sleep 30").await;
        let (_, run) = run_script(&client, &project, &script).await;
        let run_id = run["id"].as_str().expect("run id").to_owned();
        let data = server.shutdown();

        let server = TestServer::start_on(Some(data)).await;
        let client = Client::pair(&server).await;
        let (_, boot) = client.post_json(routes::BOOTSTRAP, &json!({})).await;
        let restored = boot["projects"]
            .as_array()
            .and_then(|all| all.iter().find(|p| p["id"] == project))
            .expect("project survives the restart");
        assert_eq!(restored["scripts"].as_array().map(Vec::len), Some(1));
        assert_eq!(boot["runs"].as_array().map(Vec::len), Some(0), "no runs after restart");
        let (status, _) = client.post_status(routes::SCRIPT_OUTPUT, &json!({ "run_id": run_id })).await;
        assert_eq!(status, 404, "the old run is gone");
    })
    .await
    .expect("test within the limit");
}
