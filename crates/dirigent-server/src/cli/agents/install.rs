//! `dirigent agents install <id>`.

use clap::Args;
use dirigent_catalog::{InstallOptions, NoEvents};

use super::{AgentsEnv, Terminal, pinned_version};

/// Arguments of `agents install`.
#[derive(Debug, Args)]
pub struct InstallArgs {
    /// The agent to install.
    pub id: String,
    /// The version to install. The catalog installs the version it pins; any other is refused here.
    #[arg(long)]
    pub version: Option<String>,
    /// Use only what is in the download cache and the seed directories.
    #[arg(long)]
    pub offline: bool,
}

/// Installs the entry's pinned version and prints what was installed.
pub(super) async fn install(
    args: &InstallArgs,
    env: &AgentsEnv,
    term: &mut Terminal<'_>,
) -> anyhow::Result<()> {
    let (spec, _) = env.find(&args.id)?;
    if let (Some(want), Some(pinned)) = (&args.version, pinned_version(spec))
        && *want != pinned
    {
        anyhow::bail!(
            "{} pins version {pinned}, not {want}; other versions are installed from the agents page as unreviewed updates",
            spec.id
        );
    }
    if spec.install.is_empty() {
        anyhow::bail!("{} has no managed install; install it yourself and put it on PATH", spec.id);
    }
    let opts = InstallOptions { offline: args.offline, ..InstallOptions::default() };
    let record = env.installer.install(spec, opts, None, &NoEvents).await?;
    writeln!(term.out, "installed {} {} at {}", spec.id, record.version, record.dir.display())?;
    Ok(())
}
