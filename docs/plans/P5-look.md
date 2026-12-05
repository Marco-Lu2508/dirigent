# P5 look: internationalisation and theming

Scope: PLAT-07 (ten languages, Arabic RTL) and PLAT-08 (light, dark, system, 12 themes, token recolouring, wallpapers,
corner radius, chat width, custom CSS, text size, reduced motion). Tasks: [P5-look-tasks-1.md](P5-look-tasks-1.md) (PFL0 to
PFL5, i18n) and [tasks-2](P5-look-tasks-2.md) (PFL6 to PFL9, theming, task table, waves).
Feature rows: docs/FEATURES.md lines 142-143. Related: [P5-platform.md](P5-platform.md) (settings panes, PF-P7) and
[P5-media.md](P5-media.md).

## 1. Findings (checked in this worktree and on main)

- Styles: `crates/dirigent-ui/style/` has 18 files. Tokens live in `theme.css` and `main.css`: `--bg`, `--surface`, `--text`,
  `--muted`, `--accent`, `--border`, `--ok`, `--danger`, `--radius`, and syntax colours `--tok-type`, `--tok-string`,
  `--tok-number`, `--tok-keyword`, `--tok-function`, `--tok-comment`.
- Physical direction: 10 lines in `style/` use `margin-left`, `padding-left`, `text-align`, `float` or similar. These block RTL.
- No `prefers-reduced-motion` and no `prefers-color-scheme` query exists in `style/`.
- No i18n mechanism exists on main. `crates/dirigent-ui/src/panels/heartbeat.rs:101` formats dates with a hard-coded
  `en-GB` locale.
- Leptos 0.8.23 is in the cache (`leptos-0.8.23`). No i18n crate is in the cache, and none is in Cargo.toml.

## 2. Decisions

- D1 Catalogue format: one TOML file per language at `crates/dirigent-i18n/locales/<tag>.toml`, flat keys
  (`settings.docs.title = "..."`), tags `en de es fr pt ja ko zh-Hans zh-Hant ar`. Compiled in with `include_str!`; parsed once
  at first use. Rejected: Fluent (pluralisation and gender rules we do not need yet; add it when a string needs plurals,
  as its own ADR). Rejected: `leptos_i18n` (macro-heavy, not in the cache; verify before any reconsideration).
- D2 Lookup: `t(key) -> &'static str` through a `Locale` signal provided in Leptos context. Missing key in the active
  language falls back to `en` and is logged in debug builds. English is the source of truth.
- D3 Coverage rule: a CI test (PFL2) requires every key of `en` in all nine other files. Keys present in a non-English file
  but not in `en` fail the test.
- D4 Review marker: each non-English string carries status `draft` (machine draft) or `reviewed`, in a `[status]` table
  per file (`"settings.docs.title" = "draft"`). The test requires a status for every key. Release gate: no `draft` strings
  in a release tag; the check is a warning in CI, an error on tag builds.
- D5 Direction: `ar` sets `dir="rtl"` and `lang="ar"` on `<html>`, driven by the locale signal. All new CSS uses logical
  properties (`margin-inline-start`, `padding-inline-end`, `text-align: start`, `inset-inline-*`). A lint test (PFL5) bans
  the physical forms in `style/` except a documented allow-list (`style/rtl-exceptions.txt`, empty at launch).
- D6 Dates and numbers: `Intl`-style formatting goes through one helper in `dirigent-i18n`, taking the active locale tag.
  The hard-coded `en-GB` in `heartbeat.rs` is replaced by that helper.
- D7 Theme catalogue: one Rust table `crates/dirigent-ui/src/theme/catalog.rs` holds the token values for light, dark and the
  12 named themes. CSS custom properties are generated from that table into a `<style>` element at runtime; there is no
  second copy in CSS. `system` resolves through `prefers-color-scheme` in CSS (`light-dark()` is not used: browser support
  is not uniform enough for the minimum targets).
- D8 Contrast test: a Rust test computes WCAG 2.x contrast for every theme and every text pairing: `text` on `bg` and on
  `surface`, `muted` on `bg` and `surface`, `accent` on `bg`, `border` against `surface` (non-text, 3:1). Threshold: 4.5:1
  for text, 3:1 for `accent` and `border`. Rejected: checking screenshots (not deterministic).
- D9 Reduced motion: `@media (prefers-reduced-motion: reduce)` sets `--motion: 0s` and the settings toggle can force it. Both
  paths are tested by a style-generation test that checks the variable value.
- D10 Custom CSS: user CSS is stored server-side (PLAT-06). It is run through a sanitiser that rejects `@import`, `url(`
  pointing anywhere except the instance's own `/api/wallpapers/` path, `expression(`, `behavior:`, `-moz-binding`, and
  any `</style` sequence. Rejected: a full CSS parser dependency (none verified in the cache); a deny-list over the tokens
  of a small grammar is enough for these rules.
- D11 Wallpapers: uploaded images are stored by the server as PNG, JPEG or WebP only, re-encoded (strips metadata), at most
  8 MB, served from `/api/wallpapers/{id}`. The browser never holds the file as a data URL in settings.
- D12 Text size and chat width and corner radius are settings values (bounded: text 85 to 130 percent, chat width 40 to 100 em,
  radius 0 to 16 px) written as CSS custom properties.

## 3. Module layout

- `crates/dirigent-i18n/src/{lib,catalogue,lookup,format,direction}.rs` and `locales/*.toml`.
- `crates/dirigent-ui/src/theme/{mod,catalog,css,contrast,sanitise,wallpaper}.rs`.
- `crates/dirigent-server/src/routes/{wallpapers,appearance}.rs` for the uploads and the settings write path.
- Contract additions (PFL0) in `crates/dirigent-types/src/settings.rs`: `AppearanceSettings { locale, theme, corner_radius,
  chat_width_em, text_percent, reduced_motion, custom_css_id, wallpaper_id }`.

## 4. Crates

| Crate | Size | Licence | In Cargo.toml? |
|---|---|---|---|
| toml (locale parsing) | not verified in cache | MIT/Apache-2.0 | verify in PFL1 whether it is already a workspace dependency; if not, pin the version used by the rest of the repo |
| image (re-encode) | not verified in cache | MIT/Apache-2.0 | verify in PFL8; prefer the crate `image-utils` already uses if any |

No Fluent, no `leptos_i18n`, no JavaScript. Browser-side glue (if any) needs an ADR.

## 5. Security rules

- Locale tags are checked against the fixed list; any other value falls back to `en` and is not echoed.
- Custom CSS and wallpapers are stored server-side and only served by the instance, same origin.
- Wallpaper uploads: size cap before decode, decompression-bomb guard (pixel count cap of 40 megapixels), no SVG.

## 6. Budgets and measurement

- Catalogue load: under 5 ms for all ten files (dirigent-bench case `i18n_load`, PFL8).
- Theme switch: no layout reload; CSS custom properties update in one frame.

## 7. Risks

- Machine drafts for ja, ko, ar and the Chinese variants will need native review; the draft marker keeps them visible.
- RTL visual layout is only partly covered by lint; PFL9 includes a checklist for the visual pass.
- `en-GB` date formats will change for other locales; the heartbeat panel test pins the expected output per locale.

## 8. Open product questions

See the list at the end of [P5-look-tasks-2.md](P5-look-tasks-2.md).
