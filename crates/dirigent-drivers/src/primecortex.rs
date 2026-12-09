//! The `PrimeCortex` driver: Marco's own Rust agent, spoken to over ACP stdio.
//!
//! Decision (2026-12-09): `PrimeCortex` is a plain ACP agent, so it reuses the generic
//! [`crate::acp::AcpDriver`] instead of growing a protocol of its own. `PrimeCortex`
//! differs from the other catalog agents only in identity and defaults: the binary is
//! `primecortex`, a session is started with `serve --acp`, and the model defaults come
//! from the environment (`PRIMECORTEX_MODEL`, `PRIMECORTEX_REASONING`). This wrapper
//! owns exactly those facts; everything else — `initialize`, `session/new`,
//! `session/prompt` with streaming, `session/cancel`, and the
//! `session/request_permission` round-trip into the existing approval UI — is the
//! generic ACP driver's job, and its event/error contract (missing binary reported as
//! [`DriverError::NotFound`]) is inherited unchanged.
//!
//! Start-command assumption: `primecortex serve --acp`. The `PrimeCortex` CLI accepts
//! both `serve` and `acp` as the subcommand today, and its README documents
//! `primecortex serve --acp` as the Dirigent entry point, so the catalog launch is
//! `["serve", "--acp"]`. If `PrimeCortex` later prefers the bare `acp` subcommand, only
//! the catalog entry and [`PrimeCortexDriver::command`] change.
//!
//!_Wire caveat (honest gap, 2026-12-09): the `PrimeCortex` ACP server currently speaks
//! `initialize` / `session/new` / `session/prompt` / `session/cancel` /
//! `session/request_permission` as a transport-agnostic JSON-RPC facade; its stdio
//! transport lands in the parallel `PrimeCortex` wave. Until then `primecortex serve
//! --acp` prints a readiness line and exits: Dirigent reports that as a failed start
//! (the agent process ended), never as a working session. Once the transport exists,
//! this driver needs no change. Note also that `PrimeCortex` answers a prompt with one
//! result object (`text`, `toolsRun`) rather than streamed `session/update`
//! notifications today; the generic driver maps streamed updates, so full streaming
//! follows when the `PrimeCortex` transport emits them.

use dirigent_acp::AgentCommand;
use dirigent_types::{AgentId, AgentInfo, AgentProtocol};
use futures::future::BoxFuture;

use crate::acp::{AcpAgentConfig, AcpDriver};
use crate::{AgentDriver, DriverError, SessionHandle, StartSession};

/// Catalog id of the built-in `PrimeCortex` entry.
pub const ID: &str = "primecortex";
/// Display name of `PrimeCortex`.
pub const NAME: &str = "PrimeCortex";
/// One-line description shown in the agent list and onboarding.
pub const DESCRIPTION: &str = "Marco's own Rust coding agent (eval-driven learning, native ACP server)";
/// Binary that starts the ACP server.
pub const PROGRAM: &str = "primecortex";
/// Arguments that put the binary into ACP server mode.
pub const ARGS: [&str; 2] = ["serve", "--acp"];
/// Default model when neither the catalog entry nor the user overrides it.
pub const DEFAULT_MODEL: &str = "meta/muse-ember-1.1";
/// Default reasoning effort when nothing overrides it.
pub const DEFAULT_REASONING: &str = "max";

/// Runs `PrimeCortex` sessions through the generic ACP driver with `PrimeCortex` identity
/// and defaults applied.
#[derive(Debug)]
pub struct PrimeCortexDriver {
    inner: AcpDriver,
}

impl PrimeCortexDriver {
    /// A driver for the catalog entry: `primecortex serve --acp` with the model and
    /// reasoning defaults in the environment. Creating it starts no process.
    #[must_use]
    pub fn new() -> Self {
        Self::with_command(Self::command())
    }

    /// A driver that runs `command` instead of the catalog defaults (tests point this
    /// at the fake agent). The identity stays `PrimeCortex`.
    #[must_use]
    pub fn with_command(command: AgentCommand) -> Self {
        let info = AgentInfo {
            id: AgentId::new(ID),
            name: NAME.to_owned(),
            protocol: AgentProtocol::Acp,
            available: true,
            description: Some(DESCRIPTION.to_owned()),
            runtime: None,
        };
        Self { inner: AcpDriver::new(AcpAgentConfig { info, command }) }
    }

    /// The catalog launch: binary, ACP arguments and the `PRIMECORTEX_*` defaults.
    /// A user-supplied `PRIMECORTEX_MODEL` / `PRIMECORTEX_REASONING` in the session
    /// environment still wins, because [`StartSession::env`] is applied after this.
    #[must_use]
    pub fn command() -> AgentCommand {
        AgentCommand {
            program: PROGRAM.to_owned(),
            args: ARGS.iter().map(|arg| (*arg).to_owned()).collect(),
            env: vec![
                ("PRIMECORTEX_MODEL".to_owned(), DEFAULT_MODEL.to_owned()),
                ("PRIMECORTEX_REASONING".to_owned(), DEFAULT_REASONING.to_owned()),
            ],
            env_remove_prefixes: Vec::new(),
        }
    }
}

impl Default for PrimeCortexDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentDriver for PrimeCortexDriver {
    fn info(&self) -> &AgentInfo {
        self.inner.info()
    }

    fn start_session(&self, params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>> {
        self.inner.start_session(params)
    }
}
