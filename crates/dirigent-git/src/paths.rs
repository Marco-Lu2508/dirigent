//! Argument hardening: validation of paths, reference names and revisions, and URL redaction.
//!
//! User strings reach git only after one of these checks. Each check is strict on purpose:
//! a value that passes can be placed after `--` or `--end-of-options` without changing meaning.

use crate::error::GitError;

/// Longest accepted relative path, in bytes.
const MAX_PATH_BYTES: usize = 4096;
/// Longest accepted revision expression, in bytes.
const MAX_REV_BYTES: usize = 256;

fn invalid(msg: &str) -> GitError {
    GitError::InvalidInput(msg.to_string())
}

/// Checks a path relative to the repository root.
///
/// Rejects empty paths, absolute paths, `..` and `.` components, empty components, backslashes,
/// NUL and control characters, and paths longer than 4096 bytes.
///
/// # Errors
/// Returns [`GitError::InvalidInput`] when the path fails any rule.
pub fn check_rel_path(p: &str) -> Result<&str, GitError> {
    if p.is_empty() {
        return Err(invalid("empty path"));
    }
    if p.len() > MAX_PATH_BYTES {
        return Err(invalid("path too long"));
    }
    if p.starts_with('/') {
        return Err(invalid("absolute path"));
    }
    if p.contains('\\') {
        return Err(invalid("backslash in path"));
    }
    if p.chars().any(char::is_control) {
        return Err(invalid("control character in path"));
    }
    for component in p.split('/') {
        if matches!(component, "" | "." | "..") {
            return Err(invalid("path component not allowed"));
        }
    }
    Ok(p)
}

/// Checks a branch name lexically, before git is asked (see `Repo::valid_branch_name`).
///
/// Rejects a leading `-`, whitespace, control characters, `..`, `@{`, `//`, and the characters
/// git forbids in refs (`~ ^ : ? * [ \`). Passing this check does not make a name valid; git decides.
///
/// # Errors
/// Returns [`GitError::InvalidInput`] when the name fails any rule.
pub fn check_ref_name(n: &str) -> Result<&str, GitError> {
    if n.is_empty() || n.len() > MAX_PATH_BYTES {
        return Err(invalid("branch name length"));
    }
    if n.starts_with('-') {
        return Err(invalid("branch name starts with '-'"));
    }
    if n.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(invalid("whitespace or control character in branch name"));
    }
    if n.contains("..") || n.contains("@{") || n.contains("//") {
        return Err(invalid("forbidden sequence in branch name"));
    }
    if n.chars().any(|c| matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\')) {
        return Err(invalid("forbidden character in branch name"));
    }
    if n.ends_with('/')
        || n.ends_with('.')
        || n.len() >= 5 && n.is_char_boundary(n.len() - 5) && n[n.len() - 5..].eq_ignore_ascii_case(".lock")
    {
        return Err(invalid("forbidden ending in branch name"));
    }
    Ok(n)
}

/// Checks a revision expression (`HEAD~3`, `origin/main`, `v1.0^{}`, an object id).
///
/// Rejects empty values, a leading `-`, whitespace, control characters, and values longer than 256 bytes.
///
/// # Errors
/// Returns [`GitError::InvalidInput`] when the value fails any rule.
pub fn check_rev(r: &str) -> Result<&str, GitError> {
    if r.is_empty() {
        return Err(invalid("empty revision"));
    }
    if r.len() > MAX_REV_BYTES {
        return Err(invalid("revision too long"));
    }
    if r.starts_with('-') {
        return Err(invalid("revision starts with '-'"));
    }
    if r.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(invalid("whitespace or control character in revision"));
    }
    Ok(r)
}

/// Removes the `user:password@` part of every `scheme://` URL in `s`, keeping the scheme and host.
///
/// `https://u:***@h/x.git` becomes `https://h/x.git`. Text without a URL is returned unchanged.
#[must_use]
pub fn redact_url(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find("://") {
        let (head, tail) = rest.split_at(pos + 3);
        out.push_str(head);
        let end = tail.find(|c: char| c == '/' || c.is_whitespace()).unwrap_or(tail.len());
        let (authority, after) = tail.split_at(end);
        match authority.rfind('@') {
            Some(at) => out.push_str(&authority[at + 1..]),
            None => out.push_str(authority),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_userinfo_only() {
        assert_eq!(redact_url("https://u:***@h/x.git"), "https://h/x.git");
        assert_eq!(redact_url("fatal: https://a:b@h x"), "fatal: https://h x");
        assert_eq!(redact_url("plain text"), "plain text");
    }
}
