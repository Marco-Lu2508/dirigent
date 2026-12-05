//! Unit tests of the exec plumbing that need no container engine.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;

use bollard::container::LogOutput;
use bollard::errors::Error as BollardError;
use bollard::models::ExecInspectResponse;
use futures::stream;
use tokio::io::{AsyncReadExt, duplex};

use super::{Channel, channel_of, describe_exit, exec_options, kill_command, pump_output};
use crate::sandbox::engine::ExecSpec;

#[allow(clippy::unnecessary_wraps)]
fn out(bytes: &[u8]) -> Result<LogOutput, BollardError> {
    Ok(LogOutput::StdOut { message: bytes.to_vec().into() })
}

#[allow(clippy::unnecessary_wraps)]
fn err(bytes: &[u8]) -> Result<LogOutput, BollardError> {
    Ok(LogOutput::StdErr { message: bytes.to_vec().into() })
}

fn spec() -> ExecSpec {
    ExecSpec {
        cwd: PathBuf::from("/work/space"),
        program: "agent".to_owned(),
        args: vec!["--acp".to_owned(), "x y".to_owned()],
        env: vec![("API_TOKEN".to_owned(), "s3cret=1".to_owned()), ("MODE".to_owned(), "fast".to_owned())],
    }
}

#[test]
fn exec_options_join_env_as_name_equals_value() {
    let options = exec_options(&spec(), "DIRIGENT_EXEC=abc");
    let env = options.env.unwrap();
    assert_eq!(env, ["API_TOKEN=s3cret=1", "MODE=fast", "DIRIGENT_EXEC=abc"]);
}

#[test]
fn exec_options_set_cwd_cmd_and_attach_stdin_without_terminal() {
    let options = exec_options(&spec(), "DIRIGENT_EXEC=abc");
    assert_eq!(options.working_dir.as_deref(), Some("/work/space"));
    assert_eq!(options.cmd.unwrap(), ["agent", "--acp", "x y"]);
    assert_eq!(options.tty, Some(false));
    assert_eq!(options.attach_stdin, Some(true));
    assert_eq!(options.attach_stdout, Some(true));
    assert_eq!(options.attach_stderr, Some(true));
}

#[test]
fn log_output_variants_map_to_their_channel() {
    let empty = || Vec::<u8>::new().into();
    assert_eq!(channel_of(&LogOutput::StdOut { message: empty() }), Channel::Stdout);
    assert_eq!(channel_of(&LogOutput::Console { message: empty() }), Channel::Stdout);
    assert_eq!(channel_of(&LogOutput::StdErr { message: empty() }), Channel::Stderr);
    assert_eq!(channel_of(&LogOutput::StdIn { message: empty() }), Channel::Ignore);
}

#[test]
fn the_exit_status_is_described_once_the_exec_ended() {
    let mut inspect = ExecInspectResponse { running: Some(true), exit_code: Some(0), ..Default::default() };
    assert_eq!(describe_exit(&inspect), None);
    inspect.running = Some(false);
    inspect.exit_code = Some(3);
    assert_eq!(describe_exit(&inspect).as_deref(), Some("exec exited with status 3"));
    inspect.exit_code = None;
    assert_eq!(describe_exit(&inspect), None);
}

#[test]
fn the_kill_helper_names_marker_and_signal_as_arguments() {
    let command = kill_command("DIRIGENT_EXEC=abc", "TERM");
    assert_eq!(&command[..2], ["sh", "-c"]);
    assert_eq!(&command[3..], ["sh", "DIRIGENT_EXEC=abc", "TERM"]);
}

async fn read_all(mut pipe: tokio::io::DuplexStream) -> Vec<u8> {
    let mut bytes = Vec::new();
    pipe.read_to_end(&mut bytes).await.unwrap();
    bytes
}

#[tokio::test]
async fn pump_splits_interleaved_output_and_keeps_chunk_boundaries_invisible() {
    let chunks = vec![
        out(b"{\"id\":1,\"res"),
        err(b"warn: one\n"),
        out(b"ult\":true}\n{\"id\""),
        err(b"warn: two\n"),
        Ok(LogOutput::Console { message: b":2}\n"[..].into() }),
        Ok(LogOutput::StdIn { message: b"echo"[..].into() }),
    ];
    let (stdout_reader, stdout_writer) = duplex(1024);
    let (stderr_reader, stderr_writer) = duplex(1024);
    pump_output(stream::iter(chunks), stdout_writer, stderr_writer).await;
    assert_eq!(read_all(stdout_reader).await, b"{\"id\":1,\"result\":true}\n{\"id\":2}\n");
    assert_eq!(read_all(stderr_reader).await, b"warn: one\nwarn: two\n");
}

#[tokio::test]
async fn pump_ends_both_pipes_when_the_stream_fails() {
    let chunks = vec![out(b"before"), Err(BollardError::RequestTimeoutError), out(b"after")];
    let (stdout_reader, stdout_writer) = duplex(1024);
    let (stderr_reader, stderr_writer) = duplex(1024);
    pump_output(stream::iter(chunks), stdout_writer, stderr_writer).await;
    assert_eq!(read_all(stdout_reader).await, b"before");
    assert_eq!(read_all(stderr_reader).await, Vec::<u8>::new());
}

#[tokio::test]
async fn pump_keeps_stdout_flowing_when_the_stderr_reader_is_gone() {
    let chunks = vec![err(b"lost"), out(b"kept"), err(b"lost too")];
    let (stdout_reader, stdout_writer) = duplex(1024);
    let (stderr_reader, stderr_writer) = duplex(1024);
    drop(stderr_reader);
    pump_output(stream::iter(chunks), stdout_writer, stderr_writer).await;
    assert_eq!(read_all(stdout_reader).await, b"kept");
}
