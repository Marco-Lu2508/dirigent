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

# Build the browser UI into crates/dirigent-ui/dist (embedded by the server at compile time).
ui-build:
    cd crates/dirigent-ui && trunk build --release

# Run the server with the UI built in release mode.
run *ARGS: ui-build
    cargo run -p dirigent-server -- {{ARGS}}
