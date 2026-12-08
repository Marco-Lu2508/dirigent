# Dirigent

**One fast, self-hosted workspace to conduct every AI coding agent.**

Dirigent runs on your server and gives you a browser UI for Claude Code, Codex, Gemini CLI, OpenCode, Cursor, Kiro,
Pi, oh-my-pi, Prime Agent, Hermes Agent and any other [Agent Client Protocol](https://agentclientprotocol.com) agent,
with native, first-class drivers for **Prime Agent** and **Hermes Agent**.

## Goals

- **Everything in one place.** The union of what [Codeg](https://github.com/spacering-net/codeg) and
  [GooeyPi](https://github.com/am-will/gooey-pi) can do, plus what neither has: native drivers for Prime Agent and
  Hermes Agent instead of a lowest-common-denominator protocol. See [docs/FEATURES.md](docs/FEATURES.md).
- **Rust end to end.** Server, agent runtime, history index and the browser UI (Leptos, compiled to WebAssembly) are
  Rust. JavaScript only where a browser API leaves no other way, and only with an architecture decision record.
- **Fast by budget, not by hope.** Every user-facing path has a latency and memory budget with a benchmark in CI.
  See [Performance budgets](docs/ARCHITECTURE.md#7-performance-budgets).
- **Self-hosted and server-first.** One binary or one Docker image; the browser is the client. No desktop or mobile app.
- **Safe by default.** Every agent session runs in its own process, optionally in its own sandbox container, and the
  server never needs its host's Docker socket.

## Documentation

| Document | Content |
|---|---|
| [docs/FEATURES.md](docs/FEATURES.md) | Every feature with an ID, origin, phase and acceptance criterion |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Crates, protocols, data, UI, security, performance budgets, quality bars |
| [docs/ROADMAP.md](docs/ROADMAP.md) | Phases P0 to P5, exit criteria, how work flows through planning, implementation, review and verification |
| [AGENTS.md](AGENTS.md) | Rules for AI and human contributors |
| [docs/parity/](docs/parity/) | Parity checklists: Codeg's command surface and GooeyPi's feature list |

## Run it

Dirigent is one binary that serves the browser UI and drives the agents. Start it with Docker, or build it from source.

With Docker (prebuilt multi-arch image from GitHub Container Registry):

```sh
docker run -d --name dirigent --restart unless-stopped \
  -p 127.0.0.1:3080:3080 \
  -v dirigent-data:/data \
  ghcr.io/marco-lu2508/dirigent:latest
```

Or build the image locally from source (no Rust toolchain needed on the host):

```sh
docker build -t dirigent:local .
docker run --rm -p 127.0.0.1:3080:3080 -v dirigent-data:/data dirigent:local
```

On the first start the server prints an access token once. Open `http://127.0.0.1:3080/`, enter the token to pair the
browser, and the agents that are installed on the host are listed as available. The image does not ship the agent
CLIs: to use Claude Agent, Codex, Gemini CLI and others, mount an agents file and install the commands it names, or
run the server from source on the same host.

With Docker Compose:

```sh
DIRIGENT_TOKEN=choose-a-long-random-value docker compose up -d
```

The compose file publishes the port on loopback only. Put a TLS reverse proxy in front before exposing it beyond the
host, and set `DIRIGENT_SECURE_COOKIES=true` behind HTTPS.

From source (needs the pinned toolchain in `rust-toolchain.toml`, the `wasm32-unknown-unknown` target and trunk):

```sh
just ui-build
cargo run -p dirigent-server -- --data-dir ./data --listen 127.0.0.1:3080
```

Without `just ui-build` the server still compiles and serves a placeholder page that says the UI is not built.

Configuration (flag or environment variable):

- `--listen` / `DIRIGENT_LISTEN`: address to bind (default `127.0.0.1:3080`).
- `--data-dir` / `DIRIGENT_DATA_DIR`: database and durable state (default `./data`; `/data` in the image).
- `--token` / `DIRIGENT_TOKEN`: access token. Without it, one is generated on first start and stored as a hash only.
- `--agents` / `DIRIGENT_AGENTS`: agents file (TOML). Default `<data-dir>/agents.toml`; without that file the built-in
  entries are used. Each entry is `[[agent]]` with `id`, `name`, `protocol = "acp"`, `command`, optional `args`, `env`
  and `description`. An agent is available when its command resolves on `PATH`.
- `--history` / `DIRIGENT_HISTORY`: read and index the other agents' session stores (default on; `0` turns it off, and
  the history routes then answer empty). The catalog and search index live in `<data-dir>/index`, so keep the data
  directory on a persistent volume. The server only reads the agents' own homes: in Docker mount them read-only, one
  line per agent, for example `-v ~/.claude:/home/dirigent/.claude:ro` (see the commented lines in
  `docker-compose.yml`).
- `--secure-cookies`, `--trust-proxy`, `--default-cwd`: see `dirigent --help`.

Operator commands:

```sh
dirigent healthcheck                 # exit 0 when /healthz answers 200 on the listen address, 1 otherwise
dirigent token rotate --data-dir ./data   # print a new access token once; existing browser sessions stay valid
```

## License

Apache-2.0, see [LICENSE](LICENSE). Code derived from other projects keeps their notices, see
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

Dirigent is an independent project. It is not affiliated with or endorsed by the Codeg or GooeyPi projects,
Prime Intellect or Nous Research. Product names belong to their owners and are used only to describe compatibility.
