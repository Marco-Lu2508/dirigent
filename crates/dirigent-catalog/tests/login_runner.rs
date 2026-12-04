//! Acceptance tests of the login runner (CAT-9 tests 1-10 and the cases around them), with shell scripts only: no
//! network, no real agent.
//! The end-to-end run of the fake agent's `--login` is CAT-15 test 2.
#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use dirigent_catalog::login::{LoginEvent, OutputFilter};
use dirigent_catalog::{
    LoginCommand, LoginError, LoginHandle, LoginLimits, LoginRunner, find_urls, strip_ansi,
};
use tokio::sync::mpsc;

const WAIT: Duration = Duration::from_secs(10);

/// A command that runs `body` as a shell script in `dir`.
fn script(dir: &Path, id: &str, body: &str) -> LoginCommand {
    let path = dir.join(format!("{id}.sh"));
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    LoginCommand {
        login_id: id.into(),
        program: "/bin/sh".into(),
        args: vec![path.display().to_string()],
        env: Vec::new(),
        cwd: dir.to_path_buf(),
    }
}

async fn run(cmd: LoginCommand, limits: LoginLimits) -> (LoginHandle, mpsc::Receiver<LoginEvent>) {
    let (tx, rx) = mpsc::channel(256);
    (LoginRunner::new(limits).start(cmd, tx).await.unwrap(), rx)
}

async fn next(rx: &mut mpsc::Receiver<LoginEvent>) -> LoginEvent {
    tokio::time::timeout(WAIT, rx.recv()).await.expect("no event in time").expect("events channel closed")
}

/// Reads events up to and including the first one that satisfies `done`.
async fn until(rx: &mut mpsc::Receiver<LoginEvent>, done: impl Fn(&LoginEvent) -> bool) -> Vec<LoginEvent> {
    let mut all = Vec::new();
    loop {
        let event = next(rx).await;
        let last = done(&event);
        all.push(event);
        if last {
            return all;
        }
    }
}

fn finished(event: &LoginEvent) -> bool {
    matches!(event, LoginEvent::Finished { .. })
}

fn says(text: &'static str) -> impl Fn(&LoginEvent) -> bool {
    move |event| matches!(event, LoginEvent::Output { text: t, .. } if t.contains(text))
}

fn output(events: &[LoginEvent]) -> String {
    events
        .iter()
        .filter_map(|e| if let LoginEvent::Output { text, .. } = e { Some(text.as_str()) } else { None })
        .collect()
}

fn ending(events: &[LoginEvent]) -> (bool, String) {
    match events.last() {
        Some(LoginEvent::Finished { ok, message, .. }) => (*ok, message.clone()),
        other => panic!("the events do not end with Finished: {other:?}"),
    }
}

/// Alive means running; a zombie that init has not collected yet counts as gone.
fn alive(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => !stat.rsplit(')').next().unwrap_or("").trim_start().starts_with('Z'),
        Err(_) if Path::new("/proc/self").exists() => false,
        Err(_) => Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success()),
    }
}

/// How long a process that got SIGKILL may take to disappear. The signal is already delivered when the tests look, so
/// this only bounds a hang: a process stuck in the kernel (state `D`, waiting for the disk) dies when that returns.
const KILL_SETTLES: Duration = Duration::from_secs(30);

/// What `/proc` says about a process that should be gone, for the failure message.
fn proc_state(pid: u32) -> String {
    std::fs::read_to_string(format!("/proc/{pid}/status")).map_or_else(
        |e| format!("no status: {e}"),
        |t| {
            t.lines()
                .filter(|l| ["State", "PPid", "NSpgid"].iter().any(|k| l.starts_with(k)))
                .collect::<Vec<_>>()
                .join("; ")
        },
    )
}

/// The process whose pid the script wrote to `dir/name` is gone within [`KILL_SETTLES`].
async fn assert_gone(dir: &Path, name: &str) {
    let pid: u32 = std::fs::read_to_string(dir.join(name)).unwrap().trim().parse().unwrap();
    let end = Instant::now() + KILL_SETTLES;
    while Instant::now() < end {
        if !alive(pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{name}: process {pid} is still alive: {}", proc_state(pid));
}

/// Table of (raw terminal text, what a person reads). Test 1 runs it whole and one byte at a time.
const STRIP_TABLE: [(&str, &str); 24] = [
    ("plain text", "plain text"),
    ("\x1b[31mred\x1b[0m", "red"),
    ("\x1b[1;38;5;208morange\x1b[0m!", "orange!"),
    ("\x1b[38;2;10;20;30mtrue colour\x1b[39m", "true colour"),
    ("\x1b]0;my title\x07prompt$ ", "prompt$ "),
    ("\x1b]2;title\x1b\\text", "text"),
    ("\x1b]8;;https://example.test/a\x1b\\click\x1b]8;;\x1b\\", "click"),
    ("a\x1b[2Ab\x1b[3Cc\x1b[10;5Hd", "abcd"),
    ("abc\x1b[Kdef", "abcdef"),
    ("one\r\ntwo\r\n", "one\ntwo\n"),
    ("10%\r100%\ndone", "100%\ndone"),
    ("\r\x1b[2K⠋ working\r\x1b[2K⠙ working\r\x1b[2Kdone\n", "done\n"),
    ("\x1b[2K\x1b[1Gnew\n", "new\n"),
    ("ab\x08c", "ac"),
    ("\x1bPq#0;2\x1b\\after", "after"),
    ("\x1b_Gi=1;data\x07done", "done"),
    ("\x1b(Btext\x1b)0", "text"),
    ("\x1b7a\x1b8\x1b=b", "ab"),
    ("\x1b[?2004h\x1b[?25lready\x1b[?25h", "ready"),
    ("text\x1b[31", "text"),
    ("a\x1b]0;unfinished title", "a"),
    ("tab\there\x07\x00!", "tab\there!"),
    ("héllo → ✓ 日本語 \x1b[1mbold\x1b[0m", "héllo → ✓ 日本語 bold"),
    ("", ""),
];

/// Test 1: 20 or more inputs: colours, titles, cursor moves, carriage returns. Splitting the bytes anywhere,
/// even inside an escape sequence or a character, changes nothing.
#[test]
fn t01_strip_ansi_table() {
    for (input, want) in STRIP_TABLE {
        assert_eq!(strip_ansi(input), want, "whole input {input:?}");
        let mut filter = OutputFilter::new();
        let mut got = String::new();
        for byte in input.as_bytes() {
            got.push_str(&filter.feed(&[*byte]).text);
        }
        got.push_str(&filter.finish().text);
        assert_eq!(got, want, "byte by byte {input:?}");
    }
}

/// Test 2: URLs in sentences, trailing punctuation, brackets, two URLs, and no false positives.
#[test]
fn t02_find_urls() {
    const CASES: [(&str, &[&str]); 13] = [
        ("Open https://x.test/login?code=ABC123 in your browser.", &["https://x.test/login?code=ABC123"]),
        ("Go to https://x.test/a.", &["https://x.test/a"]),
        ("Try (https://x.test/b), or <https://x.test/c>;", &["https://x.test/b", "https://x.test/c"]),
        (
            "\"https://x.test/q?a=1&b=2\" and 'http://127.0.0.1:80/cb'!",
            &["https://x.test/q?a=1&b=2", "http://127.0.0.1:80/cb"],
        ),
        (
            "https://en.wikipedia.org/wiki/Rust_(language) is long",
            &["https://en.wikipedia.org/wiki/Rust_(language)"],
        ),
        ("[docs](https://x.test/docs)", &["https://x.test/docs"]),
        ("a https://one.test/x b https://two.test/y", &["https://one.test/x", "https://two.test/y"]),
        (
            "HTTPS://UPPER.test/P and https://[::1]:8080/cb",
            &["HTTPS://UPPER.test/P", "https://[::1]:8080/cb"],
        ),
        ("no links here, only the word https, and ftp://x.test/f", &[]),
        ("http:// alone, https:/// empty, xhttps://glued.test", &[]),
        ("see x.test/path and www.x.test", &[]),
        ("mailto:me@x.test file:///etc/passwd", &[]),
        ("", &[]),
    ];
    for (text, want) in CASES {
        assert_eq!(find_urls(text), want, "text {text:?}");
    }
}

/// Test 3: a script prints a link, asks for a code and accepts only `ABC`. Events: the line, its link, the prompt
/// (which has no newline), then the answer and `Finished{ok:true}` after `send_line("ABC")`.
#[tokio::test]
async fn t03_link_prompt_input_and_success() {
    let dir = tempfile::tempdir().unwrap();
    let body = r#"echo "Open https://example.test/login?code=ABC123 to sign in."
printf 'Enter the code: '
read -r code
if [ "$code" = ABC ]; then echo ok; exit 0; fi
echo wrong; exit 1"#;
    let (handle, mut rx) = run(script(dir.path(), "t3", body), LoginLimits::default()).await;
    let LoginEvent::Output { text, .. } = next(&mut rx).await else {
        panic!("the first event is not output")
    };
    assert!(text.contains("Open https://example.test/login?code=ABC123 to sign in."), "{text:?}");
    let url = "https://example.test/login?code=ABC123";
    assert_eq!(next(&mut rx).await, LoginEvent::Link { login_id: "t3".into(), url: url.into() });
    assert_eq!(
        next(&mut rx).await,
        LoginEvent::Output { login_id: "t3".into(), text: "Enter the code: ".into() }
    );
    assert!(handle.status().running && handle.status().output.ends_with("Enter the code: "));
    handle.send_line("ABC").await.unwrap();
    let rest = until(&mut rx, finished).await;
    assert_eq!(output(&rest), "ok\n");
    assert!(ending(&rest).0);
    assert!(handle.wait().await);
    assert_eq!(handle.status().ok, Some(true));
    handle.cancel().await; // after the end it does nothing
}

/// Test 4: a wrong code ends with `Finished{ok:false}` and the exit code in the message.
#[tokio::test]
async fn t04_wrong_code_fails_with_the_exit_code() {
    let dir = tempfile::tempdir().unwrap();
    let body = "printf 'Code: '\nread -r code\n[ \"$code\" = ABC ] && exit 0\nexit 3";
    let (handle, mut rx) = run(script(dir.path(), "t4", body), LoginLimits::default()).await;
    until(&mut rx, says("Code:")).await;
    handle.send_line("WRONG").await.unwrap();
    let (ok, message) = ending(&until(&mut rx, finished).await);
    assert!(!ok && message.contains("exit code 3"), "{message}");
    assert!(!handle.wait().await);
}

/// Test 5: cancel kills the shell and its `sleep 60` child within a second. The scripts of tests 5, 6, 12 and 14 ignore
/// SIGHUP (and so do their children), so that the hang-up from closing the terminal cannot be what removes a child.
#[tokio::test]
async fn t05_cancel_kills_the_process_group() {
    let dir = tempfile::tempdir().unwrap();
    let body = "trap '' HUP\necho $$ > shell.pid\nsleep 60 &\necho $! > sleep.pid\necho started\nwait";
    let (handle, mut rx) = run(script(dir.path(), "t5", body), LoginLimits::default()).await;
    until(&mut rx, says("started")).await;
    let begin = Instant::now();
    handle.cancel().await;
    assert!(!handle.wait().await);
    assert!(begin.elapsed() < Duration::from_secs(1), "cancel took {:?}", begin.elapsed());
    assert_eq!(ending(&until(&mut rx, finished).await), (false, "cancelled".to_owned()));
    assert_gone(dir.path(), "shell.pid").await;
    assert_gone(dir.path(), "sleep.pid").await;
}

/// Test 6: a 2 s limit ends the run with "timed out" and leaves no process. The script says `started` once both pid
/// files are written, and the test reads them only after that: a shorter limit could end the run before a loaded
/// machine had even started the script.
#[tokio::test]
async fn t06_timeout_ends_the_run_and_leaves_no_process() {
    let dir = tempfile::tempdir().unwrap();
    let body = "trap '' HUP\necho $$ > shell.pid\nsleep 60 &\necho $! > sleep.pid\necho started\nwait";
    let limits = LoginLimits { timeout: Duration::from_secs(2), ..LoginLimits::default() };
    let (handle, mut rx) = run(script(dir.path(), "t6", body), limits).await;
    let mut seen = until(&mut rx, says("started")).await;
    assert!(!tokio::time::timeout(WAIT, handle.wait()).await.expect("the time limit did not end the run"));
    seen.extend(until(&mut rx, finished).await);
    let (ok, message) = ending(&seen);
    assert!(!ok && message.starts_with("timed out"), "{message}");
    assert_gone(dir.path(), "shell.pid").await;
    assert_gone(dir.path(), "sleep.pid").await;
}

/// The names the shell itself adds to the environment of what it runs, and the `TERM` that the runner sets.
const SHELL_OWN: [&str; 5] = ["PWD", "OLDPWD", "SHLVL", "_", "TERM"];
/// The variables of the server that a program may see.
const KEPT: &str =
    "PATH HOME LANG HTTP_PROXY HTTPS_PROXY ALL_PROXY NO_PROXY http_proxy https_proxy all_proxy no_proxy";

/// Test 7: a secret variable of the test process is invisible to the program, and so is every other variable
/// outside the short list; the variables that the command names are visible. A variable cannot be set in-process
/// without unsafe code, so the test first runs itself once more in a child process that has the secret.
#[tokio::test]
async fn t07_environment_is_scrubbed() {
    if std::env::var_os("DIRIGENT_TEST_SECRET").is_none() {
        let me = std::env::current_exe().unwrap();
        let args = ["--exact", "t07_environment_is_scrubbed", "--nocapture"];
        let rerun =
            Command::new(me).args(args).env("DIRIGENT_TEST_SECRET", "hunter2-env-secret").output().unwrap();
        let said =
            format!("{}{}", String::from_utf8_lossy(&rerun.stdout), String::from_utf8_lossy(&rerun.stderr));
        assert!(rerun.status.success() && said.contains("1 passed"), "{said}");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = script(dir.path(), "t7", "env");
    cmd.env = vec![("DIRIGENT_TEST_GIVEN".into(), "visible".into())];
    let (_handle, mut rx) = run(cmd, LoginLimits::default()).await;
    let dump = output(&until(&mut rx, finished).await);
    assert!(dump.contains("DIRIGENT_TEST_GIVEN=visible") && dump.contains("TERM=xterm-256color"), "{dump}");
    assert!(!dump.contains("hunter2-env-secret"), "the secret reached the program:\n{dump}");
    let seen: Vec<&str> =
        dump.lines().filter_map(|line| line.split_once('=')).map(|(name, _)| name).collect();
    let withheld: Vec<String> = std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .filter(|name| !KEPT.split(' ').any(|kept| kept == name) && !SHELL_OWN.contains(&name.as_str()))
        .collect();
    assert!(withheld.iter().any(|name| name == "DIRIGENT_TEST_SECRET"), "{withheld:?}");
    for name in &withheld {
        assert!(!seen.contains(&name.as_str()), "{name} reached the program");
    }
}

/// Test 8: two megabytes of output with a consumer that does not read: the run does not block, the status keeps
/// only the last 64 KiB, and the consumer that comes back finds the end of the output and `Finished`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t08_two_megabytes_do_not_block() {
    let dir = tempfile::tempdir().unwrap();
    let body = "yes 0123456789012345678901234567890123456789012345678 | head -n 41000\necho END-MARKER";
    let (tx, mut rx) = mpsc::channel(2);
    let handle = LoginRunner::default().start(script(dir.path(), "t8", body), tx).await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(60), handle.wait()).await.expect("the program was blocked")
    );
    let status = handle.status();
    assert!(status.output.len() <= 64 * 1024, "{} bytes kept", status.output.len());
    assert!(status.output.trim_end().ends_with("END-MARKER"));
    let events = until(&mut rx, finished).await;
    assert!(output(&events).trim_end().ends_with("END-MARKER"));
    assert!(ending(&events).0);
}

/// The text a test types where a person would paste a key.
const SECRET: &str = "s3cr3t-T0ken-9f2c71";
static LOGS: Mutex<String> = Mutex::new(String::new());

/// Collects every log line of this test process, at every level.
struct Capture;

impl std::io::Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        LOGS.lock().unwrap().push_str(&String::from_utf8_lossy(buf));
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn capture_logs() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(|| Capture)
            .try_init();
    });
}

/// Test 9: the typed text appears in no event, no status and no log line (the terminal does not echo it);
/// control characters are refused before they reach the terminal; after the exit `send_line` says `NotRunning`.
#[tokio::test]
async fn t09_typed_text_is_never_echoed_or_logged() {
    capture_logs();
    let dir = tempfile::tempdir().unwrap();
    let body = "printf 'Paste the key: '\nread -r key\necho \"got ${#key} characters\"";
    let mut cmd = script(dir.path(), "t9", body);
    cmd.env = vec![("DIRIGENT_TEST_API_KEY".into(), "env-secret-77aa".into())];
    assert!(
        !format!("{cmd:?}").contains("env-secret-77aa")
            && format!("{cmd:?}").contains("DIRIGENT_TEST_API_KEY")
    );
    let (handle, mut rx) = run(cmd, LoginLimits::default()).await;
    let mut events = until(&mut rx, says("Paste the key:")).await;
    // Ctrl-C inside the text would signal the program; it is refused, and the program goes on.
    assert!(matches!(handle.send_line("a\x03b").await, Err(LoginError::Refused(_))));
    assert!(matches!(handle.send_line(&"x".repeat(5000)).await, Err(LoginError::Refused(_))));
    handle.send_line(SECRET).await.unwrap();
    events.extend(until(&mut rx, finished).await);
    assert!(output(&events).contains(&format!("got {} characters", SECRET.len())), "{events:?}");
    assert!(!format!("{events:?}").contains(SECRET), "the typed text came back as output");
    assert!(handle.wait().await && !handle.status().output.contains(SECRET));
    assert!(matches!(handle.send_line("late").await, Err(LoginError::NotRunning)));
    let logs = LOGS.lock().unwrap().clone();
    assert!(logs.contains("input forwarded"), "nothing was logged, so this check proves nothing");
    assert!(!logs.contains(SECRET) && !logs.contains("env-secret-77aa"), "a secret reached the log");
}

/// Test 10: the program has a terminal: `tty` prints a device path.
#[tokio::test]
async fn t10_the_program_runs_on_a_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let (_handle, mut rx) = run(script(dir.path(), "t10", "tty"), LoginLimits::default()).await;
    let text = output(&until(&mut rx, finished).await);
    assert!(text.trim().starts_with("/dev/") && !text.contains("not a tty"), "{text:?}");
}

/// Escape sequences and characters cut by the terminal reads, a spinner that rewrites its line, and a hyperlink
/// whose URL is only in the escape sequence.
#[tokio::test]
async fn t11_split_sequences_spinners_and_hyperlinks() {
    let dir = tempfile::tempdir().unwrap();
    let body = r"printf '\033[3'; sleep 0.1; printf '1mred\033[0m \303'; sleep 0.1; printf '\251\n'
printf 'Waiting |\r'; sleep 0.05; printf 'Waiting /\r'; sleep 0.05; printf '\033[2KDone\n'
printf '\033]8;;https://example.test/osc\033\\click here\033]8;;\033\\\n'
echo https://example.test/again; echo https://example.test/again";
    let (_handle, mut rx) = run(script(dir.path(), "t11", body), LoginLimits::default()).await;
    let events = until(&mut rx, finished).await;
    assert_eq!(
        output(&events),
        "red é\nDone\nclick here\nhttps://example.test/again\nhttps://example.test/again\n"
    );
    let links: Vec<&str> = events
        .iter()
        .filter_map(|e| if let LoginEvent::Link { url, .. } = e { Some(url.as_str()) } else { None })
        .collect();
    assert_eq!(links, ["https://example.test/osc", "https://example.test/again"], "each link once");
}

/// What the program leaves behind does not outlive it, and does not hold the run open for its own lifetime.
#[tokio::test]
async fn t12_leftover_children_are_killed_when_the_program_exits() {
    let dir = tempfile::tempdir().unwrap();
    let cmd = script(dir.path(), "t12", "trap '' HUP\nsleep 60 &\necho $! > sleep.pid\necho done");
    let (handle, mut rx) = run(cmd, LoginLimits::default()).await;
    let begin = Instant::now();
    assert!(handle.wait().await);
    assert!(begin.elapsed() < Duration::from_secs(5), "the run waited for the leftover child");
    assert!(output(&until(&mut rx, finished).await).contains("done"));
    assert_gone(dir.path(), "sleep.pid").await;
}

/// A program that cannot be started is an error, not a sign-in that fails later.
#[tokio::test]
async fn t13_a_missing_program_is_a_start_error() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = script(dir.path(), "t13", "true");
    cmd.program = dir.path().join("no-such-program");
    let (tx, _rx) = mpsc::channel(8);
    assert!(matches!(LoginRunner::default().start(cmd, tx).await, Err(LoginError::Spawn(_))));
}

/// The server stops: dropping the runtime drops the supervisor, which kills the whole process group and marks the
/// sign-in as ended, so that no helper process is left behind and nobody waits for it forever.
#[test]
fn t14_dropping_the_runtime_kills_the_process_group() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let handle = runtime.block_on(async {
        let body = "trap '' HUP\necho $$ > shell.pid\nsleep 60 &\necho $! > sleep.pid\necho started\nwait";
        let (handle, mut rx) = run(script(dir.path(), "t14", body), LoginLimits::default()).await;
        until(&mut rx, says("started")).await;
        handle
    });
    drop(runtime);
    let status = handle.status();
    assert!(!status.running && status.ok == Some(false), "{status:?}");
    for name in ["shell.pid", "sleep.pid"] {
        let pid: u32 = std::fs::read_to_string(dir.path().join(name)).unwrap().trim().parse().unwrap();
        let end = Instant::now() + KILL_SETTLES;
        while alive(pid) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!alive(pid), "{name}: process {pid} is still alive: {}", proc_state(pid));
    }
}
