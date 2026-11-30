//! Projects: the directory a session's working directory belongs to, for grouping and filtering.

use std::path::{Path, PathBuf};

/// The project a working directory belongs to: the nearest ancestor of `cwd` (or `cwd` itself) that contains
/// `.git`, else `cwd` unchanged.
///
/// `.git` counts as a directory or a file (git worktrees and submodules leave a file). Only absolute paths are
/// looked up: a relative or empty path is returned as it is, so the result never depends on the process's own
/// working directory. Blocking: one `stat` call per ancestor.
#[must_use]
pub fn project_root(cwd: &Path) -> PathBuf {
    if cwd.is_absolute() {
        for dir in cwd.ancestors() {
            if dir.join(".git").exists() {
                return dir.to_path_buf();
            }
        }
    }
    cwd.to_path_buf()
}

/// `dir` and every ancestor directory of it as strings, nearest first (`/a/b` gives `/a/b`, `/a`, `/`). The
/// index stores them so that filtering by any directory finds the sessions below it with one exact term.
#[must_use]
pub(crate) fn ancestors_of(dir: &str) -> Vec<String> {
    let dir = normalise_dir(dir);
    Path::new(&dir)
        .ancestors()
        .filter_map(|path| path.to_str())
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A directory without trailing separators (`/a/b/` becomes `/a/b`; the root stays `/`).
#[must_use]
pub(crate) fn normalise_dir(dir: &str) -> String {
    let trimmed = dir.trim_end_matches('/');
    if trimmed.is_empty() && dir.starts_with('/') { "/".to_owned() } else { trimmed.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_directory_with_git_is_the_project() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let nested = repo.join("crates/a/src");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        assert_eq!(project_root(&nested), repo);
        assert_eq!(project_root(&repo), repo);
        // A worktree or submodule has a `.git` file.
        let linked = tmp.path().join("linked");
        std::fs::create_dir_all(linked.join("sub")).unwrap();
        std::fs::write(linked.join(".git"), "gitdir: /elsewhere\n").unwrap();
        assert_eq!(project_root(&linked.join("sub")), linked);
    }

    #[test]
    fn without_git_or_with_a_relative_path_the_cwd_is_the_project() {
        let tmp = tempfile::tempdir().unwrap();
        let plain = tmp.path().join("plain/dir");
        std::fs::create_dir_all(&plain).unwrap();
        // A directory that does not exist (the session ran on another machine) is not an error either.
        let gone = Path::new("/definitely/not/here/proj");
        assert_eq!(project_root(gone), gone);
        assert_eq!(project_root(Path::new("relative/dir")), Path::new("relative/dir"));
        assert_eq!(project_root(Path::new("")), Path::new(""));
    }

    #[test]
    fn ancestors_include_the_directory_itself_and_the_root() {
        assert_eq!(ancestors_of("/a/b/"), ["/a/b", "/a", "/"]);
        assert_eq!(ancestors_of("/"), ["/"]);
        let none = ancestors_of("");
        assert!(none.is_empty(), "{none:?}");
        assert_eq!(normalise_dir("///"), "/");
        assert_eq!(normalise_dir("rel/"), "rel");
    }
}
