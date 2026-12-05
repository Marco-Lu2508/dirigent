#!/usr/bin/env bash
# Runs the remote Hermes suite (H10) against the SSH container pair. Meant only for the hermes-contract CI job.
# The Hermes container runs sshd and the fake LLM (scripts/hermes-contract/ssh/setup.sh is its entrypoint); this
# runner is the Dirigent client. The key pair is generated per run, and the host key is confirmed through the
# first-connection flow (ssh-keyscan once, then StrictHostKeyChecking=yes against that file, never accept-new).
# Everything is built in a scratch context under RUNNER_TEMP; nothing is written into the repository tree.
set -euo pipefail

if [[ "${CI:-}" != "true" ]]; then
    echo "run-ssh.sh: refusing to run outside CI (CI=true not set). The SSH suite never touches a local Hermes or sshd." >&2
    exit 2
fi

HERMES_VERSION="${HERMES_VERSION:-0.23.3}"
# Upstream commit installed by the Dockerfile (PyPI's hermes-agent is a different release line).
HERMES_REF="${HERMES_REF:-caafe5389ae585ef77387a962aee05b1bcf17029}"
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
PAIR_DIR="$REPO_ROOT/scripts/hermes-contract/ssh"
WORK="$(mktemp -d "${RUNNER_TEMP:-/tmp}/hermes-remote.XXXXXX")"
CTX="$WORK/context"
# The ControlMaster socket path (control dir + `/` + 40-char %C + `.` + 16 chars) must stay below the 108 bytes of a
# Unix socket address. RUNNER_TEMP paths on GitHub runners are too long for that, so the control dir is short.
CONTROL_DIR="$(mktemp -d /tmp/hr-ctl.XXXXXX)"
SUFFIX="$$"
NET="dirigent-remote-net-$SUFFIX"
CONTAINER="dirigent-remote-hermes-$SUFFIX"
IMAGE="dirigent-remote-hermes:$SUFFIX"

AGENT_PID=""
cleanup() {
    if [[ -n "$AGENT_PID" ]]; then kill "$AGENT_PID" 2>/dev/null || true; fi
    docker rm -f "$CONTAINER" >/dev/null 2>&1 || true
    docker network rm "$NET" >/dev/null 2>&1 || true
    docker image rm -f "$IMAGE" >/dev/null 2>&1 || true
    rm -rf "$WORK" "$CONTROL_DIR"
}
trap cleanup EXIT

# Per-run client key pair, kept only in the throwaway directory.
mkdir -p "$WORK/client" "$CTX"
chmod 700 "$WORK/client" "$CONTROL_DIR"
ssh-keygen -q -t ed25519 -N "" -C "dirigent-ci-$SUFFIX" -f "$WORK/client/id_ed25519"

# The driver's ssh options name no identity file: keys come from the user's SSH agent (or default key files). The
# per-run key goes into a private agent of this script, so no key of the runner is read and none is written. (OpenSSH
# takes `~/.ssh` from the passwd entry, not from $HOME, so a throwaway HOME would not be seen.)
eval "$(ssh-agent -s)" >/dev/null
AGENT_PID="$SSH_AGENT_PID"
ssh-add -q "$WORK/client/id_ed25519"

# Build context: the committed pair files, the fake LLM binary, and the per-run public key.
cp "$PAIR_DIR/Dockerfile" "$PAIR_DIR/sshd_config" "$PAIR_DIR/setup.sh" "$CTX/"
cp "$REPO_ROOT/scripts/hermes-contract/fake-llm-script.json" "$CTX/fake-llm-script.json"
cp "$WORK/client/id_ed25519.pub" "$CTX/authorized_keys"
cargo build --quiet -p dirigent-fake-llm --manifest-path "$REPO_ROOT/Cargo.toml"
cp "$REPO_ROOT/target/debug/dirigent-fake-llm" "$CTX/dirigent-fake-llm"

docker build --quiet --build-arg "HERMES_VERSION=$HERMES_VERSION" --build-arg "HERMES_REF=$HERMES_REF" -t "$IMAGE" "$CTX" >/dev/null
# Fail early if the image carries another Hermes build than the pinned one (the Dockerfile checks too).
IMAGE_VERSION_OUT="$(docker run --rm --entrypoint hermes "$IMAGE" --version)"
echo "hermes (image): $IMAGE_VERSION_OUT"
if [[ "$IMAGE_VERSION_OUT" != *"Hermes Agent v${HERMES_VERSION} "* || "$IMAGE_VERSION_OUT" != *"local ${HERMES_REF:0:12}"* ]]; then
    echo "run-ssh.sh: image Hermes is not v${HERMES_VERSION} (commit ${HERMES_REF:0:12}); got: $IMAGE_VERSION_OUT" >&2
    exit 1
fi
docker network create "$NET" >/dev/null
docker run -d --name "$CONTAINER" --network "$NET" \
    -e DIRIGENT_CONTRACT_KEY="contract-dummy-key" "$IMAGE" >/dev/null

# Wait until sshd accepts TCP on port 22 (the SSH destination is the container's address, found below).
for _ in $(seq 1 60); do
    if docker exec "$CONTAINER" sh -c 'bash -c "</dev/tcp/127.0.0.1/22"' 2>/dev/null; then break; fi
    sleep 1
done

# The runner is the Docker host, not a container on the pair's network, so the container name does not resolve here:
# the SSH destination is the container's address on that network (reachable from a Linux host).
CONTAINER_IP="$(docker inspect -f '{{(index .NetworkSettings.Networks "'"$NET"'").IPAddress}}' "$CONTAINER")"
if [[ -z "$CONTAINER_IP" ]]; then
    echo "run-ssh.sh: the Hermes container has no address on $NET" >&2
    exit 1
fi

# First-connection flow: scan the host key once into a Dirigent-managed known_hosts. Every later connection checks it
# with StrictHostKeyChecking=yes, so a changed host key is refused.
KNOWN_HOSTS="$WORK/known_hosts"
ssh-keyscan -t ed25519 -p 22 "$CONTAINER_IP" >"$KNOWN_HOSTS" 2>/dev/null
if [[ ! -s "$KNOWN_HOSTS" ]]; then
    echo "run-ssh.sh: sshd in the container did not present a host key" >&2
    exit 1
fi

# sshd only accepts the dirigent user (AllowUsers in sshd_config).
export DIRIGENT_REMOTE_DESTINATION="dirigent@$CONTAINER_IP"
# The gateway port is not configured: Hermes picks it when it starts the gateway, and the tunnel test reads it from
# `hermes gateway attach --json --start` (`url`).
export DIRIGENT_REMOTE_HERMES="hermes"
export DIRIGENT_REMOTE_HOME="/home/dirigent/hermes-home"
export DIRIGENT_REMOTE_CWD="/home/dirigent/cwd"
export DIRIGENT_REMOTE_KNOWN_HOSTS="$KNOWN_HOSTS"
export DIRIGENT_REMOTE_CONTROL_DIR="$CONTROL_DIR"
export DIRIGENT_REMOTE_KEY="$WORK/client/id_ed25519"
export DIRIGENT_HERMES_CONTRACT_BIN="hermes"

cd "$REPO_ROOT"
cargo test -p dirigent-fake-hermes --test hermes_remote -- --ignored --test-threads=1
