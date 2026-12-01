# Prime Agent

Dirigent drives Prime Agent through its daemon protocol. One daemon serves every session of its entry, so the
sessions share one process and one socket.

## Entries

The native entry is built in. Without an agents file, Dirigent lists it as "Prime Agent (native)" with id `prime`,
started with `prime-agent` when no daemon answers its socket. The ACP entry "Prime Agent (ACP)" (`prime-acp`) stays
available for agents that speak ACP.

To change the native entry, put a `protocol = "prime"` entry in the agents file:

```toml
[[agent]]
id = "prime"
name = "Prime Agent (native)"
protocol = "prime"
command = "prime-agent"

[agent.prime]
socket = "/run/user/1000/prime-agent/daemon.sock"  # optional; default: <data_dir>/prime/daemon.sock
spawn = "if_absent"                                 # or "never": use only a daemon you run yourself
telemetry = "off"                                   # or "inherit" (the default)
```

`spawn = "never"` means Dirigent never starts a daemon; a session fails when no daemon answers. Use it when a daemon
runs in another container or under a service manager.

## Install

Install `prime-agent` so that it is on `PATH` for the Dirigent process. Dirigent lists the entry as available when the
command resolves to an executable file. Without it, the entry is listed as unavailable and its sessions cannot start.

## Login

Prime needs a one-time login before its first session. Run the login as the same user that runs Dirigent, because
the credentials are read from the agent directory (`PRIME_AGENT_CODING_AGENT_DIR`). Check `prime-agent --help` for the
login command of your version. Dirigent never stores the credentials itself.

## Socket shared with the TUI

Prime's own socket is `PRIME_AGENT_DAEMON_SOCKET` when set, otherwise `${TMPDIR:-/tmp}/prime-agent-<uid>/daemon.sock`.
Set the same path in the agents file (`prime.socket`) and in the TUI's environment to make both use one daemon. A
socket is a local endpoint: give it the permissions of your own user only.

## Docker

Inside a container, the socket must be reachable from Dirigent's container. Either mount the socket directory into
both containers, or run the daemon on the host and use `spawn = "never"` with the mounted socket path. The agent
directory must be writable by the daemon's user.

## Troubleshooting

- Entry shown as unavailable: `prime-agent` is not on the `PATH` of the Dirigent process. Check the service
  environment, not your shell.
- "daemon sent no hello" or a session that never starts: the daemon log is
  `<data_dir>/logs/prime-daemon.log`. Look there before changing the configuration.
- A stale socket after a crash: a new daemon on the same socket replaces it. Sessions keep running after the
  supervisor is killed; re-attach from Dirigent.
- Telemetry: set `telemetry = "off"` to ask the workers not to send telemetry (`DO_NOT_TRACK=1`,
  `PRIME_AGENT_TELEMETRY=0`).

## Real-binary tests

The suites in `crates/dirigent-drivers/tests/prime_real.rs` and `prime_real_kernel.rs` run against a real binary
named by `DIRIGENT_PRIME_BIN`. They are `#[ignore]`d and skip without that variable. The kernel suite also needs
`DIRIGENT_PRIME_KERNEL=1` and the kernel venv (`prime-agent --prime-agent-bootstrap`, one-time network). The nightly
workflow `.github/workflows/nightly-prime.yml` fetches a pinned version with `scripts/fetch-prime-agent.sh`, which
checks the SHA-256 before extracting. The workflow never runs `install.sh`.
