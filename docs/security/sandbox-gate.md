# Sandbox gate for computer use

Computer use runs only inside the Docker sandbox container, never on a host install. The check is one function in
`crates/dirigent-desktop/src/sandbox.rs`. The feature is described in [computer use](../features/computer-use.md).

## What the gate requires

`is_sandboxed` returns true only when both hold:

1. The environment variable `DIRIGENT_SANDBOX` is set to exactly `1`. Any other value, including `true`, `yes` or an
   empty string, fails.
2. The file `/.dockerenv` exists. Docker creates this marker in every container it starts.

Both lookups are injected into the function, so the decision is pure and tested without touching the real environment
(`crates/dirigent-desktop/tests/gate.rs`).

`Gate::check` runs this first, then the settings. A sandboxed process with `desktop.enabled` set to `false` answers
`disabled`. A process that fails the sandbox check answers `not_sandboxed` whatever the settings say.

## Why a host never passes

A host install does not have `/.dockerenv`, and the variable is not set by the server itself. Both conditions must
hold, so a host fails the first condition whatever the operator writes into the settings. The settings cannot override
the gate: `Gate::check` checks the sandbox before it reads `enabled`.

## What the gate does not prove

The gate checks two signals that an operator can set. A process that creates an empty `/.dockerenv` and exports
`DIRIGENT_SANDBOX=1` passes it, on a host or in a container. The gate prevents accidental start on a host. It is not an
isolation boundary. The isolation is the container itself: the desktop runs as a child of the server inside a container
whose network, file system and user are chosen by the operator.

Other container runtimes do not create `/.dockerenv`, so the gate refuses there even when the process is sandboxed. That
is a known limit, not a bug to fix by loosening the check.

## Exposure

The desktop routes add no authentication. They sit behind the server's session cookie and CSRF check, so they are
network-exposed exactly as far as the server is. Do not publish the server's port without its access token.

## What is verified

- The gate's decision is tested with injected lookups: the variable must be exactly `1`, the marker must exist, and
  both are needed.
- The start order (sandbox, then the setting) is tested in the same gate test file.

## What is not verified

- The gate has not been run inside a real Docker container in this tree. The repository `Dockerfile` sets no
  `DIRIGENT_SANDBOX` and installs no `Xvfb`, so no image built from it passes the gate.
- The threat model above is written from the code, not from a penetration test.
