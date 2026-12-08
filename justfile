set shell := ["bash", "-euo", "pipefail", "-c"]

# Everything CI runs. Run before asking for review.
ci: fmt-check clippy test ui-build

fmt:
    cargo fmt --all

fmt-check:
    cargo fmt --all -- --check

clippy:
    cargo clippy --workspace --all-targets -- -D warnings
    cargo clippy -p dirigent-ui --target wasm32-unknown-unknown -- -D warnings

test:
    cargo test --workspace

# Regenerate THIRD_PARTY_LICENSES.html from the dependency graph (cargo-about, see about.toml).
licenses:
    cargo about generate about.hbs > THIRD_PARTY_LICENSES.html

# Build the browser UI into crates/dirigent-ui/dist (embedded by the server at compile time).
ui-build:
    cd crates/dirigent-ui && trunk build --release --cargo-profile wasm-release

# Run the server with the UI built in release mode.
run *ARGS: ui-build
    cargo run -p dirigent-server -- {{ARGS}}

# Build the release server and UI, then measure the P0 budgets. Extra flags go to dirigent-bench,
# e.g. `just bench --write-baseline`. Exits 1 on a budget failure or a regression above 10 %.
bench *ARGS: ui-build
    cargo build --release -p dirigent-server --bin dirigent
    cargo run --release -p dirigent-bench -- {{ARGS}}

# Real-Hermes contract suite (HM-H9): pinned Hermes and the fake LLM in a clean CI container. Refuses outside CI.
hermes-contract:
    scripts/hermes-contract/run.sh

# Manual gate G1, not part of `ci`: needs network and downloads several hundred MB. Installs into a throwaway
# data directory, or CATALOG_LIVE_DIR to keep it; extra flags go to `agents check`, e.g. `--level 3`.
# Install and check every catalog entry from the real network (manual gate G1)
catalog-live *ARGS:
    #!/usr/bin/env bash
    set -euo pipefail
    dir="${CATALOG_LIVE_DIR:-$(mktemp -d "${TMPDIR:-/tmp}/catalog-live.XXXXXX")}"
    echo "catalog-live: data directory $dir"
    cargo run -p dirigent-server -- agents --data-dir "$dir" check --install --all {{ARGS}}
