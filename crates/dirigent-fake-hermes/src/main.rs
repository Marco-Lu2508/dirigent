//! `dirigent-fake-hermes`: a stand-in for the `hermes` CLI and its gateway. Offline; never calls a model.

mod cli;
mod control;
mod gateway;
mod model;
mod tickets;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

use gateway::Gateway;
use tickets::TicketStore;

/// Version reported by `--version`, matching the Hermes build this fake stands in for.
const VERSION: &str = "0.23.3";
/// Environment variable that names the Hermes home (profile root) of the fake.
const HOME_ENV: &str = "HERMES_HOME";
/// Environment variable that names the scenario file for `-p <profile> acp`.
const SCENARIO_ENV: &str = "DIRIGENT_FAKE_HERMES_SCENARIO";
/// Environment variable overriding how long a started gateway lives, in seconds.
const LIFETIME_ENV: &str = "DIRIGENT_FAKE_HERMES_LIFETIME_SECS";
/// Default gateway lifetime; tests stop the gateway through its pid file well before this.
const DEFAULT_LIFETIME_SECS: u64 = 300;
/// Files a running gateway writes into the home so `attach` can find it.
const PORT_FILE: &str = "gateway.port";
const CONTROL_FILE: &str = "gateway.control";
const PID_FILE: &str = "gateway.pid";
/// Exit codes from the Hermes verdict table (ref §3.2).
const EXIT_INVALID: u8 = 2;
const EXIT_ABSENT: u8 = 5;
const EXIT_INACCESSIBLE: u8 = 7;

/// Writes one line to stdout. Used only for the small verdict and probe lines.
fn say(text: &str) {
    let mut out = std::io::stdout();
    let _ = std::io::Write::write_all(&mut out, format!("{text}\n").as_bytes());
}

/// Writes a message to stderr and returns the exit code.
fn fail(text: &str, code: u8) -> ExitCode {
    eprintln!("{text}");
    ExitCode::from(code)
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    // The real CLI takes `-p <profile>` before any command; the gateway commands do not depend on it.
    let args = match args.as_slice() {
        ["-p", _, rest @ ..] if rest.first() == Some(&"gateway") => rest.to_vec(),
        _ => args,
    };
    match args.as_slice() {
        ["--version"] => {
            say(&format!("Hermes Agent v{VERSION} (fake)"));
            ExitCode::SUCCESS
        }
        ["-p", _, "acp"] => run_acp(),
        ["gateway", "attach", "--json", rest @ ..] => attach(rest.contains(&"--start")).await,
        ["gateway", "tickets", "--probe"] => {
            say(&json!({"protocol": 1, "purposes": tickets::PURPOSES}).to_string());
            ExitCode::SUCCESS
        }
        ["gateway", "tickets", "--serve"] => tickets_serve().await,
        ["gateway", "serve"] => serve_gateway().await,
        _ => fail("usage: dirigent-fake-hermes [--version | -p <profile> acp | gateway ...]", EXIT_INVALID),
    }
}

/// The Hermes home from `HERMES_HOME`, if set.
fn home() -> Option<PathBuf> {
    std::env::var_os(HOME_ENV).map(PathBuf::from)
}

/// Runs the scripted ACP agent named by `DIRIGENT_FAKE_HERMES_SCENARIO`, using the sibling `dirigent-fake-agent` binary.
fn run_acp() -> ExitCode {
    let Some(scenario) = std::env::var_os(SCENARIO_ENV) else {
        return fail(&format!("{SCENARIO_ENV} is not set"), EXIT_INVALID);
    };
    let Some(agent) =
        std::env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.join("dirigent-fake-agent")))
    else {
        return fail("cannot locate dirigent-fake-agent", EXIT_INVALID);
    };
    match Command::new(agent).arg("--script").arg(scenario).status() {
        Ok(status) => ExitCode::from(u8::try_from(status.code().unwrap_or(1)).unwrap_or(1)),
        Err(error) => fail(&format!("cannot start dirigent-fake-agent: {error}"), EXIT_INVALID),
    }
}

/// The WebSocket port and control address of a running gateway, if its control channel answers.
async fn endpoints(home: &Path) -> Option<(u16, SocketAddr)> {
    let port: u16 = std::fs::read_to_string(home.join(PORT_FILE)).ok()?.trim().parse().ok()?;
    let control: SocketAddr = std::fs::read_to_string(home.join(CONTROL_FILE)).ok()?.trim().parse().ok()?;
    TcpStream::connect(control).await.ok()?;
    Some((port, control))
}

/// Starts `gateway serve` as a detached child of this home. The child outlives this process.
fn spawn_gateway(home: &Path) -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    Command::new(exe)
        .args(["gateway", "serve"])
        .env(HOME_ENV, home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

/// `gateway attach --json [--start]`: prints one verdict; `--start` launches the gateway when none runs.
async fn attach(start: bool) -> ExitCode {
    let Some(home) = home() else {
        return fail("HERMES_HOME is not set", EXIT_INVALID);
    };
    let mut found = endpoints(&home).await;
    if found.is_none() {
        if !start {
            say(&cli::absent_verdict());
            return ExitCode::from(EXIT_ABSENT);
        }
        if spawn_gateway(&home).is_err() {
            return fail("cannot start the fake gateway", EXIT_INACCESSIBLE);
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while found.is_none() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
            found = endpoints(&home).await;
        }
    }
    let Some((port, control)) = found else {
        say(&cli::absent_verdict());
        return ExitCode::from(EXIT_ABSENT);
    };
    let Some(ticket) = control::request_ticket(control, "interactive").await else {
        return fail("gateway refused the ticket", EXIT_INACCESSIBLE);
    };
    say(&cli::ready_verdict(port, &ticket));
    ExitCode::SUCCESS
}

/// `gateway tickets --serve`: prints the hello line, then answers one ticket request per stdin line.
/// Never starts a gateway; it forwards to the running gateway's control channel.
async fn tickets_serve() -> ExitCode {
    let Some(home) = home() else {
        return fail("HERMES_HOME is not set", EXIT_INVALID);
    };
    let Some((port, control)) = endpoints(&home).await else {
        return fail("no gateway is running", EXIT_ABSENT);
    };
    let mut out = tokio::io::stdout();
    let hello = format!("{}\n", cli::tickets_hello(port));
    if out.write_all(hello.as_bytes()).await.is_err() {
        return ExitCode::from(EXIT_INACCESSIBLE);
    }
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let reply = forward_ticket(&line, control).await;
        if out.write_all(format!("{reply}\n").as_bytes()).await.is_err() {
            break;
        }
        let _ = out.flush().await;
    }
    ExitCode::SUCCESS
}

/// Answers one `{"id","purpose"}` line by asking the gateway for a ticket. The ticket never reaches a log line.
async fn forward_ticket(line: &str, control: SocketAddr) -> String {
    let Ok(request) = serde_json::from_str::<Value>(line) else {
        return json!({"id": null, "ok": false, "error": "invalid json"}).to_string();
    };
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let purpose = request.get("purpose").and_then(Value::as_str).unwrap_or_default();
    match control::request_ticket(control, purpose).await {
        Some(ticket) => {
            json!({"id": id, "ok": true, "ticket": ticket, "expires_in": tickets::TICKET_TTL_SECS})
                .to_string()
        }
        None => json!({"id": id, "ok": false, "error": "ticket refused"}).to_string(),
    }
}

/// `gateway serve` (internal, run by `attach --start`): binds the WebSocket and control listeners, records their
/// addresses under the home, and serves until its lifetime ends.
async fn serve_gateway() -> ExitCode {
    let Some(home) = home() else {
        return fail("HERMES_HOME is not set", EXIT_INVALID);
    };
    let gateway = Arc::new(Gateway { home: home.clone(), tickets: TicketStore::new() });
    let Ok(ws_addr) = gateway::bind(gateway.clone()).await else {
        return fail("cannot bind the gateway port", EXIT_INACCESSIBLE);
    };
    let Ok(control_addr) = control::bind(gateway.clone()).await else {
        return fail("cannot bind the control port", EXIT_INACCESSIBLE);
    };
    let written = std::fs::write(home.join(PORT_FILE), ws_addr.port().to_string())
        .and_then(|()| std::fs::write(home.join(CONTROL_FILE), control_addr.to_string()))
        .and_then(|()| std::fs::write(home.join(PID_FILE), std::process::id().to_string()));
    if written.is_err() {
        return fail("cannot record the gateway endpoints", EXIT_INACCESSIBLE);
    }
    let lifetime =
        std::env::var(LIFETIME_ENV).ok().and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_LIFETIME_SECS);
    tokio::time::sleep(Duration::from_secs(lifetime)).await;
    ExitCode::SUCCESS
}
