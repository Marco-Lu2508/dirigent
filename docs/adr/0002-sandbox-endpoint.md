# ADR 0002: Sandbox containers through the Docker Engine API with bollard

Status: accepted (2026-11-30)

## Context

AGT-07 allows an optional sandbox container per workspace. The P1 catalog plan left open whether Dirigent drives a
docker-compatible CLI or talks to the container engine's API directly. The architecture rules out mounting the host's
Docker socket into Dirigent.

## Decision

- Dirigent talks to a **configured container endpoint** through the Docker Engine API using the `bollard` crate (Rust,
  async). Supported endpoints: a rootless Podman or Docker socket path, or a remote engine over TCP with TLS client
  certificates. Podman serves the same API, so one client covers both.
- The well-known host socket paths (`/var/run/docker.sock`, `/run/docker.sock`) are refused unless the operator sets an
  explicit, documented override, and the UI shows a warning while that override is active.
- One container per workspace, the workspace mounted at the same path, resource limits from settings, no privileged
  mode, no host network, no extra mounts beyond the workspace and the agent's install prefix.

## Consequences

No dependency on a CLI binary inside the Dirigent image, typed errors instead of parsing CLI output, and the same code for
Docker and Podman. `bollard` is a sizeable dependency; it is compiled only with the `sandbox` cargo feature, enabled in
release builds.
