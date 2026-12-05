#!/usr/bin/env bash
# Checks that a runtime image carries git >= 2.36 with a readable system config.
# Usage: scripts/git-image-check.sh <image>
# Exit 0 when the check passes, 1 otherwise, 2 on usage errors.
set -euo pipefail

readonly MIN_GIT="2.36"

if [ "$#" -ne 1 ] || [ -z "$1" ]; then
  echo "usage: $0 <image>" >&2
  exit 2
fi
image="$1"

# Version line, e.g. "git version 2.47.2".
if ! version_out="$(docker run --rm --entrypoint git "$image" --version)"; then
  echo "FAIL: git is not runnable in $image" >&2
  exit 1
fi
version="$(printf '%s\n' "$version_out" | sed -n 's/^git version \([0-9][0-9.]*\).*/\1/p' | head -n 1)"
if [ -z "$version" ]; then
  echo "FAIL: cannot parse git version from: $version_out" >&2
  exit 1
fi

# Lowest version wins under version sort; if it is not MIN_GIT, the image is too old.
lowest="$(printf '%s\n%s\n' "$MIN_GIT" "$version" | sort -V | head -n 1)"
if [ "$lowest" != "$MIN_GIT" ]; then
  echo "FAIL: git $version is older than $MIN_GIT" >&2
  exit 1
fi

if ! docker run --rm --entrypoint git "$image" config --system --list >/dev/null; then
  echo "FAIL: git config --system --list failed in $image" >&2
  exit 1
fi

# Image size in MiB (Size is the uncompressed size in bytes reported by the engine).
bytes="$(docker image inspect --format '{{.Size}}' "$image")"
mib=$(( bytes / 1048576 ))

echo "$version_out"
echo "image: $image size: ${mib} MiB"
exit 0
