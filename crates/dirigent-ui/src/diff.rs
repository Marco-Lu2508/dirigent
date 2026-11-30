//! Line diffs for file changes shown in tool cards.

use similar::{ChangeTag, TextDiff};

/// Whether a diff line is unchanged, added or removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffTag {
    /// Present in both texts.
    Context,
    /// Only in the new text.
    Added,
    /// Only in the old text.
    Removed,
}

/// One line of a diff, without its line terminator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    /// Kind of line.
    pub tag: DiffTag,
    /// Text of the line.
    pub text: String,
}

/// Computes a line diff from `old` to `new`.
///
/// `old` is `None` for a new file, in which case every line of `new` is reported as added.
#[must_use]
pub fn diff_lines(old: Option<&str>, new: &str) -> Vec<DiffLine> {
    TextDiff::from_lines(old.unwrap_or(""), new)
        .iter_all_changes()
        .map(|change| DiffLine {
            tag: match change.tag() {
                ChangeTag::Equal => DiffTag::Context,
                ChangeTag::Insert => DiffTag::Added,
                ChangeTag::Delete => DiffTag::Removed,
            },
            text: change.value().trim_end_matches(['\r', '\n']).to_owned(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(lines: &[DiffLine], tag: DiffTag) -> usize {
        lines.iter().filter(|line| line.tag == tag).count()
    }

    #[test]
    fn changed_line_is_one_removal_and_one_addition() {
        let lines = diff_lines(Some("a\nb\n"), "a\nc\n");
        assert_eq!(count(&lines, DiffTag::Removed), 1);
        assert_eq!(count(&lines, DiffTag::Added), 1);
        assert_eq!(count(&lines, DiffTag::Context), 1);
        assert!(lines.contains(&DiffLine { tag: DiffTag::Removed, text: "b".into() }));
        assert!(lines.contains(&DiffLine { tag: DiffTag::Added, text: "c".into() }));
    }

    #[test]
    fn new_file_is_all_added() {
        let lines = diff_lines(None, "x\ny\nz\n");
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().all(|line| line.tag == DiffTag::Added));
    }
}
