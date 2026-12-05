//! Installs that need the user's confirmation: the `--confirm <id>` flag of `install` and `check --install`.

use std::io::Write;

use dirigent_catalog::{InstallError, InstallOptions, InstalledRecord, NoEvents};
use dirigent_types::AgentSpec;

use super::AgentsEnv;

/// Installs `spec`. An install whose method needs a confirmation fails with the text to echo, and the error names
/// the flag. When `confirms` names the entry, the install runs with its own text, and that text is echoed to `err`
/// as `confirmed <id>: <text>`. Confirmation stays per entry: no flag accepts every entry.
///
/// # Errors
///
/// Fails when the confirmation is missing, or when the install itself fails.
pub(super) async fn install_confirmed(
    env: &AgentsEnv,
    spec: &AgentSpec,
    offline: bool,
    confirms: &[String],
    err: &mut dyn Write,
) -> anyhow::Result<InstalledRecord> {
    let options = |confirm: Option<String>| InstallOptions { offline, confirm, ..InstallOptions::default() };
    match env.installer.install(spec, options(None), None, &NoEvents).await {
        Err(InstallError::ConfirmationRequired { text })
            if confirms.iter().any(|id| *id == spec.id.as_str()) =>
        {
            writeln!(err, "confirmed {}: {text}", spec.id)?;
            Ok(env.installer.install(spec, options(Some(text)), None, &NoEvents).await?)
        }
        Err(InstallError::ConfirmationRequired { text }) => {
            anyhow::bail!("confirmation required: {text}; pass --confirm {} to accept", spec.id)
        }
        other => Ok(other?),
    }
}
