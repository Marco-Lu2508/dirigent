# ADR 0005: Locale catalogue format and lookup

Status: accepted (2026-12-06)

## Context

P5 (look) adds ten interface languages: `en`, `de`, `es`, `fr`, `pt`, `ja`, `ko`, `zh-Hans`, `zh-Hant`, `ar`. The UI is
Leptos compiled to WebAssembly, so the catalogue must compile into the browser bundle and must not need a runtime fetch
or an external i18n macro crate that is not in the local crate cache.

## Decision

D1 Catalogue format: one TOML file per language at `crates/dirigent-i18n/locales/<tag>.toml`, flat keys
(`settings.docs.title = "..."`), tags as listed above. The files are compiled in with `include_str!` and parsed once at
first use. Rejected: Fluent (plural and gender rules are not needed yet; add it later as its own ADR when a string needs
them). Rejected: `leptos_i18n` (macro-heavy, not in the local cache; verify before reconsidering).

D2 Lookup: `t(key) -> &'static str` through a `Locale` signal provided in Leptos context. A key missing in the active
language falls back to `en` and is logged once in debug builds. English is the source of truth.

## Consequences

- Every non-English file must carry every key of `en`; a CI test enforces this (P5 PFL2, rule D3).
- Keys present in a non-English file but not in `en` fail that test.
- Review status per key (`draft` or `reviewed`, rule D4) is recorded in a `[status]` table; release builds refuse drafts.
