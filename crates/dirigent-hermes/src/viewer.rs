//! The viewer command of one profile: `hermes -p <profile> acp` on the instance's transport.

use dirigent_acp::AgentCommand;

use crate::config::HermesInstanceConfig;
use crate::transport::hermes_command;

/// Builds the command that starts an ACP viewer for `profile`. The `-p` flag is always explicit; Hermes' sticky
/// active profile is never relied on.
#[must_use]
pub fn viewer_command(cfg: &HermesInstanceConfig, profile: &str) -> AgentCommand {
    let args = vec!["-p".to_owned(), profile.to_owned(), "acp".to_owned()];
    hermes_command(cfg, &args)
}
