//! HM-H10 remote Hermes end to end over SSH. Every test is `#[ignore]`: it needs the Hermes container with sshd and
//! the fake LLM, which only the `hermes-contract` CI job's SSH pair provides (`scripts/hermes-contract/ssh/`). Locally
//! these tests only have to compile. The pure helpers in `hermes_remote/helpers.rs` have unit tests that run anywhere.
//!
//! The job points the environment below at the pair. The per-run key sits in a private `ssh-agent` of the job script
//! and the host key in a `known_hosts` file pinned by a first-connection check, so no key or host key of the runner is
//! ever read or written.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "hermes_remote/helpers.rs"]
mod helpers;
#[path = "hermes_remote/scenarios.rs"]
mod scenarios;

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use dirigent_drivers::hermes::{
    HermesDriver, HermesInstance, HermesInstanceConfig, ProfileFilter, SshTarget, Transport,
};
use dirigent_drivers::{AgentDriver, SessionHandle, StartSession};
use dirigent_hermes::{Tunnel, hermes_command, ssh_options};
use helpers::{RemoteError, check_identity, classify_ssh_failure, pinned_known_hosts};

/// A host key that is not the one the pair's sshd presents. Pinning it must make every connection fail.
const OTHER_HOST_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIqYl1Gx3ZKb7vWQ0cY5sF0tRk8hJ2mNpLa4dE9uXbVs";

/// The remote instance the job describes through the environment.
struct Remote {
    /// The pinned `hermes` executable inside the Hermes container.
    program: String,
    /// The throwaway `HERMES_HOME` on the container.
    home: PathBuf,
    /// The working directory of the sessions on the container.
    cwd: PathBuf,
    /// SSH settings: destination alias, known hosts, control socket directory.
    target: SshTarget,
}

impl Remote {
    fn from_env() -> Self {
        let var =
            |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} must be set by the SSH job"));
        Self {
            program: var("DIRIGENT_REMOTE_HERMES"),
            home: PathBuf::from(var("DIRIGENT_REMOTE_HOME")),
            cwd: PathBuf::from(var("DIRIGENT_REMOTE_CWD")),
            target: SshTarget {
                destination: var("DIRIGENT_REMOTE_DESTINATION"),
                program: var("DIRIGENT_REMOTE_HERMES"),
                known_hosts: PathBuf::from(var("DIRIGENT_REMOTE_KNOWN_HOSTS")),
                control_dir: PathBuf::from(var("DIRIGENT_REMOTE_CONTROL_DIR")),
            },
        }
    }

    fn config(&self) -> HermesInstanceConfig {
        HermesInstanceConfig {
            id: "remote".to_owned(),
            program: self.program.clone(),
            home: Some(self.home.clone()),
            profiles: ProfileFilter::All,
            transport: Transport::Ssh(self.target.clone()),
            warm_spare: false,
        }
    }

    fn driver(&self) -> HermesDriver {
        HermesDriver::new(Arc::new(HermesInstance::new(self.config())), true)
    }

    async fn start(&self) -> SessionHandle {
        let params = StartSession::new(&self.cwd);
        self.driver().start_session(params).await.expect("start a session on the remote Hermes")
    }

    /// Counts the rows of `sessions` with this id in the container's `state.db`, read over SSH with the container's
    /// `python3` (the Hermes interpreter, linked into the SSH PATH by the Dockerfile). The id and the path travel as quoted
    /// arguments, never inside the script text.
    fn count_sessions_in_state_db(&self, agent_session_id: &str) -> i64 {
        const SCRIPT: &str = "import sqlite3,sys\n\
            c=sqlite3.connect('file:'+sys.argv[1]+'?mode=ro',uri=True)\n\
            print(c.execute('SELECT COUNT(*) FROM sessions WHERE id=?',(sys.argv[2],)).fetchone()[0])";
        let db = self.home.join("state.db").display().to_string();
        let line = format!("python3 -c {} {} {}", quote(SCRIPT), quote(&db), quote(agent_session_id));
        let output = ssh_remote(&self.target, &line);
        assert!(
            output.status.success(),
            "reading state.db failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().parse().expect("the count is a number")
    }
}

/// Quotes one word for the container's POSIX shell.
fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// Runs the H9 scenarios 1, 2, 6 and 7 over the SSH pair (see `scenarios.rs`).
#[tokio::test]
#[ignore = "needs the SSH pair from the hermes-contract job"]
async fn remote_contract_1_text_reply() {
    scenarios::text_reply(&Remote::from_env()).await;
}

#[tokio::test]
#[ignore = "needs the SSH pair from the hermes-contract job"]
async fn remote_contract_2_terminal_approval() {
    scenarios::terminal_approval(&Remote::from_env()).await;
}

#[tokio::test]
#[ignore = "needs the SSH pair from the hermes-contract job"]
async fn remote_contract_6_close_then_resume() {
    scenarios::close_then_resume(&Remote::from_env()).await;
}

#[tokio::test]
#[ignore = "needs the SSH pair from the hermes-contract job"]
async fn remote_contract_7_admin_round_trips() {
    scenarios::admin_round_trips(&Remote::from_env()).await;
}

/// The gateway port the tunnel forwards to on the container. Hermes picks it when it starts the gateway, so it is
/// the one `hermes gateway attach --json --start` reports (`url`, `ws://127.0.0.1:<port>/api/ws`), never a constant.
async fn gateway_port(remote: &Remote) -> u16 {
    let verdict =
        dirigent_hermes::attach(&remote.config(), "default", true).await.expect("attach the remote gateway");
    helpers::port_of_gateway_url(verdict.url.as_deref().expect("the verdict names the gateway url"))
        .expect("the gateway url carries a port")
}

/// Runs `hermes --version` over SSH exactly as the driver builds it, and returns the process output.
fn run_hermes_over_ssh(remote: &Remote) -> std::process::Output {
    let cmd = hermes_command(&remote.config(), &["--version".to_owned()]);
    Command::new(&cmd.program).args(&cmd.args).output().expect("run ssh")
}

/// Runs a remote command line through `ssh` with the instance's options.
fn ssh_remote(target: &SshTarget, remote_line: &str) -> std::process::Output {
    let mut args = ssh_options(target);
    args.push("--".to_owned());
    args.push(target.destination.clone());
    args.push(remote_line.to_owned());
    Command::new("ssh").args(&args).output().expect("run ssh")
}

#[test]
#[ignore = "needs the SSH pair from the hermes-contract job"]
fn remote_host_key_change_is_refused() {
    let remote = Remote::from_env();
    let dir = tempfile::tempdir().unwrap();
    let mut target = remote.target.clone();
    // A fresh control socket: a live master would skip the host key check.
    target.control_dir = dir.path().join("control");
    std::fs::create_dir_all(&target.control_dir).unwrap();
    target.known_hosts = dir.path().join("known_hosts");
    std::fs::write(&target.known_hosts, pinned_known_hosts("hermes-remote", OTHER_HOST_KEY).unwrap())
        .unwrap();

    let output = run_hermes_over_ssh(&Remote { target, ..remote });
    assert!(!output.status.success(), "ssh must refuse a changed host key");
    let error = classify_ssh_failure(&String::from_utf8_lossy(&output.stderr));
    assert_eq!(error, RemoteError::HostKeyRefused, "the refusal names the host key: {error}");
}

#[test]
#[ignore = "needs the SSH pair from the hermes-contract job"]
fn remote_missing_key_gives_clear_error() {
    let dir = tempfile::tempdir().unwrap();
    let key = dir.path().join("absent_ed25519");
    let error = check_identity(&key).expect_err("an absent key file is an error");
    assert!(matches!(error, RemoteError::MissingKey(_)), "got {error:?}");
    assert!(error.to_string().contains("absent_ed25519"), "the message names the key file: {error}");
    // The real per-run key of the job exists, so the same check passes for it.
    let job_key =
        std::env::var("DIRIGENT_REMOTE_KEY").expect("DIRIGENT_REMOTE_KEY must be set by the SSH job");
    check_identity(std::path::Path::new(&job_key)).expect("the per-run key exists");
}

#[tokio::test]
#[ignore = "needs the SSH pair from the hermes-contract job"]
async fn remote_dropped_tunnel_reconnects() {
    let remote = Remote::from_env();
    // The first command opens the ControlMaster; the forward rides on it.
    assert!(run_hermes_over_ssh(&remote).status.success(), "first connection to the remote Hermes");
    // Read once, up front: the attach call itself runs over SSH and would start a new master after the drop below.
    let port = gateway_port(&remote).await;
    let first = Tunnel::open(&remote.target, port).await.expect("first tunnel");
    assert!(first.local_addr().ip().is_loopback(), "the forward is on loopback");

    // Drop the connection: closing the master takes the forward with it.
    let mut exit_args = ssh_options(&remote.target);
    exit_args.extend([
        "-O".to_owned(),
        "exit".to_owned(),
        "--".to_owned(),
        remote.target.destination.clone(),
    ]);
    let exit = Command::new("ssh").args(&exit_args).output().expect("run ssh -O exit");
    assert!(exit.status.success(), "the master closes");
    assert!(
        Tunnel::open(&remote.target, port).await.is_err(),
        "without a master the forward cannot be opened"
    );

    // Reconnect: the next command starts a new master and the forward opens again.
    assert!(run_hermes_over_ssh(&remote).status.success(), "reconnect to the remote Hermes");
    let again = Tunnel::open(&remote.target, port).await.expect("tunnel after reconnect");
    assert!(again.local_addr().ip().is_loopback());
}
