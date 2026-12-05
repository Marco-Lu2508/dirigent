//! Argument vectors of the diff runs. Each vector is built only from validated parts.

use std::ffi::OsString;

use super::DiffQuery;

/// Options shared by every diff run: no colour, no external or text conversion, and the context size.
fn base(opts: DiffQuery) -> Vec<OsString> {
    let mut v: Vec<OsString> =
        ["diff", "--no-color", "--no-ext-diff", "--no-textconv"].into_iter().map(OsString::from).collect();
    v.push(OsString::from(format!("-U{}", opts.context)));
    if opts.ignore_whitespace {
        v.push(OsString::from("-w"));
    }
    v
}

/// `git diff` between revisions (or the index or the work tree) restricted to `paths`.
///
/// `pre` holds option words such as `--cached`. `revs` follow `--end-of-options`, `paths` follow `--`.
/// With `numstat` the raw and numstat listing is produced (`-M -z`), otherwise the patch.
pub(super) fn revisions(
    opts: DiffQuery,
    pre: &[&str],
    revs: &[String],
    paths: &[String],
    numstat: bool,
) -> Vec<OsString> {
    let mut v = base(opts);
    v.push(OsString::from("-M"));
    if numstat {
        v.extend(["--raw", "--numstat", "-z"].into_iter().map(OsString::from));
    }
    v.extend(pre.iter().map(OsString::from));
    v.push(OsString::from("--end-of-options"));
    v.extend(revs.iter().map(OsString::from));
    v.push(OsString::from("--"));
    v.extend(paths.iter().map(OsString::from));
    v
}

/// `git diff --no-index` of `/dev/null` against an untracked file. Exit code 1 means "differs".
pub(super) fn untracked(opts: DiffQuery, path: &str, numstat: bool) -> Vec<OsString> {
    let mut v = base(opts);
    v.push(OsString::from("--no-index"));
    if numstat {
        v.extend(["--raw", "--numstat", "-z"].into_iter().map(OsString::from));
    }
    v.push(OsString::from("--"));
    v.push(OsString::from("/dev/null"));
    v.push(OsString::from(path));
    v
}
