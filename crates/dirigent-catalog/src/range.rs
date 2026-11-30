//! Node.js version ranges as npm writes them in `engines.node`: `||` alternatives, space-separated AND comparators,
//! `>= > <= < =`, partial versions, `^`, `~`, and `x`, `X` or `*` wildcards.
//!
//! Semantics follow node-semver: a partial bound is zero-filled on the lower side (`>=22.19` is `>=22.19.0`) and
//! widened on the upper side (`<=23` is `<24.0.0`). Only exact `major.minor.patch` versions are accepted as input.

use thiserror::Error;

/// Why a range or a version could not be read.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RangeError {
    /// The range is empty, or one of its alternatives has no comparator.
    #[error("empty range or alternative")]
    Empty,
    /// A comparator or version contains a part that is not a number, a wildcard or an operator.
    #[error("malformed range part {0:?}")]
    Malformed(String),
    /// The version to test is not an exact `major.minor.patch`.
    #[error("version {0:?} is not major.minor.patch")]
    BadVersion(String),
}

/// A version part: a number, or `None` for a wildcard or an omitted part.
type Part = Option<u64>;

/// A possibly partial version as written in a range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Partial {
    major: Part,
    minor: Part,
    patch: Part,
}

/// The operator of one comparator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Eq,
    Gt,
    Ge,
    Lt,
    Le,
    Caret,
    Tilde,
}

/// Tests whether `version` (exact `major.minor.patch`, optional leading `v`) satisfies `range`.
///
/// # Errors
///
/// Returns [`RangeError`] when the range or the version cannot be read. Nothing is guessed.
pub fn node_range_satisfied(range: &str, version: &str) -> Result<bool, RangeError> {
    let v = parse_exact(version)?;
    // Every alternative is read before any is matched, so a malformed later alternative is always an error.
    let alternatives = range.split("||").map(comparators).collect::<Result<Vec<_>, _>>()?;
    Ok(alternatives.iter().any(|comparators| comparators.iter().all(|(op, p)| matches(*op, *p, v))))
}

/// Reads the comparators of one `||` alternative. A bare operator followed by a version (`>= 24`) is joined.
fn comparators(alternative: &str) -> Result<Vec<(Op, Partial)>, RangeError> {
    let tokens: Vec<&str> = alternative.split_whitespace().collect();
    if tokens.is_empty() {
        return Err(RangeError::Empty);
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let token = tokens[i];
        let (op, rest) = split_op(token);
        let (op, rest) = if rest.is_empty() && op != Op::Eq && i + 1 < tokens.len() {
            i += 1;
            (op, tokens[i])
        } else {
            (op, rest)
        };
        if rest.is_empty() {
            // A bare wildcard (`*`, `x`) matches everything; an operator without a version is malformed.
            if is_wildcard(token) {
                out.push((Op::Ge, Partial { major: None, minor: None, patch: None }));
                i += 1;
                continue;
            }
            return Err(RangeError::Malformed(token.to_owned()));
        }
        out.push((op, parse_partial(rest)?));
        i += 1;
    }
    Ok(out)
}

/// Splits the leading operator off a comparator, returning the operator and the version text.
fn split_op(token: &str) -> (Op, &str) {
    for (prefix, op) in [
        (">=", Op::Ge),
        ("<=", Op::Le),
        (">", Op::Gt),
        ("<", Op::Lt),
        ("=", Op::Eq),
        ("^", Op::Caret),
        ("~", Op::Tilde),
    ] {
        if let Some(rest) = token.strip_prefix(prefix) {
            return (op, rest);
        }
    }
    (Op::Eq, token)
}

fn is_wildcard(text: &str) -> bool {
    matches!(text, "*" | "x" | "X")
}

/// Reads `1`, `1.2`, `1.2.3`, `1.x` and `v1.2.3`. A wildcard or an omitted part is `None`.
fn parse_partial(text: &str) -> Result<Partial, RangeError> {
    let body = text.strip_prefix('v').unwrap_or(text);
    if body.is_empty() || is_wildcard(body) {
        return Ok(Partial { major: None, minor: None, patch: None });
    }
    let mut parts = body.split('.');
    let mut next = || -> Result<Part, RangeError> {
        match parts.next() {
            None => Ok(None),
            Some(p) if is_wildcard(p) => Ok(None),
            Some(p) => p.parse::<u64>().map(Some).map_err(|_| RangeError::Malformed(text.to_owned())),
        }
    };
    let major = next()?;
    let minor = next()?;
    let patch = next()?;
    if parts.next().is_some()
        || (minor.is_none() && patch.is_some())
        || (major.is_none() && (minor.is_some() || patch.is_some()))
    {
        return Err(RangeError::Malformed(text.to_owned()));
    }
    Ok(Partial { major, minor, patch })
}

/// Reads an exact version: `major.minor.patch`, optional leading `v`, nothing else.
fn parse_exact(text: &str) -> Result<(u64, u64, u64), RangeError> {
    let body = text.strip_prefix('v').unwrap_or(text);
    let parts: Vec<&str> = body.split('.').collect();
    if parts.len() != 3 {
        return Err(RangeError::BadVersion(text.to_owned()));
    }
    let mut nums = [0_u64; 3];
    for (slot, part) in nums.iter_mut().zip(parts) {
        *slot = part.parse::<u64>().map_err(|_| RangeError::BadVersion(text.to_owned()))?;
    }
    Ok((nums[0], nums[1], nums[2]))
}

/// Zero-fills a partial lower bound.
fn lower(p: Partial) -> (u64, u64, u64) {
    (p.major.unwrap_or(0), p.minor.unwrap_or(0), p.patch.unwrap_or(0))
}

/// Tests one comparator against an exact version.
fn matches(op: Op, p: Partial, v: (u64, u64, u64)) -> bool {
    let Some(major) = p.major else {
        // `*`, `x`, `>=*` and friends match every version.
        return true;
    };
    match op {
        Op::Ge => v >= lower(p),
        Op::Lt => v < lower(p),
        Op::Gt => match (p.minor, p.patch) {
            // `>1` and `>1.x` mean `>=2.0.0`; `>1.2` means `>=1.3.0`.
            (None, _) => v >= (major + 1, 0, 0),
            (Some(minor), None) => v >= (major, minor + 1, 0),
            (Some(_), Some(_)) => v > lower(p),
        },
        Op::Le => match (p.minor, p.patch) {
            (None, _) => v < (major + 1, 0, 0),
            (Some(minor), None) => v < (major, minor + 1, 0),
            (Some(_), Some(_)) => v <= lower(p),
        },
        Op::Eq => match (p.minor, p.patch) {
            (None, _) => v.0 == major,
            (Some(minor), None) => v.0 == major && v.1 == minor,
            (Some(_), Some(_)) => v == lower(p),
        },
        Op::Caret => v >= lower(p) && v < caret_upper(p),
        Op::Tilde => v >= lower(p) && v < tilde_upper(p),
    }
}

/// Exclusive upper bound of `^`: the leftmost non-zero part may not change.
fn caret_upper(p: Partial) -> (u64, u64, u64) {
    let major = p.major.unwrap_or(0);
    match (major, p.minor, p.patch) {
        (m, _, _) if m > 0 => (m + 1, 0, 0),
        (_, None, _) => (1, 0, 0),
        (_, Some(minor), _) if minor > 0 || p.patch.is_none() => (0, minor + 1, 0),
        (_, Some(minor), patch) => (0, minor, patch.unwrap_or(0) + 1),
    }
}

/// Exclusive upper bound of `~`: the minor version may not change when one is given.
fn tilde_upper(p: Partial) -> (u64, u64, u64) {
    let major = p.major.unwrap_or(0);
    match p.minor {
        None => (major + 1, 0, 0),
        Some(minor) => (major, minor + 1, 0),
    }
}
