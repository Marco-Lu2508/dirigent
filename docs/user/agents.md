# Agents

The Agents page lists every coding agent Dirigent can start, shows whether it is installed, up to date and signed in, and installs it for you. This page also covers the `dirigent agents` command for servers without a browser.

## The catalog

Dirigent ships a catalog of 22 agents: Claude Code, Codex, OpenCode, Gemini CLI, OpenClaw, Cline, Hermes Agent, CodeBuddy, Kimi Code, Pi, Grok, Cursor, DeepSeek, Qoder, Antigravity, Kiro, ZCode, Trae, Command Code, MiniMax Code, oh-my-pi and Prime Agent. Each entry names:

- who publishes it (the trust badge: official, vendor, community or you),
- how Dirigent installs it (a downloaded archive, an npm package, a Python package or a vendor install script), and which program on your `PATH` counts instead,
- the exact version it pins, with a checksum,
- how to sign in.

An agent is **ready** when it is installed, starts, and answers the protocol handshake. Only ready agents can start sessions. A card shows one of: needs install, needs runtime (Node.js or uv is missing), unsupported on this platform, broken (installed but failing; the checks say why), or ready. A second chip shows whether the agent is signed in.

Managed installs live under `<data dir>/agents/<id>/<version>/<platform>/`. Dirigent never touches software you installed yourself: if the program is on your `PATH` Dirigent can use it, and the card says "system".

## Adding agents

The **Add agent** dialog has three tabs:

- **Registry**: search the public ACP registry. Entries without a checksum show a warning and need a tick in "accept unverified" before they install. Entries that Dirigent already ships as a built-in say "Available as" and the built-in's name.
- **Distribution JSON**: paste a registry-style distribution. Dirigent validates it as you type and shows errors, warnings and the resulting entry before you add it.
- **Command line**: a program, arguments and environment for an agent you installed yourself.

Adding custom agents can be switched off by the operator (`agents.allow_custom`). Custom entries are marked as yours or as community and ask you to type back a confirmation text before they install.

An entry in `<data dir>/agents.toml` (or the file named by `DIRIGENT_AGENTS`) shows up in the catalog too, read-only.

## Pins and updates

Every built-in pins one version and a checksum (a sha256 for archives, an integrity hash for the npm package, a lockfile for its dependencies). Installing always installs the pinned version, and Dirigent verifies the checksum before it unpacks anything.

- **Pin**: choose an installed version to keep active, and tick "hold" to leave the agent out of update checks.
- **Check for updates**: asks npm, PyPI, the registry or the vendor's updater whether something newer exists. This only runs when you ask; Dirigent does not poll. Set `catalog.update_check` to `never` to turn the check off.
- **Update**: a version that this Dirigent release ships is *reviewed*. Any other version is shown as *unreviewed* and needs a confirmation. The old version stays installed until you remove it, so you can roll back by pinning it.

A new version is verified before it becomes active; if it fails its check it is removed and the previous version stays.

## Offline installs, seed directories and mirrors

Downloads are looked up in this order: the download cache (`<data dir>/cache/downloads/<sha256>`), each **seed directory**, then the network. Every file is checked against its pinned sha256 before use, whatever its source.

A seed directory is a read-only folder with files named by their sha256. Name it with `DIRIGENT_SEED_DIR` (a `:`-separated list), `--seed-dir`, or the setting `catalog.seed_dirs`. Build one on a machine with network access:

```sh
dirigent agents prefetch --all --to /srv/dirigent-seed
```

Then carry the folder to the air-gapped host and set `DIRIGENT_SEED_DIR=/srv/dirigent-seed`. `prefetch` fetches the agent archives, install scripts and the pinned Node.js or uv runtime for the host's platform. It cannot put the npm cache into a seed directory: for npm agents, install once online and keep `<data dir>/cache/npm`, or run the installs on a connected machine and copy `<data dir>` over. `prefetch` says so for each npm and uv agent. Entries without a pinned checksum are skipped, because an offline install cannot use them.

To work through a company mirror, set `catalog.mirror` to an object of URL prefixes: `{"https://github.com/": "https://mirror.example.com/github/"}`. Hashes are still checked after a rewrite. The key `allow_http: true` lets plain `http` reach loopback and private addresses; it is meant for local test fixtures, not for production. Set `catalog.runtimes` to `system` to use the `node` and `npm` on your `PATH` instead of downloading a Node.js runtime (it must satisfy the agent's version range).

Listing the catalog, starting an installed agent, and health checks up to the version probe never use the network.

## Signing in

When an agent is signed out, its card shows **Sign in** and the sign-in panel lists the ways, in this order:

1. methods the agent announces itself (some open a browser on the machine that runs the agent),
2. terminal flows the catalog declares: a small console shows the agent's output and links, accepts one line of input, and can be cancelled,
3. an **API key**: type the key into the write-only field; Dirigent stores it encrypted and passes it to the agent as an environment variable at launch (an operator can also set `DIRIGENT_SECRET_<AGENT>_<NAME>`),
4. the agent's documentation page, always shown.

When you open Dirigent from another machine a banner reminds you that browser-based methods run on the server. Use a terminal flow or an API key there. Flows that need a full-screen terminal (Prime, oh-my-pi and Pi) are listed but disabled; use an API key, or run the login yourself. Dirigent never stores provider tokens: the agent keeps its own sign-in in its own home folder (`<data dir>/agents/<id>/home`).

On a server, `dirigent agents login <id>` runs the terminal flow on your terminal.

## Pickers

When an agent reports models, reasoning levels, modes or a fast mode, the composer toolbar shows a picker for each, in that order. A choice made during a turn applies from your next message. Dirigent never invents a list: an agent that reports nothing has no pickers. Your latest choices per agent are remembered for new sessions, and dropped if the agent no longer offers them.

## The `dirigent agents` command

All subcommands take `--data-dir` (default `./data`, or `DIRIGENT_DATA_DIR`), `--seed-dir` and `--agents`, the same as the server, and read the same `catalog.*` settings from its database.

| Command | What it does |
|---|---|
| `agents list [--json]` | One row per entry: id, name, trust, install methods, pinned and installed version. |
| `agents check [--install] [--confirm <id>]... [--all\|<id>...] [--level n]` | Checks agents and prints one row each (`ok`, `FAIL`, or `skip`, with availability, version, what failed). Level 0 looks at files and runtimes, 1 runs `--version`, 2 (the default) does the protocol handshake, 3 also starts a probe session and reports sign-in state. `--install` installs missing agents first. A system-only entry (no managed install, such as `hermes`) that is missing is a `skip` row with the command that installs it; it does not fail `--all`, and it fails when you name it. `--confirm <id>` accepts that entry's install confirmation; it is per entry, never for all. Exits 1 when any agent fails; a signed-out agent is not a failure. The summary line says `N of M agents passed, K skipped`. |
| `agents install <id> [--version v] [--offline] [--confirm <id>]` | Installs the pinned version. `--version` must equal the pin. `--offline` uses only the cache and the seed directories. An install that needs a confirmation (a vendor script, a community bridge) fails and names `--confirm <id>`; with the flag it runs and prints `confirmed <id>: <text>` to stderr. |
| `agents check` process note | After a probe, the CLI kills the agent's process group. A daemon the agent started with `setsid` escapes that group; on Linux `check` then prints `a detached <id> daemon may still run: <pids>` so you can stop it yourself. |
| `agents prefetch <id>...\|--all --to <dir>` | Fills a seed directory. Exits 1 when a download failed. |
| `agents login <id> [--flow id]` | Runs a terminal sign-in on this terminal. |

## Running with a sandbox sidecar (Docker Compose)

Sandboxed sessions run each workspace's agents in a container that a container engine starts for Dirigent. Dirigent never mounts or accepts the host's Docker socket (`/var/run/docker.sock` is refused). Instead, run a separate engine as a sidecar and point Dirigent at it. The one hard rule: **the sidecar must see the data volume and the workspaces at the same path as Dirigent**, because the agent's files are mounted into the container by path.

```yaml
services:
  dirigent:
    image: dirigent:local
    environment:
      DIRIGENT_DATA_DIR: /data
    volumes:
      - dirigent-data:/data          # the same path in both services
      - engine-run:/run/engine       # the engine's API socket
  engine:                            # rootless Podman or Docker in a container
    image: quay.io/podman/stable
    command: ["podman", "system", "service", "--time=0", "unix:///run/engine/podman.sock"]
    volumes:
      - dirigent-data:/data          # same path as above
      - engine-run:/run/engine
volumes:
  dirigent-data:
  engine-run:
```

Then, in Settings, set the sandbox endpoint to `unix:///run/engine/podman.sock`, choose an image and switch the mode on (you can also choose per session). Press **Check** to verify the setup: Dirigent creates a container, writes a file through the workspace mount, reads it on the server side and removes it. If the check fails the engine is not seeing the same paths. Keep the sidecar's own socket private to the compose network. The image needs `sh`, `tr` and `grep` (every common base image has them): Dirigent uses them to end an agent inside the container.

Containers are created per workspace with no extra capabilities, a read-only root file system, memory, CPU and process limits, and are removed after 30 idle minutes. Install folders and runtimes are mounted read-only.

## Troubleshooting

- **"checksum mismatch"**: the file at the download address is not the one the catalog pinned. Nothing was installed. If you use a mirror, check it serves the original file; otherwise a vendor may have replaced the file, and the catalog needs updating (report it).
- **"needs a runtime" / "needs Node.js"**: the managed Node.js download failed, or you chose `catalog.runtimes = system` and your Node.js is outside the agent's range. Run `dirigent agents check <id> --level 0` for the exact range.
- **Offline: "offline: missing [...]"**: the named files are in neither the cache nor a seed directory. Run `dirigent agents prefetch <id> --to <dir>` online and add the folder to `DIRIGENT_SEED_DIR`. For npm agents, keep `<data dir>/cache/npm` too.
- **Ready, but signed out**: open the sign-in panel, or run `dirigent agents login <id>`.
- **Installed but broken**: the card lists the failed check (for example the handshake with the end of the agent's error output). Check again after fixing it; results also refresh after an install, pin or settings change.
- **Sandbox check fails**: see the compose section; the usual cause is a data volume at a different path in the sidecar.
