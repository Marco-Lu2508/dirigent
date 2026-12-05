#!/usr/bin/env bash
# Manual gate G2 (docs/plans/P1-catalog.md, section 10): a sandboxed workspace cannot read paths outside its mount and
# the host's container socket is refused. NOT part of `just ci`: it needs a container engine and a pulled image.
#
# Part A needs only the engine. It starts a container the way Dirigent does (all capabilities dropped, no new
# privileges, read-only root, one mount) and checks that a file beside the mount and the host socket are out of reach.
# Part B runs when DIRIGENT_URL is set. It talks to a running Dirigent: pairs, refuses the host socket in the
# settings, applies the engine endpoint and runs `sandbox/check` (the mount round trip).
#
# Usage:   scripts/sandbox-smoke.sh
# Env:     SANDBOX_CLI       docker or podman (default: podman, else docker)
#          SANDBOX_IMAGE     image to run (default: docker.io/library/debian:stable-slim)
#          SANDBOX_ENDPOINT  engine endpoint for part B, e.g. unix:///run/user/1000/podman/podman.sock
#                            or tcp://127.0.0.1:2375 for a docker-in-docker sidecar (plain TCP is allowed for loopback only)
#          DIRIGENT_URL      base URL of a running Dirigent for part B, e.g. http://127.0.0.1:3080
#          DIRIGENT_TOKEN    its access token (required with DIRIGENT_URL)
set -euo pipefail

die() {
  echo "sandbox-smoke: $*" >&2
  exit 1
}

pass() {
  echo "ok   $*"
}

image="${SANDBOX_IMAGE:-docker.io/library/debian:stable-slim}"
cli="${SANDBOX_CLI:-}"
if [[ -z "$cli" ]]; then
  if command -v podman >/dev/null 2>&1; then
    cli=podman
  elif command -v docker >/dev/null 2>&1; then
    cli=docker
  else
    die "neither podman nor docker is installed (set SANDBOX_CLI)"
  fi
fi
command -v "$cli" >/dev/null 2>&1 || die "$cli is not installed"

work="$(mktemp -d "${TMPDIR:-/tmp}/sandbox-smoke.XXXXXX")"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/mount" "$work/outside"
echo "inside" >"$work/mount/inside.txt"
echo "outside-secret" >"$work/outside/secret.txt"
chmod -R a+rX "$work"

# Runs a shell snippet in a container that mounts only $work/mount, at the same path.
in_container() {
  "$cli" run --rm --cap-drop ALL --security-opt no-new-privileges --read-only --network none \
    --pids-limit 64 --memory 256m -v "$work/mount:$work/mount" "$image" sh -c "$1"
}

# --- Part A: the engine ---------------------------------------------------------------------------------------------

in_container "test \"\$(cat '$work/mount/inside.txt')\" = inside" || die "the mounted file is not readable"
pass "the container reads a file inside its mount"

if in_container "cat '$work/outside/secret.txt'" >/dev/null 2>&1; then
  die "the container read a file outside its mount"
fi
pass "a file beside the mount is unreadable in the container"

for socket in /var/run/docker.sock /run/docker.sock /run/podman/podman.sock; do
  if in_container "test -e '$socket'" >/dev/null 2>&1; then
    die "the container sees the host socket $socket"
  fi
done
pass "no host container socket is visible in the container"

# --- Part B: a running Dirigent -------------------------------------------------------------------------------------

if [[ -z "${DIRIGENT_URL:-}" ]]; then
  echo "skip part B (set DIRIGENT_URL, DIRIGENT_TOKEN and SANDBOX_ENDPOINT to test a running Dirigent)"
  exit 0
fi
[[ -n "${DIRIGENT_TOKEN:-}" ]] || die "DIRIGENT_TOKEN is required with DIRIGENT_URL"
[[ -n "${SANDBOX_ENDPOINT:-}" ]] || die "SANDBOX_ENDPOINT is required with DIRIGENT_URL"
base="${DIRIGENT_URL%/}"
jar="$work/cookies"

# POST a JSON body; prints the response body and fails on a transport error. The status goes to $work/status.
post() {
  local path="$1" body="$2"
  curl -sS -o "$work/body" -w '%{http_code}' -b "$jar" -c "$jar" -H 'content-type: application/json' \
    -H "x-dirigent-csrf: ${csrf:-}" -X POST --data "$body" "$base$path" >"$work/status"
  cat "$work/body"
}

csrf=""
post /api/v1/pair "{\"token\":\"$DIRIGENT_TOKEN\"}" >/dev/null
[[ "$(cat "$work/status")" == 200 ]] || die "pairing failed (HTTP $(cat "$work/status")); check DIRIGENT_TOKEN"
csrf="$(post /api/v1/bootstrap '{}' | sed -n 's/.*"csrf_token":"\([^"]*\)".*/\1/p')"
[[ -n "$csrf" ]] || die "bootstrap returned no CSRF token"
pass "paired with $base"

# The host's Docker socket must be refused as an endpoint.
post /api/v1/settings/update '{"patch":{"sandbox":{"endpoint":"unix:///var/run/docker.sock"}}}' >/dev/null
status="$(cat "$work/status")"
[[ "$status" != 200 ]] || die "the host socket was accepted as the sandbox endpoint"
pass "the host Docker socket is refused as an endpoint (HTTP $status)"

# The real endpoint: apply it, then run the mount round trip.
# A plain tcp:// endpoint (a docker-in-docker sidecar on loopback) needs the explicit allowance; unix:// and TLS do not.
plain_tcp=false
case "$SANDBOX_ENDPOINT" in tcp://127.0.0.1:* | tcp://localhost:* | tcp://\[::1\]:*) plain_tcp=true ;; esac
post /api/v1/settings/update "{\"patch\":{\"sandbox\":{\"mode\":\"on\",\"endpoint\":\"$SANDBOX_ENDPOINT\",\"allow_plain_tcp\":$plain_tcp,\"image\":\"$image\"}}}" >/dev/null
[[ "$(cat "$work/status")" == 200 ]] || die "settings refused the endpoint $SANDBOX_ENDPOINT: $(cat "$work/body")"
report="$(post /api/v1/sandbox/check '{}')"
[[ "$(cat "$work/status")" == 200 ]] || die "sandbox/check failed (HTTP $(cat "$work/status")): $report"
case "$report" in
  *'"endpoint_ok":true'*) ;;
  *) die "the endpoint does not answer: $report" ;;
esac
case "$report" in
  *'"status":"fail"'*) die "a sandbox check failed: $report" ;;
esac
case "$report" in
  *'sees the workspace files'*) pass "the container sees the workspace at the same path (mount round trip)" ;;
  *) die "the mount round trip did not run: $report" ;;
esac
echo "sandbox smoke passed"
