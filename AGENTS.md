# Rules for contributors (AI and human)

Read [docs/FEATURES.md](docs/FEATURES.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) before writing code. Every
change traces back to a feature ID.

## Workflow

- One task is one complete slice of one feature: crate code, API, UI, tests and user documentation together.
- Work on a branch named after the feature: `feat/AGT-01-acp-driver`, `fix/SES-02-codex-parser-crash`.
- Open a pull request that lists the feature IDs, the acceptance tests that prove them, and benchmark deltas for any
  change on a hot path. Keep pull requests reviewable: split anything above roughly 1,500 changed lines.
- A pull request merges only after an adversarial review by a different model or person and a green verification run.
  See [docs/ROADMAP.md](docs/ROADMAP.md#how-work-flows).
- Never force-push `main`. Conventional Commits for messages (`feat:`, `fix:`, `perf:`, `docs:`, `test:`, `refactor:`).

## Code

- Rust 2024 edition, stable toolchain. `cargo fmt`, `cargo clippy --all-targets -- -D warnings` with the pedantic group.
- No `unwrap` or `expect` outside tests unless an `// INVARIANT:` comment explains why it cannot fail.
- Libraries return typed errors with `thiserror`; only binaries use `anyhow`.
- No blocking calls on the async runtime; use `spawn_blocking` for file walks, hashing, parsing of large files.
- No source file above 2,500 lines and no function above roughly 150 lines. Split by responsibility, not by size alone.
- Public items have doc comments that say what they guarantee, not how they work.
- Respect the crate layering in the architecture document. The UI never depends on server crates.
- No new dependency without a sentence in the pull request on why it is needed and what it costs (size, build time,
  licence). No JavaScript or npm package without an ADR.
- Never put secrets, tokens, real user data or private hostnames in code, tests, fixtures, logs or commit messages.

## Tests

- Every feature has tests for its acceptance criterion; the verifier runs them.
- Every bug fix comes with a test that fails without the fix.
- Parsers are tested against fixture files and must not panic on unknown or truncated input.
- End-to-end tests use the scripted fake agents, never paid model calls.
- A test that has never failed proves nothing: check new tests against a deliberately broken version once.

## Code derived from other projects

Dirigent may translate or adapt code from Apache-2.0 or MIT projects listed in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). When you do:

1. Start the file with a header such as
   `// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg — translated to Rust and modified.`
2. Keep any copyright notice the original file carried.
3. Add the project to THIRD_PARTY_NOTICES.md if it is not listed yet.

Code from projects with any other licence needs an issue and approval first. Never copy names, logos or artwork.

## Commands

The `justfile` (added in P0) provides `just ci`, which runs formatting, clippy, all tests, the WebAssembly build and the
benchmark smoke test. Run it before asking for review.
