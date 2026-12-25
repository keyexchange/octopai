# OctopAI v1.1.1 — Multi-Stage Production Containerfile
# Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml)
# License: Apache-2.0
#
# Primary build (Podman — https://podman.io/docs/installation):
#   podman build --format docker -t octopai:1.1.1 -f Containerfile .
#   (`--format docker` preserves HEALTHCHECK metadata when building with Podman.)
#   On macOS Podman where Alpine musl DNS stalls on `npm install`, pass `--dns 8.8.8.8`
#   (or `make image CONTAINER_BUILD_FLAGS="--dns 8.8.8.8"`).
# Backup build (Docker — https://docs.docker.com/get-started/get-docker/):
#   docker build -t octopai:1.1.1 -f Containerfile .
#
# Base images are pinned as tag@digest (the multi-arch index digest), so a rebuild pulls
# the same image. To move to a newer one, change the tag, look up its digest, and replace
# both parts of the FROM line:
#   curl -s https://hub.docker.com/v2/repositories/library/<name>/tags/<tag>   # "digest" field
# Keep RUST_IMAGE in the Makefile on the same Rust image as stage 2, and the toolchain version in
# .github/workflows/ci.yml on the same Rust version.

# Stage 1: Build React 19 Studio UI
FROM docker.io/library/node:22.24.0-alpine3.24@sha256:c61d3350ca158f233d0089b94230c2225bbad04cf25d7c7b9f7dd1a113ff8a75 AS web-builder
WORKDIR /src/web
COPY web/package.json ./
RUN npm install --no-audit --no-fund
COPY web/ ./
RUN npm run build

# Stage 2: Build static-friendly Rust binaries (octopai-node & octopai-cli; needs Rust 1.89 or newer)
FROM docker.io/library/rust:1.100.1-alpine3.24@sha256:8dff9d92dbf2ec89a5f1dca2cc9f1e8fff245268023e8697a1c219c5c175f31d AS rust-builder
RUN apk add --no-cache musl-dev gcc g++ make pkgconf
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/ ./crates/
RUN cargo build --release --locked --bins

# Stage 3: Minimal non-root runtime image
FROM docker.io/library/alpine:3.24.4@sha256:f59abe656b692d901e184be3445e084786602108599d2a51d229c0f5a48c71bf AS runtime
RUN apk add --no-cache ca-certificates curl tzdata && \
    addgroup -S -g 10001 octopai && \
    adduser -S -u 10001 -G octopai -h /var/lib/octopai octopai && \
    mkdir -p /opt/octopai/web /opt/octopai/docs /opt/octopai/brand /etc/octopai /var/lib/octopai && \
    chown -R octopai:octopai /var/lib/octopai

COPY --from=rust-builder /src/target/release/octopai-node /usr/local/bin/octopai-node
COPY --from=rust-builder /src/target/release/octopai-cli /usr/local/bin/octopai-cli
COPY --from=web-builder /src/web/dist/ /opt/octopai/web/
COPY docs/site/ /opt/octopai/docs/
COPY assets/brand/ /opt/octopai/brand/
# Bundled TLS-enabled production config template. Pass `--config /etc/octopai/production.toml`
# (as deploy/kubernetes.yaml and deploy/octopai.service do) when mounting TLS certs; bare
# container runs and compose.yaml configure the node via OCTOPAI_* environment variables so
# local non-TLS runs do not fail looking for /etc/octopai/tls/tls.crt.
COPY config/production.toml /etc/octopai/production.toml

# Avoid baking policy knobs (rate limits, public registration) into ENV here so a mounted
# `--config` TOML file is not silently overridden; pass `-e OCTOPAI_*` at runtime to override.
ENV OCTOPAI_ENV=production \
    OCTOPAI_WEB_DIR=/opt/octopai/web \
    OCTOPAI_DOCS_DIR=/opt/octopai/docs \
    OCTOPAI_BRAND_DIR=/opt/octopai/brand \
    OCTOPAI_DATA_DIR=/var/lib/octopai \
    OCTOPAI_BIND=0.0.0.0:8080 \
    RUST_LOG=info,octopai=info

USER octopai:octopai
WORKDIR /var/lib/octopai
EXPOSE 8080
VOLUME ["/var/lib/octopai"]

HEALTHCHECK --interval=15s --timeout=3s --start-period=5s --retries=3 \
    CMD sh -c 'PORT="${OCTOPAI_BIND##*:}"; PORT="${PORT:-8080}"; if [ -n "${OCTOPAI_TLS_CERT:-}" ]; then curl --fail --silent --show-error --cacert "${OCTOPAI_TLS_CERT}" "https://127.0.0.1:${PORT}/healthz" >/dev/null || curl --fail --silent --show-error -k "https://127.0.0.1:${PORT}/healthz" >/dev/null; else curl --fail --silent --show-error "http://127.0.0.1:${PORT}/healthz" >/dev/null; fi' || exit 1

ENTRYPOINT ["/usr/local/bin/octopai-node"]
