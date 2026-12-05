//! The three read-only panes and the editable result pane of the merge editor. The `vm` block holds the pure row
//! builders, tested natively; the rendering lives in `view.rs`.

pub(crate) mod vm {
    use std::ops::Range;

    use dirigent_protocol::api::{GitConflictResolveRequest, RepoRef};
    use dirigent_types::merge::{ChunkChoice, ChunkKind, MergeChunk, MergeModel};

    use super::super::scroll::{Pane, pane_lines};

    /// One rendered line of a read-only pane. `text` has no line terminator.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ColumnRow {
        /// Line number in this pane, 1-based.
        pub line_no: u32,
        /// The line without its terminator.
        pub text: String,
        /// Index of the chunk the line belongs to.
        pub chunk: usize,
        /// Kind of that chunk.
        pub kind: ChunkKind,
    }

    /// One button of a chunk's gutter.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct GutterButton {
        /// Button text.
        pub label: &'static str,
        /// The choice the button sends.
        pub choice: ChunkChoice,
        /// True when this is the current choice of the chunk.
        pub pressed: bool,
    }

    /// A key the editor reacts to.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum EditorKey {
        /// Next conflict.
        Next,
        /// Previous conflict.
        Prev,
        /// Take ours in the focused conflict.
        TakeOurs,
        /// Take theirs in the focused conflict.
        TakeTheirs,
        /// Both, ours first.
        Both,
        /// Undo the last choice.
        Undo,
        /// Redo the last undone choice.
        Redo,
    }

    /// Number of lines of a read-only pane over all chunks. `Pane::Result` is served from the composed spans by the
    /// caller, so it has no lines here.
    #[must_use]
    pub fn column_len(model: &MergeModel, pane: Pane) -> usize {
        (0..model.chunks.len()).map(|i| pane_lines(model, i, pane).len()).sum()
    }

    /// The rows of `pane` whose 0-based line index is in `range`, in order. Chunks wholly before the range are skipped.
    #[must_use]
    pub fn column_rows(model: &MergeModel, pane: Pane, range: Range<usize>) -> Vec<ColumnRow> {
        let mut out = Vec::new();
        let mut offset = 0_usize;
        for (chunk, c) in model.chunks.iter().enumerate() {
            let lines = pane_lines(model, chunk, pane);
            let end = offset + lines.len();
            if end <= range.start {
                offset = end;
                continue;
            }
            if offset >= range.end {
                break;
            }
            let from = range.start.saturating_sub(offset);
            let to = range.end.min(end) - offset;
            for (i, line) in lines.iter().enumerate().take(to).skip(from) {
                out.push(ColumnRow {
                    line_no: u32::try_from(offset + i + 1).unwrap_or(u32::MAX),
                    text: line.trim_end_matches(['\n', '\r']).to_owned(),
                    chunk,
                    kind: c.kind,
                });
            }
            offset = end;
        }
        out
    }

    /// The text label of a chunk kind. Colour is never the only marker.
    #[must_use]
    pub fn kind_label(kind: ChunkKind) -> &'static str {
        match kind {
            ChunkKind::Stable => "Unchanged",
            ChunkKind::OursOnly => "Ours only",
            ChunkKind::TheirsOnly => "Theirs only",
            ChunkKind::Both => "Both",
            ChunkKind::Conflict => "Conflict",
        }
    }

    /// The gutter buttons of a chunk: none for `Stable`; otherwise take ours, take theirs, both orders, and base when
    /// the base is shown or the chunk has base lines. Exactly the button of `current` is pressed; `Auto` presses none.
    #[must_use]
    pub fn gutter_buttons(chunk: &MergeChunk, show_base: bool, current: &ChunkChoice) -> Vec<GutterButton> {
        if chunk.kind == ChunkKind::Stable {
            return Vec::new();
        }
        let mut specs: Vec<(&'static str, ChunkChoice)> = vec![
            ("Take ours", ChunkChoice::Ours),
            ("Take theirs", ChunkChoice::Theirs),
            ("Both (ours first)", ChunkChoice::OursThenTheirs),
            ("Both (theirs first)", ChunkChoice::TheirsThenOurs),
        ];
        if show_base || !chunk.base.is_empty() {
            specs.push(("Base", ChunkChoice::Base));
        }
        specs
            .into_iter()
            .map(|(label, choice)| {
                let pressed = &choice == current;
                GutterButton { label, choice, pressed }
            })
            .collect()
    }

    /// Body of `git/conflict/resolve` for the composed text of a file.
    #[must_use]
    pub fn request_resolve(repo: RepoRef, path: &str, token: &str, text: &str) -> GitConflictResolveRequest {
        GitConflictResolveRequest {
            repo,
            path: path.to_owned(),
            token: token.to_owned(),
            text: text.to_owned(),
        }
    }

    /// The editor action of a key. `key` must already be lower-cased by the caller.
    #[must_use]
    pub fn key_action(key: &str, shift: bool) -> Option<EditorKey> {
        Some(match (key, shift) {
            ("n", false) => EditorKey::Next,
            ("p", false) => EditorKey::Prev,
            ("1", false) => EditorKey::TakeOurs,
            ("2", false) => EditorKey::TakeTheirs,
            ("3", false) => EditorKey::Both,
            ("z", false) => EditorKey::Undo,
            ("z", true) => EditorKey::Redo,
            _ => return None,
        })
    }

    #[cfg(test)]
    mod tests {
        use dirigent_types::merge::{MergeChunk, MergeModel};

        use super::*;
        use crate::git::merge::scroll::Pane;

        fn lines(n: usize, tag: &str) -> Vec<String> {
            (0..n).map(|i| format!("{tag}{i}\n")).collect()
        }

        fn chunk(kind: ChunkKind, base: usize, ours: usize, theirs: usize) -> MergeChunk {
            MergeChunk { kind, base: lines(base, "b"), ours: lines(ours, "o"), theirs: lines(theirs, "t") }
        }

        /// Three chunks: a conflict (3 ours, 4 theirs), a stable chunk (2 base) and an ours-only chunk (1 ours).
        fn model() -> MergeModel {
            MergeModel {
                chunks: vec![
                    chunk(ChunkKind::Conflict, 0, 3, 4),
                    chunk(ChunkKind::Stable, 2, 0, 0),
                    chunk(ChunkKind::OursOnly, 1, 1, 1),
                    chunk(ChunkKind::TheirsOnly, 1, 1, 2),
                ],
            }
        }

        #[test]
        fn column_len_and_rows_cover_the_pane() {
            let m = model();
            for pane in [Pane::Ours, Pane::Base, Pane::Theirs] {
                let len = column_len(&m, pane);
                let all = column_rows(&m, pane, 0..len);
                assert_eq!(all.len(), len, "{pane:?}");
                let expected: usize = (0..m.chunks.len()).map(|i| pane_lines(&m, i, pane).len()).sum();
                assert_eq!(len, expected, "{pane:?}");
            }
            assert_eq!(column_len(&m, Pane::Theirs), 4 + 2 + 1 + 2);
        }

        #[test]
        fn middle_range_has_right_slice_and_one_based_numbers() {
            let m = model();
            let rows = column_rows(&m, Pane::Theirs, 2..5);
            let nums: Vec<u32> = rows.iter().map(|r| r.line_no).collect();
            assert_eq!(nums, vec![3, 4, 5]);
            assert_eq!(rows[0].text, "t2");
            assert_eq!(rows[0].chunk, 0);
            assert_eq!(rows[2].chunk, 1, "stable chunk shows base lines in theirs");
        }

        #[test]
        fn twenty_thousand_lines_window_quickly() {
            let big = MergeModel { chunks: vec![chunk(ChunkKind::Stable, 20_000, 0, 0)] };
            let started = std::time::Instant::now();
            let rows = column_rows(&big, Pane::Ours, 10_000..10_060);
            assert_eq!(rows.len(), 60);
            assert_eq!(rows[0].line_no, 10_001);
            assert!(started.elapsed() < std::time::Duration::from_millis(100));
        }

        #[test]
        fn kind_labels_cover_all_five() {
            assert_eq!(kind_label(ChunkKind::Stable), "Unchanged");
            assert_eq!(kind_label(ChunkKind::OursOnly), "Ours only");
            assert_eq!(kind_label(ChunkKind::TheirsOnly), "Theirs only");
            assert_eq!(kind_label(ChunkKind::Both), "Both");
            assert_eq!(kind_label(ChunkKind::Conflict), "Conflict");
        }

        #[test]
        fn gutter_lists_four_buttons_plus_base_and_presses_only_the_current() {
            let c = chunk(ChunkKind::Conflict, 1, 1, 1);
            let buttons = gutter_buttons(&c, false, &ChunkChoice::Theirs);
            let labels: Vec<&str> = buttons.iter().map(|b| b.label).collect();
            assert_eq!(
                labels,
                vec!["Take ours", "Take theirs", "Both (ours first)", "Both (theirs first)", "Base"]
            );
            let pressed: Vec<&str> = buttons.iter().filter(|b| b.pressed).map(|b| b.label).collect();
            assert_eq!(pressed, vec!["Take theirs"]);
            let auto = gutter_buttons(&c, false, &ChunkChoice::Auto);
            assert!(auto.iter().all(|b| !b.pressed), "Auto presses none");
            let no_base = gutter_buttons(&chunk(ChunkKind::Conflict, 0, 1, 1), false, &ChunkChoice::Auto);
            assert_eq!(no_base.len(), 4, "no base button without base lines and without show_base");
            assert_eq!(gutter_buttons(&chunk(ChunkKind::Stable, 1, 1, 1), true, &ChunkChoice::Auto).len(), 0);
        }

        #[test]
        fn resolve_body_and_key_map() {
            use dirigent_protocol::api::RepoRef;
            use dirigent_types::ProjectId;
            let repo = RepoRef::Project { project_id: ProjectId::new("p1"), worktree: None };
            let req = request_resolve(repo, "a.txt", "tok", "x\n");
            let json = serde_json::to_value(&req).unwrap_or_default();
            assert_eq!(json["path"], "a.txt");
            assert_eq!(json["token"], "tok");
            assert_eq!(json["text"], "x\n");
            assert_eq!(key_action("n", false), Some(EditorKey::Next));
            assert_eq!(key_action("p", false), Some(EditorKey::Prev));
            assert_eq!(key_action("1", false), Some(EditorKey::TakeOurs));
            assert_eq!(key_action("z", true), Some(EditorKey::Redo));
            assert_eq!(key_action("q", false), None);
        }

        /// Flow: merge3 of the fixture strings, take theirs for the conflict, and the resolve body carries the
        /// composed text and the model token.
        #[test]
        fn flow_take_theirs_then_resolve_body_carries_composed_text() {
            use dirigent_diff::merge3::{MergeOptions, merge3};
            use dirigent_protocol::api::RepoRef;
            use dirigent_types::ProjectId;

            use crate::git::merge::state::MergeState;

            let base = "one\ntwo\nthree\nfour\nfive\n";
            let ours = "ONE\ntwo\nthree\nFOUR-OURS\nfive\n";
            let theirs = "one\ntwo\nthree\nFOUR-THEIRS\nfive\nsix\n";
            let Ok(model) = merge3(base, ours, theirs, &MergeOptions::default()) else {
                panic!("fixture merges");
            };
            let mut state = MergeState::new(model);
            let conflicts = state.conflicts();
            assert_eq!(conflicts.len(), 1, "the fixture has one conflict");
            assert!(state.choose(conflicts[0], ChunkChoice::Theirs).is_ok());
            let repo = RepoRef::Project { project_id: ProjectId::new("p1"), worktree: None };
            let req = request_resolve(repo, "f.txt", "tok-1", state.composed().text.as_str());
            assert_eq!(req.text, state.composed().text);
            assert_eq!(req.token, "tok-1");
            assert!(req.text.contains("FOUR-THEIRS"), "{}", req.text);
            assert!(!MergeState::has_markers(&req.text));
        }
    }
}
