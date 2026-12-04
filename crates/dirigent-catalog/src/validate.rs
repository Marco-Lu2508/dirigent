//! Validation rules for catalog entries: what a spec may say before it is installed, launched or shown.

use dirigent_types::catalog::{AgentSpec, InstallSpec, LintLevel, NpmSpec, Trust};
use thiserror::Error;

use crate::platform::PlatformKey;

/// Why catalog data could not be read.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SpecError {
    /// A line is not valid JSON for its kind.
    #[error("line {line}: {message}")]
    Line {
        /// The 1-based line number.
        line: usize,
        /// What the parser said.
        message: String,
    },
    /// Two entries claim the same id, alias or registry id.
    #[error("name {name:?} is claimed by more than one entry")]
    Collision {
        /// The contested name.
        name: String,
    },
}

/// One finding about a spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecIssue {
    /// Error blocks the entry, warning is shown.
    pub level: LintLevel,
    /// The field, for example `install[0].targets.linux-x86_64.url`.
    pub path: String,
    /// What is wrong.
    pub message: String,
}

/// Caller-supplied rules on top of the built-in ones.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rules {
    /// Accept `http://127.0.0.1` and `http://localhost` URLs (tests and local mirrors only).
    pub allow_http_loopback: bool,
    /// Ids, aliases and registry ids already taken by other entries.
    pub reserved_ids: Vec<String>,
}

/// Checks one spec against the catalog rules. An empty result means the spec is valid.
#[must_use]
pub fn validate_spec(spec: &AgentSpec, rules: &Rules) -> Vec<SpecIssue> {
    let mut out = Vec::new();
    check_identity(spec, rules, &mut out);
    for (idx, install) in spec.install.iter().enumerate() {
        check_install(spec, idx, install, rules, &mut out);
    }
    check_env(spec, &mut out);
    check_verified(spec, &mut out);
    out
}

fn check_identity(spec: &AgentSpec, rules: &Rules, out: &mut Vec<SpecIssue>) {
    let id = spec.id.as_str();
    if !is_slug(id) {
        fail(out, "id", "id must match [a-z][a-z0-9-]{0,63}");
    }
    if rules.reserved_ids.iter().any(|taken| taken == id) {
        fail(out, "id", "id is already taken");
    }
    if let Some(registry) = spec.registry_id.as_ref().filter(|r| rules.reserved_ids.contains(r)) {
        fail(out, "registry_id", format!("registry id {registry} is already taken"));
    }
    for (i, alias) in spec.aliases.iter().enumerate() {
        let path = format!("aliases[{i}]");
        if alias == id {
            fail(out, path, "alias equals the entry id");
        } else if rules.reserved_ids.contains(alias) {
            fail(out, path, "alias is already taken");
        }
    }
}

fn check_install(
    spec: &AgentSpec,
    idx: usize,
    install: &InstallSpec,
    rules: &Rules,
    out: &mut Vec<SpecIssue>,
) {
    let base = format!("install[{idx}]");
    match install {
        InstallSpec::Binary(binary) => {
            if !is_exact(&binary.version) {
                fail(out, format!("{base}.version"), "binary version must be exact");
            }
            for (key, target) in &binary.targets {
                let path = format!("{base}.targets.{key}");
                if PlatformKey::parse(key).is_none() {
                    fail(out, path.clone(), "unknown platform key");
                }
                check_url(&format!("{path}.url"), &target.url, rules, out);
                match &target.sha256 {
                    None => warn(out, format!("{path}.sha256"), "no publisher checksum"),
                    Some(hash) if !is_sha256(hash) => {
                        fail(out, format!("{path}.sha256"), "sha256 must be 64 lowercase hex digits");
                    }
                    Some(_) => {}
                }
                check_cmd(&format!("{path}.cmd"), &target.cmd, out);
            }
        }
        InstallSpec::Npm(npm) => check_npm(spec, &base, npm, out),
        InstallSpec::Uv(uv) => {
            if !is_exact(&uv.version) {
                fail(out, format!("{base}.version"), "uv version must be exact");
            }
            if let Some(cmd) = &uv.cmd {
                check_cmd(&format!("{base}.cmd"), cmd, out);
            }
        }
        InstallSpec::Script(script) => {
            check_url(&format!("{base}.url"), &script.url, rules, out);
            match &script.sha256 {
                Some(hash) if !is_sha256(hash) => {
                    fail(out, format!("{base}.sha256"), "sha256 must be 64 lowercase hex digits");
                }
                None if script.confirm.is_none() => {
                    fail(out, format!("{base}.confirm"), "an unpinned script needs a confirm text");
                }
                _ => {}
            }
            check_rel(&format!("{base}.bin"), &script.bin, out);
        }
    }
}

fn check_npm(spec: &AgentSpec, base: &str, npm: &NpmSpec, out: &mut Vec<SpecIssue>) {
    if !is_exact(&npm.version) {
        fail(out, format!("{base}.version"), "npm version must be exact");
    }
    check_integrity(&format!("{base}.integrity"), npm.integrity.as_deref(), out);
    for script in &npm.scripts {
        if *script != npm.package {
            fail(
                out,
                format!("{base}.scripts"),
                format!("script names {script}, not the package {}", npm.package),
            );
        }
    }
    if !npm.scripts.is_empty() && spec.trust == Trust::Community && npm.confirm.is_none() {
        fail(out, format!("{base}.confirm"), "a community package with install scripts needs a confirm text");
    }
    for (i, companion) in npm.companions.iter().enumerate() {
        let path = format!("{base}.companions[{i}]");
        if !is_exact(&companion.version) {
            fail(out, format!("{path}.version"), "companion version must be exact");
        }
        check_integrity(&format!("{path}.integrity"), companion.integrity.as_deref(), out);
    }
}

fn check_integrity(path: &str, integrity: Option<&str>, out: &mut Vec<SpecIssue>) {
    match integrity {
        None => fail(out, path, "npm integrity is required"),
        Some(value) if !value.starts_with("sha512-") => fail(out, path, "integrity must start with sha512-"),
        Some(_) => {}
    }
}

fn check_url(path: &str, url: &str, rules: &Rules, out: &mut Vec<SpecIssue>) {
    let loopback = rules.allow_http_loopback && is_loopback_http(url);
    if !(url.starts_with("https://") || loopback) {
        fail(out, path, "URL must be https");
    }
}

/// Whether `url` is plain `http` to a loopback host (`127.0.0.1`, `localhost` or `[::1]`) on any port, or no port.
/// Userinfo, other hosts and non-numeric ports are refused.
fn is_loopback_http(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return false;
    }
    let (host, port) = if let Some(inner) = authority.strip_prefix('[') {
        let Some((host, after)) = inner.split_once(']') else { return false };
        (host, after)
    } else {
        match authority.find(':') {
            Some(i) => (&authority[..i], &authority[i..]),
            None => (authority, ""),
        }
    };
    let port_ok = port.is_empty()
        || port.strip_prefix(':').is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    port_ok && matches!(host, "127.0.0.1" | "localhost" | "::1")
}

fn check_cmd(path: &str, cmd: &str, out: &mut Vec<SpecIssue>) {
    check_rel(path, cmd, out);
}

fn check_rel(path: &str, rel: &str, out: &mut Vec<SpecIssue>) {
    let unsafe_path = rel.is_empty()
        || rel.starts_with('/')
        || rel.contains('\\')
        || rel.contains(':')
        || rel.split('/').any(|part| part == "..");
    if unsafe_path {
        fail(out, path, "must be a relative path without .. or drive letters");
    }
}

fn check_env(spec: &AgentSpec, out: &mut Vec<SpecIssue>) {
    for name in spec.launch.env.keys() {
        if !is_env_name(name) {
            fail(out, format!("launch.env.{name}"), "environment names are [A-Z_][A-Z0-9_]*");
        }
    }
    for (i, name) in spec.auth.env.iter().enumerate() {
        if !is_env_name(name) {
            fail(out, format!("auth.env[{i}]"), "environment names are [A-Z_][A-Z0-9_]*");
        }
    }
}

fn check_verified(spec: &AgentSpec, out: &mut Vec<SpecIssue>) {
    if let Some(date) = &spec.verified {
        let bytes = date.as_bytes();
        let shape_ok = bytes.len() == 10
            && bytes[4] == b'-'
            && bytes[7] == b'-'
            && bytes.iter().enumerate().all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit());
        if !shape_ok {
            fail(out, "verified", "verified must be YYYY-MM-DD");
        }
    }
}

fn is_slug(id: &str) -> bool {
    let mut chars = id.chars();
    id.len() <= 64
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn is_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase() || c == '_')
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// An exact version: starts with a digit, uses only version characters, and has no `x` or `*` segment.
fn is_exact(version: &str) -> bool {
    version.starts_with(|c: char| c.is_ascii_digit())
        && version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'))
        && !version.split(['.', '+', '-']).any(|seg| seg == "x" || seg == "X")
}

fn is_sha256(hash: &str) -> bool {
    hash.len() == 64 && hash.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

fn fail(out: &mut Vec<SpecIssue>, path: impl Into<String>, message: impl Into<String>) {
    push(out, LintLevel::Error, path, message);
}

fn warn(out: &mut Vec<SpecIssue>, path: impl Into<String>, message: impl Into<String>) {
    push(out, LintLevel::Warn, path, message);
}

fn push(out: &mut Vec<SpecIssue>, level: LintLevel, path: impl Into<String>, message: impl Into<String>) {
    out.push(SpecIssue { level, path: path.into(), message: message.into() });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url_issues(url: &str, allow: bool) -> Vec<SpecIssue> {
        let rules = Rules { allow_http_loopback: allow, reserved_ids: Vec::new() };
        let mut out = Vec::new();
        check_url("url", url, &rules, &mut out);
        out
    }

    #[test]
    fn loopback_http_with_any_port_is_accepted_when_allowed() {
        for url in [
            "http://127.0.0.1/a",
            "http://127.0.0.1:43123/registry.json",
            "http://localhost:8080/x",
            "http://[::1]:9000/agent.tar.gz",
            "http://[::1]/agent.tar.gz",
        ] {
            assert!(url_issues(url, true).is_empty(), "{url} should be accepted");
        }
    }

    #[test]
    fn loopback_http_is_refused_when_not_allowed() {
        for url in ["http://127.0.0.1:43123/x", "http://localhost/x", "http://[::1]:9/x"] {
            assert_eq!(url_issues(url, false).len(), 1, "{url} must be refused");
        }
    }

    #[test]
    fn other_http_hosts_are_refused_even_when_allowed() {
        for url in [
            "http://example.com/x",
            "http://10.0.0.5:8080/x",
            "http://127.0.0.1.evil.example/x",
            "http://localhost.example/x",
            "http://127.0.0.1@evil.example/x",
            "http://127.0.0.1:abc/x",
            "http://127.0.0.1:/x",
            "http://[::1/x",
            "ftp://127.0.0.1/x",
        ] {
            assert_eq!(url_issues(url, true).len(), 1, "{url} must be refused");
        }
    }

    #[test]
    fn https_is_always_accepted() {
        let issues = url_issues("https://example.com/x", false);
        assert!(issues.is_empty(), "https must pass: {issues:?}");
    }
}
