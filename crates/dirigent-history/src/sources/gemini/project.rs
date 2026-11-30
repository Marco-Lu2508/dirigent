// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Where a Gemini CLI chat belongs: the project directory that owns its `chats/` directory, resolved to a working
//! directory through `.project_root`, the `projects.json` alias map, or the session's own `$set.directories`
//! (Codeg `src-tauri/src/parsers/gemini.rs`, `resolve_project_root` and friends, lines 425-493, and the folder
//! logic of `parse_summary_from_value`, lines 646-759).

use std::path::{Path, PathBuf};

use crate::env::SourceEnv;

/// The base directory of gemini-cli's files: `.gemini` under `$GEMINI_CLI_HOME`, else under the home directory.
pub(super) fn base_dir(env: &SourceEnv) -> Option<PathBuf> {
    env.dir_or_home("GEMINI_CLI_HOME", "").map(|home| home.join(".gemini"))
}

/// The project alias of a chat file: the directory name directly above its `chats/` directory.
pub(super) fn alias_of(path: &Path) -> Option<String> {
    let parent = path.parent()?;
    let chats = if parent.file_name()?.to_str()? == "chats" { parent } else { parent.parent()? };
    let alias = chats.parent()?.file_name()?.to_str()?;
    Some(alias.to_owned())
}

/// The working directory of a project alias, from its `.project_root` file under `tmp/` or `history/`, else from
/// `projects.json`, which maps directories to aliases.
pub(super) fn root_of(base: &Path, alias: &str) -> Option<String> {
    for dir in ["tmp", "history"] {
        let file = base.join(dir).join(alias).join(".project_root");
        if let Some(text) =
            std::fs::read_to_string(file).ok().map(|raw| raw.trim().to_owned()).filter(|t| !t.is_empty())
        {
            return Some(text);
        }
    }
    let raw = std::fs::read_to_string(base.join("projects.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    value
        .get("projects")?
        .as_object()?
        .iter()
        .find_map(|(path, mapped)| (mapped.as_str() == Some(alias)).then(|| path.clone()))
}
