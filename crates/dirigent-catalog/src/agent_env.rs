//! The environment an agent process may see: a minimal base plus the names an entry allows.
//!
//! Catalog agents are third-party code. They never inherit the server's environment wholesale: only
//! [`MINIMAL_NAMES`] (PATH, HOME, TMPDIR and the system locale) come from the server process, plus the
//! variables the launch itself carries — the entry's `auth.env` names and the secret names the user stored
//! for this agent. Names that can redirect a loader or a Node runtime (`DIRIGENT_*`, `LD_*`, `DYLD_*`,
//! `NODE_OPTIONS`) are dropped from every layer, so `installed` helpers later in the chain cannot smuggle
//! them back in. Because the ACP spawn inherits the server process minus `DIRIGENT_*` (see
//! `dirigent-acp`), [`remove_prefixes`] additionally enumerates every inherited name that is not kept, so
//! the child ends up with exactly the allowlist even where the environment cannot be cleared.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;

/// The server-process variables every agent and install helper may inherit.
pub const MINIMAL_NAMES: [&str; 7] = ["PATH", "HOME", "TMPDIR", "LANG", "LC_ALL", "LC_CTYPE", "LANGUAGE"];

/// Whether `name` must never reach an agent or an install helper, whatever layer set it.
#[must_use]
pub fn is_blocked(name: &str) -> bool {
    name.starts_with("DIRIGENT_")
        || name.starts_with("LD_")
        || name.starts_with("DYLD_")
        || name == "NODE_OPTIONS"
}

/// The minimal base environment, read through `lookup` (`None` keeps the name unset).
#[must_use]
pub fn minimal_from(lookup: &dyn Fn(&str) -> Option<String>) -> BTreeMap<String, String> {
    MINIMAL_NAMES.iter().filter_map(|name| lookup(name).map(|value| ((*name).to_owned(), value))).collect()
}

/// The minimal base environment of this process, as `(name, value)` pairs for `env_clear` spawns.
#[must_use]
pub fn minimal_os() -> Vec<(String, OsString)> {
    MINIMAL_NAMES
        .iter()
        .filter_map(|name| std::env::var_os(name).map(|value| ((*name).to_owned(), value)))
        .collect()
}

/// Removes every blocked name from `env`.
pub fn scrub(env: &mut BTreeMap<String, String>) {
    env.retain(|name, _| !is_blocked(name));
}

/// Prefixes that strip everything inherited except `keep`: the blocked families unconditionally, plus the
/// exact name of every inherited variable that is not kept. `AgentCommand.env_remove_prefixes` matches by
/// prefix, so an exact name also covers longer names sharing it — over-removal is the safe direction.
#[must_use]
pub fn remove_prefixes(keep: &BTreeSet<String>, inherited: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> =
        vec!["DIRIGENT_".to_owned(), "LD_".to_owned(), "DYLD_".to_owned(), "NODE_OPTIONS".to_owned()];
    for name in inherited {
        if !keep.contains(&name) && !out.iter().any(|prefix| name.starts_with(prefix.as_str())) {
            out.push(name);
        }
    }
    out
}
