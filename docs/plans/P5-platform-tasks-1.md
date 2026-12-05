# P5 platform tasks, part 1: contracts, documents, skills, backup, updates

Design: [P5-platform.md](P5-platform.md) (decisions D1-D14). Task files: this one (PF-P0 to PF-P4) and
[tasks-2](P5-platform-tasks-2.md) (PF-P5 to PF-P8, task table, waves, file ownership).

## Rules for every task

- Follow [../../AGENTS.md](../../AGENTS.md) and the builder brief. Branch `feat/PF-P<n>-<slug>`, Conventional Commit naming the
  task, for example `feat(docs): OOXML text reader (PF-P1)`.
- Shared crates (`dirigent-types`, `dirigent-protocol`) change only in PF-P0.
- Tests never use the network. Conversion tests use fixtures written by the test, never copied from a user's file.
- Every new crate is a workspace member with `publish = false` and a licence field of `MIT OR Apache-2.0`.
- Every task changes fewer than 1 500 lines.

## PF-P0 Contract additions (Sonnet; M; wave 0; needs: none)

Files modified: `crates/dirigent-types/src/settings.rs` (add `DocsSettings`, `BackupSettings`, `UpdateSettings` fields to
`Settings`), `crates/dirigent-types/src/platform.rs` (new: `DocPreview`, `DocKind`, `BackupScope`, `BackupReport`,
`RestorePlan`, `UpdateStatus`, `InstallType`, `ScaffoldTemplate`), `crates/dirigent-types/src/lib.rs` (one `mod` line),
`crates/dirigent-protocol/src/routes.rs` (route constants for section 4 of the design), `docs/adr/0004-document-preview.md` (0003 is the media plan's browser-audio ADR).

Behaviour: types only, with `serde` derives in the same style as `settings.rs`. Defaults: docs converter off, backup
directory unset, update channel `stable`. `UpdateStatus` carries `current`, `latest`, `pinned: Option<String>`, `signed: bool`.

Acceptance:
1. Setup: `cargo test -p dirigent-types`. Action: serialise a default `Settings`, deserialise it. Expect: round trip equal.
2. Action: deserialise a settings JSON without the new keys. Expect: defaults fill in, no error (old instances stay readable).
3. Deliberate break: remove `#[serde(default)]` on `DocsSettings`. Expect: test 2 fails.
4. Setup: `cargo test -p dirigent-protocol`. Expect: route constants compile and match the strings in design section 4.

Model: Sonnet (shared contract, serde compatibility). Size M.

## PF-P1 Document preview: OOXML and PDF (Haiku; L; wave 1; needs: PF-P0)

Files created: `crates/dirigent-docs/Cargo.toml`, `crates/dirigent-docs/src/lib.rs`, `src/ooxml.rs` (DOCX, XLSX, PPTX text and
macro detection), `src/pdf.rs` (external `pdftotext` and `pdftoppm`), `src/convert.rs` (child process, timeout, caps),
`src/limits.rs`, `tests/fixtures.rs`, `tests/ooxml.rs`, `tests/pdf.rs`.
Files modified: `crates/dirigent-server/src/routes/mod.rs` (one `mod docs;` line), `crates/dirigent-server/src/routes/docs.rs`
(new: `GET /api/docs/{id}/preview` and `/raw`), `crates/dirigent-server/Cargo.toml` (path dependency on `dirigent-docs`).

Behaviour: OOXML is read as ZIP with `zip` (deflate only, existing pin). Only `word/document.xml`, `xl/sharedStrings.xml`
and `ppt/slides/slideN.xml` are parsed. XML parsing uses `quick-xml`, which is not in the local cache: verify in PF-P1 that it
is MIT or Apache-2.0 and that `quick_xml::Reader::read_event_into` exists in the version pinned. Macro parts are reported,
never parsed. The PDF path runs `pdftotext` and `pdftoppm` as child processes; if the tool is absent the route returns
`preview_unavailable` and the raw route serves the file with the headers of design D5.

Limits (design D4): 50 MB input, 256 MB output, 1 000 ZIP entries, 20 s timeout, child environment cleared with fixed `PATH`.

Security: canonical path under the workspace root, symlinks rejected, ZIP entries with `..` or an absolute name refused.

Acceptance:
1. Setup: fixtures built in the test (a minimal DOCX zip with one paragraph). Action: `cargo test -p dirigent-docs ooxml`.
   Expect: text equals the paragraph; `macros_present` false.
2. Action: a fixture containing `word/vbaProject.bin`. Expect: `macros_present` true, the binary is not read.
3. Action: a ZIP with an entry named `../evil`. Expect: `DocsError::UnsafeEntry`, no file written.
4. Action: a 60 MB input. Expect: `DocsError::TooLarge` before any parsing.
5. Action: a PDF with `pdftotext` absent (`PATH` set to an empty directory). Expect: `preview_unavailable`; `/raw` returns
   200 with `Content-Security-Policy: sandbox`.
6. Deliberate break: skip the timeout. Expect: a sleeping fake converter (test helper) keeps the test running, so a run
   with a 2 s timeout fails. Restore and confirm it returns `DocsError::Timeout` within 3 s.

Model: Haiku (parser work with a fixed design). Size L. Budget check in PF-P8.

## PF-P2 Research skills for any agent (DOC-02) (Haiku; S; wave 1; needs: PF-P0, P4 CAP-03 on main)

Files created: `packs/research/manifest.toml`, `packs/research/skills/web-research/SKILL.md`,
`packs/research/skills/citation-check/SKILL.md`, `packs/research/skills/source-table/SKILL.md`,
`crates/dirigent-server/tests/research_pack.rs`.
Files modified: none outside the pack directory and its test.

Behaviour: the pack is an ordinary CAP-03 skill pack with tag `research`. Install, adopt and removal go through the CAP-03
code; DOC-02 adds no install path (design D6). Each skill is plain Markdown with no scripts. CAP-03's installer function is
not on main yet, so the test is written against the trait name from the P4 plan and marked `verify in PF-P2`.

Acceptance:
1. Setup: a temp agent directory. Action: install the `research` pack for one agent. Expect: three skill directories
   present under the agent's skill root.
2. Action: remove the pack. Expect: directory empty, no residue (the CAP-03 rule).
3. Action: install for two agents. Expect: both agents list the pack; removing it for one leaves the other intact.
4. Deliberate break: add a `scripts/` directory to a skill. Expect: manifest validation rejects it.

Model: Haiku. Size S.

## PF-P3 Backup archive, encryption and restore (Sonnet; L; wave 1; needs: PF-P0)

Files created: `crates/dirigent-backup/Cargo.toml`, `src/lib.rs`, `src/archive.rs` (tar-like writer over `zip` or a
length-prefixed stream), `src/crypto.rs` (age wrap), `src/restore.rs` (plan, dry run, apply), `tests/roundtrip.rs`,
`tests/restore_safety.rs`.
Files modified: `crates/dirigent-server/src/routes/mod.rs` (one `mod backup;` line),
`crates/dirigent-server/src/routes/backup.rs` (new: four routes of design section 4).

Behaviour: scope is settings, projects metadata and tasks (`BackupScope`). Output is streamed through the age encryptor
(design D7). The `age` crate is not in the local cache: verify in PF-P3 that it is MIT or Apache-2.0 and that a streaming
`Encryptor` with passphrase exists. If it is not, stop and report; do not write a custom cipher.
Restore is a dry run by default (D8) and writes only after `confirm: true`.

Security: passphrases from the secret store only; archive entries with `..` or absolute paths refused; restore target
canonicalised; no write outside the target root.

Acceptance:
1. Setup: a fixture workspace with one project, two tasks, one setting. Action: backup with passphrase, restore into an
   empty root. Expect: the settings, project and task files are byte-identical to the source.
2. Action: restore with the wrong passphrase. Expect: `BackupError::Decrypt`, no files written, passphrase absent from the
   error text (grep the error's `Display` output in the test).
3. Action: restore without `confirm`. Expect: the plan lists the files and the settings diff; the target stays empty.
4. Action: an archive whose entry is `../../etc/x`. Expect: `BackupError::UnsafeEntry`, nothing written.
5. Deliberate break: write the archive without encryption. Expect: test 2 cannot pass; the test asserts the output does
   not contain the plaintext marker string.

Model: Sonnet (crypto handling and path safety). Size L.

## PF-P4 Self-update: verify, apply, roll back (Sonnet; L; wave 1; needs: PF-P0)

Files created: `crates/dirigent-update/Cargo.toml`, `src/lib.rs`, `src/manifest.rs` (version and artifact URL), `src/verify.rs`
(SHA-256 and Ed25519), `src/apply.rs` (atomic rename, keep previous binary), `src/rollback.rs` (health check, restore),
`tests/verify.rs`, `tests/rollback.rs`.
Files modified: `crates/dirigent-server/src/routes/mod.rs` (one `mod update;` line), `crates/dirigent-server/src/routes/update.rs`
(new: four routes of design section 4), `crates/dirigent-server/Cargo.toml` (path dep on `dirigent-update`).

Behaviour: digest via `sha2` 0.11.x and signature via `ed25519-compact` 2.6.1, both in the local cache (design section 3).
Verify in PF-P4 that each is a direct dependency and pin the exact version. The public key is compiled in. Install types:
`Binary` atomic rename with the previous binary kept; `Container` prints the pinned-tag compose command and never restarts
itself (design D12). After apply, the health check must pass within 60 s or the previous binary is restored (D11).

Acceptance:
1. Setup: a signed test artifact and matching manifest from a test key. Action: verify. Expect: `Ok`.
2. Action: flip one byte in the artifact. Expect: `UpdateError::DigestMismatch`, nothing installed.
3. Action: valid digest, signature from another key. Expect: `UpdateError::BadSignature`.
4. Action: apply a binary whose health check fails. Expect: previous binary restored, status `RolledBack`, failure logged.
5. Action: a manifest URL that redirects to another host. Expect: refused (`UpdateError::HostChanged`).
6. Deliberate break: skip the signature check. Expect: test 3 fails.

Model: Sonnet (signature and rollback logic). Size L.
