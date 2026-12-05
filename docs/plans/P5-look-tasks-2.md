# P5 look tasks, part 2: theming, custom CSS, wallpapers, waves

Design: [P5-look.md](P5-look.md). Part 1: [P5-look-tasks-1.md](P5-look-tasks-1.md) (PFL0 to PFL5, i18n).
Rules: as in [P5-platform-tasks-1.md](P5-platform-tasks-1.md). Every task changes fewer than 1 500 lines.

## PFL6 Theme catalogue and CSS generation (PLAT-08 core) (Sonnet; L; wave 1; needs: PFL0)

Files created: `crates/dirigent-ui/src/theme/mod.rs`, `src/theme/catalog.rs` (light, dark and the 12 named themes as Rust
tables of token values, D7), `src/theme/css.rs` (generates the custom-property block from one theme), `crates/dirigent-ui/tests/theme_css.rs`.
Files modified: `crates/dirigent-ui/src/lib.rs` (one `mod theme;` line), `crates/dirigent-ui/style/theme.css` (the
hand-written token defaults are replaced by a comment and the generated block is injected at runtime; the existing
`--bg`, `--surface`, `--text`, `--muted`, `--accent`, `--border`, `--ok`, `--danger`, `--radius`, `--tok-*` names are kept
exactly, so no component CSS changes name).

Behaviour: each theme provides the token set above plus `--motion`. `system` is resolved in CSS with
`@media (prefers-color-scheme: dark)` selecting the dark table; it is not computed in Rust. The generated block is one
`<style id="dirigent-theme">` element.

Acceptance:
1. Setup: `cargo test -p dirigent-ui theme_css`. Action: generate CSS for `dark`. Expect: each token name from the
   list appears exactly once with a value from the dark table.
2. Action: generate for each of the 14 themes. Expect: 14 blocks, same token names in each.
3. Action: the theme `system` output contains the `prefers-color-scheme` query. Expect: match.
4. Deliberate break: drop `--tok-keyword` from one theme. Expect: test 2 fails naming the theme and token.

Model: Sonnet (the token contract all UI depends on). Size L.

## PFL7 Appearance settings: server validation and routes (PLAT-06) (Haiku; M; wave 2; needs: PFL0, PFL6)

Files created: `crates/dirigent-server/src/routes/appearance.rs` (`GET` and `PUT /api/appearance`), `crates/dirigent-server/tests/appearance.rs`.
Files modified: `crates/dirigent-server/src/routes/mod.rs` (one `mod appearance;` line, merged after PF-P1 to PF-P4 per the platform plan's order).

Behaviour: `PUT` validates `locale` against the ten tags (PFL1 `Locale::parse`), `theme` against the catalogue names (PFL6), and
the bounds of PFL0. Invalid values return `400` with the field name, never the value. All settings are server state.

Acceptance:
1. Setup: `cargo test -p dirigent-server appearance`. Action: `PUT` `{ "theme": "dark", "locale": "ar" }`. Expect: `200`,
   `GET` returns the same values.
2. Action: `PUT` `{ "theme": "neon-pink-typo" }`. Expect: `400`, body names `theme`, does not echo `neon-pink-typo`.
3. Action: `PUT` `{ "text_percent": 200 }`. Expect: `400` naming `text_percent`.
4. Deliberate break: skip the theme check. Expect: test 2 fails.

Model: Haiku. Size M.

## PFL8 Custom CSS sanitiser and wallpaper upload (Sonnet; L; wave 2; needs: PFL0, PFL7)

Files created: `crates/dirigent-ui/src/theme/sanitise.rs` (D10 rules), `crates/dirigent-ui/src/theme/wallpaper.rs` (client-side
validation for the upload form only; authoritative checks are on the server), `crates/dirigent-server/src/routes/wallpapers.rs`
(`POST /api/wallpapers`, `GET /api/wallpapers/{id}`), `crates/dirigent-server/src/appearance/wallpaper_store.rs`,
`crates/dirigent-server/tests/wallpapers.rs`, `crates/dirigent-ui/tests/custom_css.rs`.
Files modified: `crates/dirigent-server/src/routes/mod.rs` (one `mod wallpapers;` line), `crates/dirigent-server/Cargo.toml`
(image re-encode crate: verify in PFL8 whether `image-utils` already has a workspace dependency; if not, pin the version
the repo uses; MIT/Apache-2.0 only).

Behaviour: custom CSS passes the sanitiser before storage and before injection (D10): rejects `@import`, `url(` except
`/api/wallpapers/`, `expression(`, `behavior:`, `-moz-binding`, `</style`. Wallpapers: PNG, JPEG or WebP only, 8 MB cap
checked before decoding, 40 megapixel cap, re-encoded (strips metadata), no SVG (D11).

Security: upload paths never come from the client; the stored id is a server-generated UUID; the wallpaper route sets
`Content-Type` from the stored format only and `Cache-Control: private`.

Acceptance:
1. Setup: `cargo test -p dirigent-ui custom_css`. Action: sanitise `body { color: red }`. Expect: unchanged.
2. Action: sanitise `@import url(https://evil.example/x.css);`. Expect: rejected with `SanitiseError::Import`.
3. Action: sanitise `body{background:url(https://evil.example/a.png)}`. Expect: rejected.
4. Action: upload a 9 MB PNG. Expect: `413` before decoding (the test checks the decoder is not invoked, via a counter).
5. Action: upload an SVG renamed to `.png`. Expect: `415`.
6. Deliberate break: remove the `</style` check. Expect: a test with `</style><script>` fails.

Model: Sonnet (input sanitising and untrusted image decoding). Size L.

## PFL9 Accessibility, reduced motion, text size and visual checklist (Haiku; M; wave 3; needs: PFL6, PFL7)

Files created: `crates/dirigent-ui/tests/reduced_motion.rs`, `crates/dirigent-ui/tests/text_scale.rs`,
`docs/look/visual-checklist.md` (RTL and theme checks for a human reviewer; no screenshots are stored in the repo).
Files modified: `crates/dirigent-ui/style/main.css` (one `@media (prefers-reduced-motion: reduce)` block setting
`--motion: 0s`; the settings toggle from PFL7 forces the same value through the `appearance` settings).

Behaviour: `text_percent` writes `font-size` on the root element through one custom property; chat width and corner radius
are written the same way (D12). Reduced motion is on by OS preference or the setting (D9).

Acceptance:
1. Setup: `cargo test -p dirigent-ui reduced_motion`. Action: generate CSS with `reduced_motion = true`. Expect: `--motion: 0s`.
2. Action: generate with `reduced_motion = false`. Expect: `--motion` is the theme default.
3. Action: `text_percent = 130`. Expect: root `font-size` is `130%`; the test asserts the value, not a pixel result.
4. Action: `corner_radius = 17` through the server path. Expect: rejected (PFL7 bounds).
5. Deliberate break: remove the media query. Expect: test 1 with the OS preference simulated fails.

Model: Haiku. Size M.

## Task table part 2

| Id | Size | Model | Wave | Needs |
|---|---|---|---|---|
| PFL6 | L | Sonnet | 1 | PFL0 |
| PFL7 | M | Haiku | 2 | PFL0, PFL6 |
| PFL8 | L | Sonnet | 2 | PFL0, PFL7 |
| PFL9 | M | Haiku | 3 | PFL6, PFL7 |

Full task table, parts 1 and 2 together:

| Id | Size | Model | Wave |
|---|---|---|---|
| PFL0 | S | Sonnet | 0 |
| PFL1 | M | Haiku | 1 |
| PFL5 | M | Haiku | 2 |
| PFL6 | L | Sonnet | 1 |
| PFL2 | S | Haiku | 2 |
| PFL3 | M | Sonnet | 2 |
| PFL4 | S | Haiku | 2 |
| PFL7 | M | Haiku | 2 |
| PFL8 | L | Sonnet | 2 |
| PFL9 | M | Haiku | 3 |

## Waves and file ownership

| Wave | Tasks | Ownership |
|---|---|---|
| 0 | PFL0 | `dirigent-types/src/settings.rs`, `routes.rs`, ADR 0005 |
| 1 | PFL1, PFL6 | disjoint: `crates/dirigent-i18n/` (new) vs `dirigent-ui/src/theme/` (new); both touch root `Cargo.toml` (PFL1 adds a member line) and `dirigent-ui/src/lib.rs` (PFL6 adds `mod theme;`); PFL6 merges after PFL1 |
| 2 | PFL2, PFL3, PFL4, PFL5, PFL7, PFL8 | PFL2 owns `dirigent-i18n/tests/coverage.rs`, `status.rs`, CI file; PFL3 owns `dirigent-ui/src/i18n.rs` and the App root; PFL4 owns `dirigent-i18n/src/format.rs` and `heartbeat.rs`; PFL5 owns `style/*.css` lines listed in the task and `rtl-exceptions.txt`; PFL7 owns `routes/appearance.rs`; PFL8 owns `theme/sanitise.rs`, `theme/wallpaper.rs`, `routes/wallpapers.rs`. PFL5 and PFL8 do not share CSS files. |
| 3 | PFL9 | `main.css` reduced-motion block, `docs/look/` |

Ownership conflicts to watch: PFL5 edits CSS files that PF-P7 also touches (`style/settings.css`, `style/settings-platform.css`).
PF-P7 merges first; PFL5 rebases and converts any physical property in those files. PFL9 edits `main.css` only after PFL5 is merged.

## Open product questions (look)

1. Languages: is the `draft` marker enough for launch, or must ja, ko, ar and the Chinese variants be reviewed by a native speaker before release?
2. Custom CSS: is it a power-user feature only (behind a setting) or visible in the default settings?
3. Wallpapers: is a single wallpaper enough, or does the design need a gallery of bundled images?
4. Fluent: do we accept a later ADR if plurals or gender become necessary, or should plurals be avoided in UI copy now?
5. Theme count: are the 12 named themes fixed at 12, or should users be able to add theme files?
