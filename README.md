# Dirigent

**One fast, self-hosted workspace to conduct every AI coding agent.**

Dirigent runs on your server and gives you a browser UI for Claude Code, Codex, Gemini CLI, OpenCode, Cursor, Kiro,
Pi, oh-my-pi, Prime Agent, Hermes Agent and any other [Agent Client Protocol](https://agentclientprotocol.com) agent,
with native, first-class drivers for **Prime Agent** and **Hermes Agent**.

> **Status: pre-alpha, specification phase.** Nothing runs yet. This repository holds the specification,
> architecture and roadmap that the implementation follows. Issues and discussion are welcome.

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

## License

Apache-2.0, see [LICENSE](LICENSE). Code derived from other projects keeps their notices, see
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

Dirigent is an independent project. It is not affiliated with or endorsed by the Codeg or GooeyPi projects,
Prime Intellect or Nous Research. Product names belong to their owners and are used only to describe compatibility.
