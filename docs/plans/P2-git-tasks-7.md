# P2 git tasks, part 7: worktrees tab, operation banner, three-pane merge editor

Rules: [P2-git-tasks-1.md](P2-git-tasks-1.md); UI rules: [P2-git-tasks-6.md](P2-git-tasks-6.md) (pure view-models tested natively, no `inner_html`, wasm gate).
Design: [P2-git-4.md](P2-git-4.md) section 8, merge types [P2-git-3.md](P2-git-3.md) 5.2, engine [P2-git-tasks-1.md](P2-git-tasks-1.md) GIT4.

## GIT30 Worktrees tab and operation banner (Haiku; M; wave 2; needs GIT25)

Modifies: `crates/dirigent-ui/src/git/{worktrees,operation}.rs`, `crates/dirigent-ui/style/git_ops.css`, and **one line** in `crates/dirigent-ui/src/composer.rs` (the registration point of this task: `<WorktreeSwitcher ctx=ctx />` next to the composer's existing controls; read the file first and add the line without touching anything else; the chat plan's composer tasks edit the same file, so the reviewer merges the line like a registration point).
Behaviour: pure `worktrees.rs::vm`: `label(w: &WorktreeInfo) -> String` (branch name, or `(detached) <short oid>`, `(main)` suffix for the main tree), `row_actions(w: &WorktreeInfo) -> Vec<WtAction>`
(`Open` = register as project when `project_id` is `None`, `Switch` = select it as the active repository, `Remove` unless `main` or `locked`), `switch_plan(w: &WorktreeInfo, current_project: Option<&ProjectId>) -> SwitchPlan { needs_open: bool, same_project: bool }` (`needs_open` when `w.project_id` is `None`, `same_project` when it equals `current_project`; choosing the current project's own tree does nothing), `slug(branch: &str) -> String` (the rule of `default_worktree_dir`: keeps `[A-Za-z0-9._-]`, other characters become `-`, repeats collapsed,
leading `.` and `-` stripped, at most 60 characters, empty becomes `wt`), `add_valid(branch: &str, new_branch: bool) -> Result<(), &'static str>` (same early check as `branches::valid_new_name`, copied, not imported, so GIT29 and GIT30 stay independent).
`WorktreeSwitcher` (GooeyPi parity: "switch linked git worktrees from the composer"): a compact `<select>` of `Repo::worktrees()` of the open session's project (loaded lazily on focus), shown only when the project is a git repository with more than one worktree. A session's agent runs in one fixed directory, so "switching" means continuing in a new session there: choosing a worktree runs the pure `switch_plan` (below); when `needs_open` it first calls `git/worktree/open`, then creates a session with `CreateSessionRequest { project_id: Some(<worktree project>), ..CreateSessionRequest::new(<current agent>) }` through the existing `actions::create_session` and opens it. The current session stays untouched and appears in the sidebar as before.
`WorktreesTab`: list with branch, path, dirty marker (a `git/worktree/remove` preview is requested only on demand), "Add worktree" dialog (branch, "new branch" checkbox, start point, optional path; shows the default path from `slug` as placeholder text; an "Open as new project" checkbox, default on, runs `git/worktree/open` right after creating, which is the "create a branch worktree as a new workspace" flow), `Open as project` (`git/worktree/open`; the returned project becomes the picker's selection), `Switch`, and `Remove` through the `ConfirmDialog` (first call `confirm:false` lists the dirty files, a second explicit "Force remove" checkbox appears only when the list is non-empty).
Pure `operation.rs::vm`: `banner(status: &RepoStatus) -> Option<Banner { kind: OperationKind, text: String, conflicts: usize, can_continue: bool }>` (`can_continue` = zero conflicted entries), `text` "Merge in progress: N conflicts left" or "Rebase in progress: N conflicts left" (singular for 1).
`OperationBanner`: shown while `status.operation` is `Some`; buttons "Continue" (disabled while conflicts remain, calls `git/continue`), "Abort" (opens the `ConfirmDialog` with the text "Discard the merge and return to the state before it?"; `git/abort` only after confirm), and a list of conflicted files, each opening the merge editor through `git.merge_path = Some(path)`; a `GitOperationResponse` with `completed:false` refreshes and keeps the banner.
Acceptance tests (native):

1. `label` for a branch, a detached tree and the main tree; `row_actions` for main (no Remove), locked (no Remove), unregistered (`Open`), registered (no `Open`).
2. `slug` for `feat/login page`, `..`, `---`, `ü/x`, 100 `a` characters equals the same expected values as GIT12 test 5 (the two tests share the table in a comment: a change in one requires the other).
3. `add_valid` accepts `feat/x`, rejects `-x`, `a..b`, empty.
4. `banner` for a status with `operation: Merge` and two conflicted entries gives text `Merge in progress: 2 conflicts left`, `can_continue == false`; with none `can_continue == true`; with `operation: None` gives `None`; one conflict says `1 conflict left`.
5. Request builders for add, open, remove (golden JSON, `confirm` false and true).
6. `switch_plan` for an unregistered worktree gives `needs_open: true`; for the current project's own tree `same_project: true`; for a registered other tree `needs_open: false`.
7. `[M]` set `can_continue = true` always: test 4 fails. `[M]` allow Remove for main: test 1 fails. `[M]` return `needs_open: false` for unregistered trees: test 6 fails.
Done when: tests pass; UI gates.

## GIT31 Merge editor state machine and scroll sync (Sonnet; M; wave 2; needs GIT4, GIT25)

Modifies: `crates/dirigent-ui/src/git/merge/{state,scroll}.rs` (stubs of GIT25). Creates: nothing (tests are `#[cfg(test)]` modules in the two files plus `crates/dirigent-ui/tests/merge_flow.rs`).
Behaviour: pure code over `dirigent_types::{MergeModel, ChunkChoice, Composed}` and `dirigent_diff::{compose, default_choices}`. No signals, no web types.

```rust
// state.rs
pub enum Side { Ours, Theirs }
pub struct MergeState { /* model, choices, composed, focus, edited, undo, redo */ }
impl MergeState {
    pub fn new(model: MergeModel) -> Self;                         // choices = default_choices, composed = compose(..), focus on the first conflict
    pub fn model(&self) -> &MergeModel;
    pub fn composed(&self) -> &Composed;
    pub fn choices(&self) -> &[ChunkChoice];
    pub fn conflicts(&self) -> Vec<usize>;                         // chunk indices with kind Conflict, in order
    pub fn unresolved(&self) -> Vec<usize>;                        // conflicts whose choice is still Auto
    pub fn choose(&mut self, chunk: usize, choice: ChunkChoice) -> Result<(), MergeStateError>;
    pub fn accept_all(&mut self, side: Side);                      // every Conflict chunk (not OursOnly/TheirsOnly, which already merged) takes the side
    pub fn focus(&self) -> Option<usize>;
    pub fn next_conflict(&mut self) -> Option<usize>;              // wraps around
    pub fn prev_conflict(&mut self) -> Option<usize>;
    pub fn undo(&mut self) -> bool;  pub fn redo(&mut self) -> bool;          // 100 steps
    pub fn reset(&mut self);                                       // back to default_choices, drops manual edits, clears history
    pub fn edit_result(&mut self, text: String);                   // manual edit: choices frozen, composed untouched, edited = Some(text)
    pub fn discard_edits(&mut self);
    pub fn is_edited(&self) -> bool;
    pub fn result_text(&self) -> &str;                             // edited text or composed.text
    pub fn can_save(&self) -> bool;                                // (unresolved is empty and not edited) or (edited and no marker lines)
    pub fn has_markers(text: &str) -> bool;                        // any line starting with "<<<<<<< ", "=======" exactly, or ">>>>>>> "
}
pub enum MergeStateError { OutOfRange, NotAConflict, Frozen }      // choose on a Stable chunk is NotAConflict; choose while edited is Frozen
```
`scroll.rs`: `pub enum Pane { Ours, Base, Theirs, Result }`; `pub fn pane_lines(model: &MergeModel, chunk: usize, pane: Pane) -> &[String]` with the table: Ours pane shows `base` for Stable and TheirsOnly, `ours` for OursOnly, Both and Conflict; Theirs pane shows `base` for Stable and OursOnly,
`theirs` for TheirsOnly and Conflict, `ours` for Both; Base pane always `base`; Result pane is not served here (its line ranges come from `Composed.spans`).
`pub struct Anchor { pub chunk: usize, pub top: [f64; 4] }` (pixel top of the chunk in each pane, order Ours, Base, Theirs, Result) and `pub fn anchors(model: &MergeModel, composed: &Composed, line_h: f64) -> Vec<Anchor>` (cumulative line counts times `line_h`, one extra final anchor for the end),
`pub fn sync_offset(anchors: &[Anchor], from: Pane, to: Pane, scroll_top: f64) -> f64` (find the chunk whose `from` span holds `scroll_top`, interpolate linearly inside the chunk onto the `to` span; clamps at both ends; an empty `anchors` returns `scroll_top`).
Acceptance tests (native; `tests/merge_flow.rs` uses the model of the fixture merge built by `dirigent_diff::merge3` from three literal strings):

1. `new` focuses the first conflict, `unresolved()` equals `conflicts()`, `can_save()` is false; after `choose` for every conflict `can_save()` is true and `composed().text` equals the expected text; `choose` on a Stable chunk is `NotAConflict`, on 99 `OutOfRange`.
2. `accept_all(Ours)` makes the result equal `git merge-file --ours`-style text (the test computes it by composing `Ours` for each conflict); `accept_all(Theirs)` likewise; unrelated `OursOnly`/`TheirsOnly` chunks are unchanged.
3. Undo and redo: five choices, three undos restore the earlier `composed().text`, a new choice clears redo; the 101st step drops the oldest; `undo()` on empty history is `false`.
4. `edit_result("x\n")` freezes: `choose` is `Frozen`, `result_text` is `x\n`, `can_save()` is true; `edit_result` with a `<<<<<<< ours` line gives `can_save() == false` (`has_markers`); `discard_edits` restores the composed text and choices; `reset` returns to the initial state and clears undo.
5. `next_conflict` wraps from the last conflict to the first and `prev_conflict` the other way; with no conflicts both return `None`.
6. `pane_lines` for each chunk kind and pane equals the table (one assertion per cell, 5 kinds x 3 panes).
7. `anchors`/`sync_offset`: a model whose first chunk has 10 base lines, 2 ours lines and 5 theirs lines; scrolling the Ours pane to the middle of that chunk puts the Theirs pane in the middle of its 5 lines; scrolling to the end maps to the end; a round trip `Ours -> Theirs -> Ours` returns the start within 1 px; empty anchors return the input.
8. `has_markers` accepts `=======` only as a whole line and `<<<<<<< x` with a space; a line `<<<<<<<x` or text containing the marker inside a line is not a marker.
9. `[M]` make `accept_all` also overwrite `OursOnly` chunks: test 2 fails. `[M]` let `can_save` ignore `has_markers`: test 4 fails. `[M]` make `sync_offset` return `scroll_top`: test 7 fails.
Done when: tests pass; wasm check of `dirigent-ui`; UI gates.

## GIT32 Merge editor component (Sonnet; L; wave 3; needs GIT25, GIT26, GIT31)

Modifies: `crates/dirigent-ui/src/git/merge/{mod,panes}.rs`, `crates/dirigent-ui/style/merge.css`. Creates: `crates/dirigent-ui/src/git/merge/rows.rs` ... **declared by GIT25 as a stub** (GIT25's file list names `merge/{mod,state,panes,scroll}.rs` only): the pure row builders therefore live in a `pub(crate) mod vm` block at the top of `panes.rs`.
Behaviour: `MergeEditor(ctx, path)` loads `git/conflict/model` (through GIT25's `api::conflict_model`) into a `RwSignal<Load<ConflictModel>>`; when `whole_file_only` is `Some(reason)` it shows the reason text and three buttons from `ConflictSide`
(`Keep ours`, `Keep theirs`, `Delete file`, the first two hidden for `DeleteConflict` where the side that deleted it is a "Keep deleted" button), each calling `git/conflict/side`. Otherwise it builds a `MergeState` (GIT31) and shows:

- a toolbar: file path, "N conflicts left" (`unresolved().len()`), Previous and Next conflict, "Accept all ours", "Accept all theirs", Undo, Redo, "Reset", a "Show base" checkbox (default off), a "Save and mark resolved" button (enabled by `can_save()`; sends `git/conflict/resolve` with `ConflictModel.token` and `result_text()`; on 409 shows "The file changed on disk, reload" with a Reload button that reloads the model and drops local choices), "Back" (asks to confirm when `is_edited()` or any choice differs from default);
- three read-only columns (Ours, optional Base, Theirs) and the result column. Column headers show the labels from the model. Each column renders its lines from `pane_lines` as rows of fixed height 20 px, **windowed with `git::diff_vm::visible_rows`** (at most `MAX_MOUNTED_ROWS` rows mounted per column) and the spacer heights from `spacers`;
  a chunk's rows carry a class and a text label for the kind (`Conflict`, `Ours only`, `Theirs only`, `Both`) so colour is never the only marker; the focused conflict has `aria-current="true"`;
- a gutter between columns with, per non-Stable chunk, buttons "Take ours", "Take theirs", "Both (ours first)", "Both (theirs first)" and "Base" (the last only when the base is shown or the chunk has base lines) that call `choose` with the matching `ChunkChoice`; the button of the current choice has `aria-pressed="true"`;
- the result column: a `<textarea>` (`aria-label="Merged result"`, `spellcheck=false`, wrap off, monospace) whose value is `result_text()`; an `on:input` handler calls `edit_result`; when `is_edited()` a banner "You edited the result by hand; choices are locked" with "Discard manual edits"; the unresolved conflicts of an unedited result show git-style marker text exactly as `compose` produces it;
- scroll sync with `sync_offset` on `scroll` events of any column (a guard flag prevents feedback loops; browser part behind the wasm cfg), keyboard: `n`/`p` next/previous conflict (scrolls the focused chunk into view), `1` take ours, `2` take theirs, `3` both, `z` undo, `Shift+z` redo, active only when focus is inside the editor and not in the textarea.
Pure `panes.rs::vm`: `column_rows(model: &MergeModel, pane: Pane, range: Range<usize>) -> Vec<ColumnRow { line_no: u32, text: String, chunk: usize, kind: ChunkKind }>` (global line numbers per pane, rows of a range of the flattened pane), `column_len(model, pane) -> usize`, `kind_label(kind: ChunkKind) -> &'static str`, `gutter_buttons(chunk: &MergeChunk, show_base: bool, current: &ChunkChoice) -> Vec<GutterButton { label: &'static str, choice: ChunkChoice, pressed: bool }>`, `request_resolve(repo, path, token, text) -> GitConflictResolveRequest`, `key_action(key: &str, shift: bool) -> Option<EditorKey>`.
Acceptance tests (native):

1. `column_len` for each pane of a three-chunk model equals the sum of `pane_lines` lengths; `column_rows(.., 0..column_len)` concatenates to the same lines; a range in the middle returns the right slice with correct 1-based line numbers; a 20,000-line model returns 60 rows for a 60-row range in under 100 ms.
2. `kind_label` for the five kinds; `gutter_buttons` for a Conflict chunk lists ours, theirs, both x2 (and base when `show_base`), exactly one has `pressed` for the current choice (`Auto` presses none).
3. `request_resolve` JSON equals the golden body of `GitConflictResolveRequest`; `key_action("n", false)` is next, `("p", false)` previous, `("1", false)` take ours, `("z", true)` redo, `("q", false)` none.
4. Flow test (`tests/merge_flow.rs` extended by this task, a second file `tests/merge_editor_vm.rs` instead to keep GIT31 the owner of the first): loads the `conflicted_merge` model JSON written by the test, drives `MergeState` through "take theirs" for the one conflict, and the request body built by `request_resolve` carries exactly `composed().text` and the model token.
5. Source test: `merge/*.rs` contain no `inner_html`; the textarea is the only `<textarea>`.
6. `just ui-build` succeeds; wasm clippy passes; the WebAssembly size delta of GIT25 to GIT32 together is reported in the PR (target under 120 KiB compressed for the git UI, [P2-git-4.md](P2-git-4.md) section 10).
7. `[M]` return `base` lines for the Theirs pane of a `TheirsOnly` chunk: tests 1 and 4 of GIT31 and test 1 here fail. `[M]` press no button for the current choice: test 2 fails.
Done when: tests pass; UI gates; manual gate **G-merge**: with the fixture repository of GIT34 open the editor in a real browser, resolve both files, commit; record in the PR (cannot run in CI: no browser driver in the workspace).
