//! Project scaffolding (plan `docs/plans/P5-platform.md`, task PFP5, PLAT-10).
//!
//! A template is a directory with a `template.toml` manifest and the files to copy. `scaffold` creates a new
//! directory under a parent that must lie inside the workspace, copies the files with `{{name}}` replaced, and
//! never overwrites an existing file. No shell runs and no hook executes.

pub mod render;
pub mod template;

use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

pub use template::{Template, list_templates, load_template};

/// Errors of scaffolding. No variant carries file contents.
#[derive(Debug, thiserror::Error)]
pub enum ScaffoldError {
    /// The project name is not 1 to 64 characters of `a-z`, `0-9` and `-`.
    #[error("project name is not valid (1 to 64 characters of a-z, 0-9 and -)")]
    InvalidName,
    /// The parent directory is a symbolic link.
    #[error("parent directory is a symbolic link")]
    Symlink,
    /// The parent directory resolves outside the workspace root.
    #[error("parent directory is outside the workspace")]
    OutsideWorkspace,
    /// No bundled template has this identifier.
    #[error("unknown template")]
    UnknownTemplate,
    /// The target directory already exists.
    #[error("target directory already exists")]
    Exists,
    /// A template on disk is malformed or contains an unsafe path or link.
    #[error("template is malformed: {0}")]
    Template(String),
    /// Reading or writing failed.
    #[error("scaffold I/O failed: {0}")]
    Io(#[from] std::io::Error),
}

/// Checks a project name against the allowed charset and length.
///
/// # Errors
///
/// Returns [`ScaffoldError::InvalidName`] when the name is empty, longer than 64 bytes, or contains any character
/// other than `a-z`, `0-9` or `-`.
pub fn validate_name(name: &str) -> Result<(), ScaffoldError> {
    let len_ok = (1..=64).contains(&name.len());
    let chars_ok = name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if len_ok && chars_ok { Ok(()) } else { Err(ScaffoldError::InvalidName) }
}

/// Creates a new project `name` from template `template_id` under `parent_dir`, which is resolved against
/// `workspace`. Returns the canonical path of the new project directory.
///
/// # Errors
///
/// Fails with [`ScaffoldError::InvalidName`] before touching the disk when the name is unsafe, with
/// [`ScaffoldError::Symlink`] when the parent itself is a link, with [`ScaffoldError::OutsideWorkspace`] when the
/// canonical parent is not inside the workspace, and with [`ScaffoldError::Exists`] when the target exists.
pub fn scaffold(
    workspace: &Path,
    parent_dir: &Path,
    templates_root: &Path,
    template_id: &str,
    name: &str,
) -> Result<PathBuf, ScaffoldError> {
    validate_name(name)?;
    let template = load_template(templates_root, template_id)?;

    let parent = workspace.join(parent_dir);
    if fs::symlink_metadata(&parent)?.file_type().is_symlink() {
        return Err(ScaffoldError::Symlink);
    }
    let workspace_canon = fs::canonicalize(workspace)?;
    let parent_canon = fs::canonicalize(&parent)?;
    if !parent_canon.starts_with(&workspace_canon) {
        return Err(ScaffoldError::OutsideWorkspace);
    }

    let target = parent_canon.join(name);
    fs::create_dir(&target).map_err(|err| {
        if err.kind() == std::io::ErrorKind::AlreadyExists {
            ScaffoldError::Exists
        } else {
            ScaffoldError::Io(err)
        }
    })?;

    for (rel, bytes) in &template.files {
        safe_relative(rel)?;
        let dest = target.join(rel);
        if let Some(dir) = dest.parent() {
            fs::create_dir_all(dir)?;
        }
        let out = match std::str::from_utf8(bytes) {
            Ok(text) => render::render_text(text, name).into_bytes(),
            Err(_) => bytes.clone(),
        };
        // `create_new` refuses to overwrite anything that appeared meanwhile.
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&dest)?;
        file.write_all(&out)?;
    }
    Ok(target)
}

/// Rejects any path that is absolute or contains anything other than plain names.
pub(crate) fn safe_relative(rel: &Path) -> Result<(), ScaffoldError> {
    let mut count = 0usize;
    for component in rel.components() {
        match component {
            Component::Normal(_) => count += 1,
            _ => return Err(ScaffoldError::Template(format!("unsafe path {}", rel.display()))),
        }
    }
    if count == 0 {
        return Err(ScaffoldError::Template("empty path".to_owned()));
    }
    Ok(())
}
