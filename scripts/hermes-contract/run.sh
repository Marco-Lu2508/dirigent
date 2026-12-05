#!/usr/bin/env bash
# Runs the real-Hermes contract suite. Meant only for the hermes-contract CI job, inside its clean container.
# Refuses to run on a machine with a live Hermes: it requires CI=true and a throwaway HERMES_HOME it creates itself.
set -euo pipefail

if [[ "${CI:-}" != "true" ]]; then
    echo "run.sh: refusing to run outside CI (CI=true not set). The contract suite never touches a local Hermes." >&2
    exit 2
fi

# Pinned Hermes Agent release the driver targets (docs/plans/P1-hermes-interfaces.md, v0.23.3).
# PyPI's hermes-agent is a different release line (its newest is 0.19.0), and the real v0.23.3 carries version 0.0.0
# in its pyproject, so the install pins the upstream git commit HERMES_REF. HERMES_VERSION is only the label that
# `hermes --version` must print.
HERMES_VERSION="${HERMES_VERSION:-0.23.3}"
HERMES_REF="${HERMES_REF:-caafe5389ae585ef77387a962aee05b1bcf17029}"
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

# Throwaway home. Every variable Hermes reads is pointed here, never at the caller's home.
WORK="$(mktemp -d "${RUNNER_TEMP:-/tmp}/hermes-contract.XXXXXX")"
export HOME="$WORK/home"
export HERMES_HOME="$WORK/hermes-home"
export XDG_CONFIG_HOME="$WORK/xdg-config"
export XDG_DATA_HOME="$WORK/xdg-data"
export XDG_CACHE_HOME="$WORK/xdg-cache"
mkdir -p "$HOME" "$HERMES_HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME"

# Hermes starts its own gateway for a session and detaches it (`gateway run --idle-exit`), so it outlives the test
# binary and keeps writing into the throwaway home while `rm -rf` runs ("Directory not empty" fails the job). Stop every
# process whose executable or working directory is inside $WORK, politely first, and wait until they are gone.
stop_work_processes() {
    local pid target round signal proc found
    for round in 1 2 3; do
        found=0
        signal=TERM
        [[ $round -ge 2 ]] && signal=KILL
        for proc in /proc/[0-9]*; do
            pid="${proc#/proc/}"
            [[ "$pid" == "$$" ]] && continue
            target="$(readlink "$proc/exe" 2>/dev/null || true)"
            if [[ "$target" != "$WORK"/* ]]; then
                target="$(readlink "$proc/cwd" 2>/dev/null || true)"
            fi
            if [[ "$target" == "$WORK"/* ]]; then
                found=1
                kill -s "$signal" "$pid" 2>/dev/null || true
            fi
        done
        [[ $found -eq 0 ]] && return 0
        sleep 1
    done
}

FAKE_LLM_PID=""
cleanup() {
    if [[ -n "$FAKE_LLM_PID" ]]; then
        kill "$FAKE_LLM_PID" 2>/dev/null || true
        wait "$FAKE_LLM_PID" 2>/dev/null || true
    fi
    stop_work_processes
    rm -rf "$WORK"
}
trap cleanup EXIT

# Dummy key: the fake LLM does not check it, and no real provider is contacted.
export DIRIGENT_CONTRACT_KEY="contract-dummy-key"

# Install the pinned tag from a checkout and verify the commit behind it. A git+https install cannot work here:
# Hermes refuses to build wheels outside its own editable flow (setup.py), so the checkout is installed editable.
# The tag is cloned, and HEAD must equal HERMES_REF: that comparison is the supply-chain pin.
git clone --quiet --depth 1 --branch "v${HERMES_VERSION}" https://github.com/NousResearch/hermes-agent.git "$WORK/hermes-src"
HERMES_HEAD="$(git -C "$WORK/hermes-src" rev-parse HEAD)"
if [[ "$HERMES_HEAD" != "$HERMES_REF" ]]; then
    echo "run.sh: tag v${HERMES_VERSION} resolves to commit $HERMES_HEAD, expected HERMES_REF $HERMES_REF." >&2
    exit 1
fi

# Hermes needs Python 3.14 for its uv.lock (requires-python allows 3.11 to 3.14, the lock covers >= 3.14).
uv venv --quiet --python 3.14 "$WORK/venv"
# shellcheck disable=SC1091
source "$WORK/venv/bin/activate"

# browser-harness pins pillow 12.3.0, while Hermes pins Pillow 13.0.0 in its own [tool.uv] override-dependencies,
# which only applies to checkout installs. Passing the same override here keeps the resolution working.
printf '%s\n' 'Pillow==13.0.0' > "$WORK/overrides.txt"
uv pip install --quiet --override "$WORK/overrides.txt" -e "$WORK/hermes-src[acp]"

HERMES_BIN="$(command -v hermes)"
HERMES_VERSION_OUT="$("$HERMES_BIN" --version)"
echo "hermes: $HERMES_VERSION_OUT"
# Fail early if the installed build is not the pinned one: the release label and the commit prefix must both appear.
# `hermes --version` prints e.g. "Hermes Agent v0.23.3 (2026.9.24) · stable · local caafe5389ae5".
if [[ "$HERMES_VERSION_OUT" != *"Hermes Agent v${HERMES_VERSION} "* || "$HERMES_VERSION_OUT" != *"local ${HERMES_REF:0:12}"* ]]; then
    echo "run.sh: installed Hermes is not v${HERMES_VERSION} (commit ${HERMES_REF:0:12})." >&2
    echo "run.sh: expected: Hermes Agent v${HERMES_VERSION} ... local ${HERMES_REF:0:12}" >&2
    echo "run.sh: got:      $HERMES_VERSION_OUT" >&2
    exit 1
fi

# Fake LLM on loopback, serving the scripted replies from the committed script.
cargo build --quiet -p dirigent-fake-llm --manifest-path "$REPO_ROOT/Cargo.toml"
FAKE_LLM_BIN="$REPO_ROOT/target/debug/dirigent-fake-llm"
PORT_FILE="$WORK/fake-llm.port"
"$FAKE_LLM_BIN" --script "$REPO_ROOT/scripts/hermes-contract/fake-llm-script.json" \
    --addr 127.0.0.1:0 --port-file "$PORT_FILE" &
FAKE_LLM_PID=$!
for _ in $(seq 1 50); do
    [[ -s "$PORT_FILE" ]] && break
    sleep 0.1
done
FAKE_PORT="$(cat "$PORT_FILE")"

# Throwaway config.yaml: a custom OpenAI-compatible provider at the fake LLM, with the dummy key from the environment.
cat > "$HERMES_HOME/config.yaml" <<EOF
model:
  provider: dirigent-fake
  default: fake-a
providers:
  dirigent-fake:
    api: http://127.0.0.1:${FAKE_PORT}/v1
    key_env: DIRIGENT_CONTRACT_KEY
    models:
      fake-a: {}
      fake-b: {}
# Hermes' ACP toolset leaves clarify out; the contract test of the clarify question needs it.
platform_toolsets:
  acp: [hermes-acp, clarify]
EOF

# One synthetic memory entry in the throwaway home for the admin test: Hermes can edit and delete memory entries
# through its API, but not create them.
mkdir -p "$HERMES_HOME/memories"
printf '%s\n' 'contract-synthetic-memory entry' > "$HERMES_HOME/memories/MEMORY.md"

export DIRIGENT_HERMES_CONTRACT_BIN="$HERMES_BIN"
export DIRIGENT_HERMES_CONTRACT_HOME="$HERMES_HOME"
export DIRIGENT_HERMES_CONTRACT_CWD="$WORK/cwd"
mkdir -p "$DIRIGENT_HERMES_CONTRACT_CWD"

cd "$REPO_ROOT"
cargo test -p dirigent-fake-hermes --test hermes_contract -- --ignored --test-threads=1
