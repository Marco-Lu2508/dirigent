# ADR 0004: Document preview, backup, update and scaffold contracts

Status: accepted (2026-12-06)

## Context

P5 adds document previews (PDF and Office files), backups with restore, an update check and apply path, and project
scaffolding. Their wire types and route paths are shared by the server and the browser UI, so they are fixed in the
contract crate before any service is built. Office conversion (PFP1) is the piece that needs an ADR of its own; this
record only fixes the contracts. The media plan already uses ADR 0003 for browser audio.

## Decision

D1 Types live in `crates/dirigent-types/src/platform.rs`: `DocPreview`, `DocKind`, `BackupScope`, `BackupReport`,
`RestorePlan`, `UpdateStatus`, `InstallType`, `ScaffoldTemplate`. They use the same serde style as `settings.rs`.

D2 Settings: `docs.converter_enabled` (default `false`), `backup.directory` (default unset), `update.channel`
(default `stable`). Each new `Settings` field is `#[serde(default)]`, so documents written before P5 still load.

D3 Routes are listed in `crates/dirigent-protocol/src/routes.rs` exactly as in section 4 of
`docs/plans/P5-platform.md`: `/api/v1/docs/{id}/preview`, `/api/v1/docs/{id}/raw`, `/api/v1/backup`,
`/api/v1/backup/restore/plan`, `/api/v1/backup/restore`, `/api/v1/update/{status,check,apply,rollback}`,
`/api/v1/scaffold` and `/api/v1/scaffold/templates`.

D4 `UpdateStatus.pinned` is `Option<String>`: an update never moves past a pinned version. `signed` tells the UI whether
the release carries a verified signature.

## Consequences

- The types are contracts only. A route that a service does not implement answers with `Unsupported`, and the UI hides
  the control.
- Changing a field name or a wire value after this ADR is a breaking change and needs a new ADR.
