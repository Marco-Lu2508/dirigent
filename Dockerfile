# syntax=docker/dockerfile:1
# Multi-stage build of the Dirigent server with its browser UI embedded.
# Stage 1 compiles the UI (trunk) and both binaries with the pinned toolchain; stage 2 is the runtime image.

ARG RUST_VERSION=1.100.1
ARG TRUNK_VERSION=0.22.2

FROM rust:${RUST_VERSION}-trixie AS builder
ARG TRUNK_VERSION
WORKDIR /src

# WebAssembly target for the UI and the pinned trunk binary (prebuilt release, no compile step).
RUN rustup target add wasm32-unknown-unknown \
 && curl -fsSL "https://github.com/trunk-rs/trunk/releases/download/v${TRUNK_VERSION}/trunk-x86_64-unknown-linux-gnu.tar.gz" \
    | tar -xz -C /usr/local/bin trunk \
 && trunk --version

# Copy the sources, then build. `.dockerignore` keeps target/, dist/ and the git metadata out of the context.
COPY . .

# The UI build writes crates/dirigent-ui/dist, which rust-embed embeds into the server binary.
RUN cd crates/dirigent-ui && trunk build --release

RUN cargo build --release --locked -p dirigent-server -p dirigent-fake-agent \
 && install -m 0755 target/release/dirigent /out-dirigent \
 && install -m 0755 target/release/dirigent-fake-agent /out-dirigent-fake-agent

FROM debian:trixie-slim AS runtime

# Minimal runtime: CA certificates for HTTPS calls made by agent processes, nothing else. The UI and the database
# are embedded or in /data.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --system --gid 10001 dirigent \
 && useradd --system --uid 10001 --gid dirigent --home-dir /data --shell /usr/sbin/nologin dirigent \
 && mkdir -p /data \
 && chown dirigent:dirigent /data

COPY --from=builder /out-dirigent /usr/local/bin/dirigent
COPY --from=builder /out-dirigent-fake-agent /usr/local/bin/dirigent-fake-agent

ENV DIRIGENT_DATA_DIR=/data \
    DIRIGENT_LISTEN=0.0.0.0:3080

VOLUME /data
EXPOSE 3080
USER 10001:10001
WORKDIR /data

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD ["dirigent", "healthcheck"]

ENTRYPOINT ["dirigent"]
