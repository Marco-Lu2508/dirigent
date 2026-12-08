# syntax=docker/dockerfile:1
# Multi-stage build of the Dirigent server with its browser UI embedded.
# Stage 1 compiles the UI (trunk) and both binaries with the pinned toolchain; stage 2 is the runtime image.

# Docker Hub tags Rust images by release; point releases can lag. The image only supplies rustup:
# rust-toolchain.toml pins the exact toolchain, installed below right after the sources are copied.
ARG RUST_VERSION=1.100
ARG TRUNK_VERSION=0.22.2

FROM rust:${RUST_VERSION}-trixie AS builder
ARG TRUNK_VERSION
# Set by BuildKit for each platform of a multi-arch build (amd64 or arm64).
ARG TARGETARCH
WORKDIR /src

# Install python3 so Trunk's post_build CSP loader hook (hooks/externalise-loader.py) can run in the builder image.
RUN apt-get update \
 && apt-get install -y --no-install-recommends python3 \
 && rm -rf /var/lib/apt/lists/*

# The pinned trunk binary (prebuilt release, verified against its published
# SHA-256, no compile step). The trunk asset is chosen by the target architecture.
RUN case "${TARGETARCH}" in \
      amd64) TRUNK_TRIPLE=x86_64-unknown-linux-gnu ;; \
      arm64) TRUNK_TRIPLE=aarch64-unknown-linux-gnu ;; \
      *) echo "unsupported TARGETARCH: '${TARGETARCH}' (expected amd64 or arm64)" >&2; exit 1 ;; \
    esac \
 && base="https://github.com/trunk-rs/trunk/releases/download/v${TRUNK_VERSION}" \
 && curl -fsSL "${base}/trunk-${TRUNK_TRIPLE}.tar.gz" -o /tmp/trunk.tar.gz \
 && curl -fsSL "${base}/trunk-${TRUNK_TRIPLE}.tar.gz.sha256" -o /tmp/trunk.sha256 \
 && echo "$(cut -d' ' -f1 /tmp/trunk.sha256)  /tmp/trunk.tar.gz" | sha256sum -c - \
 && tar -xz -C /usr/local/bin -f /tmp/trunk.tar.gz trunk \
 && rm -f /tmp/trunk.tar.gz /tmp/trunk.sha256 \
 && trunk --version

# Copy the sources, then build. `.dockerignore` keeps target/, dist/ and the git metadata out of the context.
COPY . .

# Install the toolchain pinned in rust-toolchain.toml (with its wasm32 target) instead of relying on the image's.
RUN rustup toolchain install && rustup show active-toolchain

# The UI build writes crates/dirigent-ui/dist, which rust-embed embeds into the server binary.
RUN cd crates/dirigent-ui && trunk build --release --cargo-profile wasm-release

# `sandbox` compiles the Docker Engine client (bollard) that runs agents in a container (ADR 0002); without it the
# server answers "no sandbox support" to every sandbox call.
RUN cargo build --release --locked -p dirigent-server --features dirigent-server/sandbox -p dirigent-fake-agent \
 && install -m 0755 target/release/dirigent /out-dirigent \
 && install -m 0755 target/release/dirigent-fake-agent /out-dirigent-fake-agent

FROM debian:trixie-slim AS runtime

# Minimal runtime: CA certificates for HTTPS calls made by agent processes, nothing else. The UI and the database
# are embedded or in /data.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates git \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --system --gid 10001 dirigent \
 && useradd --system --uid 10001 --gid dirigent --home-dir /data --shell /usr/sbin/nologin dirigent \
 && mkdir -p /data \
 && chown dirigent:dirigent /data

COPY --from=builder /out-dirigent /usr/local/bin/dirigent
COPY --from=builder /out-dirigent-fake-agent /usr/local/bin/dirigent-fake-agent
COPY --from=builder /src/templates /usr/local/share/dirigent/templates

ENV DIRIGENT_DATA_DIR=/data \
    DIRIGENT_LISTEN=0.0.0.0:3080 \
    DIRIGENT_TEMPLATES_DIR=/usr/local/share/dirigent/templates

VOLUME /data
EXPOSE 3080
USER 10001:10001
WORKDIR /data

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD ["dirigent", "healthcheck"]

ENTRYPOINT ["dirigent"]
