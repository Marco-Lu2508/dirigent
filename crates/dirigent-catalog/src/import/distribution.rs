//! Custom agents from a pasted registry `distribution` object: the same conversion and rules as a registry import.

use std::collections::BTreeMap;

use dirigent_types::agent::AgentProtocol;
use dirigent_types::catalog::{
    AgentSource, AgentSpec, AuthHints, BinarySpec, BinaryTarget, ChecksumBy, InstallSpec, Launch, Links,
    NpmSpec, Quirks, Trust, UvSpec,
};
use dirigent_types::ids::AgentId;
use serde_json::Value;

use super::registry::host_targets;
use super::{
    ImportError, archive_format, check, pinned, reserved_names, split_package, valid_npm_name,
    valid_python_name,
};
use crate::builtin::Catalog;
use crate::platform::PlatformKey;

/// Builds a custom entry from a registry `distribution` object (`npx`, `uvx` or `binary`).
///
/// `dist` may hold one kind only. `version` is the agent's version, used as the binary version. Built-in ids and
/// aliases are the reserved names.
/// The entry is checked against the catalog rules; a violation is an error, not a warning.
///
/// # Errors
///
/// Returns [`ImportError::Malformed`] for a shape that is not a distribution object, and
/// [`ImportError::Invalid`] for any rule it breaks (http URL, `..` in `cmd`, a range instead of an exact version, a
/// git source, an id equal to a built-in alias).
pub fn spec_from_distribution(
    id: &AgentId,
    name: &str,
    dist: &Value,
    version: Option<&str>,
    host: &PlatformKey,
    allow_http_loopback: bool,
) -> Result<AgentSpec, ImportError> {
    let obj =
        dist.as_object().ok_or_else(|| ImportError::Malformed("distribution must be an object".into()))?;
    let mut install = Vec::new();
    let mut launch = Launch::default();
    let mut unpinned = false;
    if let Some(npx) = obj.get("npx") {
        let (package, args, env) = package_parts(npx)?;
        let (name_part, ver) = split_package(&package, false);
        if !valid_npm_name(&name_part) {
            return Err(ImportError::Malformed(format!("npm package {name_part:?} is not a registry name")));
        }
        exact_or_absent(&name_part, ver.as_deref())?;
        unpinned |= ver.is_none();
        install.push(InstallSpec::Npm(NpmSpec {
            package: name_part,
            version: ver.clone().unwrap_or_default(),
            integrity: None,
            bin: None,
            node: None,
            scripts: Vec::new(),
            companions: Vec::new(),
            confirm: None,
        }));
        launch.args = args;
        launch.env = env;
    }
    if let Some(uvx) = obj.get("uvx") {
        let (package, args, env) = package_parts(uvx)?;
        let (name_part, ver) = split_package(&package, true);
        if !valid_python_name(&name_part) {
            return Err(ImportError::Malformed(format!(
                "Python package {name_part:?} is not a registry name"
            )));
        }
        exact_or_absent(&name_part, ver.as_deref())?;
        unpinned |= ver.is_none();
        install.push(InstallSpec::Uv(UvSpec {
            package: name_part,
            version: ver.clone().unwrap_or_default(),
            python: None,
            cmd: None,
            allow_build: false,
        }));
        launch.args = args;
        launch.env = env;
    }
    if let Some(binary) = obj.get("binary") {
        let targets = binary_targets(binary, host)?;
        if !targets.is_empty() {
            let version = version.unwrap_or_default().to_owned();
            install.push(InstallSpec::Binary(BinarySpec {
                version,
                targets,
                checksum_by: ChecksumBy::Publisher,
            }));
        }
    }
    if install.is_empty() {
        return Err(ImportError::Malformed("no npx, uvx or binary method runs on this host".into()));
    }
    let spec = AgentSpec {
        id: id.clone(),
        name: name.to_owned(),
        description: String::new(),
        protocol: AgentProtocol::Acp,
        source: AgentSource::Distribution,
        registry_id: None,
        aliases: Vec::new(),
        links: Links { docs: String::new(), repository: None },
        license: None,
        trust: Trust::User,
        install,
        system: None,
        launch,
        auth: AuthHints::default(),
        quirks: Quirks::default(),
        verified: None,
        todo: Vec::new(),
    };
    check(&spec, unpinned, reserved_names(Catalog::builtin()), allow_http_loopback)?;
    Ok(spec)
}

/// Reads `package`, `args` and `env` of an npx or uvx object.
/// A version written in a distribution object must be exact; a missing one is allowed and resolved later.
fn exact_or_absent(name: &str, version: Option<&str>) -> Result<(), ImportError> {
    match version {
        Some(v) if pinned(Some(v)).is_none() => {
            Err(ImportError::Malformed(format!("version {v:?} of {name} must be exact (no range or tag)")))
        }
        _ => Ok(()),
    }
}

/// A package spec with its launch arguments and environment.
type PackageParts = (String, Vec<String>, BTreeMap<String, String>);

/// Reads `package`, `args` and `env` of an npx or uvx object.
fn package_parts(value: &Value) -> Result<PackageParts, ImportError> {
    let package = value
        .get("package")
        .and_then(Value::as_str)
        .ok_or_else(|| ImportError::Malformed("npx/uvx needs a package string".into()))?
        .to_owned();
    let args = string_list(value.get("args"))?;
    let env = string_map(value.get("env"))?;
    Ok((package, args, env))
}

/// Converts the `binary` object (platform key to archive) for the targets on `host`.
fn binary_targets(binary: &Value, host: &PlatformKey) -> Result<BTreeMap<String, BinaryTarget>, ImportError> {
    let map = binary.as_object().ok_or_else(|| ImportError::Malformed("binary must be an object".into()))?;
    let mut parsed = BTreeMap::new();
    for (key, raw) in map {
        let archive = raw
            .get("archive")
            .and_then(Value::as_str)
            .ok_or_else(|| ImportError::Malformed(format!("binary {key} needs an archive URL")))?;
        let cmd = raw
            .get("cmd")
            .and_then(Value::as_str)
            .ok_or_else(|| ImportError::Malformed(format!("binary {key} needs a cmd")))?;
        parsed.insert(
            key.clone(),
            crate::import::registry::RegistryBinary {
                archive: archive.to_owned(),
                cmd: cmd.to_owned(),
                sha256: raw.get("sha256").and_then(Value::as_str).map(str::to_owned),
                args: string_list(raw.get("args"))?,
                env: BTreeMap::new(),
            },
        );
    }
    let picked = host_targets(&parsed, host);
    Ok(picked
        .into_iter()
        .map(|(key, t)| {
            (
                key.clone(),
                BinaryTarget {
                    url: t.archive.clone(),
                    sha256: t.sha256.clone(),
                    format: archive_format(&t.archive),
                    cmd: t.cmd.clone(),
                    args: if t.args.is_empty() { None } else { Some(t.args.clone()) },
                },
            )
        })
        .collect())
}

fn string_list(value: Option<&Value>) -> Result<Vec<String>, ImportError> {
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| ImportError::Malformed("args must be strings".into()))
            })
            .collect(),
        Some(_) => Err(ImportError::Malformed("args must be an array".into())),
    }
}

fn string_map(value: Option<&Value>) -> Result<BTreeMap<String, String>, ImportError> {
    match value {
        None | Some(Value::Null) => Ok(BTreeMap::new()),
        Some(Value::Object(map)) => map
            .iter()
            .map(|(k, v)| {
                v.as_str()
                    .map(|s| (k.clone(), s.to_owned()))
                    .ok_or_else(|| ImportError::Malformed("env values must be strings".into()))
            })
            .collect(),
        Some(_) => Err(ImportError::Malformed("env must be an object".into())),
    }
}
