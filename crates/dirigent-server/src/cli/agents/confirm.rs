//! Installs that need the user's confirmation: the `--yes` flag and `--confirm <id>` of `install` and
//! `check --install`, plus an explicitly requested (unreviewed) version.

use std::io::Write;

use dirigent_catalog::{InstallError, InstallOptions, InstalledRecord, NoEvents};
use dirigent_types::AgentSpec;

use super::AgentsEnv;

/// Installs `spec` at `version` (the pin when `None`). An install whose method needs a confirmation
/// fails with the text to echo; it is accepted only when the invocation said so explicitly — `--yes`,
/// or `--confirm <id>` naming this entry (confirmation stays per entry: no flag accepts every entry
/// of a `check --all` except the separate `--yes` of that invocation). The accepted text is echoed to
/// `err` as `confirmed <id>: <text>`. The installer itself verifies the result before activating it.
///
/// # Errors
///
/// Fails when the confirmation is missing, or when the install itself fails.
pub(super) async fn install_confirmed(
    env: &AgentsEnv,
    spec: &AgentSpec,
    offline: bool,
    confirms: &[String],
    yes: bool,
    version: Option<String>,
    err: &mut dyn Write,
) -> anyhow::Result<InstalledRecord> {
    let options = |confirm: Option<String>| InstallOptions {
        offline,
        confirm,
        version: version.clone(),
        accept_unreviewed: yes,
        ..InstallOptions::default()
    };
    match env.installer.install(spec, options(None), None, &NoEvents).await {
        Err(InstallError::ConfirmationRequired { text })
            if yes || confirms.iter().any(|id| *id == spec.id.as_str()) =>
        {
            writeln!(err, "confirmed {}: {text}", spec.id)?;
            Ok(env.installer.install(spec, options(Some(text)), None, &NoEvents).await?)
        }
        Err(InstallError::ConfirmationRequired { text }) => {
            anyhow::bail!("confirmation required: {text}; pass --yes or --confirm {} to accept", spec.id)
        }
        other => Ok(other?),
    }
}
