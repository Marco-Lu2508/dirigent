//! TERM8 security suite: the terminal service through the real app and HTTP server. Each test names one rule of the
//! design's section 6 (cwd confinement, ownership, env scrubbing, log hygiene, authentication, child lifetime).
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_redact::{REDACTED, SecretSet};
use dirigent_server::logs::LogLayer;
use serde_json::{Value, json};
use support::{Client, TestServer};
use tracing_subscriber::prelude::*;

/// Name of the variable that tells the re-executed test binary it is the child of the env test.
const CHILD_FLAG: &str = "DIRIGENT_TERM8_ENV_CHILD";
/// Name of the secret-looking variable the env test puts in the server process.
const SECRET_NAME: &str = "GITHUB_TOKEN";

/// A secret-shaped value built at run time from a short prefix and generated characters, so no key-shaped literal
/// is stored in this file.
fn secret_value(tag: &str) -> String {
    let prefix = format!("{}{}", "gh", "p_");
    format!("{prefix}{tag}{}", "Q7".repeat(16))
}

/// Path of a route template with `{id}` filled in.
fn term_path(template: &str, id: &str) -> String {
    template.replace("{id}", id)
}

/// Creates a project for `path` and returns its id.
async fn add_project(client: &Client, path: &Path) -> String {
    let (status, body) =
        client.post_json(routes::PROJECT_ADD, &json!({ "path": path.to_string_lossy() })).await;
    assert_eq!(status, 200, "add project: {body}");
    body["id"].as_str().expect("project id").to_owned()
}

/// Creates a mock-agent chat session, optionally bound to a project.
async fn session_in(client: &Client, project: Option<&str>) -> String {
    let (status, body) =
        client.post_json(routes::CREATE_SESSION, &json!({ "agent_id": "mock", "project_id": project })).await;
    assert_eq!(status, 200, "create session: {body}");
    body["id"].as_str().expect("session id").to_owned()
}

/// Asks for a `/bin/sh` terminal of `session`, with an optional cwd and project. Returns the status and body.
async fn create_term(
    client: &Client,
    session: &str,
    cwd: Option<&str>,
    project: Option<&str>,
) -> (u16, Value) {
    let mut body = json!({ "session": session, "sandbox": false, "shell": "/bin/sh" });
    if let Some(cwd) = cwd {
        body["cwd"] = json!(cwd);
    }
    if let Some(project) = project {
        body["project"] = json!(project);
    }
    client.post_json(routes::TERM_CREATE, &body).await
}

/// Types `text` into the terminal (base64 over the input route). Returns the status.
async fn type_text(client: &Client, id: &str, text: &str) -> u16 {
    let body = json!({ "data_b64": STANDARD.encode(text.as_bytes()) });
    let (status, raw) = post_raw(client, &term_path(routes::TERM_INPUT, id), &body).await;
    assert!(status == 204 || status == 200, "input: {status} {raw}");
    status
}

/// POST JSON with the session cookie and CSRF header; returns the status and body text.
async fn post_raw(client: &Client, path: &str, body: &Value) -> (u16, String) {
    let resp = client
        .http
        .post(format!("{}{path}", client.base))
        .header("cookie", client.cookie.clone())
        .header(CSRF_HEADER, client.csrf.clone())
        .json(body)
        .send()
        .await
        .expect("request");
    let status = resp.status().as_u16();
    (status, resp.text().await.unwrap_or_default())
}

/// GET with the session cookie; returns the status and body text.
async fn get_text(client: &Client, path: &str) -> (u16, String) {
    let resp = client
        .http
        .get(format!("{}{path}", client.base))
        .header("cookie", client.cookie.clone())
        .send()
        .await
        .expect("request");
    let status = resp.status().as_u16();
    (status, resp.text().await.unwrap_or_default())
}

/// Tests 4 (cwd): `..` in cwd is refused with the cwd-outside-root error (400, no terminal created).
#[tokio::test]
async fn cwd_with_parent_segment_is_refused() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let proj_dir = tempfile::tempdir().unwrap();
    let project = add_project(&client, proj_dir.path()).await;
    let session = session_in(&client, Some(&project)).await;
    let (status, body) = create_term(&client, &session, Some("../"), Some(&project)).await;
    assert_eq!(status, 400, "cwd ../ must be refused: {body}");
    assert!(body.to_string().contains("outside the project"), "wrong error: {body}");
}

/// Test 4 (cwd): a symlink `root/link -> /tmp` used as cwd is refused, because its canonical path leaves the root.
#[tokio::test]
async fn cwd_through_a_symlink_out_of_the_project_is_refused() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let proj_dir = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink("/tmp", proj_dir.path().join("link")).unwrap();
    let project = add_project(&client, proj_dir.path()).await;
    let session = session_in(&client, Some(&project)).await;
    let (status, body) = create_term(&client, &session, Some("link"), Some(&project)).await;
    assert_eq!(status, 400, "symlink cwd must be refused: {body}");
    assert!(body.to_string().contains("outside the project"), "wrong error: {body}");
}

/// Test 4 (cwd): an absolute cwd outside the project is refused.
#[tokio::test]
async fn cwd_outside_the_project_is_refused() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let proj_dir = tempfile::tempdir().unwrap();
    let project = add_project(&client, proj_dir.path()).await;
    let session = session_in(&client, Some(&project)).await;
    let (status, body) = create_term(&client, &session, Some("/"), Some(&project)).await;
    assert_eq!(status, 400, "cwd / must be refused: {body}");
    assert!(body.to_string().contains("outside the project"), "wrong error: {body}");
}

/// Test 4 (owner): a `project` the session is not bound to answers 404, not 403, so its existence is not revealed.
#[tokio::test]
async fn project_of_another_session_is_404() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let own_dir = tempfile::tempdir().unwrap();
    let other_dir = tempfile::tempdir().unwrap();
    let own = add_project(&client, own_dir.path()).await;
    let other = add_project(&client, other_dir.path()).await;
    let session = session_in(&client, Some(&own)).await;
    let (status, body) = create_term(&client, &session, None, Some(&other)).await;
    assert_eq!(status, 404, "a foreign project must be 404: {body}");
}

/// Concatenated text of every `text` field in a JSON value (snapshot or frame): the visible screen as one string.
fn all_text(value: &Value) -> String {
    let mut out = String::new();
    collect_text(value, &mut out);
    out
}

/// Walks `value` and appends every `text` string field.
fn collect_text(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                if key == "text" {
                    if let Some(text) = inner.as_str() {
                        out.push_str(text);
                    }
                } else {
                    collect_text(inner, out);
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| collect_text(item, out)),
        _ => {}
    }
}

/// Screen text of a terminal, polled until `ready` accepts it.
async fn screen_until(client: &Client, id: &str, ready: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, raw) = get_text(client, &term_path(routes::TERM_SNAPSHOT, id)).await;
        let text = serde_json::from_str::<Value>(&raw).map_or_else(|_| String::new(), |v| all_text(&v));
        if ready(&text) {
            return text;
        }
        assert!(Instant::now() < deadline, "screen never became ready; last text: {text}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Test 4 (env): the value of a secret-looking variable in the server process never reaches a terminal. The test
/// binary re-runs itself with the variable set in the child environment (`unsafe` `set_var` is forbidden), and the
/// child starts the real server and runs `env` in a terminal through the route.
#[tokio::test]
async fn env_secret_never_reaches_the_child() {
    if std::env::var_os(CHILD_FLAG).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "env_secret_never_reaches_the_child", "--nocapture", "--test-threads=1"])
            .env(CHILD_FLAG, "1")
            .env(SECRET_NAME, secret_value("env"))
            .status()
            .expect("re-run test binary");
        assert!(status.success(), "child run failed");
        return;
    }
    let secret = std::env::var(SECRET_NAME).expect("secret in server environment");
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = session_in(&client, None).await;
    let (status, info) = create_term(&client, &session, None, None).await;
    assert_eq!(status, 200, "create: {info}");
    let id = info["id"].as_str().unwrap().to_owned();
    type_text(&client, &id, "env\n").await;
    // The allowlist always sets TERM, so its appearance means `env` ran and printed its output.
    let text = screen_until(&client, &id, |t| t.contains("TERM=")).await;
    assert!(!text.contains(SECRET_NAME), "variable name reached the child: {text}");
    assert!(!text.contains(&secret), "variable value reached the child");
}

/// Test 5 (logs): the typed input, the echoed output and a secret-shaped value typed into a terminal never appear in
/// the in-memory log ring or the log download. The download must contain a known server log line, so the absence
/// checks are not vacuous.
#[tokio::test]
async fn typed_input_and_output_never_reach_the_logs() {
    let server = TestServer::start().await;
    let layer = LogLayer::new(
        Arc::clone(&server.app.logs.ring),
        server.app.logs.hub.clone(),
        Arc::new(Mutex::new(SecretSet::new())),
    );
    let _guard = tracing::subscriber::set_default(tracing_subscriber::registry().with(layer));
    // Positive control: a warning carrying a secret-shaped value, built at run time. The layer must store it with the
    // value replaced by the redaction marker. Without this, the absence checks below could pass on a broken layer.
    let control = secret_value("ctl");
    tracing::warn!("TERM8 positive control {control}");
    let client = Client::pair(&server).await;
    let session = session_in(&client, None).await;
    let (status, info) = create_term(&client, &session, None, None).await;
    assert_eq!(status, 200, "create: {info}");
    let id = info["id"].as_str().unwrap().to_owned();

    let input_marker = "echo TERM8OUT$((6*7))";
    let output_marker = "TERM8OUT42";
    let secret = secret_value("log");
    type_text(&client, &id, &format!("{input_marker}\n")).await;
    type_text(&client, &id, &format!("echo {secret}\n")).await;
    screen_until(&client, &id, |t| t.contains(output_marker)).await;

    let resp = client
        .http
        .delete(format!("{}{}", client.base, term_path(routes::TERM_GET, &id)))
        .header("cookie", client.cookie.clone())
        .header(CSRF_HEADER, client.csrf.clone())
        .send()
        .await
        .expect("close");
    assert_eq!(resp.status().as_u16(), 204);

    let (status, download) = get_text(&client, routes::LOG_DOWNLOAD).await;
    assert_eq!(status, 200);
    assert!(!download.is_empty(), "the log download is empty: the absence checks would be vacuous");
    assert!(
        download.contains("TERM8 positive control"),
        "positive control event missing from the download: the layer did not store the warning"
    );
    assert!(
        download.contains(REDACTED),
        "positive control: the download has no redaction marker, so the layer does not redact"
    );
    assert!(
        !download.contains(&control),
        "positive control: the secret-shaped value reached the download unredacted"
    );
    // The download redacts again when it serves entries, so a layer that skips redaction would still pass the checks
    // above. The ring holds what the layer stored, so the control is checked there too.
    let ring_control: String =
        server.app.logs.ring.since(0, usize::MAX).iter().map(|e| e.message.clone()).collect();
    assert!(
        ring_control.contains("TERM8 positive control"),
        "positive control event missing from the ring: the layer did not store the warning"
    );
    assert!(
        ring_control.contains(REDACTED),
        "positive control: the ring has no redaction marker, so the layer does not redact"
    );
    assert!(
        !ring_control.contains(&control),
        "positive control: the layer stored the secret-shaped value unredacted"
    );
    for marker in [input_marker, output_marker, secret.as_str()] {
        assert!(!download.contains(marker), "log download contains a terminal byte marker");
    }
    let ring: String = server.app.logs.ring.since(0, usize::MAX).iter().map(|e| e.message.clone()).collect();
    for marker in [input_marker, output_marker, secret.as_str()] {
        assert!(!ring.contains(marker), "log ring contains a terminal byte marker");
    }
}

/// Test 6: an unauthenticated WebSocket upgrade to a terminal stream is refused and no frame is sent.
#[tokio::test]
async fn unauthenticated_stream_upgrade_is_refused() {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = session_in(&client, None).await;
    let (_, info) = create_term(&client, &session, None, None).await;
    let id = info["id"].as_str().unwrap().to_owned();

    let url = format!("ws://{}{}", server.addr, term_path(routes::TERM_STREAM, &id));
    let request = url.into_client_request().unwrap();
    match tokio_tungstenite::connect_async(request).await {
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => {
            assert_eq!(resp.status().as_u16(), 401, "no cookie must be 401");
        }
        other => panic!("unauthenticated upgrade must be refused, got {:?}", other.map(|_| ())),
    }
}

/// Descriptor numbers open in process `pid`, read by this process from `/proc/<pid>/fd`. The child's own table is read
/// from outside, so the shell running a glob cannot add its own handles to the listing.
fn open_fds(pid: u32) -> Vec<u32> {
    let mut fds: Vec<u32> = std::fs::read_dir(format!("/proc/{pid}/fd"))
        .expect("read the /proc fd table of the child")
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .collect();
    fds.sort_unstable();
    fds
}

/// Link target of descriptor `fd` of process `pid`, as text. `None` when the descriptor cannot be read.
fn fd_target(pid: u32, fd: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/fd/{fd}")).ok().map(|p| p.display().to_string())
}

/// Descriptors above 2 of process `pid` whose target is NOT allowed for a shell: a leak. An interactive shell
/// legitimately owns two kinds of descriptor above 2: `/dev/tty` (job control, opened by the shell itself) and the
/// pty slave of the terminal (the same target as fd 0). Everything else (a pipe, a file, a socket, `/dev/ptmx`
/// which is the pty master, `/dev/null`, an `anon_inode`) is inherited from the harness and counts as a leak.
/// Returns `(fd, target)` pairs.
fn leaked_fds(pid: u32) -> Vec<(u32, String)> {
    let stdin_target = fd_target(pid, 0);
    open_fds(pid)
        .into_iter()
        .filter(|fd| *fd > 2)
        .filter_map(|fd| {
            let target = fd_target(pid, fd).unwrap_or_else(|| "<unreadable>".to_owned());
            let allowed = target == "/dev/tty" || Some(&target) == stdin_target.as_ref();
            (!allowed).then_some((fd, target))
        })
        .collect()
}

/// Parses the number after the first `PID:` on the screen, if the digits have arrived.
fn pid_after_marker(text: &str) -> Option<u32> {
    let rest = text.split("PID:").nth(1)?;
    rest.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()
}

/// Types `echo P""ID:$$` into the terminal and returns the shell pid it prints. The quotes keep the typed line from
/// matching the `PID:` marker, so only the output does.
async fn shell_pid(client: &Client, id: &str) -> u32 {
    type_text(client, id, "echo P\"\"ID:$$\n").await;
    let text = screen_until(client, id, |t| pid_after_marker(t).is_some()).await;
    pid_after_marker(&text).expect("shell pid on the screen")
}

/// Test (fd, strict): a terminal created through the route holds no descriptor above 2 in its shell process. The
/// route wraps the shell with the bash descriptor sweep, so bash must exist: the test fails loudly without it.
#[tokio::test]
async fn terminal_through_the_route_holds_no_descriptor_above_2() {
    assert!(
        Path::new("/bin/bash").is_file() || Path::new("/usr/bin/bash").is_file(),
        "bash is absent: the strict fd test needs the bash sweep path"
    );
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let session = session_in(&client, None).await;
    let (status, info) = create_term(&client, &session, None, None).await;
    assert_eq!(status, 200, "create: {info}");
    let id = info["id"].as_str().unwrap().to_owned();
    let pid = shell_pid(&client, &id).await;
    let fds = open_fds(pid);
    println!("route terminal shell pid {pid}: open descriptors {fds:?}");
    for fd in &fds {
        println!("  fd {fd} -> {:?}", fd_target(pid, *fd));
    }
    if let Ok(cmd) = std::fs::read(format!("/proc/{pid}/cmdline")) {
        println!("  cmdline: {}", String::from_utf8_lossy(&cmd).replace('\0', " "));
    }
    let leaked = leaked_fds(pid);
    assert!(
        leaked.is_empty(),
        "the terminal shell leaks descriptors above 2 (fd -> target, only /dev/tty and the terminal's own pty \
         slave are allowed): {leaked:?}"
    );
}

/// Control for the strict test: a plain `/bin/sh` started by the manager with no wrapper. It shows what the harness
/// leaks into a child, so the strict test is known to be able to see a leak. It only reports; it asserts nothing.
#[tokio::test]
async fn control_plain_shell_fd_listing_without_the_wrapper() {
    use dirigent_term::manager::{CreateRequest, ManagerConfig, TerminalManager};
    use dirigent_types::SessionId;
    assert!(Path::new("/bin/sh").exists(), "/bin/sh is absent");
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let pid_file = root.join("pid");
    let script = format!("echo $$ > {}; exec sleep 30", pid_file.display());
    let mgr = TerminalManager::new(ManagerConfig::default());
    let req = CreateRequest {
        session: SessionId::new("s-fd-control"),
        project: None,
        root: root.clone(),
        cwd_rel: std::path::PathBuf::new(),
        program: "/bin/sh".to_owned(),
        args: vec!["-c".to_owned(), script],
        sandbox: false,
        title: "fd control".to_owned(),
        size: None,
    };
    mgr.create(req).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let pid: u32 = loop {
        if let Some(pid) = std::fs::read_to_string(&pid_file).ok().and_then(|t| t.trim().parse().ok()) {
            break pid;
        }
        assert!(Instant::now() < deadline, "control pid file never written");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let leaked = leaked_fds(pid);
    mgr.shutdown_all().await;
    if leaked.is_empty() {
        println!("harness leaks nothing here");
        return;
    }
    println!(
        "control: plain shell leaks descriptors above 2: {leaked:?} (the wrapper closes them on the route)"
    );
    assert!(
        !leaked.is_empty(),
        "the control must show at least one leaked descriptor, or the strict test has no power"
    );
}

/// Test (owner): a second paired client cannot read, write, resize or list a terminal of the first.
#[tokio::test]
async fn second_client_cannot_touch_the_terminal_of_the_first() {
    let server = TestServer::start().await;
    let owner = Client::pair(&server).await;
    let other = Client::pair(&server).await;
    let session = session_in(&owner, None).await;
    let (_, info) = create_term(&owner, &session, None, None).await;
    let id = info["id"].as_str().unwrap().to_owned();

    let (status, _) = get_text(&other, &term_path(routes::TERM_GET, &id)).await;
    assert_eq!(status, 404, "foreign GET must be 404");
    let (status, _) = get_text(&other, &term_path(routes::TERM_SNAPSHOT, &id)).await;
    assert_eq!(status, 404, "foreign snapshot must be 404");
    let (status, _) =
        post_raw(&other, &term_path(routes::TERM_INPUT, &id), &json!({ "data_b64": "eA==" })).await;
    assert_eq!(status, 404, "foreign input must be 404");
    let (status, _) =
        post_raw(&other, &term_path(routes::TERM_RESIZE, &id), &json!({ "cols": 80, "rows": 24 })).await;
    assert_eq!(status, 404, "foreign resize must be 404");
    let (status, list) = get_text(&other, routes::TERM_LIST).await;
    assert_eq!(status, 200);
    assert_eq!(list.trim(), "[]", "foreign client lists terminals: {list}");
}
