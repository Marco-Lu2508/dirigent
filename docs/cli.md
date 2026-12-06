# dirigent-cli reference

`dirigent-cli` is the command-line client for a running Dirigent server (PLAT-04). Usage, with examples, is in
[crates/dirigent-cli/README.md](../crates/dirigent-cli/README.md). This page is the reference: exit codes, environment
variables, token file rules and the limits of the client.

## Commands

| Command | Purpose |
|---|---|
| `ask -a AGENT [PROMPT]` | Send one prompt to one agent and print the reply. |
| `attach SESSION [--from SEQ]` | Replay a session's events, then follow them until idle or Ctrl-C. |
| `version` | Print the client version. |

Global flags, accepted before the command: `--url URL` and `--token-file PATH`.

## Exit codes

| Code | Name | Meaning |
|---|---|---|
| 0 | Completed | The turn completed, or the session went idle. |
| 1 | AgentError | The agent reported an error. |
| 2 | Usage | Bad arguments, missing configuration, an unusable token file, or a refused token. |
| 3 | Unreachable | The server could not be reached, or the event stream closed and reconnects ran out. |
| 4 | PermissionDenied | A permission request was denied (`ask --auto-deny`). |

These numbers are part of the contract (D9): scripts branch on them, so they are never renumbered. The table above is
checked against `crates/dirigent-cli/src/exit.rs` by a test.

## Environment variables

| Variable | Used for | Precedence |
|---|---|---|
| `DIRIGENT_URL` | Server base URL, for example `http://127.0.0.1:3080`. | `--url` wins over it. |
| `DIRIGENT_TOKEN` | Access token. | Wins over `--token-file`. |

Empty values are treated as unset. Only `http://` server URLs are supported by this build.

## Token file rules

The token is read from `--token-file PATH` when `DIRIGENT_TOKEN` is unset. The file is refused when:

- it cannot be opened or read (exit 2);
- its permission bits give any access to the group or to others, on Unix (exit 2): run `chmod 600` on it;
- it holds no token once one trailing newline (`\n` or `\r\n`) is removed (exit 2).

The token is never printed, never logged and never accepted as a command-line argument: `--token` is an unknown flag
and exits with code 2. Error messages name the file, never its content.

## What the client does not do

- No pairing. The browser pairs with the server; the client only uses a token that already exists.
- No operator commands. Token rotation, agent management and the other operator commands stay on the server binary,
  `dirigent-server` (D8). For example, create a token with `dirigent-server token rotate`.
- No agents of its own. It asks a running server; it does not start or install agents.
- No interactive permission prompt. `ask --auto-deny` is the only mode.
- No `https://` URLs in this build.
