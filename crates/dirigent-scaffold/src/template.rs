//! Loading of bundled templates. A template is a directory holding `template.toml` and the files to copy.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::{ScaffoldError, safe_relative, validate_name};
use dirigent_types::platform::ScaffoldTemplate;

/// The manifest file of a template directory.
pub const MANIFEST: &str = "template.toml";

#[derive(Debug, Deserialize)]
struct Manifest {
    id: String,
    name: String,
    description: String,
}

/// A template loaded into memory: its manifest fields and every file to copy, by relative path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    /// Identifier, equal to the directory name.
    pub id: String,
    /// Name shown in the picker.
    pub name: String,
    /// One-line description.
    pub description: String,
    /// Files to copy, as (relative path, bytes). `template.toml` is not among them.
    pub files: Vec<(PathBuf, Vec<u8>)>,
}

impl Template {
    /// The wire description of this template.
    #[must_use]
    pub fn info(&self) -> ScaffoldTemplate {
        ScaffoldTemplate {
            id: self.id.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
        }
    }
}

/// Loads template `id` from `templates_root`.
///
/// # Errors
///
/// Returns [`ScaffoldError::UnknownTemplate`] for an invalid or missing identifier, and
/// [`ScaffoldError::Template`] when the manifest is malformed, the identifier does not match the directory, or a file
/// is a symlink or has an unsafe path.
pub fn load_template(templates_root: &Path, id: &str) -> Result<Template, ScaffoldError> {
    if validate_name(id).is_err() {
        return Err(ScaffoldError::UnknownTemplate);
    }
    let dir = templates_root.join(id);
    if !dir.is_dir() {
        return Err(ScaffoldError::UnknownTemplate);
    }
    let manifest_text = fs::read_to_string(dir.join(MANIFEST))?;
    let manifest: Manifest =
        toml::from_str(&manifest_text).map_err(|err| ScaffoldError::Template(err.to_string()))?;
    if manifest.id != id {
        return Err(ScaffoldError::Template(format!("manifest id {} does not match {id}", manifest.id)));
    }
    let mut files = Vec::new();
    collect(&dir, Path::new(""), &mut files)?;
    Ok(Template { id: manifest.id, name: manifest.name, description: manifest.description, files })
}

/// Lists every loadable template under `templates_root`, sorted by identifier. Directories without a valid manifest
/// are skipped.
///
/// # Errors
///
/// Returns [`ScaffoldError::Io`] when the root cannot be read.
pub fn list_templates(templates_root: &Path) -> Result<Vec<ScaffoldTemplate>, ScaffoldError> {
    let mut out = Vec::new();
    for entry in fs::read_dir(templates_root)? {
        let entry = entry?;
        let Ok(id) = entry.file_name().into_string() else {
            continue;
        };
        if let Ok(template) = load_template(templates_root, &id) {
            out.push(template.info());
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// Walks `dir` recursively and records every regular file except the manifest at the top level.
fn collect(dir: &Path, rel: &Path, files: &mut Vec<(PathBuf, Vec<u8>)>) -> Result<(), ScaffoldError> {
    for entry in fs::read_dir(dir.join(rel))? {
        let entry = entry?;
        let name = entry.file_name();
        let child_rel = rel.join(&name);
        let kind = fs::symlink_metadata(entry.path())?.file_type();
        if kind.is_symlink() {
            return Err(ScaffoldError::Template(format!(
                "symbolic link in template: {}",
                child_rel.display()
            )));
        }
        if kind.is_dir() {
            collect(dir, &child_rel, files)?;
        } else if kind.is_file() {
            if child_rel.as_os_str() == MANIFEST {
                continue;
            }
            safe_relative(&child_rel)?;
            files.push((child_rel, fs::read(entry.path())?));
        } else {
            return Err(ScaffoldError::Template(format!("unsupported file type: {}", child_rel.display())));
        }
    }
    Ok(())
}
