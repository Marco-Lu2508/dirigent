# P5 look tasks, part 1: contracts, catalogue, lookup, CI coverage, direction

Design: [P5-look.md](P5-look.md) (decisions D1-D12). Task files: this one (PFL0 to PFL5, internationalisation) and
[tasks-2](P5-look-tasks-2.md) (PFL6 to PFL9, theming, task table, waves).
Rules: as in [P5-platform-tasks-1.md](P5-platform-tasks-1.md). Branch `feat/PFL<n>-<slug>`, Conventional Commit naming the task.
Shared crates (`dirigent-types`) change only in PFL0. Every task changes fewer than 1 500 lines.

## PFL0 Contract additions (Sonnet; S; wave 0; needs: none)

Files modified: `crates/dirigent-types/src/settings.rs` (add `AppearanceSettings` to `Settings` with `#[serde(default)]`),
`crates/dirigent-types/src/lib.rs` (no new module; the struct lives in `settings.rs`), `crates/dirigent-protocol/src/routes.rs`
(route constants `/api/appearance`, `/api/wallpapers`).
Files created: `docs/adr/0005-i18n-catalogue.md` (D1 and D2 in ADR form; next free number after 0004 from PF-P0).

Behaviour: `AppearanceSettings { locale: String, theme: String, corner_radius: u8, chat_width_em: u16, text_percent: u8,
reduced_motion: bool, custom_css_id: Option<String>, wallpaper_id: Option<String> }`. Defaults: `locale = "en"`,
`theme = "system"`, `corner_radius = 8`, `chat_width_em = 48`, `text_percent = 100`, `reduced_motion = false`.
Validation constants are defined here: `corner_radius` 0..=16, `chat_width_em` 40..=100, `text_percent` 85..=130.

Acceptance:
1. Setup: `cargo test -p dirigent-types`. Action: round trip a default `AppearanceSettings`. Expect: equal.
2. Action: deserialise settings JSON without `appearance`. Expect: defaults fill in.
3. Action: `theme = "unknown"` passes deserialisation (validation is server-side, PFL7). Expect: round trip keeps the string.
4. Deliberate break: remove `#[serde(default)]` from `appearance`. Expect: test 2 fails.

Model: Sonnet (shared contract, serde compatibility). Size S.

## PFL1 Locale catalogue crate and loader (Haiku; M; wave 1; needs: PFL0)

Files created: `crates/dirigent-i18n/Cargo.toml` (dependency `toml` pinned to the version in the workspace root, 1.2.3),
`crates/dirigent-i18n/src/lib.rs`, `src/catalogue.rs` (parse and index), `src/lookup.rs` (`Locale`, `t(key)`, fallback),
`locales/en.toml` (seed keys only: `app.title`, `settings.docs.title`, `settings.backup.title`, `settings.update.title`),
`tests/catalogue.rs`.
Files modified: root `Cargo.toml` (add workspace member `crates/dirigent-i18n`).

Behaviour: `Catalogue::load()` reads the ten files compiled in with `include_str!`. `Locale::parse(tag)` accepts only the ten
tags of design D1; other input returns `I18nError::UnknownLocale` and the caller uses `en` (the tag is not echoed).
`t(key)` returns `&'static str`, falls back to `en`, and in debug builds logs a missing key once.

Acceptance:
1. Setup: `cargo test -p dirigent-i18n catalogue`. Action: load. Expect: ten languages indexed, `en` has four keys.
2. Action: `Locale::parse("xx")`. Expect: `UnknownLocale`, message text does not contain `xx`.
3. Action: `t("missing.key")` with locale `de`. Expect: the English value of a key that exists in `en` (test uses
   `app.title`), and for an absent key, the key itself.
4. Deliberate break: index only `en` and return `""` for missing keys. Expect: test 3 fails.

Model: Haiku. Size M.

## PFL2 Coverage CI test: every key in all ten languages (Haiku; S; wave 2; needs: PFL1)

Files created: `crates/dirigent-i18n/tests/coverage.rs`, `crates/dirigent-i18n/tests/status.rs`.
Files modified: `crates/dirigent-i18n/locales/` (no new strings; PFL2 fills only the key set that PFL1 seeded, for the nine
non-English tags, marked `draft`), `.github/workflows/ci.yml` (one job step `cargo test -p dirigent-i18n`; if the file
does not exist on main, the task creates it only with that step, and the parent confirms the path).

Behaviour: the test requires every `en` key in each of the nine other files (design D3), rejects keys in a language file
that `en` does not have, and requires a `[status]` entry per key with value `draft` or `reviewed` (D4). A release-tag check
(`DIRIGENT_RELEASE=1`) fails when any `draft` remains.

Acceptance:
1. Setup: `cargo test -p dirigent-i18n coverage`. Action: run with the seeded files. Expect: pass.
2. Action: delete `settings.docs.title` from `ja.toml`. Expect: failure naming the file and key.
3. Action: add `extra.key` only to `fr.toml`. Expect: failure naming the key.
4. Action: `DIRIGENT_RELEASE=1 cargo test -p dirigent-i18n status` with any `draft`. Expect: failure.
5. Deliberate break: skip the status check. Expect: test 4 fails.

Model: Haiku. Size S.

## PFL3 Locale state in Leptos and HTML direction (Sonnet; M; wave 2; needs: PFL1, PFL0)

Files created: `crates/dirigent-i18n/src/direction.rs` (`Direction::{Ltr, Rtl}` from a `Locale`), `crates/dirigent-ui/src/i18n.rs`
(provides a `RwSignal<Locale>` in Leptos context and a `t!`-free helper `tr(key)`), `crates/dirigent-ui/tests/i18n_ctx.rs`.
Files modified: `crates/dirigent-ui/src/lib.rs` (one `mod i18n;` line), the app root component (provides the context; the
file is the one `App` component in `dirigent-ui`, located by grep before editing), the `<html>` attributes (`lang`, `dir`) set
by the root component.

Behaviour: the locale signal is initialised from the server's `AppearanceSettings.locale` (PFL0). Changing it updates `lang`
and `dir` in one reactive effect. `Direction::Rtl` only for `ar`. No hard-coded user-facing text is introduced by this task.

Acceptance:
1. Setup: `cargo test -p dirigent-ui i18n_ctx`. Action: set locale `ar`. Expect: `dir` = `rtl`, `lang` = `ar`.
2. Action: set `de`. Expect: `dir` = `ltr`, `lang` = `de`.
3. Action: `tr("settings.docs.title")` with locale `ja`. Expect: the `ja` string.
4. Deliberate break: hard-code `Direction::Ltr`. Expect: test 1 fails.

Model: Sonnet (reactive context, root component). Size M.

## PFL4 Locale-aware dates and numbers (Haiku; S; wave 2; needs: PFL1)

Files created: `crates/dirigent-i18n/src/format.rs` (date and number formatting per tag, pure Rust, no `Intl` call from
the server), `crates/dirigent-i18n/tests/format.rs`.
Files modified: `crates/dirigent-ui/src/panels/heartbeat.rs` (line 101: replace the hard-coded `en-GB` `to_locale_string`
with the helper from `dirigent-i18n::format`; the file is confirmed to contain that call before editing).

Behaviour: `format_date(tag, date)` and `format_number(tag, n)`. The UI keeps using the browser `Intl` through `js_sys` for
display, passing the locale tag from `Locale`; the helper supplies the tag, so the `en-GB` literal disappears. Server code
formats in ISO 8601 only.

Acceptance:
1. Setup: `cargo test -p dirigent-i18n format`. Action: format a fixed date for `en`, `de`, `ar`. Expect: the expected
   strings in the test table (the table is written by the test, not copied from another app).
2. Action: `grep -n "en-GB" crates/dirigent-ui/src/panels/heartbeat.rs`. Expect: no match.
3. Deliberate break: restore the `en-GB` literal. Expect: the grep check fails (test 2).

Model: Haiku. Size S.

## PFL5 Logical-property lint for RTL (Haiku; M; wave 2; needs: PFL0)

Files created: `crates/dirigent-i18n/tests/rtl_lint.rs` (reads `crates/dirigent-ui/style/*.css`, bans physical forms),
`crates/dirigent-ui/style/rtl-exceptions.txt` (empty at launch, one `file:line` per line with a reason in a comment).
Files modified: the CSS files that contain the physical forms found by the test (currently about 10 lines, enumerated by the
test's first run and listed in this task's PR description). Each file change is one line replacing a physical property with
its logical form. No other style rewrite.

Behaviour: forbidden forms: `margin-left`, `margin-right`, `padding-left`, `padding-right`, `left:`, `right:`,
`text-align: left|right`, `float: left|right`, `border-left`, `border-right`. Replacements: `margin-inline-start`,
`margin-inline-end`, `padding-inline-*`, `inset-inline-start`, `inset-inline-end`, `text-align: start|end`, `float: inline-start`
(float is replaced with flex or grid where the layout needs it; no `float` at all is the preferred fix).

Acceptance:
1. Setup: `cargo test -p dirigent-i18n rtl_lint`. Action: run on the current style directory. Expect: pass after the
   listed replacements.
2. Action: add `.x { margin-left: 4px; }` to a temp copy of a style file (test fixture). Expect: failure naming the file and
   line.
3. Action: add the same line with an entry in `rtl-exceptions.txt`. Expect: pass.
4. Deliberate break: remove the test's comment-skip logic. Expect: a commented `/* margin-left */` line fails; the test
   should skip comments, so the break is visible as a failure on the fixture with a comment.

Model: Haiku. Size M.

## Task table part 1

| Id | Size | Model | Wave | Needs |
|---|---|---|---|---|
| PFL0 | S | Sonnet | 0 | none |
| PFL1 | M | Haiku | 1 | PFL0 |
| PFL2 | S | Haiku | 2 | PFL1 |
| PFL3 | M | Sonnet | 2 | PFL0, PFL1 |
| PFL4 | S | Haiku | 2 | PFL1 |
| PFL5 | M | Haiku | 2 | PFL0 |

Tasks PFL6 to PFL9 (theming) and the waves are in [P5-look-tasks-2.md](P5-look-tasks-2.md).
