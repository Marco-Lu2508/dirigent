//! Gateway bootstrap: `hermes gateway attach --json` and the verdict it prints (reference §3.2).

use crate::config::HermesInstanceConfig;
use crate::error::HermesError;
use crate::ticket::Ticket;
use crate::transport::{hermes_command, spawn_error, spawn_retrying, to_tokio};

/// A ready verdict: the gateway accepts clients at `url` with one of `protocols`, and `ticket` is the first
/// single-use ticket of the attach call.
#[derive(Debug)]
pub struct AttachVerdict {
    /// State named by Hermes, `ready` for a successful verdict.
    pub state: String,
    /// WebSocket URL of the gateway, when Hermes printed one.
    pub url: Option<String>,
    /// Subprotocols the gateway speaks, in Hermes' order.
    pub protocols: Vec<String>,
    /// Single-use ticket for the interactive channel, when Hermes printed one.
    pub ticket: Option<Ticket>,
}

/// Runs `hermes -p <profile> gateway attach --json [--start]` and parses the verdict.
///
/// Exit code 0 yields the verdict. Any other exit code (2 to 7) yields `HermesError::Verdict` with the state and
/// message Hermes printed; exit 5 (absent or starting) is the caller's cue to retry with `start = true`.
pub async fn attach(
    cfg: &HermesInstanceConfig,
    profile: &str,
    start: bool,
) -> Result<AttachVerdict, HermesError> {
    let mut args = vec![
        "-p".to_owned(),
        profile.to_owned(),
        "gateway".to_owned(),
        "attach".to_owned(),
        "--json".to_owned(),
    ];
    if start {
        args.push("--start".to_owned());
    }
    let command = hermes_command(cfg, &args);
    let mut process = to_tokio(&command);
    process
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let child = spawn_retrying(&mut process).await.map_err(spawn_error)?;
    let output = child.wait_with_output().await.map_err(HermesError::Io)?;
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let body: serde_json::Value = serde_json::from_str(stdout.trim())
        .map_err(|error| HermesError::Protocol(format!("attach printed no JSON verdict: {error}")))?;
    if !body.is_object() {
        return Err(HermesError::Protocol("attach verdict is not a JSON object".into()));
    }
    let state = body.get("state").and_then(|value| value.as_str()).unwrap_or("unknown").to_owned();
    if code == 0 && state != "ready" {
        return Err(HermesError::Protocol(format!(
            "attach exited 0 without a ready verdict (state `{state}`)"
        )));
    }
    if code != 0 {
        return Err(HermesError::Verdict {
            exit_code: code,
            state,
            reason_code: body.get("reason_code").and_then(|value| value.as_str()).map(str::to_owned),
            message: body.get("message").and_then(|value| value.as_str()).unwrap_or_default().to_owned(),
        });
    }
    Ok(AttachVerdict {
        state,
        url: body.get("url").and_then(|value| value.as_str()).map(str::to_owned),
        protocols: body.get("protocols").and_then(|value| value.as_array()).map_or_else(Vec::new, |items| {
            items.iter().filter_map(|item| item.as_str().map(str::to_owned)).collect()
        }),
        ticket: body
            .get("ticket")
            .and_then(|value| value.as_str())
            .map(|value| Ticket::new(value.to_owned())),
    })
}
