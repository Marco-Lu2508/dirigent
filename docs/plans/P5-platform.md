# P5 platform: documents, research skills, backup and sync, project boot, updates

Scope: DOC-01 (Office and PDF preview), DOC-02 (research skills through CAP-03), PLAT-05 (backup and sync), PLAT-10 (project
boot), PLAT-11 (updates). Tasks: [P5-platform-tasks-1.md](P5-platform-tasks-1.md). Feature rows: docs/FEATURES.md lines 129-146.
Media plan: [P5-media.md](P5-media.md). Look plan: [P5-look.md](P5-look.md).

## 1. Findings (checked in this worktree)

- Workspace `Cargo.toml` pins `zip = "9.9.0"` with `default-features = false, features = ["deflate"]` (line 115). The registry
  cache has `zip-9.9.0`, `sha2-0.11.3`, `ed25519-compact-2.6.1`. These cover the archive, hash and signature needs below.
- Not in `/opt/data/.cargo/registry/src/*/`: `age`, `quick-xml`, `fluent`, any PDF text crate, any WebDAV client. Every
  signature that uses them is marked `verify in <task>`.
- `docs/plans/P2-editor.md` (decision D11, external converter) is not in this worktree. The external-converter option below
  follows the wording the brief gives for D11; the parent must confirm D11 when merging.
- The `dirigent-desktop` and `dirigent-voice` crates are from the media plan. This plan adds `dirigent-docs`,
  `dirigent-backup`, `dirigent-update` and `dirigent-scaffold`. None exists yet; each is a new workspace member.

## 2. Decisions

- D1 DOC-01 preview is server-side conversion to text and PNG page images, never a JavaScript viewer. Rejected: a JS
  viewer (needs an ADR and a JS dependency; forbidden by AGENTS.md without one).
- D2 DOCX, XLSX and PPTX are read as ZIP plus XML. The reader accepts only the XML parts it names (`word/document.xml`,
  `xl/sharedStrings.xml`, `ppt/slides/slideN.xml`). Rejected: LibreOffice inside Dirigent (large, runs macros).
- D3 Macros are never executed. `vbaProject.bin` and any `xl/macrosheets` entry are skipped and listed as "macros present".
- D4 Conversion runs with a 20 s timeout, a 50 MB input cap, a 256 MB output cap and a 1 000-entry ZIP limit. Each
  conversion runs in a child process; the child gets no network and no workspace write access.
- D5 PDF: text extraction and page rendering come from an external converter (`pdftotext`, `pdftoppm`, poppler, GPL-free
  build assumed) enabled by configuration. Without the converter, the PDF viewer shows the file in an `<iframe>` served
  from `/api/docs/{id}/raw` with `Content-Security-Policy: sandbox` and `X-Content-Type-Options: nosniff`. Rejected: a pure
  Rust PDF renderer (no candidate verified in the cache; verify in PF-P1 before adopting one).
- D6 Research skills (DOC-02) are ordinary CAP-03 skill packs with a `research` tag. DOC-02 adds no new install path.
- D7 Backup uses `age` with a passphrase or recipient keys. Rejected: a custom cipher (never). The `age` crate is not in the
  cache; verify in PF-P3 that it is MIT/Apache-2.0 and that its streaming API exists.
- D8 Restore is a dry run by default: it lists the files and the settings diff, and writes only after confirmation.
- D9 Sync (PLAT-05) is two backends: a directory path (file sync, for example a mounted share) and WebDAV over HTTPS.
  WebDAV needs an HTTP client; none is confirmed in the cache, so PF-P3 verifies it before the task starts. Sync is
  one-way push or pull per profile; there is no automatic merge of settings.
- D10 Updates (PLAT-11) verify a SHA-256 digest of the artifact and an Ed25519 signature over the digest. `sha2` and
  `ed25519-compact` are in the cache. The public key ships in the binary; the server never trusts a key from the download.
- D11 Update install keeps the previous binary (or container image tag) as `rollback`. A failed health check within 60 s of
  start restores it automatically and logs the failure to PLAT-09.
- D12 Container installs do not self-update the image. The update path pulls a pinned tag, checks the digest, and prints the
  compose command; the user restarts. Rejected: mounting the Docker socket to restart itself (ADR 0002 forbids it).
- D13 Agent version pinning (PLAT-11, second half) stores a version per agent in the settings table; the catalog refuses
  unpinned installs when the pin is set.
- D14 Project boot (PLAT-10) scaffolds from templates in `templates/` inside the repo. A template is a directory with a
  `template.toml`; the scaffolder substitutes `{{name}}` only and writes no file outside the new project directory.
  Live preview reuses the browser pane (P4).

## 3. Crates and modules

| Crate | Size | Licence | In Cargo.toml? |
|---|---|---|---|
| zip 9.9.0 | present | MIT | yes (deflate only) |
| sha2 0.11.x | present | MIT/Apache-2.0 | verify in PF-P4 whether it is a direct dep |
| ed25519-compact 2.6.1 | present | MIT | verify in PF-P4 |
| quick-xml | not cached | MIT | no; verify in PF-P1 |
| age | not cached | MIT/Apache-2.0 | no; verify in PF-P3 |
| WebDAV client or reqwest | not cached | MIT/Apache-2.0 | no; verify in PF-P3 |

Modules:

- `dirigent-docs/src/{lib,ooxml,pdf,convert,limits}.rs`: converter entry, OOXML reader, PDF via external tool, limits.
- `dirigent-backup/src/{lib,archive,crypto,restore,sync}.rs`.
- `dirigent-update/src/{lib,manifest,verify,apply,rollback}.rs`.
- `dirigent-scaffold/src/{lib,template,render}.rs`.

## 4. Routes (style of crates/dirigent-protocol/src/routes.rs)

- `GET  /api/docs/{id}/preview` JSON: `{ kind, pages: [url], text: Option<String>, macros_present: bool }`.
- `GET  /api/docs/{id}/raw` PDF bytes, sandboxed headers as in D5.
- `POST /api/backup` body `{ scope: [settings|projects|tasks], passphrase_ref }` returns `{ path, bytes, sha256 }`.
- `POST /api/backup/restore/plan` and `POST /api/backup/restore` (body carries the plan id).
- `GET  /api/update/status`, `POST /api/update/check`, `POST /api/update/apply`, `POST /api/update/rollback`.
- `POST /api/scaffold` body `{ template, name, parent_dir }`; `GET /api/scaffold/templates`.

## 5. Security rules

- Paths: every input path is canonicalised and must sit under the workspace root or the backup directory; symlinks are
  rejected for conversion inputs and for restore targets.
- Conversion child processes receive a cleared environment with `PATH` fixed, no inherited secrets.
- Restore never writes outside the target root; archive entries containing `..` or absolute paths are refused.
- Passphrases come from the secret store and are never logged or put into error text.
- Update manifests and artifacts are fetched only from the configured URL over HTTPS; no redirect to another host.
- Routes require the existing session auth; `/api/update/apply` and `/api/backup/restore` also need an explicit confirm flag.
- Security note: the update and backup routes are network-exposed when the web service is on. Their auth is the existing
  session check; no new unauthenticated route is added.

## 6. Budgets and measurement

- Preview of a 10 MB DOCX: under 2 s, RSS under 150 MB in the child process (dirigent-bench, new case `docs_preview`).
- Backup of 500 MB workspace metadata: under 60 s on one core; memory streams, never holds the archive in RAM.
- Update check: under 3 s on the configured URL; timeout 10 s.

## 7. Risks

- Converter quality for complex DOCX layouts is partial; the preview is a text-and-image approximation, stated in the UI.
- age and WebDAV crates are unverified; PF-P3 may force a different crate, which changes the task sizes.
- Self-update on a bare binary needs an atomic rename; Windows file locking can make it fail, so rollback is mandatory.

## 8. Open product questions

See the list at the end of [P5-platform-tasks-1.md](P5-platform-tasks-1.md).
