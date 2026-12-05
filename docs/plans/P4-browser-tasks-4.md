# P4 browser tasks, part 4: skill packs, generative UI, docs and gates (PB18-PB22, table, waves, ownership)

Design: [P4-browser.md](P4-browser.md) (D17 skill packs, D18 generative UI). Previous: [tasks-1](P4-browser-tasks-1.md), [tasks-2](P4-browser-tasks-2.md), [tasks-3](P4-browser-tasks-3.md).
Rules: as in [tasks-3](P4-browser-tasks-3.md#rules-for-every-task). Sizes and models: S up to 300 changed lines, M up to 700, L up to 1,200; none exceeds 1,500.

## PB18 Skill pack manifest and index (Haiku; M; wave 2; needs PB0)

Creates: `crates/dirigent-drivers/src/skills/{mod,manifest,index}.rs`, `crates/dirigent-drivers/tests/skill_manifest.rs`,
`crates/dirigent-drivers/tests/fixtures/skills/{valid_pack,bad_hash,escape_path}/pack.toml` (plus the files they list).
Modifies: `crates/dirigent-drivers/src/lib.rs` (one `pub mod skills;` line).

Behaviour: `pack.toml` has `name`, `version` (semver), `agent` (one of the configured agents), and `files` = array of `{ path, sha256 }`.
`PackManifest::load(dir)` rejects a manifest whose file path is absolute, contains `..`, or resolves (after symlink resolution) outside
the pack directory. `verify(dir)` recomputes SHA-256 for every listed file and returns `PackError::HashMismatch { path }` on any difference.
The index is one JSON file under `DIRIGENT_HOME/skills/index.json` recording installed packs, the files they wrote and their hashes; it is
the only source for removal (D17: removal deletes exactly the manifest's files).

Acceptance tests:

1. Load `valid_pack`: name, version and file count match the fixture.
2. Load `escape_path` (a file entry `../../.bashrc`): `PackError::PathEscapes`, nothing read.
3. Setup: symlink inside the pack pointing to `/etc/passwd`. Action: load. Expectation: `PathEscapes`.
4. Verify `bad_hash` (one byte changed): `HashMismatch` naming the file.
5. Index round trip: write, reload, equal values; the file is written atomically (temp then rename).
6. `[M]` skip the `..` check: test 2 fails.

Done when: tests 1-6 pass; `cargo test -p dirigent-drivers skill_manifest`.

## PB19 Skill pack install, adopt, remove, backup (Sonnet; L; wave 3; needs PB18, PB0)

Creates: `crates/dirigent-drivers/src/skills/{install,adopt,remove,backup}.rs`, `crates/dirigent-drivers/tests/skill_packs.rs`,
`crates/dirigent-server/src/routes/skills.rs`, `crates/dirigent-server/tests/skills_routes.rs`.
Modifies: `crates/dirigent-drivers/src/skills/mod.rs` (declare the new modules, PB18 owns the rest of the file's contents),
`crates/dirigent-server/src/routes/mod.rs` (mount).

Behaviour: install copies each verified file into the agent's own skill directory (path from the agent config, checked under the
home directory, symlinks refused at the destination), records every written file in the index. Remove deletes exactly the files the
index lists for that pack, then removes the index entry; directories are removed only if empty afterwards. Adopt registers existing
skills in the index without moving them (the files are hashed, not copied). Backup writes `tar` (pure-Rust writer, no shell) to
`DIRIGENT_HOME/backups/skills/<pack>-<version>-<unix>.tar`. Routes: `GET /api/v1/skills/packs`, `POST /api/v1/skills/packs` (install from
a local directory path, CSRF), `DELETE /api/v1/skills/packs/{id}`, `POST /api/v1/skills/adopt`, `POST /api/v1/skills/packs/{id}/backup`.

Acceptance tests:

1. Setup: fresh home dir, `valid_pack`. Action: install, then remove. Expectation: the home directory tree is byte-identical to before install (CAP-03 "no residue"; the test walks the tree and compares hashes).
2. Action: install a pack whose destination file already exists and is not in the index. Expectation: `Conflict`, nothing written.
3. Setup: a user file `notes.md` placed in the skill directory after install. Action: remove. Expectation: `notes.md` still exists, every pack file is gone.
4. Action: adopt an existing skill folder. Expectation: index lists it, the file's bytes and location unchanged.
5. Action: backup then restore the tar into an empty dir. Expectation: manifest hashes verify.
6. Action: install with the destination directory a symlink to `/tmp`. Expectation: `SymlinkRefused`, nothing written.
7. `[M]` remove by directory glob instead of index list: test 3 fails.

Done when: tests 1-7 pass; `cargo test -p dirigent-drivers skill_packs`; `cargo test -p dirigent-server skills`.

## PB20 Generative UI spec parser (Haiku; M; wave 2; needs PB0)

Creates: `crates/dirigent-types/src/ui_spec/{parse,limits}.rs` (PB0 created `ui_spec.rs` with the types; this task adds the parser
module as a sub-directory and keeps `ui_spec.rs` as the root), `crates/dirigent-types/tests/ui_spec_parse.rs`,
`crates/dirigent-types/tests/golden_ui_spec/*.json` (one valid spec per component kind, plus invalid cases).
Modifies: `crates/dirigent-types/src/ui_spec.rs` (add `mod parse; mod limits;` and the `UiSpec::parse` re-export; PB0 owns the types).

Behaviour (D18): `UiSpec::parse(block: &str) -> Result<UiSpec, UiSpecError>` accepts the body of a fenced `dirigent-ui` block. Rules:
`version` must be `1`; `root` is a `UiNode`. Tag set: `card`, `table`, `chart` (`kind` bar, line, pie), `list`, `text`, `code`, `badge`,
`link` (scheme http, https, mailto only). Limits: depth at most 8, at most 2,000 nodes, input at most 64 KiB. Unknown tag, unknown
field and schema error all map to `UiSpecError`. The caller renders the raw block as text when parsing fails (PB21 owns rendering).

Acceptance tests:

1. Every component kind in `golden_ui_spec/` parses and re-serialises to the committed bytes (`to_string_pretty`).
2. Unknown tag `{"tag":"iframe"}`: `UnknownTag("iframe")`.
3. `link` with `javascript:alert(1)`: `BadScheme`.
4. Depth 9 nested `card` and a 2,001-node list: `TooDeep` and `TooManyNodes`.
5. 64 KiB + 1 input: `TooLarge` without parsing.
6. `[M]` allow `javascript:` in `link`: test 3 fails.

Done when: tests 1-6 pass; `cargo test -p dirigent-types ui_spec`; `cargo check -p dirigent-types --target wasm32-unknown-unknown`.

## PB21 Generative UI renderer (Sonnet; L; wave 4; needs PB20, PB0)

Creates: `crates/dirigent-ui/src/chat/ui_spec/{mod,card,table,chart,list,text,code,badge,link}.rs`, `crates/dirigent-ui/tests/ui_spec_render.rs`
(wasm-bindgen-test for rendering, native unit tests for the pure chart scaling).
Modifies: `crates/dirigent-ui/src/chat/mod.rs` (declare `ui_spec`), `crates/dirigent-ui/src/chat/message.rs` (detect a fenced `dirigent-ui`
block in agent output and call `UiSpec::parse`; on error render the raw block as a text node, per CHAT-07).

Behaviour: every node renders as Leptos components with `{}` text nodes only. No `inner_html`, no raw HTML node, no `<iframe>`. `link`
uses `href` only after the scheme check from PB20 is repeated in the UI (defence in depth). `chart` renders inline SVG built from numbers
(`f64`, finite only; NaN bars render as zero height with a text note). `table` caps rendered rows at 500 with a "truncated" line.

Acceptance tests:

1. Golden spec with one of each kind renders the expected element count (a `table` with 3 rows gives 3 `tr` in the body).
2. Chart with values `[1.0, NaN, 3.0]` renders three bars, the middle one of height 0 (pure function test).
3. Text node `<img src=x onerror=alert(1)>` in a `card` title: the DOM contains the literal string and no `img` element.
4. `link` with `https://example.com/?q="><script>` renders `href` as an attribute value, no `script` element.
5. Invalid block (unknown tag): the message shows the raw block text, nothing else from that block.
6. `[M]` render the `text` node through `inner_html`: test 3 fails.

Done when: tests 1-6 pass; `cargo check -p dirigent-ui --target wasm32-unknown-unknown`; `just fmt-check`.

## PB22 Browser, canvas and capability docs, budget gate and manual gate (Haiku; M; wave 7; needs PB11, PB14, PB16, PB19, PB21)

Creates: `docs/user/canvas.md`, `docs/user/capabilities.md`, `docs/user/mcp.md`, `docs/user/skill-packs.md`, `docs/user/ui-spec.md` (the JSON schema
and component kinds of D18, with one example per kind; the schema is the one parsed by PB20, documented here, not re-invented),
`crates/dirigent-bench/src/browser_budget.rs` (measures the wasm payload of `dirigent-ui` and the canvas cull time of PB14 test 4).
Modifies: `docs/user/browser.md` (PB11 created it; this task only adds the links and the limits section), `docs/ARCHITECTURE.md` (the
`dirigent-browser` row: "Headless Chromium over CDP, screencast, annotations; SSRF policy; testkit with fake CDP server").

Behaviour: the bench reads the compressed wasm size against the section 7 budget (< 2 MB) and records the canvas cull p95 from PB14.
Docs links resolve; `ui-spec.md` lists the same tags and limits as the parser, checked by a test that reads the doc table.

Acceptance tests:

1. `cargo run -p dirigent-bench -- browser-budget` prints the wasm compressed size and fails over 2 MB.
2. Every link in the five docs resolves (`scripts/check-links` if present, otherwise the manual check of PB11).
3. The tag table in `ui-spec.md` equals the set of `UiNode` tags in `dirigent-types` (a test parses the markdown table).
4. Manual gate, recorded in the PR (not automated): an agent fills a scripted form while the user watches (BRW-01), takeover pauses the agent,
   annotations reach the next prompt (BRW-02), 200 items pan and zoom at 60 fps on the reference laptop (CANVAS-01), a skill pack installs
   and removes with no residue (CAP-03), an installed MCP server is callable from the next ACP session (CAP-02).
5. `[M]` drop the `ui-spec.md` tag `link`: test 3 fails.

Done when: tests 1-5 pass; docs committed; the manual gate result is written into the PR description, not into the repo.

## Task table

| Id | Title | Size | Model | Wave | Needs |
|---|---|---|---|---|---|
| PB0 | Contract additions | L | Sonnet | 0 | none |
| PB1 | CDP client over WebSocket | L | Sonnet | 1 | PB0 |
| PB2 | Fake CDP server testkit | M | Haiku | 1 | PB0 |
| PB3 | SSRF and URL policy | M | Haiku | 1 | PB0 |
| PB4 | Chromium launcher and profile isolation | M | Haiku | 2 | PB1, PB2 |
| PB5 | Tabs, sessions and actions | L | Sonnet | 3 | PB1, PB4 |
| PB6 | Browser service routes and session guard | M | Haiku | 4 | PB0, PB5 |
| PB7 | Screencast fan-out to the paired user | L | Sonnet | 5 | PB1, PB5, PB6 |
| PB8 | Takeover and cursor state | M | Sonnet | 6 | PB5, PB7 |
| PB9 | Annotations | M | Haiku | 4 | PB1, PB5 |
| PB10 | Share page and console errors | M | Haiku | 5 | PB1, PB5, PB6 |
| PB11 | Browser UI: viewer, overlay, takeover, annotate, share | L | Sonnet | 7 | PB6-PB10 |
| PB12 | Board store and item model | M | Haiku | 1 | PB0 |
| PB13 | Board routes and events | M | Haiku | 2 | PB12, PB0 |
| PB14 | Board UI: pan, zoom, culling | L | Sonnet | 3 | PB12, PB13 |
| PB15 | Capability inventory: per-agent CLI probes | L | Sonnet | 1 | PB0 |
| PB16 | Capabilities page: route and UI | L | Sonnet | 2 | PB15, PB0 |
| PB17 | MCP: scan, add, remove, secrets by reference | L | Sonnet | 2 | PB0, PB15 |
| PB18 | Skill pack manifest and index | M | Haiku | 1 | PB0 |
| PB19 | Skill pack install, adopt, remove, backup | L | Sonnet | 2 | PB18, PB0 |
| PB20 | Generative UI spec parser | M | Haiku | 1 | PB0 |
| PB21 | Generative UI renderer | L | Sonnet | 2 | PB20, PB0 |
| PB22 | Docs, budget gate, manual gate | M | Haiku | 8 | PB11, PB14, PB16, PB19, PB21 |

Sonnet is used for protocol and concurrency cores (PB1, PB5, PB7, PB8), the security-sensitive MCP and skill install paths (PB17, PB19),
and the larger UI tasks. Everything else is Haiku.

## Waves

- Wave 0: PB0 (contracts and all module and mount stubs).
- Wave 1: PB1, PB2, PB3, PB12, PB15, PB18, PB20.
- Wave 2: PB4, PB13, PB16, PB17, PB19, PB21.
- Wave 3: PB5, PB14.
- Wave 4: PB6, PB9.
- Wave 5: PB7, PB10.
- Wave 6: PB8.
- Wave 7: PB11.
- Wave 8: PB22.

Each task owns only the files it creates, plus the single shared edit named in its own section (for example `state.rs`, `docs/user/browser.md`).
Two tasks of one wave never own the same file; this was checked by a script over the Creates and Modifies lines of tasks-1 to tasks-4.

## File ownership

- `crates/dirigent-types/src/{browser,canvas,capabilities,mcp,skills,ui_spec}.rs`: PB0 owns the type files; PB20 adds `ui_spec/` submodules only.
- `crates/dirigent-protocol/src/routes/{browser,p4}.rs`: PB0 only.
- `crates/dirigent-store/src/canvas.rs` and `dirigent-store` schema: PB0 (schema), PB12 (module).
- `crates/dirigent-browser/src/**`: PB1-PB10, one task per file (`cdp/client` PB1, `testkit` PB2, `ssrf` PB3, `launch` PB4, `tabs` PB5, `screencast` PB7, `control` PB8, `annotate` PB9, `share` PB10). Module declarations are from PB0.
- `crates/dirigent-drivers/src/{capabilities,mcp,skills}/**`: PB15, PB17, PB18, PB19, one owner per sub-directory.
- `crates/dirigent-server/src/routes/{canvas,capabilities,mcp,skills}.rs`: PB13, PB16, PB17, PB19 (one each); mounts are from PB0.
- `crates/dirigent-ui/src/{browser,canvas,capabilities,chat/ui_spec}/**`: PB11, PB14, PB16, PB21 (one each).
- `crates/dirigent-ui/src/state.rs`: the PB0 arms are replaced by PB11 (`Browser`), PB14 (`Canvas`); no other task edits it.
- `docs/user/*.md`: PB11 (`browser.md`), PB22 (the other five); `docs/ARCHITECTURE.md`: PB22 only.

## Open product questions

1. Which Chromium is the default: the Debian package in the image (size, D2) or a user-supplied binary path only?
2. Should `allow_hosts` default to empty (deny all) or to a short list for common dev hosts such as localhost?
3. Is the screencast frame cap of 10 fps acceptable on slow links, or should it drop to 2 fps automatically?
4. Which agent CLIs ship with a capability listing command today (D14 names Hermes and Pi only); what do the other agents expose?
5. Does the MCP registry need to be the official one, or may the user configure any URL (D15 assumes any, user-configured)?
6. Should a skill pack be allowed to come from a remote URL, or only from a local directory (D17 assumes local only)?
7. Is the 60 fps canvas target measured on the reference laptop or on a fixed CI runner?
