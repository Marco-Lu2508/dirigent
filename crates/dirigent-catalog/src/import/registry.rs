//! The ACP registry: tolerant parsing of `registry.json`, conversion of its entries into catalog specs, and the
//! views the add dialog lists.

use std::collections::BTreeMap;

use dirigent_types::agent::AgentProtocol;
use dirigent_types::catalog::{
    AgentSource, AgentSpec, AuthHints, BinarySpec, BinaryTarget, ChecksumBy, InstallSpec, Launch, Links,
    NpmSpec, Quirks, Trust, UvSpec,
};
use dirigent_types::ids::AgentId;
use serde::Deserialize;

use super::{
    ImportError, ImportedSpec, archive_format, check, pinned, reserved_names, split_package, valid_npm_name,
    valid_python_name,
};
use crate::builtin::Catalog;
use crate::platform::PlatformKey;

/// One agent of the registry. Unknown fields are ignored.
#[derive(Debug, Clone, Deserialize)]
pub struct RegistryAgent {
    /// Registry id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Version.
    #[serde(default)]
    pub version: String,
    /// Description.
    #[serde(default)]
    pub description: String,
    /// Source repository.
    #[serde(default)]
    pub repository: Option<String>,
    /// Website.
    #[serde(default)]
    pub website: Option<String>,
    /// Licence.
    #[serde(default)]
    pub license: Option<String>,
    /// Ways to run it.
    #[serde(default)]
    pub distribution: Distribution,
}

/// The distribution kinds of a registry agent.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Distribution {
    /// Binary archives by platform key.
    #[serde(default)]
    pub binary: BTreeMap<String, RegistryBinary>,
    /// An npm package run with npx.
    #[serde(default)]
    pub npx: Option<RegistryPackage>,
    /// A Python package run with uvx.
    #[serde(default)]
    pub uvx: Option<RegistryPackage>,
}

/// One platform's binary archive in the registry.
#[derive(Debug, Clone, Deserialize)]
pub struct RegistryBinary {
    /// Download URL.
    pub archive: String,
    /// Program inside the archive.
    pub cmd: String,
    /// Publisher sha256, when published.
    #[serde(default)]
    pub sha256: Option<String>,
    /// Arguments for this platform.
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment for the launch.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// An npm or uv package named in the registry, with `name@version` (or `name==version` for uv).
#[derive(Debug, Clone, Deserialize)]
pub struct RegistryPackage {
    /// Package spec as the registry writes it.
    pub package: String,
    /// Arguments of the launch.
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment of the launch.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// A parsed registry document. `warnings` lists agents that were skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryDoc {
    /// The registry's own version field.
    pub version: String,
    /// Agents that parsed.
    pub agents: Vec<RegistryAgent>,
    /// One line per skipped agent.
    pub warnings: Vec<String>,
}

impl PartialEq for RegistryAgent {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.version == other.version
    }
}

impl Eq for RegistryAgent {}

/// Parses `registry.json`. Unknown fields are ignored; an agent that does not parse is skipped with a warning.
///
/// # Errors
///
/// Returns [`ImportError::Malformed`] when the text is not JSON or has no `agents` array.
pub fn parse_registry(json: &str) -> Result<RegistryDoc, ImportError> {
    let root: serde_json::Value =
        serde_json::from_str(json).map_err(|e| ImportError::Malformed(e.to_string()))?;
    let list = root
        .get("agents")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| ImportError::Malformed("no agents array".into()))?;
    let version = root.get("version").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned();
    let mut agents = Vec::new();
    let mut warnings = Vec::new();
    for (index, raw) in list.iter().enumerate() {
        match serde_json::from_value::<RegistryAgent>(raw.clone()) {
            Ok(agent) => agents.push(agent),
            Err(e) => {
                let id = raw.get("id").and_then(serde_json::Value::as_str).unwrap_or("?");
                warnings.push(format!("agent {index} ({id}) skipped: {e}"));
            }
        }
    }
    Ok(RegistryDoc { version, agents, warnings })
}

/// Converts one registry agent into a validated catalog entry for this host.
///
/// Binary targets are kept only for `host` (same OS and CPU, gnu or musl). An npm or uv package without an exact
/// version is accepted and listed in `unpinned`; it is not resolved here.
///
/// # Errors
///
/// Returns [`ImportError::Malformed`] when no install method runs on this host or a name is not a registry name,
/// and [`ImportError::Invalid`] when the converted entry breaks a catalog rule.
pub fn registry_to_spec(
    a: &RegistryAgent,
    host: &PlatformKey,
    cat: &Catalog,
    allow_http_loopback: bool,
) -> Result<ImportedSpec, ImportError> {
    let mut install = Vec::new();
    let mut unpinned = Vec::new();
    let mut launch = Launch::default();
    let mut missing_checksums = 0;
    let targets = host_targets(&a.distribution.binary, host);
    if !targets.is_empty() {
        let mut map = BTreeMap::new();
        for (key, target) in &targets {
            if target.sha256.is_none() {
                missing_checksums += 1;
            }
            map.insert((*key).clone(), binary_target(target));
        }
        if let Some((_, first)) = targets.first() {
            launch.env.clone_from(&first.env);
        }
        install.push(InstallSpec::Binary(BinarySpec {
            version: a.version.clone(),
            targets: map,
            checksum_by: ChecksumBy::Publisher,
        }));
    }
    if let Some(npx) = &a.distribution.npx {
        let (name, version) = split_package(&npx.package, false);
        if !valid_npm_name(&name) {
            return Err(ImportError::Malformed(format!("npm package name {name:?} is not a registry name")));
        }
        if pinned(version.as_deref()).is_none() {
            unpinned.push(name.clone());
        }
        install.push(InstallSpec::Npm(NpmSpec {
            package: name,
            version: pinned(version.as_deref()).unwrap_or("").to_owned(),
            integrity: None,
            bin: None,
            node: None,
            scripts: Vec::new(),
            companions: Vec::new(),
            confirm: None,
        }));
        launch.args.clone_from(&npx.args);
        launch.env.clone_from(&npx.env);
    }
    if let Some(uvx) = &a.distribution.uvx {
        let (name, version) = split_package(&uvx.package, true);
        if !valid_python_name(&name) {
            return Err(ImportError::Malformed(format!(
                "Python package name {name:?} is not a registry name"
            )));
        }
        if pinned(version.as_deref()).is_none() {
            unpinned.push(name.clone());
        }
        install.push(InstallSpec::Uv(UvSpec {
            package: name,
            version: pinned(version.as_deref()).unwrap_or("").to_owned(),
            python: None,
            cmd: None,
            allow_build: false,
        }));
        launch.args.clone_from(&uvx.args);
        launch.env.clone_from(&uvx.env);
    }
    if install.is_empty() {
        return Err(ImportError::Malformed(format!("no install method of {} runs on this host", a.id)));
    }
    let spec = AgentSpec {
        id: AgentId::new(a.id.clone()),
        name: a.name.clone(),
        description: a.description.clone(),
        protocol: AgentProtocol::Acp,
        source: AgentSource::Registry,
        registry_id: Some(a.id.clone()),
        aliases: Vec::new(),
        links: Links {
            docs: a.website.clone().or_else(|| a.repository.clone()).unwrap_or_default(),
            repository: a.repository.clone(),
        },
        license: a.license.clone(),
        trust: Trust::Community,
        install,
        system: None,
        launch,
        auth: AuthHints::default(),
        quirks: Quirks::default(),
        verified: None,
        todo: Vec::new(),
    };
    let has_unpinned = !unpinned.is_empty();
    check(&spec, has_unpinned, reserved_names(cat), allow_http_loopback)?;
    Ok(ImportedSpec { spec, unpinned, missing_checksums })
}

/// The registry targets that run on `host`: same OS and CPU, and the same libc (gnu or musl).
pub(crate) fn host_targets<'a>(
    targets: &'a BTreeMap<String, RegistryBinary>,
    host: &PlatformKey,
) -> Vec<(&'a String, &'a RegistryBinary)> {
    targets.iter().filter(|(key, _)| PlatformKey::parse(key).is_some_and(|k| same_host(k, host))).collect()
}

fn same_host(key: PlatformKey, host: &PlatformKey) -> bool {
    key.is_musl() == host.is_musl() && key.as_str().split('-').take(2).eq(host.as_str().split('-').take(2))
}

fn binary_target(t: &RegistryBinary) -> BinaryTarget {
    BinaryTarget {
        url: t.archive.clone(),
        sha256: t.sha256.clone(),
        format: archive_format(&t.archive),
        cmd: t.cmd.clone(),
        args: if t.args.is_empty() { None } else { Some(t.args.clone()) },
    }
}
