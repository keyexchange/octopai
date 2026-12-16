# OctopAI v1.0.1 — Multi-Stage Production Containerfile
# Author: Prof Ash (ash@keyexchange.org)
# License: Apache-2.0

# Stage 1: Build React 19 Studio UI
FROM docker.io/library/node:22-alpine AS web-builder
WORKDIR /src/web
COPY web/package.json ./
RUN npm install --no-audit --no-fund
COPY web/ ./
RUN npm run build

# Stage 2: Build static-friendly Rust binaries (octopai-node & octopai-cli)
FROM docker.io/library/rust:alpine AS rust-builder
RUN apk add --no-cache musl-dev gcc g++ make pkgconf
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/ ./crates/
RUN cargo build --release --locked --bins

# Stage 3: Minimal non-root runtime image
FROM docker.io/library/alpine:3.21 AS runtime
RUN apk add --no-cache ca-certificates tzdata && \
    addgroup -S -g 10001 octopai && \
    adduser -S -u 10001 -G octopai -h /var/lib/octopai octopai && \
    mkdir -p /opt/octopai/web /opt/octopai/docs /opt/octopai/brand /etc/octopai /var/lib/octopai && \
    chown -R octopai:octopai /var/lib/octopai

COPY --from=rust-builder /src/target/release/octopai-node /usr/local/bin/octopai-node
COPY --from=rust-builder /src/target/release/octopai-cli /usr/local/bin/octopai-cli
COPY --from=web-builder /src/web/dist/ /opt/octopai/web/
COPY docs/site/ /opt/octopai/docs/
COPY assets/brand/ /opt/octopai/brand/
COPY config/production.toml /etc/octopai/production.toml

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
    CMD sh -c 'PORT="${OCTOPAI_BIND##*:}"; PORT="${PORT:-8080}"; if [ -n "${OCTOPAI_TLS_CERT:-}" ]; then wget -qO- --no-check-certificate "https://127.0.0.1:${PORT}/healthz" >/dev/null; else wget -qO- "http://127.0.0.1:${PORT}/healthz" >/dev/null; fi' || exit 1

ENTRYPOINT ["/usr/local/bin/octopai-node"]
