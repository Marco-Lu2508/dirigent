# P2 git tasks, part 6: browser UI (`dirigent-ui/src/git/`)

Rules: [P2-git-tasks-1.md](P2-git-tasks-1.md). Design: [P2-git-4.md](P2-git-4.md) section 8 (files and components), types
[P2-git-3.md](P2-git-3.md), routes [P2-git-2.md](P2-git-2.md) section 4. UI facts verified in the P2 plan: panels switch through
`state.rs` `enum Panel` and `app.rs`; long lists use `windowing::compute`; no browser storage (`tests/no_browser_storage.rs`); no JavaScript.

UI rules for every task here (they replace "UI test per element" of P1, because the workspace has no browser test runner):

- Every component is a thin Leptos function over a **pure view-model** (functions or structs in the same module or its `*_vm.rs` twin, no `web_sys`, no signals)
  that is unit-tested natively with `cargo test -p dirigent-ui`. The component only maps view-model values to elements and event handlers to `api.rs` calls.
  Browser-only code lives in functions that are `#[cfg(target_arch = "wasm32")]` with a no-op native twin, as `windowing` and `socket` do.
- The wasm gate applies: `just ui-build` and `cargo clippy -p dirigent-ui --target wasm32-unknown-unknown -- -D warnings`.
- Accessibility: every button has a text or `aria-label`; lists are `<ul>` or `<table>` with headings; dialogs have `role="dialog"`, `aria-modal`, a labelled title, a focus trap
  and Escape (the pattern of `sidebar.rs` `focus_by_id` and `trap_tab`; GIT25 copies the two functions into `git/confirm.rs`, so ownership stays clean).
- Text goes through Leptos text nodes only (never `inner_html`), so file content cannot inject markup. A test greps the git UI sources (GIT25 test 6).
- No new dependency except `dirigent-diff` (path crate) in GIT25.

## GIT25 UI shell: panel, state, API wrappers, confirm dialog, stubs (Sonnet; M; wave 1; needs GIT0, GIT0b)

Creates: `crates/dirigent-ui/src/git/{mod,state,api,confirm,changes,commit_box,diff_view,diff_vm,image_diff,log,branches,stash,worktrees,operation}.rs`,
`crates/dirigent-ui/src/git/merge/{mod,state,panes,scroll}.rs`, `crates/dirigent-ui/style/{git_shell,git_changes,diff,git_log,git_stash,git_ops,merge}.css`,
`crates/dirigent-ui/tests/git_ui_sources.rs`.
Every file except `mod.rs`, `state.rs`, `api.rs`, `confirm.rs` and `git_shell.css` is a **stub** that compiles and shows its final public signature with a placeholder body
(`view! { <p class="muted">"Not available yet"</p> }`), so later tasks fill only their own files: `pub fn ChangesTab(ctx: Ctx) -> impl IntoView`, `pub fn CommitBox(ctx: Ctx) -> impl IntoView`,
`pub fn DiffView(file: Signal<FileDiff>, mode: Signal<DiffViewMode>, actions: Option<HunkActions>) -> impl IntoView`
(`pub struct HunkActions { pub stage: Callback<u32>, pub unstage: Callback<u32>, pub discard: Callback<u32> }`, defined in the `diff_view.rs` stub),
`pub fn ImageDiff(old: Option<BlobContent>, new: Option<BlobContent>) -> impl IntoView`, `pub fn LogTab(ctx: Ctx) -> impl IntoView`, `pub fn BranchesTab(ctx: Ctx) -> impl IntoView`,
`pub fn StashTab(ctx: Ctx) -> impl IntoView`, `pub fn WorktreesTab(ctx: Ctx) -> impl IntoView`, `pub fn WorktreeSwitcher(ctx: Ctx) -> impl IntoView` (both in `worktrees.rs`), `pub fn OperationBanner(ctx: Ctx) -> impl IntoView`,
`pub fn MergeEditor(ctx: Ctx, path: String) -> impl IntoView`; `diff_vm.rs` holds `pub struct DiffVm;`; `merge/state.rs` and `merge/scroll.rs` hold empty `pub struct` shells named in
[P2-git-4.md](P2-git-4.md) section 8.
Modifies: `crates/dirigent-ui/src/{main,app,state}.rs`, `crates/dirigent-ui/index.html` (seven `<link data-trunk rel="css" href="style/....css" />` lines),
`crates/dirigent-ui/Cargo.toml` (`dirigent-diff.workspace = true`).
Behaviour:

- `main.rs`: `mod git;`. `state.rs`: `Panel::Git` appended last; field `AppState.git: git::state::GitState` (default); the arm `GlobalEvent::Git(event) => return self.git.apply_event(event)` replaces
  GIT0's empty arm (it returns `Action::None` and sets `git.stale = true`; it never returns `Action::Resync`). `app.rs`: `Panel::Git => view! { <GitPanel ctx=ctx /> }.into_any()` and
  `tab(Panel::Git, "Changes")` with a badge showing `git.changed_count()` (hidden at 0).
- `git/state.rs` (pure): `GitState { repo: Option<RepoRef>, status: Option<RepoStatus>, tab: GitTab, selection: Option<Selection>, diff: Load<FileDiff>, merge_path: Option<String>, stale: bool, busy: u32, seen_revision: u64, notice: Option<String> }`,
  `enum GitTab { Changes, Log, Branches, Stash, Worktrees }`, `enum Load<T> { Idle, Loading, Ready(T), Failed(String) }`, `struct Selection { scope: DiffScope, path: String }`,
  `apply_event(&mut self, &GitEvent) -> Action` (ignores events of other roots; sets `stale` when `revision > seen_revision`), `changed_count()`,
  `groups(&self) -> Groups { conflicts, staged, unstaged, untracked: Vec<StatusEntry> }` (an entry is in `staged` when `index` is `Some` and in `unstaged` when `worktree` is `Some`, in both lists when both;
  untracked entries separate; conflicted entries only in `conflicts`), `select_repo`, `begin()`/`end()` for `busy`.
- `git/api.rs`: one `pub fn <name>(ctx: Ctx, repo: RepoRef, ...)` wrapper per route of [P2-git-2.md](P2-git-2.md) section 4 that reports errors to `ctx.error` (using `crate::api::post`); success updates
  `ctx.state` (`status`, `diff`) and clears `stale`; a 409 on a hunk or resolve request triggers one automatic `refresh(ctx)`; `pub fn refresh(ctx: Ctx)` reloads `git/status` and the selected diff.
  A pure `request_<name>` builder per route returns the body struct and is unit-tested.
- `git/mod.rs`: `GitPanel`: a repository picker (`<select>` over `state.projects` plus the open session's `cwd` when it has no project; the value is a `RepoRef`), a `git/info` check (a clear empty state when
  `installed` is false or `too_old`), a tab bar with `aria-current`, the active tab's component, `OperationBanner`, and, when `git.merge_path` is set, `MergeEditor` in place of the tab area with a
  "Back to changes" button. It calls `refresh` on first show and whenever `stale` is true, plus a 30 s timer while visible (browser part behind the wasm cfg, native twin no-op). Not a repository: a card
  with a "Create repository" button calling `git/init`.
- `git/confirm.rs`: `pub fn ConfirmDialog(title: String, items: Vec<String>, confirm_label: String, on_confirm: Callback<()>, on_cancel: Callback<()>) -> impl IntoView` and the pure
  `pub fn clip_items(items: &[String], max: usize) -> (Vec<String>, usize)` (the first `max` entries and the count of the rest, shown as "and N more").
- `style/git_shell.css`: panel layout, tabs, `.git-list`, buttons, `.git-banner`, `.dialog`, using only custom properties of `theme.css`. The other six CSS files are stubs with a comment.
- `tests/git_ui_sources.rs`: reads every `src/git/**/*.rs` with `std::fs` and asserts none contains `inner_html`, `localStorage`, `sessionStorage` or `eval(`.

Acceptance tests (native `cargo test -p dirigent-ui`):

1. `GitState::groups` for entries (modified-unstaged, staged, both, untracked, conflicted) returns the exact lists described; `changed_count` equals the entry count.
2. `apply_event` of a `Changed` event with a higher revision sets `stale`; the same revision does not; an event for another `root` is ignored.
3. A `state.rs` test folds `ServerMessage::Global { event: GlobalEvent::Git(..) }` through `AppState::on_server_message` and sets `git.stale`.
4. Each request builder in `api.rs` serialises to the JSON of its body in part 3 (golden strings) for 12 representative routes including `RepoRef::Session`.
5. `clip_items` over 12 items with `max 10` returns 10 entries and 2.
6. The source-grep test passes; `just ui-build` and the wasm clippy pass.
7. `[M]` make `groups` put an entry with both index and worktree changes only in `staged`: test 1 fails. `[M]` add `inner_html` to any git file: test 6 fails.

Done when: tests pass; UI gates; the whole `cargo test -p dirigent-ui` still passes.

## GIT26 DiffView, image diff and the tool-card switch (Sonnet; M; wave 2; needs GIT1, GIT3, GIT25)

Modifies: `crates/dirigent-ui/src/git/{diff_view,diff_vm,image_diff}.rs`, `crates/dirigent-ui/style/diff.css`, `crates/dirigent-ui/src/items.rs`, `crates/dirigent-ui/src/main.rs` (remove `mod diff;`).
Deletes: `crates/dirigent-ui/src/diff.rs`.
Behaviour: `diff_vm.rs` (pure): `ROW_HEIGHT_PX: f64 = 20.0`, `OVERSCAN: usize = 10`, `MAX_MOUNTED_ROWS: usize = 120`;
`pub fn visible_rows(total: usize, scroll_top: f64, viewport: f64) -> std::ops::Range<usize>` (fixed row height, computed by arithmetic without allocating `total` values; the length never exceeds `MAX_MOUNTED_ROWS`);
`pub fn spacers(total: usize, range: &Range<usize>) -> (f64, f64)`; `pub fn row_text(row: &RowView) -> String` (prefix `+`, `-` or a space plus the text; hunk headers verbatim);
`pub fn split_by_spans(text: &str, spans: &[Span]) -> Vec<(String, bool)>`; `pub fn collapsed(row_count: usize) -> bool` (true above 400); `pub fn mode_toggle(mode: DiffViewMode) -> DiffViewMode`;
`pub fn data_url(blob: &BlobContent) -> Option<String>` (only `image/png`, `image/jpeg`, `image/gif`, `image/webp` with data present).
`DiffView`: a scroll container with `role="region"` and an `aria-label` of the file path; total rows from `dirigent_diff::layout::row_count(file, mode)`; rows in view from `window_rows(file, mode, range.start, range.len(), word_diff)`;
word spans become `<mark>` elements inside the line, split by `split_by_spans`; a header with the path (`old_path → path` for renames), counts, a split/inline toggle, and a "Whitespace" toggle that re-requests the diff; hunk headers show Stage,
Unstage and Discard buttons when `actions` is `Some`; banners for `truncated`, `binary` (replaced by `ImageDiff` when the path has an image extension) and `submodule`. View mode, context lines, word diff and whitespace come from
`Settings.git` and are changed through the existing settings patch call (read `act_settings.rs` for the pattern first), never stored in the browser.
`ImageDiff`: `<img src=data:...>` per side that has data, `alt` "old" or "new", the byte sizes; a side without data shows "none (added)" or "none (deleted)".
`items.rs`: `ToolContent::Diff { path, old_text, new_text }` builds a `FileDiff` with `dirigent_diff::diff_texts(old.unwrap_or(""), new_text, path, path, &DiffOptions::default())` and renders `DiffView` without hunk actions,
inside a `<details>` when `collapsed(row_count)`. The old `diff.rs` tests live on in `dirigent-diff` (GIT1).
Acceptance tests (native):

1. `visible_rows(10_000, 0.0, 600.0)` is `0..40` (30 visible plus overscan 10); at `scroll_top 100_000.0` the range has at most 50 rows around row 5,000; for any scroll and any viewport up to 4,000 px the length is at most `MAX_MOUNTED_ROWS`; `spacers` plus mounted heights equal `total * 20`.
2. `split_by_spans("let x = 1;", &[Span{start:4,end:5}])` gives `[("let ", false), ("x", true), (" = 1;", false)]`; spans on multi-byte text (`"é a"`) never split a character.
3. `row_text` gives `"+foo"`, `"-bar"`, `" baz"`; an HTML-looking line stays literal text.
4. `data_url` gives `Some("data:image/png;base64,...")` for png and `None` for `image/svg+xml` and for missing data.
5. `collapsed(400)` is false and `collapsed(401)` true; the existing `items` tests pass after `diff.rs` is removed.
6. `window_rows` for 80 rows of a generated 10,000-line `FileDiff` in both modes finishes in under 1 s (stability bound; GIT33 measures the real number).
7. `[M]` return `0..total` from `visible_rows`: test 1 fails. `[M]` accept `image/svg+xml` in `data_url`: test 4 fails.

Done when: tests pass; UI gates.

## GIT27 Changes tab and commit box (Haiku; M; wave 3; needs GIT25, GIT26)

Modifies: `crates/dirigent-ui/src/git/{changes,commit_box}.rs`, `crates/dirigent-ui/style/git_changes.css`. The pure helpers live in a `pub(crate) mod vm { .. }` block at the top of each of the two files (no extra files).
Behaviour (pure view-model in `changes.rs::vm`):

- `rows(groups: &Groups) -> Vec<Row>` with `enum Row { Heading { title: &'static str, count: usize }, File { entry: StatusEntry, group: GroupKind } }` and `enum GroupKind { Conflict, Staged, Unstaged, Untracked }`; headings "Conflicts", "Staged changes", "Changes", "Untracked" appear only for non-empty groups. `status_letter(entry, group) -> char` (`M A D R C T U ?`), `label(entry) -> String` (`old → new` for renames), `next_selection(rows, current, key) -> Option<Selection>` for `j`/`k`, `actions(group) -> &'static [FileAction]` (`Stage` for Unstaged and Untracked, `Unstage` for Staged, `Discard` for Unstaged and Untracked and Staged-added, `Open` for Conflict, `Ignore` for Untracked), `scope_for(group) -> DiffScope` (`Staged` for Staged, `WorkTree` otherwise).
- `ChangesTab`: groups with a "select all" checkbox per group, per-file buttons from `actions`, a click on a row sets `git.selection` and loads `git/diff/file` into `git.diff` (the `DiffView` of GIT26 shows it in a split layout to the right with hunk actions: Stage hunk / Unstage hunk / Discard hunk wired to `api::stage_hunks` etc., `token` from the loaded `FileDiff`), conflicts open the merge editor by setting `git.merge_path` (GIT32), rows windowed through `windowing::compute` above 200 rows (row height 28 px), keyboard: `j`/`k`, `s`, `u`, `d` (discard asks the `ConfirmDialog` with the server preview: the first call goes with `confirm:false`, the dialog lists `files` and `untracked` through `clip_items`, the second call with `confirm:true`).
- `commit_box.rs::vm`: `can_commit(message: &str, staged: usize, amend: bool) -> bool` (message trimmed non-empty and (`staged > 0` or `amend`)), `subject_hint(message: &str) -> SubjectHint { len: usize, too_long: bool }` (over 72 characters), `build_request(repo, message, amend, signoff) -> GitCommitRequest`. `CommitBox`: textarea with `aria-label="Commit message"`, amend and sign-off checkboxes, the staged-file count, a "Generate" button that calls `git/commit-message` with a fresh `request_id` (`uuid`-free: `format!("{now_ms:x}-{counter}")`), shows a spinner and a "Cancel" button calling `git/commit-message/cancel`, names the agent that will receive the staged diff ("Sends the staged diff to <agent>") before the first use in a page session, then fills the textarea; "Commit" calls `git/commit`, clears the box on success, shows hook output from a 400 in a `<pre>` (text node).
The acceptance tests are native and need no server; the end-to-end use of the server routes is proved by GIT34.
Acceptance tests (native):

1. `rows` for groups with 2 staged, 1 unstaged, 0 untracked, 1 conflict gives headings Conflicts, Staged changes, Changes in that order with counts and no Untracked heading.
2. `status_letter`/`label`/`actions`/`scope_for` tables for each group and for a rename.
3. `next_selection` moves down and up, skips headings, stops at the ends.
4. `can_commit("", 3, false)` false, `("x", 0, false)` false, `("x", 0, true)` true, `("  ", 3, false)` false; `subject_hint` flags 73 characters.
5. `build_request` JSON equals the golden body of GIT25's style (amend, signoff, empty paths).
6. A 5,000-row list uses `windowing::compute` and mounts at most 60 rows (pure helper `mounted(rows_total, scroll_top, viewport) -> Range<usize>` tested).
7. `[M]` let `can_commit` ignore the message: test 4 fails. `[M]` map Staged to `DiffScope::WorkTree`: test 2 fails.
Done when: tests pass; UI gates.

## GIT28 Log tab (Haiku; M; wave 3; needs GIT25, GIT26)

Modifies: `crates/dirigent-ui/src/git/log.rs`, `crates/dirigent-ui/style/git_log.css`.
Behaviour: pure `log.rs::vm`: `PAGE: u32 = 100`, `next_offset(loaded: usize) -> u32`, `short(oid: &str) -> &str` (first 8 characters), `relative(time_s: i64, now_s: i64) -> String` (a 20-line function of its own, not imported from `history/view.rs` which belongs to another feature, with the steps "just now", "N min ago", "N h ago", "N d ago", then `YYYY-MM-DD` computed by the civil-from-days algorithm), `refs_label(refs: &[String]) -> Vec<RefChip>` (`RefChip { text, kind: Branch|Tag|Head }`), `graph_hint(c: &CommitInfo) -> &'static str` (`"merge"` for 2+ parents else `"commit"`, shown as text, no graphics).
`LogTab`: author filter input (debounced by 300 ms with the wasm timer), path filter text input, windowed list (28 px rows) of commits with short oid, subject, author, relative time and ref chips, "Load more" appending the next page (`git/log` with `offset = loaded`), click shows the commit: a `git/diff/files` of `DiffScope::Commit { rev }` list and the `DiffView` of the clicked file (read-only), a "Reset to here…" menu with Soft, Mixed, Hard that opens the `ConfirmDialog` with the preview (`git/reset` with `confirm:false`; for Hard only the dialog's confirm button sends `confirm:true`; Soft and Mixed also use the dialog so the user sees the commits that would leave the branch).
Acceptance tests (native):

1. `next_offset(100)` is 100, `next_offset(0)` 0; `short` of a 40-character oid is 8 characters and of a 5-character string is unchanged.
2. `relative` for 10 s, 5 min, 3 h, 2 days and 90 days (`2026-...` date string equals the expected civil date for fixed timestamps incl. a leap day `2028-02-29`).
3. `refs_label` for `["main","tag: v1","origin/main"]` gives Branch, Tag, Branch chips with the `tag: ` prefix removed from the text.
4. `graph_hint` for 0, 1 and 2 parents.
5. Reset request builder: `build_reset(repo, rev, mode, confirm)` JSON equals the golden body; the pure `needs_dialog(mode) -> bool` is true for all three modes.
6. `[M]` return `"commit"` for 2 parents: test 4 fails. `[M]` skip the leap-day rule: test 2 fails.
Done when: tests pass; UI gates.

## GIT29 Branches and stash tabs (Haiku; M; wave 3; needs GIT25, GIT26)

Modifies: `crates/dirigent-ui/src/git/{branches,stash}.rs`, `crates/dirigent-ui/style/git_stash.css`.
Behaviour: pure `branches.rs::vm`: `valid_new_name(name: &str) -> Result<(), &'static str>` mirroring the server rule in the browser for early feedback only (non-empty, <= 200 bytes, no leading `-` or `.`, none of space `~^:?*[\` and no `..`, `@{` or trailing `/` or `.lock`; the server stays authoritative), `sections(list: &BranchList) -> Vec<Section>` (Local with the current branch first, Remote), `row_actions(b: &BranchInfo, current: bool) -> Vec<BranchAction>` (`Checkout` unless current; `OpenWorktree` when `worktree` is `Some` and not the current tree; `Delete` unless current or checked out in a worktree).
`BranchesTab`: lists, "New branch" form (name, start point select, "Switch to it"), checkout (a `GitCheckoutResponse.worktree_path` shows the notice "Branch is checked out in <path>" with a button that selects the worktrees tab), a dirty-tree conflict (409) shows the message with a "Stash and switch" button that repeats the call with `stash_first: true`, delete through the `ConfirmDialog` listing the unique commits of the preview (`force` checkbox shown only after a 409 "not fully merged").
Pure `stash.rs::vm`: `title(e: &StashEntry) -> String` (`stash@{n}: message`), `can_push(message: &str) -> bool` (<= 500 characters, no control characters), `build_push(..)`.
`StashTab`: list, "Stash changes" dialog (message, include untracked, keep index), apply, pop (a response with `completed:false` shows the conflict files and opens the Changes tab), drop and clear through `ConfirmDialog` (preview from `confirm:false`), click shows the stash diff through `git/diff/files` and `git/diff/file` with `DiffScope::Stash { index }`.
Acceptance tests (native):

1. `valid_new_name` accepts `feature/x-1`, `ü`, rejects `-x`, `a..b`, `a b`, `x.lock`, `a/`, `@{x}`, a 201-byte name.
2. `sections` puts the current branch first among locals; `row_actions` for current, other, worktree-held, remote branches equal the expected lists.
3. `title` and `can_push` for 500 and 501 characters and for a newline.
4. Request builders for checkout with and without `stash_first`, push, drop (golden JSON).
5. The pure `merge_notice(resp: &GitOperationResponse) -> Option<String>` returns the conflict list text for `completed:false` and `None` otherwise.
6. `[M]` allow deleting the current branch in `row_actions`: test 2 fails. `[M]` allow a leading `-` in `valid_new_name`: test 1 fails.
Done when: tests pass; UI gates.
