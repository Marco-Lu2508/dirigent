# Phase 1 plan: agent catalog, install, auth and pickers (P1-A4)

Status: design, 2026-11-30, branch `design/P1-A4-catalog`. Planner: Hermes. Builders: Kiro `claude-haiku-5.5`; escalate one task to `claude-sonnet-5.5` after two failed review rounds (ROADMAP rule).

Scope: AGT-02 (built-in catalog), AGT-03 (custom agents, ACP registry), AGT-07 (container part), AGT-08 (model, reasoning and mode pickers), the agents part of PLAT-06. Per-agent pin and update come from AGT-02 itself; PLAT-11 (P5) adds the server's own update and rollback.
Not in scope: restart/backoff and non-container resource limits (AGT-07 driver plan), native Prime/Hermes/Pi drivers (AGT-04..06), full terminals (ENG-06, P2), server self-update (PLAT-11, P5), per-agent config editors (CAP-01, P4).

Files: this design; [contracts](P1-catalog-contracts.md) (proposed shared-type changes, **not applied**); [tasks 1](P1-catalog-tasks-1.md) (CAT-0..CAT-10) and [tasks 2](P1-catalog-tasks-2.md) (CAT-11..CAT-19); [pins](data/p1-catalog-builtin.jsonl) (22 built-ins and the Node/uv runtimes).

Exit criterion (FEATURES.md and the ROADMAP P1 row): every catalog agent installs and runs a turn in CI against its fake; every AGT-02 entry installs into a clean container, passes preflight and shows its login flow when unauthenticated; a command-line-only agent runs a full turn; a registry entry installs with one click; a model, reasoning or mode switch takes effect on the next turn; a sandboxed workspace cannot read outside its mount.

## 0. Verified facts (2026-11-30)

- **ACP schema 1.22.0** (`agent-client-protocol-schema`, re-exported by SDK 5.6.1 as `agent_client_protocol::v1::schema`). Stable: `authenticate{methodId}`; `initialize.authMethods` with `AuthMethod::Agent` (call `authenticate`) and `AuthMethod::Terminal{args, env}` (the client runs the agent program again with the extra args/env in a terminal; exit 0 means signed in; never sent to `authenticate`); `ClientCapabilities.auth.terminal` (agents may offer terminal methods only when it is true); `logout` with `agentCapabilities.auth.logout`; JSON-RPC error -32000 (`ErrorCode::AuthRequired`).
- Stable too: `NewSessionResponse.modes` (`SessionModeState`) and `.config_options` (`SessionConfigOption`: select or boolean, category `mode|model|thought_level|model_config|other`), `session/set_mode`, `session/set_config_option` (the response is the full option list), notifications `current_mode_update` and `config_option_update`.
- Feature-gated, not used: `auth/status`, `session/options`, the `speed` category (without the feature it parses as `Other("speed")`). **Absent**: `models` in `session/new` and `session/set_model`. Kiro, Hermes and Grok still use that older draft (`models`, `session/set_model`; Codeg 0.50.1 notes: Kiro has no `configOptions` at all, Hermes sends both), so it is read and sent untyped: `UntypedMessage` implements `JsonRpcRequest` with `Response = serde_json::Value`.
- **ACP registry** (`https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json`): 75,571 bytes, 46 agents, `extensions: []`, `ETag`, `Last-Modified`, `cache-control: public, max-age=300`, JSON schemas beside it (`registry.schema.json`, `agent.schema.json`). 143 binary targets: sha256 on 106, missing on 37 (cortex-code, corust-agent, cursor, devin, junie, stakpak, vtcode). Formats: tar.gz 84, zip 43, tar.bz2 6, raw executable 10. Eight platform keys including `-musl`. npx 23, uvx 2 (`minion-code@0.1.44` pins uvx with `@`, not `==`). `grok-build` points at an npm `alpha` tag. 14 of our 22 built-ins have a registry entry; openclaw, hermes, deepseek, zcode, trae, command-code, oh-my-pi and prime-agent do not.
- **npm**, real npm 12.2.2 and 11.19.1 against a local fixture registry (scratch `/opt/data/cache/scratch/p1a4/npmtest`): a project prefix with `npm install --ignore-scripts` then `npm rebuild <name> --foreground-scripts` runs only that package's script, not its dependency's. npm 12 blocks even `npm rebuild` unless the project `package.json` carries `allowScripts`; npm 11 accepts both. `NPM_CONFIG_USERCONFIG` and `NPM_CONFIG_GLOBALCONFIG` must be two different files (same file: "double-loading config"). A user `.npmrc` with another registry breaks installs. A tampered tarball fails with `EINTEGRITY`. `npm ci --offline --cache <dir>` reinstalls from a saved lockfile; with an empty cache it fails.
- **Runtimes**: Node 24.22.3 (npm 11.19.1) satisfies every pinned `engines` range (openclaw needs `>=24.16.0 <25 || >=26.1.0`); official musl build for x64 only. uv 0.13.10 honours `UV_TOOL_DIR`, `UV_TOOL_BIN_DIR`, `UV_CACHE_DIR` and `UV_PYTHON_INSTALL_DIR` (checked with `uv tool dir`, `tool dir --bin`, `python dir`, `cache dir`) and `tool install` takes `--no-config --no-build --offline --python` (read from `--help`); there was no end-to-end uv install (no PyPI fixture).
- **Vendors**: the Prime Agent tarball (66 MB executable plus assets) runs `prime-agent --version` straight from the extracted directory; omp ships one raw 238-310 MB executable per target behind `build.stencil.so` (302 to `dl.stencil.so`); Cursor's archives (~177 MB) have no published checksum; Claude's binary is 235 MB. Archives range from 23 MB (Prime Agent) to 310 MB, so progress, disk checks and a cache matter.
- **Codeg 0.50.1** (reference only): installs npm packages globally with EACCES and user-prefix fallbacks and patches around the user's `.npmrc` with per-command flags (Dirigent avoids both with its own prefix and config files); pins reviewed versions and offers "latest" as a separate action; stores per-conversation selector state; terminal-auth methods appear only for clients that advertise `auth.terminal` (Command Code, Hermes `--setup`).

## 1. Decisions

| # | Decision | Why |
|---|---|---|
| D1 | New crate `dirigent-catalog` holds logic; serde types live in `dirigent-types::catalog` and `::controls`; the sandbox is a module of `dirigent-drivers`. | The UI may depend only on types and protocol; download/archive/PTY dependencies must stay out of `dirigent-drivers`. ARCHITECTURE §2 gets one table row (CAT-16). |
| D2 | Five install methods in one ordered list: `binary`, `npm`, `uv`, `script`, plus a separate `system` detector. First runnable method wins; `system` is the fallback when nothing managed is installed. | The 22 built-ins need exactly these: 7 binary (Claude also npm), 14 npm, 1 script (TRAE). |
| D3 | Everything lives under the data dir (`agents/`, `runtimes/`, `cache/`). Nothing global: no `npm -g`, no user `.npmrc`, no `~/.local` writes except the agent's own state. | Reproducible, removable, works in a read-only image plus one volume. |
| D4 | Pins are exact and reviewed: sha256 for archives, SRI sha512 for the top-level npm tarball, lockfile for transitive npm deps. "Latest" is a separate, labelled, unreviewed action. | Supply chain; same stance as Codeg, stricter on hashes. |
| D5 | npm scripts are off by default: `--ignore-scripts`, then `npm rebuild` only for names in `scripts`. | Behaves the same on npm 11 and 12 (verified). |
| D6 | Managed Node and uv are pinned runtimes installed through the same binary path. `runtimes.node = managed` by default. | A clean container has no Node; reproducibility beats reusing a system Node. |
| D7 | Offline-capable: content-addressed download cache, read-only seed directories, a URL-prefix mirror, `npm ci --offline` from saved lockfiles. No background polling; update checks run on demand. | Air-gapped installs and the no-network test suite use the same mechanism. |
| D8 | UI-managed agents live in SQLite (`agent_defs`, `agent_state`). `agents.toml` (P0-T7) stays as a read-only source. | PLAT-06: every setting is server-side state; keeps T7 working. |
| D9 | Auth: what the agent advertises wins; catalog `terminal` login specs are the fallback; a PTY line-mode login runner serves both; TUI-only logins wait for ENG-06. | Remote browsers cannot reach a server-side `localhost` callback, so terminal and API-key paths must exist. |
| D10 | Pickers: one normalised `SessionControls` list (config options, modes, legacy models), one `ControlsChanged` event with the full snapshot, one set command. | The UI renders by `kind`; the driver routes by `source`; agents that lack a control simply lack it. |
| D11 | Sandbox: container runtime driven through a `docker`-compatible CLI against a configured endpoint; workspace mounted at the same path; install roots read-only; the host socket is rejected. | Testable with a fake CLI, no new Rust dependency, matches the documented `docker exec -i` wrapper. |
| D12 | All shared-contract changes are additive and land first in CAT-0 after review of the contracts file. | AGENTS.md: shared contracts change only with a PR note. |

## 2. Catalog model (a)

### 2.1 One entry type

`AgentSpec` (contracts file) describes every agent: built in, imported or user-defined. Built-in data is JSON Lines embedded in the binary (`crates/dirigent-catalog/data/builtin.jsonl`; first version is the [pins file](data/p1-catalog-builtin.jsonl)). The database stores the same schema, and a pasted distribution JSON is converted into it.

- Identity: `id` (`[a-z][a-z0-9-]{0,63}`, built-in ids reserved), `name`, `description`, `protocol` (`acp` for every P1 entry), `source` (`builtin|registry|distribution|command|file`), `registry_id`, `aliases` (registry ids folded into a built-in, e.g. `opencode-v2`), `links.docs/repository`, `license`, `trust` (`official|vendor|community|user`).
- `install[]`, ordered managed methods: `binary{version, targets{platform: {url, sha256, format, cmd, args?}}, checksum_by}`, `npm{package, version, integrity, bin, node, scripts, companions, confirm}`, `uv{package, version, python, cmd, allow_build}`, `script{url, sha256?, shell, bin, update_args, confirm}`.
- `system{cmd, args?, probe_dirs, install_url, update_args}` detects a user-managed install. `launch{program?, args, env}` says what to run (`{install_dir}` is expanded in env values; Pi needs it).
- `auth{env[], terminal[LoginSpec], docs}`, `quirks{mcp_servers, client_fs, path_map, requires_native}`, `verified` (review date), `todo` (data notes, never shown).

Built-ins, in the order of AGT-02 (pins and hashes are in the data file; `ACP` means the agent announces the method itself):

| id | registry id | managed methods (pin) | launch args | sign-in |
|---|---|---|---|---|
| claude-code | claude-acp | binary 0.113.0, npm | none | ACP; env `ANTHROPIC_API_KEY` |
| codex | codex-acp | npm 2.12.1 | none | ACP (`api-key`, `chat-gpt`) |
| opencode | opencode, opencode-v2 | binary 2.4.3 | `acp` | terminal: append `--login` |
| gemini-cli | gemini | npm 0.71.1 | `--acp` | env `GEMINI_API_KEY` |
| openclaw | none | npm 2026.11.12 | `acp` | docs (`mcp_servers=false`) |
| cline | cline | npm 3.0.76 | `--acp` | docs |
| hermes | none | npm 0.23.4 (community bridge, confirm) | `acp` | terminal: append `--setup` |
| codebuddy | codebuddy-code | npm 2.188.0 | `--acp` | docs |
| kimi-code | kimi-code | npm 2.8.1 | `acp` | docs |
| pi | pi-acp | npm 0.0.35 + companion `pi` 1.7.0 | none | TUI only (`/login`) |
| grok | grok-build | npm 1.0.92 (registry 1.0.96 is npm `alpha`) | `agent stdio` | env `XAI_API_KEY` |
| cursor | cursor | binary 2026.11.22 (maintainer sha256) | `acp` | ACP (`cursor_login`) |
| deepseek | none | npm 0.13.0 | none | env `DEEPSEEK_API_KEY` |
| qoder | qoder | npm 1.1.101 | `--acp` | terminal: `qoder login` |
| antigravity | antigravity-acp | binary 1.5.2 (system `agy acp`) | none (`--uid=` on linux) | ACP; system: `--login` |
| kiro | kiro | binary 3.6.2 | `acp` | terminal: `kiro-cli login` |
| zcode | none | npm 0.98.0, needs official ZCode | `server` | in ZCode |
| trae | none | script, unpinned, confirm | `acp serve` | terminal `login`; env token |
| command-code | none | npm 1.93.5 | `acp` | terminal `login`; env key |
| minimax-code | minimax-code | npm 0.8.0 | `acp` | docs |
| oh-my-pi | none | binary 19.3.0 (raw) | `acp` | TUI only (`/login`) |
| prime-agent | none | binary 0.10.5 | `--mode acp` | TUI only (`/login`) |

Pin rule: the registry version where it lists the agent, otherwise npm `latest` or the vendor channel manifest of 2026-11-30; deviations (Grok, Hermes, Qoder, OpenClaw, ZCode) are in each entry's `todo`. Nobody has reviewed these packages for Dirigent: the live run in CAT-16 is the review gate, and it settles each `scripts` list (rule: the package's own name when npm says `hasInstallScript`, else empty).

### 2.2 ACP registry import

- `RegistryClient::refresh` sends `If-None-Match`; a 304 keeps the snapshot. The snapshot (`cache/registry.json`, `.etag`, fetch time) is the offline copy. Parsing is tolerant: unknown fields are ignored, an invalid agent is skipped with a warning, nothing panics.
- Conversion to `AgentSpec`: `binary` keeps only targets valid on this host (gnu or musl from the server's compile-time `target_env`); `npx` becomes `npm` (split `name@version`; an unpinned package is resolved against npm at import and marked unreviewed); `uvx` becomes `uv` (accepts `==` and `@`); registry `args`/`env` go to `launch`. Windows keys are kept and never selected.
- The browser lists registry agents with: runs on this host, already built in (via `registry_id`/`aliases`, "available as Claude Code"), already added, license, version. "Add and install" is one click; Add alone is allowed.
- A target without sha256 (37 of 143) is refused unless `accept_unverified`; the computed hash is stored (trust on first use) and later installs must match; the UI says "no publisher checksum".
- A newer registry version shows "update available (registry, unreviewed)"; installing converts again and keeps the old version for rollback.

### 2.3 Custom agents

- **Distribution JSON**: paste a registry `distribution` object (or a whole registry agent) plus id and name. Same conversion and validation as an import. Rules (CAT-2): https URLs, 64-hex sha256, `cmd` relative without `..`, npm/uv specs are registry names with exact versions (no URLs, git, file, tags or ranges), env names `[A-Z_][A-Z0-9_]*`, id not equal to a built-in id or alias.
- **Command line**: any program, parsed with POSIX shell-words rules and never run through a shell. Lints: `docker|podman|nerdctl|kubectl exec` without `-i` is rejected, with `-t/--tty/-it` is rejected (a TTY mangles JSON lines); `ssh -t/-tt` is rejected, `ssh` without `-T` or `-o BatchMode=yes` warns (a password prompt would swallow the handshake); `sh -c` warns.
- A wrapped agent sees another filesystem: for `ssh`/`exec` wrappers `quirks.client_fs=false` is the default (no `fs` capability is advertised), and `quirks.path_map{local, remote}` rewrites the session `cwd`.
- A custom agent runs with the server user's rights. Creation needs the normal session and CSRF; `agents.allow_custom=false` switches the feature off.

### 2.4 Precedence and storage

Built-in (embedded) and file (`agents.toml`, read-only in the UI) entries plus UI-managed rows in `agent_defs` form one id space; a collision is an error at add time. Any entry can carry overrides in `agent_state` (enabled, extra env, args, pin, hold, preferred method, last-used picks); identity never changes, and removing a built-in only disables it. Secret env values are not stored by this plan: `env_secret` names resolve through a `SecretResolver` supplied by the server, which reads `DIRIGENT_SECRET_<AGENT>_<NAME>` from the server environment until the store grows a secrets module (open question 3).

## 3. Install, update, pin (b)

### 3.1 Layout under `data_dir`

```
agents/<id>/<version>/<platform>/   one immutable install per version; platform is linux-x86_64, linux-aarch64-musl, ...
  .dirigent-install.json            method, spec digest, runtime used, sha256/integrity, lockfile sha256, size, time
  npm/ | <archive tree> | uv/       method-specific payload
agents/<id>/active.json             {"version","platform"}, replaced atomically (temp file + rename)
agents/<id>/home/                   HOME of script installs and of sandboxed runs (login state of the agent)
runtimes/node/<ver>/<platform>/     managed Node with npm; runtimes/uv/<ver>/<platform>/; runtimes/python/ (uv-managed)
cache/downloads/<sha256>[.part]     content-addressed archives; cache/npm/, cache/uv/, cache/registry.json (+ .etag)
```

`*.staging-*` directories are swept at start. Two versions are kept after an update (`catalog.keep_versions`, default 2) so a rollback needs no network. `cache/downloads` is trimmed to `catalog.cache_max_bytes` (default 2 GiB), oldest first, never a file an active install references.

### 3.2 Methods

- **binary.** Download with at most 5 redirects, every hop https (a test policy allows loopback http), streamed into `cache/downloads/<sha256>.part` while hashing; connect timeout 10 s, stall timeout 30 s, cap `catalog.max_download_bytes` (1 GiB), proxy variables honoured. The sha256 is checked before anything is unpacked; a mismatch deletes the file and fails with `ChecksumMismatch{expected, actual}`. Unpack into `.staging-<rand>/` (`tar.gz`, `tar.bz2`, `zip`; `raw` stores the file as `cmd`): reject absolute paths, `..`, links leaving the root and device files, strip setuid/setgid, cap 50,000 entries and 8 GiB. The tree stays intact (Kiro, Cursor and Prime ship trees). `cmd` must be a regular file under the root, get mode 755 and start with the platform's magic bytes (ELF, Mach-O or `#!`). Then rename staging to `<version>/<platform>/`.
- **npm.** (1) Ensure the managed Node (3.4) and check the entry's `node` range. (2) Write `npm/package.json`: `{"name":"dirigent-agent-prefix","private":true,"dependencies":{<pkg>:"<exact>",<companions>},"allowScripts":{<name>:true}}`. (3) In `npm/`, with PATH `<node bin>:$PATH` and `NPM_CONFIG_USERCONFIG`/`NPM_CONFIG_GLOBALCONFIG` set to two different empty files under `cache/npm-rc/`: `npm install --ignore-scripts --include=optional --no-audit --no-fund --no-update-notifier --loglevel=error --cache <data>/cache/npm --registry <npm registry>`. (4) If `scripts` is not empty: `npm rebuild <names> --foreground-scripts`. (5) In `package-lock.json` the entry `node_modules/<pkg>` must carry exactly the pinned `integrity`, else delete the install and fail with `IntegrityMismatch`; `node_modules/.bin/<bin>` must exist. Transitive dependencies are pinned by the lockfile of step 3, kept in the install record; repair and offline reinstall run `npm ci --offline --ignore-scripts` from it. Steps 2 to 5 were run by hand on npm 11.19.1 and 12.2.2 against the fixture registry (section 0). Lockfile `resolved` URLs keep the host used at install time, so an online repair after a mirror change runs `npm install` from the saved `package.json`; offline `npm ci` is unaffected because the cache is keyed by integrity.
- **uv.** `uv tool install --no-config --no-build <pkg>==<version> [--python <req>]` with `UV_TOOL_DIR=<root>/uv/tools`, `UV_TOOL_BIN_DIR=<root>/uv/bin`, `UV_CACHE_DIR=<data>/cache/uv`, `UV_PYTHON_INSTALL_DIR=<data>/runtimes/python`. A version pin only: neither the registry nor PyPI offers a hash, so the record says `checksum: none`. `allow_build` drops `--no-build`. The program is `cmd` or the one executable in `uv/bin`; several and no `cmd` is an error.
- **script.** Fetched into the cache like an archive. With `sha256` it is verified before it runs; without, the user must confirm the entry's `confirm` text (`InstallRequest.confirm` echoes the text) and the script's sha256 is shown and recorded. Run as `<shell> <script> <args>` in a staging dir with `HOME=<data>/agents/<id>/home`, a minimal PATH (system dirs plus managed runtimes), proxy variables only, a 10-minute limit, output streamed to the job. Success needs an executable at `bin` below that HOME. There is no pin: the record stores what `--version` prints; updating runs `update_args` (the vendor's updater).
- **system.** Installs nothing. Resolves `cmd` on PATH and `probe_dirs` (`~` expanded), version from `--version` (best effort, 5 s). Used when no managed install is active and the preference is `auto` or `system`; the status says "unpinned system install".

### 3.3 Hashes and trust

Every method view carries a checksum state: `publisher` (vendor or registry hash), `maintainer` (computed by a Dirigent maintainer, Cursor only, `checksum_by`), `recorded` (trust on first use), `none` (refused unless accepted). The UI shows trust level and checksum state together. `community` entries and every `script` method show their `confirm` text, and the install request must set the matching confirmation flag.

### 3.4 Runtimes

`kind: "runtime"` lines pin Node 24.22.3 and uv 0.13.10. `Runtimes::ensure` installs them through the binary path into `runtimes/<id>/<version>/<platform>/`. Launching an npm agent prepends `<node bin>` and `<install>/npm/node_modules/.bin` to PATH; the inherited PATH stays behind them because agents call `git` and friends. `runtimes.node=system` uses `node` and `npm` from PATH when they satisfy the entry. No musl-arm64 Node exists: that platform needs the system setting, and preflight says so.

### 3.5 Offline and mirrors

- Listing the catalog, launching an installed agent, preflight levels 0-2 and the last update badges never touch the network.
- Download lookup: `cache/downloads/<sha256>`, then each seed dir (`DIRIGENT_SEED_DIR`, `catalog.seed_dirs`, read-only, same layout), then the network. npm uses `npm ci --offline` when a lockfile and cache exist, else `npm install`.
- An install that cannot proceed offline names what is missing (`InstallError::Offline{missing}`): "needs `node-v24.22.3-linux-x64.tar.gz` and the npm cache for `cline@3.0.76`". `dirigent agents prefetch <id...|--all> --to <dir>` (CAT-16) builds a seed dir online.
- `catalog.mirror{rewrites[{from,to}], npm_registry, uv_index, allow_http}` rewrites artifact URL prefixes (hashes still checked) and redirects npm and uv. `allow_http` works for loopback and private hosts only; the conformance suite uses it to point the real entries at local fixtures.
- A custom URL that resolves to a loopback, link-local or private address is refused unless a mirror entry allows it (SSRF through "add agent").

### 3.6 Update, pin, roll back

- Effective version: `agent_state.pinned_version`, else the first runnable method's version. `hold` hides update offers.
- `agents/updates` (on demand, cached 6 h) asks npm `dist-tags.latest`, PyPI, the registry snapshot, and whether a script entry has `update_args`. `reviewed` is true only for the version this server's catalog ships; any other needs `accept_unreviewed`.
- A new version installs beside the old one, passes preflight level 2, and only then replaces `active.json`. A failed handshake removes it and the old version stays active. Pinning an installed version rewrites `agent_state` and `active.json`; pinning a missing one installs it first. Uninstall refuses the active version unless it is the only one.
- Running sessions keep their process; the next session uses the new version. Upgrading Dirigent changes the built-in pins and shows "update available (reviewed)". Nothing installs without a click.

### 3.7 Concurrency and failure

One job per agent (a second request returns the running job), two jobs at once overall, `flock` on `agents/<id>/.lock` against a second server process; cancel kills the child and removes staging. Failures are typed `InstallError`s with a user message and, where it helps, a `Fix` (install runtime, seed cache, open docs). Logs strip URL query strings and never print env values.

## 4. Preflight and health (c)

Levels: **0 Local** (a few ms per agent, one background task after the server listens, so cold start is untouched): platform supported, runtime present and in range, install record readable, `cmd` executable, integrity files present, disk space (3x the archive before an install), `requires_native` present. **1 Probe**: `<cmd> --version` (5 s). **2 Handshake**: `AcpProbe::initialize` (20 s) with the real launch command, `initialize` only, then kill; records `agentInfo`, capabilities and `authMethods`; failure shows the stderr tail and exit code. **3 Session**: `session/new` in a temp dir to read controls and detect `auth_required` (30 s); on demand only ("Check sign-in", the model list in settings). At most two probes run at once.

A check is `CheckItem{id, status, message, fix}`; ids: `platform`, `runtime`, `installed`, `integrity`, `exec`, `native`, `disk`, `sandbox`, `handshake`, `auth`. `Availability` is `Ready`, `NeedsInstall`, `NeedsRuntime`, `Unsupported` or `Broken`; `AgentInfo.available` stays `availability == Ready`, so P0 session creation is unchanged. For `claude-code` and `codex` preflight explains that a vendor CLI on PATH does not satisfy the adapter entry. A session that dies in `initialize` marks the agent `Broken` with the stderr tail until the next passing check. Results are recomputed after install, pin, settings change and server start.

## 5. Auth flows (d)

Sources, in priority order:

1. **Announced by the agent** in `initialize.authMethods`. Dirigent advertises `auth.terminal = true`, so agents may add terminal methods. `Agent` methods call ACP `authenticate`; `Terminal` methods run `<launch program> <launch args> + method args` with the method's env in the login runner; exit 0 counts, then the agent is probed again.
2. **Detected**: `session/new` or `prompt` fails with -32000. `AcpError::AuthRequired(methods)` becomes `DriverError::AuthRequired`, the API answers `AgentAuthRequired` (HTTP 424) and the UI opens the sign-in panel. Expiry mid-session becomes a Notice plus `AuthState::Unauthenticated`.
3. **Declared by the catalog**: `auth.terminal[]` (the launch program with `args` appended, or replacing the launch args when `replace_launch_args`), `auth.env[]` (API-key variable names), `auth.docs`. Fallbacks for agents that announce nothing. `tui: true` specs (Prime, omp, Pi: `/login` inside a full-screen UI) are listed but disabled until ENG-06; API-key env works today. An entry with nothing announced and nothing declared still shows its docs link and env names, never an empty panel.

**Login runner** (`dirigent-catalog::login`, CAT-9): PTY via `portable-pty` (login CLIs refuse to run without a TTY), `TERM=xterm-256color`, no inherited secrets, neutral cwd, 10-minute limit. Output is stripped of ANSI/OSC sequences and streamed as `LoginEvent::Output`; URLs become `LoginEvent::Link`; a line typed in the browser goes to stdin (`logins/input`, never logged or stored); `logins/cancel` hangs up; `Finished{ok}` triggers a probe and a catalog snapshot. The last 64 KB stay available through `logins/status` (dropped 10 minutes after the login ends) so a reloaded page can rejoin. One login per agent.

**UI.** The agent card shows "Signed out" and **Sign in**. The panel lists every announced method, every declared terminal flow, an "API key" option (env name, write-only field, stored as a secret and passed as env at launch) and the docs link. Terminal flows open a small console: scrolling text, clickable links, one input line, Cancel, exit status. When the browser's host is not loopback a banner says: "Methods that open a browser run on the server. Use a terminal flow or an API key." Logout shows when the agent announced `auth.logout`. Dirigent never stores provider tokens; it keeps only the env values the user typed, and the agent's home directory belongs to the agent.

## 6. Model, reasoning and mode pickers (e)

`SessionControls.options[]` merges what the agent reports into one list. Each option has `kind`, `source`, `value` and `choices`.

| Source | Read from | Set with | Note |
|---|---|---|---|
| `ConfigOption` | `session/new` `configOptions`, `config_option_update`, the `session/set_config_option` response | `session/set_config_option{configId, value}` | Stable. Value is a choice id or a boolean. The response is the whole new list. |
| `Mode` | `modes`, `current_mode_update` | `session/set_mode{modeId}` | Stable. Hidden when a config option of category `mode` exists. |
| `LegacyModel` | untyped `models{currentModelId, availableModels[]}` in the `session/new` response | untyped `session/set_model{sessionId, modelId}` | Older draft, still used by Kiro, Hermes and Grok. Hidden when a `model` config option exists. |

Kind: ACP category `model` is Model, `thought_level` Reasoning, `mode` Mode, `model_config` ModelSetting, `Other("speed")` Speed (fast mode). Without a category the option id decides: `model`; `mode`; `reasoning_effort|effort|thought_level|thinking`; `fast_mode|fast|speed|service_tier`. This is UX only, correctness never depends on it; anything else is Other and sits under "More". Grouped choices keep their `group` (provider).

- `ControlsChanged(SessionControls)` is emitted only when the normalised snapshot differs from the last one (Hermes resends its list every turn). It is stored as a normal event; `Transcript.controls` and `TranscriptResponse.controls` carry the latest, so a reload shows the pickers.
- One command, `SessionCommand::SetControl{control_id, value, accepted}`; the driver routes by `source`. An unknown id or a value outside `choices` is rejected before anything is sent. Switching during a turn is allowed; the UI shows the choice as pending ("applies from your next message") until a snapshot confirms it.
- `AgentCapabilities.set_model` becomes true when a settable Model control exists (P0 hardcodes false).
- Persistence: the latest picks per agent (`agent_state.default_picks`) apply to new sessions and skip ids or values the agent no longer offers; a restarted session re-applies the picks of its last snapshot after `session/new` or `session/load` (`apply_picks`). No controls reported means no pickers: Dirigent never invents a model list.
- Before a session exists, settings call `agents/controls`, a level-3 probe session.
- UI: Model, Reasoning, Mode and Fast sit in the composer toolbar in that order; selects with more than 12 choices become a searchable list, booleans become switches; absent controls are hidden; the toolbar is read-only while a session is Starting or Failed.

## 7. Sandbox containers (f)

Settings `sandbox.config`: `mode` (`off|on`; `CreateSessionRequest.sandbox` overrides per session), `cli` (`docker`, `podman` or an absolute path; none is bundled), `endpoint` (`unix:///run/user/1000/podman/podman.sock`, `tcp://host:2376` with TLS files under `<data>/secrets/sandbox/`, or `ssh://user@host`, handed to the CLI as `DOCKER_HOST`), `image`, `network` (`bridge` default, `none` or a named network; `host` is rejected), `memory`, `cpus`, `pids`, `user`, `read_only_rootfs` (true), `idle_minutes` (30), `platform` (default: the host key, because agent files are mounted from here).

- **Never the host socket.** The endpoint validator rejects `/var/run/docker.sock`, `/run/docker.sock`, any path that resolves to them (symlinks followed) and plain `tcp://` to a non-loopback host unless `allow_plain_tcp` is set explicitly. Mount sources get the same check: no sockets, no `/`, `/proc`, `/sys`, `/dev`, `/etc`, `/run`, `/var/run`, no ancestor of the data dir.
- The daemon behind the endpoint must see the same paths as Dirigent (a compose sidecar that mounts the data volume at the same place, or a rootless daemon on the same host). `sandbox/check` proves it: create a container, write a file through the workspace mount, read it on the server side, remove it.
- **One container per workspace** (`dirigent-<instance8>-<hash12>`; labels `dirigent.managed`, `dirigent.instance`, `dirigent.workspace`), created lazily with `--init` running `tail -f /dev/null`, reaped after `idle_minutes` without sessions; at start the server removes containers with its instance label that no session needs. Each session is its own process: `<cli> exec -i -w <cwd> -e NAME ... <container> <program> <args>`. The wrapper never emits `-t`, and env values go by name (`-e NAME`, value in the CLI's environment), never on the command line.
- Mounts: workspace read-write at the same absolute path (so `session/new{cwd}` and the server's `fs` handlers need no mapping); the agent's install dir and the managed runtimes read-only at their own paths; `agents/<id>/home` read-write as `/home/agent` (`HOME`); `tmpfs` on `/tmp`. Nothing else.
- Flags: `--cap-drop ALL --security-opt no-new-privileges --read-only --pids-limit N --memory M --memory-swap M --cpus C --user <uid>:<gid>`; podman also gets `--userns=keep-id`.
- A dead container fails every session of its workspace with a clear message and is recreated on the next start; an exec crash affects only its own session (P0 isolation rule).
- Verification: unit tests assert the exact CLI arguments against a fake CLI. The real check ("cannot read outside its mount") is a manual gate (G2).

## 8. Proposed contract changes (g)

Full declarations: [contracts](P1-catalog-contracts.md). All additive; this plan applies none of them. CAT-0 lands them after review.

1. `dirigent-types`: new modules `catalog` (AgentSpec and parts, AgentStatus, CheckItem, Fix, AuthInfo, LoginOption, UpdateOffer, JobView, RegistryInfo, CatalogEntry, AgentState, CatalogEvent, LoginEvent) and `controls` (SessionControls, ControlOption, ControlKind, ControlSource, ControlValue, ControlChoice).
2. `SessionEventKind::ControlsChanged(SessionControls)` and `Transcript.controls`; `Transcript::apply` handles it (touches the exhaustive match in `transcript.rs` and the UI reducer).
3. `dirigent-protocol`: routes `catalog/*`, `agents/*`, `logins/*`, `jobs/*`, `sessions/control`, `sandbox/*` with bodies; `ServerMessage::Catalog{event}` (unsequenced, snapshot semantics: the UI reloads `catalog/list` after every `Hello` and on `CatalogEvent::Reload`); `ErrorCode::AgentAuthRequired` (HTTP 424); `TranscriptResponse.controls`; `CreateSessionRequest.sandbox`.
4. `dirigent-drivers`: `SessionCommand::SetControl`, `DriverError::AuthRequired`. The `AgentDriver` trait itself is unchanged.
5. `dirigent-acp`: `AcpError::AuthRequired`, `AcpSession::set_control`, `AcpProbe`, `AcpSessionConfig::new` plus `client_fs` and `agent_cwd`; the handshake advertises `auth.terminal`.
6. `dirigent-store`: migration `0002_catalog.sql` (`agent_defs`, `agent_state`); settings keys `catalog.*`, `sandbox.config`, `agents.allow_custom`.
7. Unchanged: `AgentInfo`, `AgentCapabilities`, `AgentProtocol`, `AgentDriver`, transcript items, the event sequence and events table.

Merge note: other P1 plans will add `SessionEventKind`, `SessionCommand` and `ErrorCode` variants too. Every name here starts with `Controls`, `Catalog` or `Agent`, so conflicts stay mechanical.

## 9. Task graph (h)

```
L0  CAT-0 contracts | CAT-1 fake agent | CAT-2 catalog core | CAT-3 fetch+archive | CAT-10 sandbox runtime
L1  CAT-4 import (2) | CAT-5 npm+Node (2,3) | CAT-7 ACP probe+auth (0,1) | CAT-8 controls (0,1) | CAT-9 login runner (0)
L2  CAT-6 uv+script (3,5)
L3  CAT-11 installer+resolver (2,3,5,6)
L4  CAT-12 preflight (2,7,11)
L5  CAT-13 service+store (0,4,11,12)
L6  CAT-14 catalog API (13) | CAT-15 auth, controls, session wiring (7,8,9,10,13)
L7  CAT-16 conformance suite, CLI, docs (14,15)
UI  CAT-17 agents page | CAT-18 add agent + sign-in | CAT-19 pickers   (start after CAT-0 against the contract, wire after L6)
Critical path: CAT-3, 5, 6, 11, 12, 13, 15, 16. Everything else runs beside it.
```

| Task | Title | Size | Needs | Crates | Feature |
|---|---|---|---|---|---|
| CAT-0 | Contract additions | M | none | types, protocol, acp (call sites) | AGT-02, AGT-03, AGT-08 |
| CAT-1 | Fake agent: auth, modes, options, login | M | none | fake-agent | AGT-02, AGT-08 (test infra) |
| CAT-2 | Catalog core: validation, platform keys, built-in data | M | none | catalog (new) | AGT-02 |
| CAT-3 | Fetch and archive engine, test kit | L | none | catalog | AGT-02 |
| CAT-4 | Import: registry, distribution JSON, command line | M | 2 | catalog | AGT-03 |
| CAT-5 | npm installer and managed Node | L | 2, 3 | catalog | AGT-02 |
| CAT-6 | uv and script installers | M | 3, 5 | catalog | AGT-02, AGT-03 |
| CAT-7 | ACP probe, `authenticate`, auth errors | M | 0, 1 | acp | AGT-02 |
| CAT-8 | Controls: parsing, snapshots, set commands | L | 0, 1 | acp, drivers | AGT-08 |
| CAT-9 | Login runner (PTY) | M | 0 | catalog | AGT-02 |
| CAT-10 | Sandbox runtime | M | none | drivers | AGT-07 |
| CAT-11 | Installer, resolver, versions, updates | L | 2, 3, 5, 6 | catalog | AGT-02 |
| CAT-12 | Preflight and health | M | 2, 7, 11 | catalog | AGT-02 |
| CAT-13 | Catalog service, store, events | L | 0, 4, 11, 12 | server, store | AGT-02, AGT-03, PLAT-06 |
| CAT-14 | Catalog HTTP API | M | 13 | server | AGT-02, AGT-03, PLAT-06 |
| CAT-15 | Auth, controls and sandbox in sessions | L | 7, 8, 9, 10, 13 | server | AGT-02, AGT-07, AGT-08 |
| CAT-16 | Conformance suite, CLI, docs | M | 14, 15 | fake-agent tests, server, docs | AGT-02 |
| CAT-17 | UI: agents page | M | 0 | ui | AGT-02, PLAT-06 |
| CAT-18 | UI: add agent and sign-in | M | 0 | ui | AGT-02, AGT-03 |
| CAT-19 | UI: pickers | M | 0 | ui | AGT-08 |

Sizes: M up to about 1,000 changed lines, L up to the 1,500-line PR cap in AGENTS.md. Branches follow AGENTS.md: `feat/<FEATURE-ID>-<slug>` with the feature of the Feature column, for example `feat/AGT-02-catalog-core` for CAT-2. Task specs: [tasks 1](P1-catalog-tasks-1.md), [tasks 2](P1-catalog-tasks-2.md).

## 10. Rules and gates

Rules for every task (the same as P0): `source /opt/data/projects/dirigent-env.sh`; done means `just fmt-check`, `just clippy`, `just test` for the workspace plus the task's tests (and `just ui-build` for UI); dependencies only through `[workspace.dependencies]` with a one-line reason in the commit; Conventional Commit naming the task (`feat(catalog): ... (CAT-5)`); no push, no merge; contracts change only through CAT-0; each new test is shown once to fail against a deliberately broken implementation; no network and no model in any test (local fixture servers on `127.0.0.1:0`, fake npm, uv and docker, the fake agent); integration tests that need the fake-agent binary live in `crates/dirigent-fake-agent/tests/` (Cargo sets `CARGO_BIN_EXE_*` only there); no `unwrap` outside tests, `thiserror` in libraries, public items documented, files under 2,500 lines.

ADRs first (AGENTS.md: "no JavaScript or npm package without an ADR"; ARCHITECTURE §10 lists the sandbox endpoint as open): Hermes writes `docs/adr/` entries before the dependent task merges. **ADR-npm-agents** (before CAT-5): the 15 npm-distributed agent packages with licence and trust level from the data file, the managed Node download, the `--ignore-scripts` policy, the exit plan (`runtimes.node=system`, or drop an entry). **ADR-sandbox-endpoint** (before CAT-10 merges): the decision of open question 2.

Manual gates before P1 closes (not in `just ci`): **G1** `dirigent agents check --install --all` in the release image on an empty data volume with network and no logins: every entry installs and passes level 2; fix pins and `scripts` lists from the result. **G2** `scripts/sandbox-smoke.sh` against rootless Podman: a file outside the mount is unreadable and the host socket is refused. **G3** air-gapped run: `prefetch` to a seed dir, then install with `--network none`.

## 11. Out of scope and open questions

Out of scope: per-agent config editors, MCP assignment, skills, Windows servers, background auto-update, restart and backoff, full terminals, native Prime/Hermes/Pi drivers.

Risks: vendor URLs and installers can change after 2026-11-30 (G1 finds out); `reqwest` with `rustls` pulls `aws-lc-rs`, which needs a C toolchain and may complicate the musl build (CAT-3 decides and says so); an agent that keeps its sign-in only in memory would need `authenticate` on the session's own connection (an `AcpSessionConfig.pre_auth` escape hatch, not built until an agent needs it); the untyped `session/new` in CAT-8 must keep behaving like the typed call (cwd, MCP servers).

Questions for Marco:
1. Hermes: ship the community npm bridge (`hermes-agent@0.23.4`, install script clones the official repo) as a managed method behind a confirm click, or keep Hermes system-only?
2. Sandbox endpoint (ARCHITECTURE §10): this plan assumes a docker-compatible CLI against a same-path daemon (compose sidecar or rootless Podman). Choose the Engine API client (`bollard`) instead?
3. Agent API keys at rest: wait for a store secrets module, or build a minimal one inside P1? Until then env values come from `DIRIGENT_SECRET_<AGENT>_<NAME>`.
4. Managed Node is downloaded on the first npm install (about 58 MB). Bake it into a `full` image through a seed dir instead?
5. Who reviews the 15 npm pins and the omp, Prime and TRAE sources? G1 only proves they run.
6. TUI-only sign-in (Prime, omp, Pi) waits for ENG-06. Acceptable for P1?
7. Fast mode is read from the string category `speed`; fine until the SDK stabilises it?
