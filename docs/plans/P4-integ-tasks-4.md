# P4 integrations, tasks part 4: CLI (PLAT-04)

Design: [P4-integ.md](P4-integ.md) (D8 binary split, D9 transport and exit codes, D10 auth, section 3 CLI crate).
Rules: [tasks-1](P4-integ-tasks-1.md) "Rules for every task". Previous: [tasks-3](P4-integ-tasks-3.md) (PI10-PI14).
Next: [tasks-5](P4-integ-tasks-5.md) (PI21-PI25, usage, wave table, file ownership, open questions).

Verified at a067fea: `crates/dirigent-server/src/main.rs` uses `cli::agents::{AgentsArgs, run_cli}`, `cli::{healthcheck, rotate_token}`
(operator commands stay in the server binary, D8). `clap` 4 with `derive` and `env` is in the workspace. `tokio-tungstenite`
is in the workspace (version 0.30.0). `dirigent-protocol::ws` has `ServerMessage` and `ClientMessage`; the streaming event is
`ServerMessage`, with no new event type (PI0). `crates/dirigent-cli` does not exist yet: PI15 creates it.

## PI15 CLI crate shell, config, exit codes, token file (Haiku; M; wave 5; needs PI0)

Creates: `crates/dirigent-cli/Cargo.toml`, `crates/dirigent-cli/src/{main,config,exit,token}.rs`,
`crates/dirigent-cli/tests/config.rs`, `crates/dirigent-cli/tests/exit_codes.rs`.
Modifies: `Cargo.toml` (member `crates/dirigent-cli`; `[workspace.dependencies]` line `dirigent-cli` path and version `0.0.1`
only if another crate needs it, otherwise none), `Cargo.lock`.

Behaviour:
- `main.rs`: clap tree `dirigent [--url URL] [--token-file PATH] <subcommand>`, subcommands `ask` (PI16), `attach` (PI18),
  `version`. The binary name is `dirigent` (`[[bin]] name = "dirigent"`).
- `config.rs`: `Config { url: Url, token: ForgeToken-like secret }` (the CLI has its own `CliToken(Zeroizing<String>)` type with the
  same `Debug` rule as PI1, not a dependency on `dirigent-forge`). Sources in order: flag, env `DIRIGENT_URL`, env `DIRIGENT_TOKEN`,
  `--token-file`. The token is never a command-line argument (D10). A token file must be mode `0600` on Unix; wider modes are an
  error with the path printed, never the content.
- `exit.rs`: `Exit` enum with the stable codes of D9: `Completed = 0`, `AgentError = 1`, `Usage = 2`, `Unreachable = 3`,
  `PermissionDenied = 4`. `impl From<Exit> for ExitCode`.
- `token.rs`: reads the token file, trims one trailing newline, rejects an empty file.

Acceptance tests:

1. `DIRIGENT_TOKEN` set and `--token-file` absent: config uses the env token; `Debug` of the config does not contain the value.
2. A token file with mode `0644` fails with a message containing the path and not the token.
3. A token file with mode `0600` and content `test-token-0000\n` yields the token `test-token-0000` (trailing newline removed).
4. An empty token file fails.
5. `dirigent ask` with no `--url` and no env: exit code `2`.
6. Exit codes: `Exit::Completed as u8 == 0` through `Exit::PermissionDenied == 4`; a test lists all five.
7. `cargo clippy -p dirigent-cli --all-targets -- -D warnings` passes; `cargo deny check` passes for new deps.
8. `[M]` accept the token from a `--token` argument: test 1 fails (the parser must reject the flag, asserted by a parse error).

Done when: tests pass; gates for `dirigent-cli`. Model: Haiku. Wave 5.

## PI16 `dirigent ask`: prompt, stdin, text and NDJSON output (Sonnet; M; wave 6; needs PI15)

Why Sonnet: the streaming loop maps server events to output and exit codes; a protocol boundary.

Creates: `crates/dirigent-cli/src/ask.rs`, `crates/dirigent-cli/src/output.rs`, `crates/dirigent-cli/src/client.rs`,
`crates/dirigent-cli/tests/ask.rs`, `crates/dirigent-cli/tests/support/mod.rs` (a `TcpListener` stub that speaks HTTP/1.1
for `CLI_ASK` and a WebSocket handshake for events; no new crate).
Modifies: `crates/dirigent-cli/src/main.rs` (adds the `ask` subcommand), `crates/dirigent-cli/Cargo.toml` (adds `tokio-tungstenite`,
`serde_json`, `url`, `zeroize`, `clap` from the workspace).

Behaviour (D9):
- `dirigent ask -a <agent> [--session S] [--model M] [--json] [--auto-deny] [PROMPT | -]`.
  - Prompt: the positional argument; `-` or no argument and a non-terminal stdin reads stdin to the end. `ask -a codex "review this"`
    with piped input from `git diff` prints the review; the piped diff is appended to the prompt after a blank line.
  - Without any prompt and with a terminal stdin: exit `2` (usage).
- Client: `POST CLI_ASK` with `AskRequest` (PI0), gets `AskResponse { session, turn }`, then opens the WebSocket and filters
  events for that turn. Connection failure before the response: exit `3`.
- Output: text mode prints assistant text deltas to stdout and progress (tool calls, status) to stderr. `--json` prints one NDJSON
  line per `ServerMessage` event for the turn, unchanged shape (no CLI-specific event type).
- Permission request from the agent (`ServerMessage` permission variant): with `--auto-deny` (default) the CLI sends the deny
  answer and exits `4` after the turn ends. There is no interactive prompt.
- Agent error event: exit `1`. Turn completed: exit `0`.
- stdout is never written with tokens or the `Authorization` header.

Acceptance tests (stub server, no network):

1. `ask -a fake -- "hi"` against the stub that streams two text deltas prints `hello world` (concatenated) to stdout and exit `0`.
2. `echo "diff body" | ask -a fake -` sends the stdin text in the `AskRequest.prompt` (stub asserts the body contains `diff body`).
3. `ask -a fake --json "hi"` prints N NDJSON lines, each parses as JSON, and the line count equals the events the stub sent.
4. A stub permission request with default `--auto-deny` gives exit `4`; the stub saw a deny answer.
5. A stub agent error event gives exit `1`; server unreachable (closed port) gives exit `3`.
6. No prompt and terminal stdin gives exit `2` (tested through an injected `is_terminal` boolean in `Config`).
7. `[M]` write progress to stdout instead of stderr: test 1 fails (stdout must equal the text only).

Done when: tests pass; gates for `dirigent-cli`. Model: Sonnet (streaming protocol boundary). Wave 6.

## PI17 `dirigent ask` against the real server: smoke test script (Haiku; S; wave 7; needs PI16, PI11)

Creates: `crates/dirigent-cli/tests/e2e_ask.rs` (ignored by default; runs with `--ignored` and an env `DIRIGENT_E2E_URL`
and `DIRIGENT_E2E_TOKEN_FILE`; uses the fake agent `dirigent-fake-agent`, verified in the workspace members list),
`scripts/cli-smoke.sh` (runs the e2e test with the fake agent; no network to a forge).
Modifies: none.

Behaviour: starts nothing itself; the operator starts `dirigent-server` with the fake agent config and the token file, then runs
the script. The script refuses to run when `DIRIGENT_E2E_URL` is not `127.0.0.1` or `localhost`.

Acceptance tests:

1. With a running local server and the fake agent, `ask -a fake "ping"` prints the fake agent's reply and exits `0`.
2. The script exits `2` when `DIRIGENT_E2E_URL` points at a non-loopback host.
3. `[M]` remove the loopback check in the script: test 2 fails.

Done when: test 1 passes on a developer machine; test 2 passes in CI. Model: Haiku. Wave 7.

## PI18 `dirigent attach`: replay from the sequence cursor (Sonnet; M; wave 7; needs PI16)

Why Sonnet: reconnection and cursor replay are a concurrency and ordering core, the same contract as the browser (ARCHITECTURE 3.1).

Creates: `crates/dirigent-cli/src/attach.rs`, `crates/dirigent-cli/tests/attach.rs`.
Modifies: `crates/dirigent-cli/src/main.rs` (adds the `attach <session>` subcommand), `crates/dirigent-cli/src/client.rs` (WebSocket
reconnect with cursor).

Behaviour:
- `dirigent attach <session> [--from SEQ] [--json]`: opens the WebSocket, asks for replay from the cursor (`--from`, default 0),
  then streams live events until the session is idle or Ctrl-C (exit `0`, SIGINT handled by `tokio::signal::ctrl_c`).
- Reconnect: on a dropped socket the client resumes from the last seen sequence number, at most 5 attempts with 1, 2, 4, 8, 16 s
  delays; then exit `3`.
- Duplicate or out-of-order events (sequence not greater than the last seen) are dropped and counted; the count is printed to
  stderr at exit.

Acceptance tests (stub server):

1. Replay: stub sends events seq 1..5; `attach --from 3` prints events 3..5 only.
2. Drop after seq 4, reconnect: the second connection requests `from=4`; the output has each event exactly once.
3. Duplicate seq 4 sent twice: output has it once; stderr reports one duplicate.
4. Six failed reconnects give exit `3`.
5. Ctrl-C (simulated via a cancellation token in tests) gives exit `0` and no further requests.
6. `[M]` reset the cursor to 0 on reconnect: test 2 fails (events 1..4 reprinted).

Done when: tests pass; gates for `dirigent-cli`. Model: Sonnet. Wave 7.

## PI19 CLI help, man-style docs and README section (Haiku; S; wave 8; needs PI16, PI18)

Creates: `crates/dirigent-cli/README.md` (usage with the piped `git diff` example and the exit code table), `docs/cli.md`
(one page: exit codes, env vars, token file rules, what the CLI does not do: no pairing, no operator commands).
Modifies: `docs/ARCHITECTURE.md` (section 2 note: `dirigent` binary built from `dirigent-cli`; operator commands on the server
binary, D8), `docs/FEATURES.md` (row PLAT-04 status only: no behaviour change text beyond the status line).

Acceptance tests:

1. `dirigent --help`, `dirigent ask --help`, `dirigent attach --help` each exit `0` and list every flag from PI16 and PI18.
2. The exit code table in `docs/cli.md` matches `exit.rs` (a test parses the table and compares the numbers).
3. Every link in the new docs resolves (the repo link checker, `just docs-links`, verified in PI19).
4. `[M]` change an exit code in the docs table: test 2 fails.

Done when: tests pass; gates for `dirigent-cli`; link check passes. Model: Haiku. Wave 8.

## PI20 CLI and server release check: operator commands stay on the server (Haiku; S; wave 8; needs PI15, PI16)

Creates: `crates/dirigent-cli/tests/layering.rs`.
Modifies: none (the check is a test).

Behaviour: asserts the one-way graph of D8: `dirigent-cli`'s dependency tree (from `cargo metadata`, run by the test with the
locked lock file) does not include `dirigent-server` or `dirigent-store`, and the `dirigent-server` binary still defines
`healthcheck`, `token rotate` and `agents`.

Acceptance tests:

1. `cargo metadata --locked` for `dirigent-cli` lists no `dirigent-server` and no `dirigent-store` dependency.
2. `dirigent-server --help` lists `healthcheck`, `token`, `agents`.
3. `[M]` add `dirigent-server` as a dependency of `dirigent-cli`: test 1 fails.

Done when: tests pass; gates for `dirigent-cli` and `dirigent-server`. Model: Haiku. Wave 8.

## Part 4 notes

- The CLI never reimplements pairing (D10). If a user has no token, the CLI prints the message "create a token with
  `dirigent-server token rotate`" and exits `2`; this message is in PI15's `config.rs` (text verified in PI15).
- The NDJSON schema is the `ServerMessage` serialisation; a schema change in `ws.rs` breaks PI16 test 3 by design.
