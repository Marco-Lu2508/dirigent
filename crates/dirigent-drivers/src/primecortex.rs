//! The `PrimeCortex` driver: Marco's own Rust agent, spoken to over ACP stdio.
//!
//! Decision (2026-12-09): `PrimeCortex` is a plain ACP agent, so it reuses the generic
//! [`crate::acp::AcpDriver`] instead of growing a protocol of its own. `PrimeCortex`
//! differs from the other catalog agents only in identity and defaults: the binary is
//! `primecortex`, a session is started with the `acp` subcommand, and the model defaults come
//! from the environment (`PRIMECORTEX_MODEL`, `PRIMECORTEX_REASONING`). This wrapper
//! owns exactly those facts; everything else — `initialize`, `session/new`,
//! `session/prompt` with streaming, `session/cancel`, and the
//! `session/request_permission` round-trip into the existing approval UI — is the
//! generic ACP driver's job, and its event/error contract (missing binary reported as
//! [`DriverError::NotFound`]) is inherited unchanged.
//!
//! Launch alignment (2026-12-09): the catalog and this driver launch
//! `primecortex acp`. The `PrimeCortex` CLI on `main` dispatches both `serve` and
//! `acp` to the same stdio ACP server (`serve_stdio`), but its flag parser rejects
//! the old `--acp` flag (`unknown flag`), so `primecortex serve --acp` never
//! started a server there. The bare `acp` subcommand works against `main` today
//! and keeps working if the CLI later also accepts `serve --acp` — there is
//! nothing to change back. The stdio transport itself exists on the
//! `PrimeCortex` side (newline-delimited JSON-RPC with streamed
//! `session/update` notifications, `session/cancel` and the permission
//! round-trip), so no driver change was needed for the transport; only the
//! Host `fs/*` callbacks (implemented 2026-12-10, wave 6): the generic ACP host
//! answers `fs/read_text_file` and `fs/write_text_file` from the session workspace
//! with the same confinement as the local fs tools — a path escape is an error, never
//! a silent empty answer. Reads need no approval; writes go through the ordinary
//! permission path (host-synthesised request: allow/reject once, allow-always remembered
//! for the session), so a refused write never touches the file system. `PrimeCortex`
//! tools still run locally in its own workspace, which the host tolerates: the
//! callbacks serve every ACP agent that asks the host, `PrimeCortex` included if it
//! ever delegates file access.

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
pub const ARGS: [&str; 1] = ["acp"];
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
    /// A driver for the catalog entry: `primecortex acp` with the model and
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
