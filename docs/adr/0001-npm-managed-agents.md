# ADR 0001: Agents distributed through npm are managed installs, not Dirigent dependencies

Status: accepted (2026-11-30)

## Context

`AGENTS.md` forbids JavaScript and npm packages without an ADR. That rule protects Dirigent's own code: the server and
the UI are Rust. Many agents in the catalog (Claude Agent, Codex, Gemini CLI, pi, Qwen Code, Kimi Code, Auggie, Cline,
GitHub Copilot) are distributed only as npm packages and need Node.js to run.

## Decision

- Dirigent itself still contains no JavaScript and depends on no npm package.
- Agents distributed through npm are installed as **managed agent installs**: each into its own prefix under the data
  directory, from an exact pin with the registry integrity hash and a lockfile, with `--ignore-scripts` and empty user
  and global npm configuration; install scripts run only for an explicit per-agent rebuild allowlist. Nothing is
  installed globally.
- Node.js is a pinned managed runtime, downloaded on first use into the data directory and verified by checksum. Images
  can bake it in through a seed directory (Docker build argument `WITH_NODE=true`) for offline use.
- Hermes Agent is not offered as a managed install: Dirigent detects a system `hermes` on `PATH` and links to the
  official install instructions. A community npm wrapper is not used.
- Every pin change in the catalog data is checked against its live source before merging (hash, version, source URL in
  the pull request).

## Consequences

The npm supply chain of an agent is that agent's risk, bounded by isolation per prefix, exact pins and no install
scripts by default. Dirigent's own supply chain stays Rust-only and is checked by `cargo deny`.
