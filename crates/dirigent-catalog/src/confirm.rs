//! The confirmation texts an install can demand, in one place.
//!
//! The server gate, the installer and the method views must all name the same text: for an npm or script
//! entry it is the entry's `confirm` (a script without one names its URL), for a binary without a published
//! checksum it is generated from the artifact name. A client may also confirm with the agent id itself; the
//! installer translates that alias into the text of the method it actually runs.

use dirigent_types::catalog::{InstallSpec, ScriptSpec};

/// The text a binary download without a published checksum demands.
#[must_use]
pub fn binary_text(url: &str) -> String {
    format!("Install {} without a published checksum", file_name(url))
}

/// The text an unverified install script demands: the entry's `confirm`, else a sentence naming its URL.
#[must_use]
pub fn script_text(spec: &ScriptSpec) -> String {
    spec.confirm.clone().unwrap_or_else(|| format!("Run the unverified install script from {}", spec.url))
}

/// The text installing `method` on `platform` demands, if it demands one.
#[must_use]
pub(crate) fn required_text(method: &InstallSpec, platform: &str) -> Option<String> {
    match method {
        InstallSpec::Binary(binary) => {
            let target = binary.targets.get(platform)?;
            target.sha256.is_none().then(|| binary_text(&target.url))
        }
        InstallSpec::Npm(npm) => npm.confirm.clone(),
        InstallSpec::Script(script) => Some(script_text(script)),
        InstallSpec::Uv(_) => None,
    }
}

/// The last path segment of a URL without its query: the name of the artifact.
pub(crate) fn file_name(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or(path).to_owned()
}
