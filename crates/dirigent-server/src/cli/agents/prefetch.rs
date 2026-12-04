//! `dirigent agents prefetch`: fills a seed directory with the artifacts offline installs need.

use std::path::{Path, PathBuf};

use anyhow::Context;
use clap::Args;
use dirigent_catalog::{FetchRequest, PlatformKey, RuntimeId};
use dirigent_types::AgentSpec;
use dirigent_types::catalog::InstallSpec;

use super::{AgentsEnv, Terminal};

/// Arguments of `agents prefetch`.
#[derive(Debug, Args)]
pub struct PrefetchArgs {
    /// Prefetch every entry.
    #[arg(long)]
    pub all: bool,
    /// The seed directory to fill. Files are named by their sha256, the layout `DIRIGENT_SEED_DIR` reads.
    #[arg(long)]
    pub to: PathBuf,
    /// The agents to prefetch.
    pub ids: Vec<String>,
}

/// One download an install needs.
struct Artifact {
    label: String,
    url: String,
    sha256: String,
}

/// Downloads the artifacts of the selected entries (through the cache, the seed directories and the mirror) and
/// copies each into `--to` under its sha256. Returns 1 when any download failed.
pub(super) async fn prefetch(
    args: &PrefetchArgs,
    env: &AgentsEnv,
    term: &mut Terminal<'_>,
) -> anyhow::Result<u8> {
    let selected = env.select(args.all, &args.ids)?;
    std::fs::create_dir_all(&args.to).with_context(|| format!("cannot create {}", args.to.display()))?;
    let mut failed = 0_usize;
    for (spec, _) in &selected {
        let (artifacts, notes) = artifacts_of(env, spec)?;
        for note in notes {
            writeln!(term.err, "{}: {note}", spec.id)?;
        }
        for artifact in artifacts {
            match fetch_into(env, &artifact, &args.to).await {
                Ok(bytes) => writeln!(
                    term.out,
                    "prefetched {}: {} ({} bytes, sha256 {})",
                    spec.id,
                    artifact.label,
                    bytes,
                    &artifact.sha256[..12.min(artifact.sha256.len())]
                )?,
                Err(err) => {
                    failed += 1;
                    writeln!(term.err, "FAIL {}: {}: {err:#}", spec.id, artifact.label)?;
                }
            }
        }
    }
    Ok(u8::from(failed > 0))
}

/// The artifacts the installer would download for `spec` on this host, and notes about what a seed dir cannot hold.
fn artifacts_of(env: &AgentsEnv, spec: &AgentSpec) -> anyhow::Result<(Vec<Artifact>, Vec<String>)> {
    let host = PlatformKey::host().context("no catalog target exists for this platform")?;
    let mut out = Vec::new();
    let mut notes = Vec::new();
    // The installer's choice: the first runnable method that is not a script, else a lone script.
    let method = spec
        .install
        .iter()
        .find(|m| match m {
            InstallSpec::Binary(b) => b.targets.contains_key(host.as_str()),
            InstallSpec::Script(_) => false,
            _ => true,
        })
        .or_else(|| {
            spec.install.iter().find(|m| spec.install.len() == 1 && matches!(m, InstallSpec::Script(_)))
        });
    match method {
        None if spec.install.is_empty() => {
            notes.push("nothing to prefetch (not a managed install)".to_owned());
        }
        None => notes.push(format!("no install method runs on {host}")),
        Some(InstallSpec::Binary(b)) => {
            let target = &b.targets[host.as_str()];
            push(&mut out, &mut notes, name_of(&target.url), &target.url, target.sha256.as_deref());
        }
        Some(InstallSpec::Script(s)) => {
            push(&mut out, &mut notes, name_of(&s.url), &s.url, s.sha256.as_deref());
        }
        Some(InstallSpec::Npm(n)) => {
            runtime(env, RuntimeId::Node, host, &mut out);
            notes.push(format!(
                "the npm cache of {}@{} is not part of a seed directory; run `install` once online, then keep <data>/cache/npm",
                n.package, n.version
            ));
        }
        Some(InstallSpec::Uv(_)) => {
            runtime(env, RuntimeId::Uv, host, &mut out);
            notes.push("the uv cache is not part of a seed directory; run `install` once online".to_owned());
        }
    }
    Ok((out, notes))
}

fn push(out: &mut Vec<Artifact>, notes: &mut Vec<String>, label: String, url: &str, sha: Option<&str>) {
    match sha {
        Some(sha256) => {
            out.push(Artifact { label, url: url.to_owned(), sha256: sha256.to_ascii_lowercase() });
        }
        None => {
            notes.push(format!("{label} has no pinned checksum; an offline install cannot use it, skipped"));
        }
    }
}

/// Adds the pinned runtime archive of this host.
fn runtime(env: &AgentsEnv, id: RuntimeId, host: PlatformKey, out: &mut Vec<Artifact>) {
    let target = env.runtime_catalog.runtime(id).and_then(|r| r.targets.get(host.as_str()));
    if let Some(t) = target {
        out.push(Artifact {
            label: name_of(&t.url),
            url: t.url.clone(),
            sha256: t.sha256.to_ascii_lowercase(),
        });
    }
}

/// The file name of a URL, without query or fragment.
fn name_of(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.rsplit('/').next().unwrap_or(path).to_owned()
}

/// Fetches one artifact (verified against its sha256) and copies it to `<to>/<sha256>`; returns its size.
async fn fetch_into(env: &AgentsEnv, artifact: &Artifact, to: &Path) -> anyhow::Result<u64> {
    let request = FetchRequest {
        url: artifact.url.clone(),
        sha256: Some(artifact.sha256.clone()),
        label: artifact.label.clone(),
    };
    let fetched = env.downloader.fetch(request, &|_| {}).await?;
    let target = to.join(&fetched.sha256);
    if !target.is_file() {
        let part = to.join(format!(".{}.part", fetched.sha256));
        std::fs::copy(&fetched.path, &part).with_context(|| format!("cannot write {}", part.display()))?;
        std::fs::rename(&part, &target).with_context(|| format!("cannot move into {}", target.display()))?;
    }
    Ok(fetched.bytes)
}
