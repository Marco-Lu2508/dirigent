# dirigent-cli

`dirigent-cli` is the command-line client for a running Dirigent server. It asks one agent a prompt, or attaches to a
session and follows its events, so scripts and CI can use an agent without the browser. The binary is named
`dirigent-cli` because the server binary owns the name `dirigent`.

The full reference (exit codes, environment variables, token file rules, what the client does not do) is in
[docs/cli.md](../../docs/cli.md).

## Configure

The client needs a server URL and an access token:

```sh
export DIRIGENT_URL=http://127.0.0.1:3080
export DIRIGENT_TOKEN="$(cat ~/.config/dirigent/token)"
```

Or keep the token in a file with mode 0600 and pass its path:

```sh
dirigent-cli --url http://127.0.0.1:3080 --token-file ~/.config/dirigent/token ask -a codex "hello"
```

The token is never a command-line argument: `--token` is rejected by the parser.

## Ask

`ask` sends one prompt to one agent and prints the assistant text on stdout. Progress goes to stderr.

Pipe a diff into a review:

```sh
git diff | dirigent-cli ask -a codex "review this"
```

Without a prompt argument, or with `-`, the prompt is read from stdin. Piped text is appended after the argument when
both are given. Stdin is limited to 1 MiB.

```sh
git diff | dirigent-cli ask -a codex -
```

Other flags:

- `--session SESSION` continues an existing session; a new one is started when it is omitted.
- `--model MODEL` sets the model of a new session.
- `--json` prints one NDJSON line per event of the turn instead of the assistant text.
- `--auto-deny` denies permission requests. It is the only mode: there is no interactive prompt, so a request that is
  denied ends the command with exit code 4.

## Attach

`attach` replays a session's events, then follows them live until the session is idle or Ctrl-C.

```sh
dirigent-cli attach SESSION_ID --from 1 --json
```

- `--from SEQ` prints event `SEQ` first; earlier events are not replayed.
- `--json` prints NDJSON lines instead of the assistant text.

A dropped connection is resumed from the last printed event, at most five times; after that the command exits with
code 3.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | The turn completed, or the session went idle. |
| 1 | The agent reported an error. |
| 2 | Bad arguments, missing configuration, or an unusable token file. |
| 3 | The server could not be reached, or the event stream closed for good. |
| 4 | A permission request was denied (`ask --auto-deny`). |

The numbers are stable: scripts depend on them.

## Version

```sh
dirigent-cli version
```

Prints the program name and the version, then exits 0.

## Exit codes

| Code | Name | Meaning |
|---|---|---|
| 0 | Completed | The turn completed, or the session went idle. |
| 1 | AgentError | The agent reported an error. |
| 2 | Usage | Bad arguments, missing configuration, an unusable token file, or a refused token. |
| 3 | Unreachable | The server could not be reached, or the event stream closed for good. |
| 4 | PermissionDenied | A permission request was denied (`ask --auto-deny`). |

The reference with the environment variables and token file rules is in [docs/cli.md](../../docs/cli.md).
