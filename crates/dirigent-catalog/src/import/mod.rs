//! Import of catalog entries from the ACP registry, pasted distribution JSON and command lines.
//!
//! Every converter returns an [`AgentSpec`] that has passed the catalog rules of [`crate::validate_spec`]. The only
//! network path is [`RegistryClient`]; tests use local fixtures and never download the live registry.

mod client;
mod command;
mod distribution;
mod registry;

pub use client::{RegistryClient, registry_views};
pub use command::{CommandOptions, Lint, spec_from_command_line};
pub use distribution::spec_from_distribution;
pub use registry::{RegistryAgent, RegistryDoc, parse_registry, registry_to_spec};

use dirigent_types::catalog::{AgentSpec, ArchiveFormat, LintLevel};
use thiserror::Error;

use crate::builtin::Catalog;
use crate::validate::{Rules, validate_spec};

/// Why an entry could not be imported.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ImportError {
    /// The input is not JSON, or it lacks the fields the importer needs.
    #[error("malformed input: {0}")]
    Malformed(String),
    /// The converted entry breaks a catalog rule. One message per broken rule.
    #[error("entry is invalid: {}", .0.join("; "))]
    Invalid(Vec<String>),
    /// A command line cannot be run as an agent.
    #[error("command line: {0}")]
    Command(String),
}

/// A converted registry or distribution entry, with what the caller still has to resolve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedSpec {
    /// The entry.
    pub spec: AgentSpec,
    /// npm or uv packages named without an exact version. They are not installable until resolved.
    /// Resolution is NOT done in this module: the npm resolver of CAT-5 (`npm`/`range`, wired after CAT-5 merges)
    /// turns each name into an exact version and integrity. Until CAT-5 is wired, nothing resolves these names, so
    /// the install path (not yet built) must treat the entry as unpinned and refuse it.
    pub unpinned: Vec<String>,
    /// Binary targets on this host that carry no publisher sha256.
    pub missing_checksums: usize,
}

/// Names that an imported entry may not take: built-in ids and aliases.
pub(crate) fn reserved_names(cat: &Catalog) -> Vec<String> {
    cat.agents()
        .iter()
        .flat_map(|agent| std::iter::once(agent.id.as_str().to_owned()).chain(agent.aliases.iter().cloned()))
        .collect()
}

/// Runs the catalog rules on an imported entry and fails on any error.
///
/// Two findings are expected for imports and are dropped: a missing npm `integrity` (it is recorded on the first
/// install, as a checksum is) and, for a package named without a version, the missing exact version.
pub(crate) fn check(
    spec: &AgentSpec,
    unpinned: bool,
    reserved: Vec<String>,
    allow_http_loopback: bool,
) -> Result<(), ImportError> {
    let rules = Rules { allow_http_loopback, reserved_ids: reserved };
    let messages: Vec<String> = validate_spec(spec, &rules)
        .into_iter()
        .filter(|issue| issue.level == LintLevel::Error)
        .filter(|issue| issue.message != "npm integrity is required")
        .filter(|issue| !(unpinned && issue.path.ends_with(".version")))
        .map(|issue| format!("{}: {}", issue.path, issue.message))
        .collect();
    if messages.is_empty() { Ok(()) } else { Err(ImportError::Invalid(messages)) }
}

/// Archive format of a download, from its URL path (query and fragment ignored).
pub(crate) fn archive_format(url: &str) -> ArchiveFormat {
    let path = url.split(['?', '#']).next().unwrap_or(url).to_ascii_lowercase();
    let file = path.rsplit('/').next().unwrap_or_default();
    // Extensions are read from the end: "x.tar.gz" splits into ["gz", "tar", "x"].
    let ext: Vec<&str> = file.rsplitn(3, '.').collect();
    match ext.as_slice() {
        ["gz", "tar", ..] | ["tgz", ..] => ArchiveFormat::TarGz,
        ["bz2", "tar", ..] | ["tbz2", ..] => ArchiveFormat::TarBz2,
        ["zip", ..] => ArchiveFormat::Zip,
        _ => ArchiveFormat::Raw,
    }
}

/// Splits `name@version` (also scoped `@scope/name@version`) or, with `eq_sep`, `name==version`.
/// The version is `None` when none is given. A leading `@` is part of the name, never a separator.
pub(crate) fn split_package(spec: &str, eq_sep: bool) -> (String, Option<String>) {
    if eq_sep && let Some((name, version)) = spec.split_once("==") {
        return (name.to_owned(), Some(version.to_owned()));
    }
    match spec.rfind('@') {
        Some(at) if at > 0 => (spec[..at].to_owned(), Some(spec[at + 1..].to_owned())),
        _ => (spec.to_owned(), None),
    }
}

/// A version the importer accepts as pinned: it starts with a digit (tags such as `latest` do not count).
pub(crate) fn pinned(version: Option<&str>) -> Option<&str> {
    version.filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
}

/// npm package names: optional `@scope/`, then lowercase letters, digits and `-._~`.
pub(crate) fn valid_npm_name(name: &str) -> bool {
    let bare = match name.strip_prefix('@') {
        Some(scoped) => match scoped.split_once('/') {
            Some((scope, pkg)) if !scope.is_empty() && !pkg.is_empty() => {
                return scope.chars().all(is_npm_char) && pkg.chars().all(is_npm_char);
            }
            _ => return false,
        },
        None => name,
    };
    !bare.is_empty() && bare.chars().all(is_npm_char)
}

fn is_npm_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.' | '_' | '~')
}

/// Python distribution names: ASCII letters, digits, `-`, `_` and `.`.
pub(crate) fn valid_python_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}
