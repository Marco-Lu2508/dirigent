//! Confined file access for the agent: reads and writes only inside the session working directory.

use std::path::{Component, Path, PathBuf};

use agent_client_protocol::{Error, ErrorCode};

/// Rejects relative paths and paths that contain `..` components before touching the file system.
fn check_absolute(path: &Path) -> Result<(), Error> {
    if !path.is_absolute() {
        return Err(Error::new(
            ErrorCode::INVALID_PARAMS,
            format!("path must be absolute: {}", path.display()),
        ));
    }
    if path.components().any(|component| matches!(component, Component::ParentDir)) {
        return Err(Error::new(ErrorCode::INVALID_PARAMS, "path must not contain '..'"));
    }
    Ok(())
}

fn outside(path: &Path) -> Error {
    Error::new(
        ErrorCode::INVALID_PARAMS,
        format!("path is outside the session directory: {}", path.display()),
    )
}

/// Resolves a path the agent wants to read. The canonical path (symlinks followed) must lie inside `cwd`.
pub(crate) async fn resolve_read(cwd: &Path, path: &Path) -> Result<PathBuf, Error> {
    check_absolute(path)?;
    let canonical = tokio::fs::canonicalize(path).await.map_err(|error| {
        Error::new(ErrorCode::RESOURCE_NOT_FOUND, format!("cannot read {}: {error}", path.display()))
    })?;
    if !canonical.starts_with(cwd) {
        return Err(outside(path));
    }
    Ok(canonical)
}

/// Resolves a path the agent wants to write. The parent directory must canonicalise inside `cwd`; an existing
/// target is checked too, so a symlink cannot lead outside.
pub(crate) async fn resolve_write(cwd: &Path, path: &Path) -> Result<PathBuf, Error> {
    check_absolute(path)?;
    let Some(file_name) = path.file_name() else {
        return Err(Error::new(ErrorCode::INVALID_PARAMS, "path has no file name"));
    };
    let parent = path.parent().unwrap_or(path);
    let canonical_parent = tokio::fs::canonicalize(parent).await.map_err(|error| {
        Error::new(ErrorCode::INVALID_PARAMS, format!("cannot write into {}: {error}", parent.display()))
    })?;
    if !canonical_parent.starts_with(cwd) {
        return Err(outside(path));
    }
    let target = canonical_parent.join(file_name);
    if let Ok(existing) = tokio::fs::canonicalize(&target).await
        && !existing.starts_with(cwd)
    {
        return Err(outside(path));
    }
    Ok(target)
}

/// Largest file the agent may read in one call. Larger files are refused before they are loaded.
pub(crate) const MAX_READ_BYTES: u64 = 10 * 1024 * 1024;

/// Reads a text file, optionally starting at a 1-based `line` and returning at most `limit` lines.
///
/// # Errors
/// Refuses paths outside `cwd`, and files larger than [`MAX_READ_BYTES`], before reading them.
pub(crate) async fn read_text(
    cwd: &Path,
    path: &Path,
    line: Option<u32>,
    limit: Option<u32>,
) -> Result<String, Error> {
    let resolved = resolve_read(cwd, path).await?;
    let metadata = tokio::fs::metadata(&resolved).await.map_err(|error| {
        Error::new(ErrorCode::INTERNAL_ERROR, format!("cannot read {}: {error}", path.display()))
    })?;
    if metadata.len() > MAX_READ_BYTES {
        return Err(Error::new(
            ErrorCode::INVALID_PARAMS,
            format!("file is larger than {MAX_READ_BYTES} bytes: {}", path.display()),
        ));
    }
    let content = tokio::fs::read_to_string(&resolved).await.map_err(|error| {
        Error::new(ErrorCode::INTERNAL_ERROR, format!("cannot read {}: {error}", path.display()))
    })?;
    if line.is_none() && limit.is_none() {
        return Ok(content);
    }
    let skip = line.map_or(0, |line| usize::try_from(line.saturating_sub(1)).unwrap_or(usize::MAX));
    let take = limit.map_or(usize::MAX, |limit| usize::try_from(limit).unwrap_or(usize::MAX));
    Ok(content.split_inclusive('\n').skip(skip).take(take).collect())
}

/// Writes a text file after the user approved it through the permission path.
///
/// The confinement check runs first: a path outside `cwd` is an error before any
/// approval is asked, and a denied approval never reaches the file system.
///
/// # Errors
/// Propagates the confinement errors of [`resolve_write`] and the denied error of the
/// approval; an approved write that fails is an internal error.
pub(crate) async fn write_approved(
    shared: &crate::shared::Shared,
    path: &Path,
    content: &str,
) -> Result<(), Error> {
    let target = resolve_write(&shared.cwd, path).await?;
    crate::permissions::ask_write(shared, &target).await?;
    tokio::fs::write(&target, content).await.map_err(|error| {
        Error::new(ErrorCode::INTERNAL_ERROR, format!("cannot write {}: {error}", path.display()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn refuses_files_over_the_read_limit_before_reading() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("big.txt");
        // A sparse file: the length is over the limit but no data is written.
        std::fs::File::create(&big).unwrap().set_len(MAX_READ_BYTES + 1).unwrap();
        let error = read_text(dir.path(), &big, None, None).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
        assert!(error.message.contains("larger than"));
    }

    #[tokio::test]
    async fn reads_files_at_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("exact.txt");
        std::fs::File::create(&file).unwrap().set_len(MAX_READ_BYTES).unwrap();
        let content = read_text(dir.path(), &file, None, None).await.unwrap();
        assert_eq!(content.len(), usize::try_from(MAX_READ_BYTES).unwrap());
    }
}
