//! The terminal side of a sign-in: the program started as a session leader on a pseudo-terminal with a scrubbed
//! environment, and the supervisor task that reads its output, enforces the limits and kills its whole process group.

use std::os::fd::AsFd;
use std::os::unix::process::ExitStatusExt;
use std::pin::Pin;
use std::process::ExitStatus;
use std::sync::Arc;
use std::time::Duration;

use pty_process::{Command, OwnedReadPty, OwnedWritePty, Size};
use rustix::process::{Pid, Signal};
use rustix::termios::{LocalModes, OptionalActions, tcgetattr, tcsetattr};
use tokio::io::AsyncReadExt;
use tokio::process::Child;
use tokio::sync::mpsc;
use tokio::time::{Instant, Sleep};
use tracing::debug;

use super::ansi::{Cleaned, OutputFilter};
use super::{LoginCommand, LoginError, LoginEvent, LoginLimits, Outbox, Shared, push_tail};

/// Terminal rows and columns. Wide, so that programs do not break a long URL over several lines.
const ROWS: u16 = 50;
const COLS: u16 = 1000;
/// The only variables taken from the server's own environment. Everything else is withheld from the program.
const INHERITED: &str =
    "PATH HOME LANG HTTP_PROXY HTTPS_PROXY ALL_PROXY NO_PROXY http_proxy https_proxy all_proxy no_proxy";
/// A half-written line is shown after this much silence: it is a prompt that waits for input.
const PROMPT_IDLE: Duration = Duration::from_millis(250);
/// How long the terminal is still read after the program ended, for output left in its buffer.
const DRAIN_GRACE: Duration = Duration::from_millis(500);
/// How long a killed program gets to be reaped.
const REAP_GRACE: Duration = Duration::from_secs(2);
/// How long the last events may wait for a consumer that has stopped reading.
const FINAL_DELIVERY: Duration = Duration::from_secs(30);

/// A started program: both halves of its terminal, the process and its process group.
pub(super) struct Spawned {
    pub(super) reader: OwnedReadPty,
    pub(super) writer: OwnedWritePty,
    pub(super) child: Child,
    pub(super) group: Option<Pid>,
}

/// Starts `cmd` on a new pseudo-terminal. The program becomes a session leader, so its group is its own.
pub(super) fn spawn(cmd: &LoginCommand) -> Result<Spawned, LoginError> {
    let fail = |what: &str, err: &dyn std::fmt::Display| LoginError::Spawn(format!("{what}: {err}"));
    let (pty, pts) = pty_process::open().map_err(|e| fail("opening a terminal", &e))?;
    pty.resize(Size::new(ROWS, COLS)).map_err(|e| fail("sizing the terminal", &e))?;
    echo_off(&pty).map_err(|e| fail("configuring the terminal", &e))?;
    let parent =
        std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)));
    let child = Command::new(&cmd.program)
        .args(&cmd.args)
        .env_clear()
        .envs(child_env(&cmd.env, parent))
        .current_dir(&cmd.cwd)
        .kill_on_drop(true)
        .spawn(pts)
        .map_err(|e| fail(&format!("starting {}", cmd.program.display()), &e))?;
    let group = child.id().and_then(|pid| i32::try_from(pid).ok()).and_then(Pid::from_raw);
    let (reader, writer) = pty.into_split();
    Ok(Spawned { reader, writer, child, group })
}

/// The environment of the program: the few variables of the server it needs, `TERM`, then the caller's own.
pub(super) fn child_env(
    given: &[(String, String)],
    parent: impl IntoIterator<Item = (String, String)>,
) -> Vec<(String, String)> {
    let mut env: Vec<_> =
        parent.into_iter().filter(|(name, _)| INHERITED.split(' ').any(|kept| kept == name)).collect();
    env.push(("TERM".to_owned(), "xterm-256color".to_owned()));
    env.extend(given.iter().cloned());
    env
}

/// Switches terminal echo off, so that what is typed (a code, a key) is never written back into the output.
fn echo_off(fd: impl AsFd) -> rustix::io::Result<()> {
    let mut modes = tcgetattr(&fd)?;
    modes.local_modes.remove(LocalModes::ECHO | LocalModes::ECHOE | LocalModes::ECHOK | LocalModes::ECHONL);
    tcsetattr(&fd, OptionalActions::Now, &modes)
}

/// Sends SIGKILL to every process of a group.
fn kill_group(group: Pid) {
    // Group 1 would mean every process, and our own group would end the server: never signal either.
    if group != Pid::INIT && group != rustix::process::getpgrp() {
        let _ = rustix::process::kill_process_group(group, Signal::KILL);
    }
}

/// Cleans up when the supervisor is dropped before it finished (the runtime stops, the task is aborted): the group
/// of a program that is still ours is killed, and the sign-in counts as ended, so that nobody waits for it forever.
struct Cleanup {
    group: Option<Pid>,
    shared: Arc<Shared>,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(group) = self.group.take() {
            kill_group(group);
        }
        self.shared.status.send_if_modified(|status| {
            let was_running = std::mem::replace(&mut status.running, false);
            status.ok.get_or_insert(false);
            was_running
        });
    }
}

/// Why the supervisor stopped the program.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    Cancelled,
    TimedOut,
}

/// Runs a sign-in to its end: reads and cleans the output, answers cancel and the time limit, and reports.
///
/// The status is final before `Finished` is queued, and the terminal is read whatever the consumer of `events`
/// does, so a slow or absent consumer never stalls the program.
pub(super) async fn supervise(
    mut reader: OwnedReadPty,
    mut child: Child,
    group: Option<Pid>,
    shared: Arc<Shared>,
    events: mpsc::Sender<LoginEvent>,
    limits: LoginLimits,
) {
    let mut guard = Cleanup { group, shared: Arc::clone(&shared) };
    let mut filter = OutputFilter::new();
    let mut outbox = Outbox::new(shared.keep);
    let mut buf = vec![0_u8; 16 * 1024];
    let far = Duration::from_hours(24 * 365);
    let timeout = tokio::time::sleep(limits.timeout.min(far));
    let idle = tokio::time::sleep(PROMPT_IDLE);
    let drain = tokio::time::sleep(far);
    tokio::pin!(timeout);
    tokio::pin!(idle);
    tokio::pin!(drain);
    let mut exit: Option<std::io::Result<ExitStatus>> = None;
    let mut stop = None;
    let mut eof = false;
    while !(eof && exit.is_some()) {
        let running = exit.is_none() && stop.is_none();
        tokio::select! {
            read = reader.read(&mut buf), if !eof => match read {
                Ok(n) if n > 0 => {
                    publish(&shared, &mut outbox, filter.feed(&buf[..n]));
                    outbox.flush(&events);
                    idle.as_mut().reset(Instant::now() + PROMPT_IDLE);
                }
                other => {
                    debug!(login = %shared.id, error = ?other.err().map(|e| e.kind()), "terminal closed");
                    eof = true;
                }
            },
            status = child.wait(), if exit.is_none() => {
                exit = Some(status);
                // Anything the program left behind must not outlive it, nor hold the terminal open.
                if let Some(group) = guard.group.take() {
                    kill_group(group);
                }
                drain.as_mut().reset(Instant::now() + DRAIN_GRACE);
            }
            () = &mut idle, if filter.has_partial() => {
                publish(&shared, &mut outbox, filter.flush_partial());
                outbox.flush(&events);
            }
            () = shared.cancel.notified(), if running => {
                stop = Some(Stop::Cancelled);
                end_now(&guard, &mut child, drain.as_mut());
            }
            () = &mut timeout, if running => {
                stop = Some(Stop::TimedOut);
                end_now(&guard, &mut child, drain.as_mut());
            }
            () = &mut drain, if exit.is_some() || stop.is_some() => break,
            res = events.reserve(), if outbox.has_events() => match res {
                Ok(permit) => outbox.send_one(permit),
                Err(_) => outbox.close(),
            },
        }
    }
    publish(&shared, &mut outbox, filter.finish());
    if exit.is_none() {
        if let Some(group) = guard.group.take() {
            kill_group(group);
        }
        let _ = child.start_kill();
        exit = tokio::time::timeout(REAP_GRACE, child.wait()).await.ok();
    }
    let (ok, message) = outcome(stop, exit, limits.timeout);
    debug!(login = %shared.id, ok, %message, "sign-in ended");
    if let Ok(mut writer) = shared.writer.try_lock() {
        writer.take();
    }
    shared.status.send_modify(|status| {
        status.running = false;
        status.ok = Some(ok);
    });
    outbox.push(LoginEvent::Finished { login_id: shared.id.clone(), ok, message });
    let _ = tokio::time::timeout(FINAL_DELIVERY, outbox.deliver_all(&events)).await;
}

/// Kills the program and its group because it was cancelled or ran out of time, and bounds the wait for its exit.
fn end_now(guard: &Cleanup, child: &mut Child, drain: Pin<&mut Sleep>) {
    if let Some(group) = guard.group {
        kill_group(group);
    }
    let _ = child.start_kill();
    drain.reset(Instant::now() + REAP_GRACE);
}

/// Records cleaned text in the status and queues it, and its links, for the consumer.
fn publish(shared: &Shared, outbox: &mut Outbox, cleaned: Cleaned) {
    if !cleaned.text.is_empty() {
        shared.status.send_modify(|status| push_tail(&mut status.output, &cleaned.text, shared.keep));
        outbox.push(LoginEvent::Output { login_id: shared.id.clone(), text: cleaned.text });
    }
    for url in cleaned.links {
        outbox.push(LoginEvent::Link { login_id: shared.id.clone(), url });
    }
}

/// Whether the sign-in succeeded and the final message. Cancel and the time limit fail it, unless the program had
/// ended by itself (an exit code, not our kill) before they took effect: then its own result stands.
fn outcome(stop: Option<Stop>, exit: Option<std::io::Result<ExitStatus>>, limit: Duration) -> (bool, String) {
    let ended_itself = matches!(&exit, Some(Ok(status)) if status.code().is_some());
    match (stop.filter(|_| !ended_itself), exit) {
        (Some(Stop::Cancelled), _) => (false, "cancelled".to_owned()),
        (Some(Stop::TimedOut), _) => (false, format!("timed out after {}", human(limit))),
        (None, Some(Ok(status))) => match (status.code(), status.signal()) {
            (Some(0), _) => (true, "completed (exit code 0)".to_owned()),
            (Some(code), _) => (false, format!("failed (exit code {code})")),
            (None, Some(signal)) => (false, format!("failed (terminated by signal {signal})")),
            (None, None) => (false, "failed".to_owned()),
        },
        (None, Some(Err(err))) => (false, format!("failed ({err})")),
        (None, None) => (false, "failed (the program did not exit)".to_owned()),
    }
}

fn human(limit: Duration) -> String {
    match limit.as_secs() {
        0 => format!("{} ms", limit.as_millis()),
        secs @ 1..=119 => format!("{secs} s"),
        secs => format!("{} min", secs / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::{Stop, child_env, outcome};
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;
    use std::time::Duration;

    fn owned(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    /// A secret in the server's environment never reaches the program; the listed variables and the caller's do.
    #[test]
    fn only_the_listed_variables_of_the_server_reach_the_program() {
        let parent = owned(&[
            ("PATH", "/usr/bin"),
            ("DIRIGENT_TOKEN", "pairing-secret"),
            ("ANTHROPIC_API_KEY", "sk-secret"),
            ("https_proxy", "http://proxy.test:3128"),
            ("TERM", "dumb"),
        ]);
        let given = owned(&[("PATH", "/opt/agent/bin"), ("GEMINI_API_KEY", "given")]);
        let env = child_env(&given, parent);
        let names: Vec<&str> = env.iter().map(|(name, _)| name.as_str()).collect();
        assert!(!names.contains(&"DIRIGENT_TOKEN") && !names.contains(&"ANTHROPIC_API_KEY"), "{names:?}");
        assert!(names.contains(&"https_proxy") && names.contains(&"GEMINI_API_KEY"), "{names:?}");
        // Later entries win when the command is built, so `TERM` is ours and `PATH` is the caller's.
        let last = |name: &str| env.iter().rev().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
        assert_eq!((last("TERM"), last("PATH")), (Some("xterm-256color"), Some("/opt/agent/bin")));
    }

    /// Our own kill never counts as success; a program that ended by itself keeps its result even when a cancel or
    /// the time limit raced with its end.
    #[test]
    fn the_final_result() {
        let exit = |raw| Some(Ok(ExitStatus::from_raw(raw))); // a raw wait status: `code << 8`, or a signal number
        let done = (true, "completed (exit code 0)");
        let cases = [
            (None, exit(0), done),
            (None, exit(3 << 8), (false, "failed (exit code 3)")),
            (None, exit(9), (false, "failed (terminated by signal 9)")),
            (Some(Stop::Cancelled), exit(9), (false, "cancelled")),
            (Some(Stop::TimedOut), exit(9), (false, "timed out after 300 ms")),
            (Some(Stop::TimedOut), None, (false, "timed out after 300 ms")),
            (Some(Stop::Cancelled), exit(0), done),
            (Some(Stop::TimedOut), exit(1 << 8), (false, "failed (exit code 1)")),
            (None, None, (false, "failed (the program did not exit)")),
        ];
        for (stop, status, (ok, message)) in cases {
            assert_eq!(outcome(stop, status, Duration::from_millis(300)), (ok, message.to_owned()));
        }
        assert_eq!(outcome(Some(Stop::TimedOut), None, Duration::from_secs(600)).1, "timed out after 10 min");
    }
}
