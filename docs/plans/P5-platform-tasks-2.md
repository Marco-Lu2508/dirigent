# P5 platform tasks, part 2: scaffold, sync, UI, pinning, docs, waves

Design: [P5-platform.md](P5-platform.md). Part 1: [P5-platform-tasks-1.md](P5-platform-tasks-1.md) (PF-P0 to PF-P4).
Rules are those of part 1.

## PF-P5 Project boot: scaffold and live preview (PLAT-10) (Haiku; M; wave 2; needs: PF-P0)

Files created: `crates/dirigent-scaffold/Cargo.toml`, `src/lib.rs`, `src/template.rs` (reads `template.toml`), `src/render.rs`
(`{{name}}` substitution only), `templates/web-static/template.toml` and its files, `templates/rust-bin/template.toml` and its
files, `crates/dirigent-server/src/routes/scaffold.rs` (routes of design section 4), `crates/dirigent-server/tests/scaffold.rs`.
Files modified: `crates/dirigent-server/src/routes/mod.rs` (one `mod scaffold;` line).

Behaviour: `POST /api/scaffold` writes a new directory under `parent_dir`, which must be under the workspace root. The
name is validated (`[a-z0-9-]{1,64}`). The template files are copied with `{{name}}` replaced; no other substitution, no
shell hooks. Live preview is the P4 browser pane pointed at the static entry file; the server serves the scaffold directory
read-only under `/api/scaffold/{id}/preview/`.

Acceptance:
1. Setup: a temp workspace. Action: scaffold `web-static` named `demo`. Expect: `index.html` exists and contains `demo`,
   no file was written outside `<workspace>/demo`.
2. Action: name `../escape`. Expect: `ScaffoldError::InvalidName`, nothing created.
3. Action: `parent_dir` is a symlink to `/tmp`. Expect: refused (`ScaffoldError::Symlink`).
4. Action: scaffold `rust-bin` and run `cargo check` on it in the test. Expect: exit 0 (gated behind `#[ignore]` with a
   note, run in CI's dedicated job).
5. Deliberate break: replace `{{name}}` substitution with arbitrary `{{...}}` substitution. Expect: test 1 still passes;
   add a test that `{{env.HOME}}` stays literal. Expect: that test fails with the break, passes with the fix.

Model: Haiku. Size M.

## PF-P6 Configuration sync: directory and WebDAV (PLAT-05, sync half) (Sonnet; L; wave 2; needs: PF-P3)

Files created: `crates/dirigent-backup/src/sync.rs` (`SyncBackend` trait, `DirSync`, `WebDavSync`), `crates/dirigent-backup/tests/sync.rs`,
`crates/dirigent-server/src/routes/sync.rs` (`POST /api/backup/sync/push`, `POST /api/backup/sync/pull`).
Files modified: `crates/dirigent-backup/src/lib.rs` (one `pub mod sync;` line), `crates/dirigent-server/src/routes/mod.rs`
(one `mod sync;` line), `crates/dirigent-backup/Cargo.toml` (HTTP client only if PF-P6 verifies it: MIT/Apache-2.0, pinned,
not in the local cache).

Behaviour: a sync pushes one encrypted backup (PF-P3 output) to the target and pulls it back for restore through the PF-P3
plan. There is no merge of settings: pull shows the dry-run plan and writes only on confirm (design D9). `DirSync` writes
through a temp file and rename. `WebDavSync` requires HTTPS; plain HTTP is refused unless the operator sets a documented
flag. WebDAV credentials come from the secret store.

Acceptance:
1. Setup: a `DirSync` on a temp directory. Action: push, then pull into an empty root. Expect: pulled restore equals the
   source (byte-identical files).
2. Action: a `WebDavSync` pointed at an `http://` URL. Expect: `SyncError::InsecureScheme`, no request sent (the test server
   counts zero requests).
3. Action: a WebDAV test server (local, in-process) returns 500 on PUT. Expect: `SyncError::Remote`, the local backup
   untouched.
4. Action: interrupted write (test hook that fails after the temp file). Expect: no partial file at the target.
5. Deliberate break: write directly to the target without rename. Expect: test 4 fails (partial file visible).

Model: Sonnet (remote state and atomicity). Size L.

## PF-P7 Settings panes: documents, backup, updates (PLAT-06 extension) (Haiku; L; wave 2; needs: PF-P0, PF-P1 to PF-P4 routes)

Files created: `crates/dirigent-ui/src/settings/docs.rs`, `src/settings/backup.rs`, `src/settings/update.rs`,
`style/settings-platform.css`, `crates/dirigent-ui/src/docs_viewer.rs` (preview pane, text and page images, macro notice),
`crates/dirigent-ui/tests/platform_panes.rs` (uses the existing crate test setup, no browser).
Files modified: `crates/dirigent-ui/src/settings/mod.rs` (register three panes; owned by this task in wave 2),
`crates/dirigent-ui/style/settings.css` (import line only, or the new file linked in the existing style chain).

Behaviour: the docs pane shows the converter state, whether it is `preview_unavailable`, and the sandbox-only PDF fallback.
The backup pane has a scope picker, a passphrase field that submits to the secret store route (never stored in the browser),
a restore plan view with a confirm button. The update pane shows current, latest, signed state and rollback. All settings
are server state (PLAT-06): no `localStorage`.

Acceptance:
1. Setup: `cargo test -p dirigent-ui platform_panes`. Action: render the restore plan view with two files. Expect: two
   rows; the confirm button disabled until the checkbox is set.
2. Action: the update pane with `signed: false`. Expect: a warning element, apply button disabled.
3. Action: grep `localStorage` in the three new files. Expect: no matches.
4. Action: grep for string literals in the three panes that are not wrapped by the i18n lookup. Expect: none (uses PF-L check
   from the look plan, which lands later; this test is added to the look plan's CI when it merges).
5. Deliberate break: enable apply with `signed: false`. Expect: test 2 fails.

Model: Haiku. Size L.

## PF-P8 Platform docs, budget check and bench case (Haiku; S; wave 3; needs: PF-P1 to PF-P7)

Files created: `docs/platform/documents.md`, `docs/platform/backup.md`, `docs/platform/updates.md`,
`docs/platform/scaffold.md`, `crates/dirigent-bench/src/cases/docs_preview.rs` (new bench case, design section 6).
Files modified: `docs/FEATURES.md` (status column for DOC-01, DOC-02, PLAT-05, PLAT-10, PLAT-11 only),
`crates/dirigent-bench/src/cases/mod.rs` (one `mod docs_preview;` line).

Acceptance:
1. Setup: `cargo run -p dirigent-bench -- docs_preview`. Action: run on the 10 MB DOCX fixture. Expect: wall time under 2 s
   and RSS of the child under 150 MB (ARCHITECTURE.md section 7 budget).
2. Action: `scripts/check-links.sh docs/platform`. Expect: exit 0 (links resolve).
3. Deliberate break: mark a feature Done in FEATURES.md without its test name. Expect: the feature-status check fails.

Model: Haiku. Size S.

## PF-P9 Agent version pinning (PLAT-11, pinning half) (Haiku; M; wave 2; needs: PF-P0, PF-P4)

Files created: `crates/dirigent-server/src/catalog/pin.rs` (pin lookup and refusal), `crates/dirigent-server/tests/pinning.rs`.
Files modified: `crates/dirigent-server/src/catalog/mod.rs` (one `mod pin;` line), `crates/dirigent-server/src/routes/catalog.rs`
(install route checks the pin; owned by this task in wave 2).

Behaviour: a pinned agent version (design D13) is stored in settings. Install and update of that agent refuse any other
version with `CatalogError::PinnedVersion`. Unpin is an explicit route with confirm. The catalog's sandbox code path is
unchanged (`catalog/sandbox.rs` is not touched).

Acceptance:
1. Setup: pin `agent-x` to `1.2.0`. Action: install `1.3.0`. Expect: `CatalogError::PinnedVersion`, nothing installed.
2. Action: install `1.2.0`. Expect: success.
3. Action: unpin without confirm. Expect: refused, pin unchanged.
4. Deliberate break: skip the pin check in the install route. Expect: test 1 fails.

Model: Haiku. Size M.

## Task table

| Id | Size | Model | Wave | Needs |
|---|---|---|---|---|
| PF-P0 | M | Sonnet | 0 | none |
| PF-P1 | L | Haiku | 1 | PF-P0 |
| PF-P2 | S | Haiku | 1 | PF-P0, P4 CAP-03 on main |
| PF-P3 | L | Sonnet | 1 | PF-P0 |
| PF-P4 | L | Sonnet | 1 | PF-P0 |
| PF-P5 | M | Haiku | 2 | PF-P0 |
| PF-P6 | L | Sonnet | 2 | PF-P3 |
| PF-P7 | L | Haiku | 2 | PF-P0, PF-P1 to PF-P4 |
| PF-P8 | S | Haiku | 3 | PF-P1 to PF-P7 |
| PF-P9 | M | Haiku | 2 | PF-P0, PF-P4 |

## Waves and file ownership

| Wave | Tasks | Ownership |
|---|---|---|
| 0 | PF-P0 | shared contracts, ADR 0003 |
| 1 | PF-P1, PF-P2, PF-P3, PF-P4 | disjoint crates `dirigent-docs`, pack directory, `dirigent-backup`, `dirigent-update`; each adds one `mod` line to `routes/mod.rs`, merged in order P1, P3, P4 |
| 2 | PF-P5, PF-P6, PF-P7, PF-P9 | P5 owns `dirigent-scaffold`, `templates/`, `routes/scaffold.rs`; P6 owns `dirigent-backup/src/sync.rs` (and `lib.rs` line after P3 merged); P7 owns `dirigent-ui/src/settings/{docs,backup,update,mod}.rs`; P9 owns `catalog/pin.rs` and `routes/catalog.rs` |
| 3 | PF-P8 | docs, bench case, `FEATURES.md` status column |

Conflicts: two wave-1 tasks both add a `mod` line to `routes/mod.rs`. Merge order is fixed (P1, P3, P4) and each rebases on
the previous; no task in a wave rewrites that file otherwise.

## Open product questions (platform)

1. Converter for PDF: require poppler on the host or ship it in the container image? (Affects D5 and the install size.)
2. WebDAV: is HTTP over a LAN a supported case, with the flag, or HTTPS only?
3. Update channel: is `stable` the only channel at launch, or do beta builds need a second manifest?
4. Backup passphrase: one per instance, or per scope (settings separate from projects)?
5. Scaffold templates: do users add their own under `~/.dirigent/templates`, or only the bundled set?
