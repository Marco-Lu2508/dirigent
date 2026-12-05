//! Commands in a container through the Engine API (ADR 0002): create an exec, start it attached, split the
//! multiplexed output into stdout and stderr pipes, and report and end the program through [`ExecLifecycle`].

use bollard::Docker;
use bollard::container::LogOutput;
use bollard::errors::Error as BollardError;
use bollard::exec::{CreateExecOptions, StartExecOptions, StartExecResults};
use bollard::models::ExecInspectResponse;
use futures::{Stream, StreamExt};
use tokio::io::{AsyncWriteExt, DuplexStream, duplex};
use tokio::sync::watch;

use super::super::SandboxError;
use super::bollard_engine::engine_err;
use super::bollard_exec_lifecycle::ExecLifecycle;
use super::{ExecSpec, ExecStream};

/// Buffer of each output pipe between the engine's stream and the reader of the program's output.
const PIPE_BYTES: usize = 64 * 1024;
/// Environment variable that tags every process of one exec, so that `kill` can find them again.
const MARKER_VAR: &str = "DIRIGENT_EXEC";
/// Shell script of the kill helper: `sh -c SCRIPT sh <NAME=value> <signal>` signals every process whose environment
/// holds the marker line (the program and its children; the helper itself does not carry the marker).
const KILL_SCRIPT: &str = "for p in /proc/[0-9]*; do if tr '\\0' '\\n' <\"$p/environ\" 2>/dev/null | grep -qxF \"$1\"; \
                           then kill -s \"$2\" \"${p#/proc/}\" 2>/dev/null; fi; done";

/// Which pipe a chunk of the engine's output belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Channel {
    Stdout,
    Stderr,
    Ignore,
}

/// Maps a chunk of the multiplexed stream to a pipe. `Console` is the raw remainder at the end of a stream.
pub(super) fn channel_of(chunk: &LogOutput) -> Channel {
    match chunk {
        LogOutput::StdOut { .. } | LogOutput::Console { .. } => Channel::Stdout,
        LogOutput::StdErr { .. } => Channel::Stderr,
        LogOutput::StdIn { .. } => Channel::Ignore,
    }
}

/// The exec request of `spec`: stdin, stdout and stderr attached, no terminal (it would corrupt the line framing).
/// `marker` (a `NAME=value` line) is added to the environment. Pure; never logged, the values may be secrets.
pub(super) fn exec_options(spec: &ExecSpec, marker: &str) -> CreateExecOptions<String> {
    let mut cmd = vec![spec.program.clone()];
    cmd.extend(spec.args.iter().cloned());
    let mut env: Vec<String> = spec.env.iter().map(|(name, value)| format!("{name}={value}")).collect();
    env.push(marker.to_owned());
    CreateExecOptions {
        attach_stdin: Some(true),
        attach_stdout: Some(true),
        attach_stderr: Some(true),
        tty: Some(false),
        env: Some(env),
        cmd: Some(cmd),
        working_dir: Some(spec.cwd.to_string_lossy().into_owned()),
        ..Default::default()
    }
}

/// The helper command that sends `signal` (`TERM`, `KILL`) to the processes tagged with `marker`.
pub(super) fn kill_command(marker: &str, signal: &str) -> Vec<String> {
    ["sh", "-c", KILL_SCRIPT, "sh", marker, signal].map(str::to_owned).to_vec()
}

/// The description of the end of an exec, or `None` while the engine still reports it as running.
pub(super) fn describe_exit(inspect: &ExecInspectResponse) -> Option<String> {
    if inspect.running == Some(true) {
        return None;
    }
    inspect.exit_code.map(|code| format!("exec exited with status {code}"))
}

/// Copies the engine's multiplexed output into the two pipes until the stream ends or fails, then closes both
/// (the readers see end of file). A pipe whose reader is gone is skipped, so the other one keeps flowing.
pub(super) async fn pump_output<S>(mut output: S, stdout: DuplexStream, stderr: DuplexStream)
where
    S: Stream<Item = Result<LogOutput, BollardError>> + Unpin,
{
    let mut sinks = [Some(stdout), Some(stderr)];
    while let Some(item) = output.next().await {
        let chunk = match item {
            Ok(chunk) => chunk,
            Err(err) => {
                tracing::debug!(%err, "the exec output stream failed");
                break;
            }
        };
        let sink = match channel_of(&chunk) {
            Channel::Stdout => &mut sinks[0],
            Channel::Stderr => &mut sinks[1],
            Channel::Ignore => continue,
        };
        let failed = match sink {
            Some(pipe) => pipe.write_all(AsRef::<[u8]>::as_ref(&chunk)).await.is_err(),
            None => false,
        };
        if failed {
            *sink = None;
        }
    }
}

/// Starts `spec` in `container` and returns its streams.
pub(super) async fn start(
    docker: &Docker,
    container: &str,
    spec: ExecSpec,
) -> Result<ExecStream, SandboxError> {
    let marker = format!("{MARKER_VAR}={}", uuid::Uuid::new_v4().simple());
    let created =
        docker.create_exec(container, exec_options(&spec, &marker)).await.map_err(|e| engine_err(&e))?;
    let options = StartExecOptions { detach: false, tty: false, output_capacity: None };
    let started = docker.start_exec(&created.id, Some(options)).await.map_err(|e| engine_err(&e))?;
    let StartExecResults::Attached { output, input } = started else {
        return Err(SandboxError::Engine("the engine did not attach to the command".to_owned()));
    };
    let (stdout_reader, stdout_writer) = duplex(PIPE_BYTES);
    let (stderr_reader, stderr_writer) = duplex(PIPE_BYTES);
    let (done_tx, done) = watch::channel(false);
    let pump = tokio::spawn(async move {
        pump_output(output, stdout_writer, stderr_writer).await;
        let _ = done_tx.send(true);
    });
    let lifecycle = ExecLifecycle::new(docker.clone(), container, created.id, marker, done, pump);
    Ok(ExecStream {
        reader: Box::pin(stdout_reader),
        writer: input,
        stderr: Some(Box::pin(stderr_reader)),
        lifecycle: Box::new(lifecycle),
    })
}

#[cfg(test)]
mod tests;
