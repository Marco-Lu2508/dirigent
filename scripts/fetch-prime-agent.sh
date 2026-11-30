#!/usr/bin/env bash
# Downloads a prime-agent release tarball from the installer's channel, verifies its SHA-256 against the
# channel's SHA256SUMS, extracts it and prints the path of the binary.
#
# Usage: scripts/fetch-prime-agent.sh <version>
# Env:   PRIME_AGENT_DOWNLOAD_BASE_URL  channel base URL (file:// works for local tests)
#        DIRIGENT_CACHE                 cache root (default: $HOME/.cache/dirigent)
#
# This script never runs install.sh: install.sh stops running daemons and edits ~/.local/bin.
set -euo pipefail

readonly DEFAULT_BASE_URL="https://pub-728493de92a943e2a9b2d17b4719f318.r2.dev"

die() {
  echo "fetch-prime-agent: $*" >&2
  exit 1
}

if [[ $# -ne 1 ]]; then
  die "usage: $0 <version>"
fi
version="$1"
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  die "invalid version '$version' (expected X.Y.Z)"
fi

case "$(uname -s):$(uname -m)" in
  Linux:x86_64) platform=linux-x64 ;;
  Linux:aarch64) platform=linux-arm64 ;;
  Darwin:arm64) platform=darwin-arm64 ;;
  Darwin:x86_64) platform=darwin-x64 ;;
  *) die "no prime-agent build for $(uname -s) $(uname -m)" ;;
esac

base="${PRIME_AGENT_DOWNLOAD_BASE_URL:-$DEFAULT_BASE_URL}"
base="${base%/}"
cache_root="${DIRIGENT_CACHE:-$HOME/.cache/dirigent}"
dest="${cache_root}/prime-agent/${version}"
tarball="prime-agent-${version}-${platform}.tar.gz"
binary="${dest}/prime-agent"

if command -v sha256sum >/dev/null 2>&1; then
  sha256() { sha256sum "$1" | awk '{print $1}'; }
elif command -v shasum >/dev/null 2>&1; then
  sha256() { shasum -a 256 "$1" | awk '{print $1}'; }
else
  die "need sha256sum or shasum"
fi

work="$(mktemp -d "${TMPDIR:-/tmp}/fetch-prime-agent.XXXXXX")"
trap 'rm -rf "$work"' EXIT

curl -fsSL --retry 3 -o "${work}/SHA256SUMS" "${base}/releases/v${version}/SHA256SUMS" \
  || die "could not download SHA256SUMS for ${version}"
curl -fsSL --retry 3 -o "${work}/${tarball}" "${base}/releases/v${version}/${tarball}" \
  || die "could not download ${tarball}"

expected="$(awk -v f="$tarball" '$2 == f || $2 == "*"f { print $1; exit }' "${work}/SHA256SUMS")"
if [[ -z "$expected" ]]; then
  die "no checksum for ${tarball} in SHA256SUMS"
fi
actual="$(sha256 "${work}/${tarball}")"
if [[ "$actual" != "$expected" ]]; then
  die "checksum mismatch for ${tarball}: expected ${expected}, got ${actual}"
fi

mkdir -p "$dest"
tar -xzf "${work}/${tarball}" -C "$dest" || die "could not extract ${tarball}"
if [[ ! -x "$binary" ]]; then
  # Tarballs may nest the binary in a folder; find it and link it to the expected path.
  found="$(find "$dest" -type f -name prime-agent -perm -u+x | head -n 1)"
  [[ -n "$found" ]] || die "prime-agent binary not found in ${tarball}"
  [[ "$found" == "$binary" ]] || ln -sf "$found" "$binary"
fi

echo "$binary"
