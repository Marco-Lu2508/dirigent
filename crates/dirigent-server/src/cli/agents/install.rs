//! `dirigent agents install <id>`.

use clap::Args;

use super::confirm::install_confirmed;
use super::{AgentsEnv, Terminal, pinned_version};

/// Arguments of `agents install`.
#[derive(Debug, Args)]
pub struct InstallArgs {
    /// The agent to install.
    pub id: String,
    /// The version to install. The catalog installs the version it pins; any other needs `--yes` and is
    /// installed as an unreviewed update — or refused honestly when the entry provides no such version.
    #[arg(long)]
    pub version: Option<String>,
    /// Use only what is in the download cache and the seed directories.
    #[arg(long)]
    pub offline: bool,
    /// Accept this entry's install confirmation (repeatable). Its text is echoed to stderr as `confirmed <id>: <text>`.
    /// `--yes` on the `agents` command accepts it for this invocation instead.
    #[arg(long = "confirm", value_name = "ID")]
    pub confirm: Vec<String>,
}

/// Installs the requested version (the pin by default) and prints what was actually installed.
///
/// # Errors
///
/// Fails for an unknown agent, a non-pinned `--version` without `--yes`, a missing confirmation, or a
/// failed install.
pub(super) async fn install(
    args: &InstallArgs,
    env: &AgentsEnv,
    term: &mut Terminal<'_>,
    yes: bool,
) -> anyhow::Result<()> {
    let (spec, _) = env.find(&args.id)?;
    if let (Some(want), Some(pinned)) = (&args.version, pinned_version(spec))
        && *want != pinned
        && !yes
    {
        anyhow::bail!(
            "{} pins version {pinned}, not {want}; pass --yes to install {want} as an unreviewed update",
            spec.id
        );
    }
    if spec.install.is_empty() {
        anyhow::bail!("{} has no managed install; install it yourself and put it on PATH", spec.id);
    }
    let record =
        install_confirmed(env, spec, args.offline, &args.confirm, yes, args.version.clone(), term.err)
            .await?;
    writeln!(term.out, "installed {} {} at {}", spec.id, record.version, record.dir.display())?;
    Ok(())
}
