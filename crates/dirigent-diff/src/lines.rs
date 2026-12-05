//! Line splitting and joining: the only place that decides where a line ends.

/// Splits `text` into lines. Each line keeps its terminator (`\n`, so `\r\n` stays whole); the last
/// line has none when the text does not end with a newline. Empty text gives no lines.
#[must_use]
pub fn split_lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// Joins lines produced by [`split_lines`] back into the original text. For any `x`,
/// `join_lines(&split_lines(x)) == x`.
#[must_use]
pub fn join_lines<S: AsRef<str>>(lines: &[S]) -> String {
    lines.iter().map(AsRef::as_ref).collect()
}
