//! Merge composer: builds the result text from a merge model and the chosen side of each chunk.

use dirigent_types::merge::{ChunkChoice, ChunkKind, Composed, MergeChunk, MergeModel, ResultSpan};

use crate::lines::{join_lines, split_lines};

/// Labels of the automatic conflict markers in `compose`: ours, base (unused in the two-sided markers), theirs.
const AUTO_LABELS: (&str, &str, &str) = ("ours", "base", "theirs");

/// The choices that take every chunk automatically; the default when no choice was made.
#[must_use]
pub fn default_choices(model: &MergeModel) -> Vec<ChunkChoice> {
    vec![ChunkChoice::Auto; model.chunks.len()]
}

/// Composes the result text. A missing choice means `Auto`. Lines keep their terminators, so the text is the plain
/// concatenation of each chunk's chosen lines. Spans are line ranges of the result, 0-based, end exclusive.
#[must_use]
pub fn compose(model: &MergeModel, choices: &[ChunkChoice]) -> Composed {
    compose_with(model, choices, AUTO_LABELS)
}

/// Git-style conflict markers for every conflict, all unresolved. `labels` are (ours, base, theirs) as in
/// `git merge-file -L`; the two-sided marker form prints only the ours and theirs labels.
#[must_use]
pub fn conflict_markers(model: &MergeModel, labels: (&str, &str, &str)) -> String {
    compose_with(model, &default_choices(model), labels).text
}

/// The shared composition of `compose` and `conflict_markers`.
fn compose_with(model: &MergeModel, choices: &[ChunkChoice], labels: (&str, &str, &str)) -> Composed {
    let mut text = String::new();
    let mut unresolved = Vec::new();
    let mut spans = Vec::with_capacity(model.chunks.len());
    let mut total: usize = 0;
    // True when the text so far ends in a line without its terminator; the next piece then continues that line.
    let mut open_tail = false;
    for (index, chunk) in model.chunks.iter().enumerate() {
        let choice = choices.get(index).unwrap_or(&ChunkChoice::Auto);
        let piece = render(chunk, choice, labels, index, &mut unresolved);
        let continues = usize::from(open_tail && !piece.is_empty());
        let start = total;
        total = start + split_lines(&piece).len() - continues;
        spans.push(ResultSpan {
            chunk: u32::try_from(index).unwrap_or(u32::MAX),
            start_line: u32::try_from(start).unwrap_or(u32::MAX),
            end_line: u32::try_from(total).unwrap_or(u32::MAX),
        });
        if !piece.is_empty() {
            open_tail = !piece.ends_with('\n');
        }
        text.push_str(&piece);
    }
    Composed { text, unresolved, spans }
}

/// The text one chunk contributes for one choice. Records the chunk in `unresolved` when it is a conflict with `Auto`.
fn render(
    chunk: &MergeChunk,
    choice: &ChunkChoice,
    labels: (&str, &str, &str),
    index: usize,
    unresolved: &mut Vec<u32>,
) -> String {
    match choice {
        ChunkChoice::Custom { text } => text.clone(),
        ChunkChoice::Base => join(&chunk.base),
        ChunkChoice::Ours => side(chunk, Side::Ours),
        ChunkChoice::Theirs => side(chunk, Side::Theirs),
        ChunkChoice::OursThenTheirs => both_sides(chunk, Side::Ours, Side::Theirs),
        ChunkChoice::TheirsThenOurs => both_sides(chunk, Side::Theirs, Side::Ours),
        ChunkChoice::Auto => match chunk.kind {
            ChunkKind::Stable => join(&chunk.base),
            ChunkKind::OursOnly | ChunkKind::Both => side(chunk, Side::Ours),
            ChunkKind::TheirsOnly => side(chunk, Side::Theirs),
            ChunkKind::Conflict => {
                unresolved.push(u32::try_from(index).unwrap_or(u32::MAX));
                markers(chunk, labels)
            }
        },
    }
}

/// Which side of a chunk to take.
#[derive(Clone, Copy)]
enum Side {
    Ours,
    Theirs,
}

/// One side's lines. A `Stable` chunk has the base lines on both sides; a `Both` chunk keeps the shared lines in `ours`.
fn side(chunk: &MergeChunk, which: Side) -> String {
    match (chunk.kind, which) {
        (ChunkKind::Stable, _) => join(&chunk.base),
        (ChunkKind::Both, _) | (_, Side::Ours) => join(&chunk.ours),
        (_, Side::Theirs) => join(&chunk.theirs),
    }
}

/// First side then second side. A `Stable` or `Both` chunk has only one distinct side, so it is taken once.
fn both_sides(chunk: &MergeChunk, first: Side, second: Side) -> String {
    if matches!(chunk.kind, ChunkKind::Stable | ChunkKind::Both) {
        return side(chunk, first);
    }
    let mut out = side(chunk, first);
    out.push_str(&side(chunk, second));
    out
}

/// The git-style marker block of a conflict: our lines, a separator, their lines. Each marker starts on its own line,
/// so a side without a final newline gets one inside the block.
fn markers(chunk: &MergeChunk, labels: (&str, &str, &str)) -> String {
    let mut out = format!("<<<<<<< {}\n", labels.0);
    out.push_str(&terminated(&side(chunk, Side::Ours)));
    out.push_str("=======\n");
    out.push_str(&terminated(&side(chunk, Side::Theirs)));
    out.push_str(">>>>>>> ");
    out.push_str(labels.2);
    out.push('\n');
    out
}

/// `text`, with a line terminator added when it is non-empty and does not end with one.
fn terminated(text: &str) -> String {
    let mut out = text.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Joins a chunk's lines.
fn join(lines: &[String]) -> String {
    join_lines(lines)
}
