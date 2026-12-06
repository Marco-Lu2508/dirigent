//! `dirigent ask`: sends one prompt to one agent and follows the events of its turn (D9).
//!
//! Exit codes (`exit.rs`): 0 turn completed, 1 agent error, 2 usage or refused token, 3 server unreachable or the
//! event stream closed, 4 a permission request was denied (`--auto-deny` is the only mode: there is no prompt).

use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;

use clap::Args;
use dirigent_protocol::api::PermissionAnswerRequest;
use dirigent_protocol::routes;
use dirigent_protocol::ws::ServerMessage;
use dirigent_types::{
    AskRequest, AskResponse, NoticeLevel, PermissionOptionKind, PermissionRequest, SessionEventKind,
    TranscriptItem,
};

use crate::client::{self, ClientError, Events, Session};
use crate::config;
use crate::exit::Exit;
use crate::output::Output;

/// Largest stdin body accepted, in bytes. Larger input is a usage error.
pub const STDIN_LIMIT: usize = 1 << 20;

/// Arguments of `dirigent ask`.
#[derive(Debug, Args)]
pub struct AskArgs {
    /// Agent to ask, by identifier.
    #[arg(short = 'a', long, value_name = "AGENT")]
    agent: String,
    /// Existing session to continue; a new session is started when omitted.
    #[arg(long, value_name = "SESSION")]
    session: Option<String>,
    /// Model for a new session; the agent's default when omitted.
    #[arg(long, value_name = "MODEL")]
    model: Option<String>,
    /// Print one NDJSON line per event of the turn instead of the assistant text.
    #[arg(long)]
    json: bool,
    /// Deny permission requests. This is the only mode: there is no interactive prompt.
    #[arg(long)]
    auto_deny: bool,
    /// Prompt text. `-` or no prompt reads the prompt from a non-terminal stdin.
    prompt: Option<String>,
}

/// No prompt could be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PromptError {
    /// No prompt argument and stdin is a terminal, or the stdin text is empty.
    #[error("no prompt: pass PROMPT, or pipe text to stdin and pass `-`")]
    Missing,
}

/// Builds the prompt from the argument and the piped stdin. `stdin_is_terminal` is injected so the terminal case can be
/// tested. Piped text is appended after a blank line when a prompt argument is also given.
pub fn compose_prompt(
    arg: Option<&str>,
    stdin_is_terminal: bool,
    stdin_text: &str,
) -> Result<String, PromptError> {
    let stdin_text = if stdin_is_terminal { "" } else { stdin_text };
    let prompt = match arg {
        None | Some("-") => stdin_text.to_owned(),
        Some(text) if stdin_text.trim().is_empty() => text.to_owned(),
        Some(text) => format!("{text}\n\n{stdin_text}"),
    };
    if prompt.trim().is_empty() { Err(PromptError::Missing) } else { Ok(prompt) }
}

fn note(msg: &str) {
    let _ = writeln!(std::io::stderr().lock(), "dirigent: {msg}");
}

fn read_stdin() -> Result<String, String> {
    let mut buf = Vec::new();
    std::io::stdin()
        .lock()
        .take(STDIN_LIMIT as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|err| format!("cannot read stdin: {err}"))?;
    if buf.len() > STDIN_LIMIT {
        return Err(format!("stdin is larger than {STDIN_LIMIT} bytes"));
    }
    String::from_utf8(buf).map_err(|_| "stdin is not valid UTF-8".to_owned())
}

/// Reports a client error on stderr and maps it to an exit code. A refused token is a usage error.
fn fail(err: &ClientError) -> Exit {
    note(&err.to_string());
    match err {
        ClientError::Rejected => Exit::Usage,
        _ => Exit::Unreachable,
    }
}

/// Runs `dirigent ask`. `url_flag` and `token_file` are the global flags of the shell.
pub async fn run(args: AskArgs, url_flag: Option<String>, token_file: Option<PathBuf>) -> Exit {
    let terminal = std::io::stdin().is_terminal();
    let stdin_text = if terminal {
        String::new()
    } else {
        match read_stdin() {
            Ok(text) => text,
            Err(msg) => {
                note(&msg);
                return Exit::Usage;
            }
        }
    };
    let prompt = match compose_prompt(args.prompt.as_deref(), terminal, &stdin_text) {
        Ok(prompt) => prompt,
        Err(err) => {
            note(&err.to_string());
            return Exit::Usage;
        }
    };
    let cfg = match config::from_process(url_flag, token_file) {
        Ok(cfg) => cfg,
        Err(err) => {
            note(&err.to_string());
            return Exit::Usage;
        }
    };
    if cfg.url.scheme() != "http" {
        note("only http:// server URLs are supported by this build");
        return Exit::Usage;
    }
    let out = Output::new(args.json);
    let session = match Session::open(cfg.url.clone(), &cfg.token).await {
        Ok(session) => session,
        Err(err) => return fail(&err),
    };
    // The socket opens before the ask so that no event of the new turn can be missed.
    let mut events = match session.events().await {
        Ok(events) => events,
        Err(err) => return fail(&err),
    };
    let since = match client::read_hello(&mut events).await {
        Ok(seq) => seq,
        Err(err) => return fail(&err),
    };
    if let Err(err) = client::send_resume(&mut events, since).await {
        return fail(&err);
    }
    let request = AskRequest { agent: args.agent, prompt, session: args.session, model: args.model };
    let reply: AskResponse = match session.call(routes::CLI_ASK, &request).await {
        Ok(reply) => reply,
        Err(err) => return fail(&err),
    };
    turn(&session, &mut events, &reply, &out).await
}

/// Follows the events of the turn until it ends, then maps the outcome to an exit code.
async fn turn(session: &Session, events: &mut Events, reply: &AskResponse, out: &Output) -> Exit {
    let mut agent_error = false;
    let mut denied = false;
    let mut last_text: Option<char> = None;
    loop {
        let msg = match client::next_message(events).await {
            Ok(Some(msg)) => msg,
            Ok(None) => {
                note(&ClientError::Closed.to_string());
                return Exit::Unreachable;
            }
            Err(err) => return fail(&err),
        };
        let ServerMessage::Event { event, .. } = &msg else {
            continue;
        };
        if event.session_id.as_str() != reply.session {
            continue;
        }
        if out.is_json() && Output::ndjson(&msg).is_err() {
            return Exit::Usage;
        }
        match &event.kind {
            SessionEventKind::AgentMessageChunk { text, .. } => {
                if !out.is_json() {
                    if Output::text(text).is_err() {
                        return Exit::Usage;
                    }
                    last_text = text.chars().last().or(last_text);
                }
            }
            SessionEventKind::ItemAdded(TranscriptItem::Notice { level, text }) => {
                let tag = if matches!(level, NoticeLevel::Error) { "error" } else { "notice" };
                Output::progress(&format!("[{tag}] {text}"));
                agent_error |= matches!(level, NoticeLevel::Error);
            }
            SessionEventKind::ItemAdded(TranscriptItem::ToolCall(call)) => {
                Output::progress(&format!("[tool] {}", call.title));
            }
            SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(req))
                if req.resolution.is_none() =>
            {
                denied = true;
                let body = PermissionAnswerRequest {
                    session_id: event.session_id.clone(),
                    request_id: req.id.clone(),
                    option_id: deny_option(req),
                };
                if let Err(err) = session.call::<_, serde_json::Value>(routes::ANSWER_PERMISSION, &body).await
                {
                    return fail(&err);
                }
                Output::progress(&format!("[permission] denied: {}", req.title));
            }
            SessionEventKind::TurnEnded { .. } => {
                if !out.is_json() && last_text.is_some_and(|c| c != '\n') {
                    let _ = Output::text("\n");
                }
                return finish(agent_error, denied);
            }
            SessionEventKind::Closed => {
                note("the session was closed before the turn ended");
                return Exit::AgentError;
            }
            _ => {}
        }
    }
}

/// The reject option of a permission request, or `None` (cancel) when the agent offered none.
fn deny_option(req: &PermissionRequest) -> Option<String> {
    req.options
        .iter()
        .find(|opt| matches!(opt.kind, PermissionOptionKind::RejectOnce | PermissionOptionKind::RejectAlways))
        .map(|opt| opt.id.clone())
}

fn finish(agent_error: bool, denied: bool) -> Exit {
    if agent_error {
        Exit::AgentError
    } else if denied {
        Exit::PermissionDenied
    } else {
        Exit::Completed
    }
}
