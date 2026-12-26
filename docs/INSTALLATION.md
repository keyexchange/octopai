# Installation & Operations Guide

**Authors:** [Ash Mozano](https://github.com/amozano) and [Lars Mæhlum](https://github.com/maehluml) · **Version:** `2.0.0` · **License:** [Apache-2.0](../LICENSE)

> **TL;DR**
> - **Fastest local start:** Build `web/` with [npm](https://docs.npmjs.com/downloading-and-installing-node-js-and-npm) (`npm --prefix web install --no-audit --no-fund && npm --prefix web run build`), build `octopai-node` with `cargo build --release --workspace`, and run `./target/release/octopai-node --config config/local_mesh.toml`.
> - **Production must-haves:** Set a 32-byte `OCTOPAI_MASTER_KEY`, enable TLS 1.3 / 1.2 (`OCTOPAI_TLS_CERT` and `OCTOPAI_TLS_KEY`), use a persistent volume for [SQLite](https://www.sqlite.org/download.html) WAL, and complete first-run admin setup immediately. Note that `OCTOPAI_ENV=production` unconditionally enforces `Secure` `__Host-` cookies and HSTS.
> - **Zero mandatory dependencies:** External LLMs are optional HTTP adapters; peer nodes support registry and status probing; [Qdrant](https://qdrant.tech/documentation/guides/installation/) and [Zenoh](https://zenoh.io/docs/getting-started/installation/) REST are registration-only in `v2.0.0` (live sync/forwarding planned).

---

## 1. Choose a Deployment Path

```mermaid
flowchart LR
  START["Deploy OctopAI v2.0.0"] --> A["Local Dev: Cargo + Node"]
  START --> B["Single Host: Binary + systemd"]
  START --> C["Containers: Podman / Docker + Compose"]
  START --> D["Cluster: Kubernetes StatefulSet"]
  B --> TLS["TLS 1.3 / 1.2 + OCTOPAI_MASTER_KEY + Persistent SQLite WAL"]
  C --> TLS
  D --> TLS
```

| Requirement | Local / Evaluation | Production Node |
|---|---|---|
| CPU / RAM | 2 vCPU, 1 GB RAM (no GPU required) | 4+ vCPU, 2–4 GB RAM (size separately for any local LLM) |
| Disk | 500 MB free | SSD/NVMe with durable `fsync` for SQLite WAL |
| Rust (source build) | [Rust / `rustup`](https://rustup.rs/) `1.89+` (`cargo`, `rustc`) | Same (or use prebuilt `Containerfile`) |
| Node.js (UI build) | [Node.js](https://nodejs.org/en/download) `20.19+` or `22.12+` and [npm](https://docs.npmjs.com/downloading-and-installing-node-js-and-npm) | Build-time only; not needed at runtime |
| Network | Loopback `127.0.0.1:8080` | HTTPS `8443` (TLS 1.3 / 1.2) or trusted reverse proxy |

### Prerequisites & External Tools

| Tool / Runtime | Role | Required? | Official Download / Install |
|---|---|---|---|
| Podman | Primary container engine | For container builds/runs | https://podman.io/docs/installation |
| Podman Compose | Primary Compose runner | For multi-node Compose | https://github.com/containers/podman-compose#installation |
| Docker | Backup/fallback container engine | Optional fallback | https://docs.docker.com/get-started/get-docker/ |
| Docker Compose | Backup/fallback Compose runner | Optional fallback | https://docs.docker.com/compose/install/ |
| Rust / `rustup` | Workspace compiler toolchain (`1.89+`) | For source builds | https://rustup.rs/ |
| Node.js | Studio UI build runtime (`20.19+` or `22.12+`) | For source builds | https://nodejs.org/en/download |
| npm | Studio UI package manager | For source builds | https://docs.npmjs.com/downloading-and-installing-node-js-and-npm |
| Git | Version control | For cloning source | https://git-scm.com/downloads |
| Jujutsu (`jj`) | Maintainer VCS (`main` branch workflow) | Optional (maintainers) | https://jj-vcs.github.io/jj/latest/install-and-setup/ |
| GNU Make | Convenience targets (`Makefile`) | Optional | https://www.gnu.org/software/make/ |
| OpenSSL | Master key & local TLS cert generation | Recommended | https://openssl-library.org/source/ |
| curl | HTTP/HTTPS probing & API snippets | Recommended | https://curl.se/download.html |
| SQLite | Online WAL `.backup` CLI (embedded via `rusqlite` at runtime) | For CLI backups | https://www.sqlite.org/download.html |
| Python 3 | JSON parsing in shell snippets | Optional | https://www.python.org/downloads/ |
| Kubernetes / `kubectl` | Cluster orchestration (`deploy/kubernetes.yaml`) | Optional | https://kubernetes.io/docs/tasks/tools/ |
| Prometheus | Scraping `GET /metrics` | Optional | https://prometheus.io/download/ |
| systemd | Linux service manager (`deploy/octopai.service`) | Optional | https://systemd.io/ |
| Caddy | Reverse proxy / automatic TLS | Optional | https://caddyserver.com/download |
| Nginx | Reverse proxy / TLS termination | Optional | https://nginx.org/en/download.html |
| Envoy | Reverse proxy / edge routing | Optional | https://www.envoyproxy.io/docs/envoy/latest/start/install |
| Let's Encrypt | Automated ACME TLS certificates | Optional | https://letsencrypt.org/getting-started/ |
| WABT (`wat2wasm`) | Assemble `.wat` text to `.wasm` actors | Optional | https://github.com/WebAssembly/wabt/releases |
| `cargo-llvm-cov` | Rust workspace code coverage | Optional | https://github.com/taiki-e/cargo-llvm-cov#installation |
| Ollama | Local `openai_compat` LLM server | Optional adapter | https://ollama.com/download |
| `llama.cpp` | Local GGUF LLM server | Optional adapter | https://github.com/ggml-org/llama.cpp |
| `BitNet.cpp` | Local 1.58-bit ternary LLM server | Optional adapter | https://github.com/microsoft/BitNet |
| `mistral.rs` | Local high-throughput Rust LLM server | Optional adapter | https://github.com/EricLBuehler/mistral.rs |
| vLLM | GPU cluster LLM server | Optional adapter | https://docs.vllm.ai/en/latest/getting_started/installation/ |
| LM Studio | Desktop `openai_compat` LLM server | Optional adapter | https://lmstudio.ai/download |
| Qdrant | Vector DB (registration-only in `v2.0.0`) | Optional adapter | https://qdrant.tech/documentation/guides/installation/ |
| Zenoh | Pub/sub mesh (REST registration-only in `v2.0.0`) | Optional / planned | https://zenoh.io/docs/getting-started/installation/ |
| NATS | External messaging broker (planned transport) | Planned (`v2.2.x`) | https://docs.nats.io/running-a-nats-service/introduction/installation |
| Apache Iggy | Rust-native message streaming (planned transport) | Planned (`v2.2.x`) | https://iggy.rs/ |
| Substrate | External parachain anchor target (export built-in) | Planned relayer (`v2.3.x`) | https://docs.polkadot.com/develop/parachains/install-polkadot-sdk/ |
| Firecracker | Linux KVM microVM host isolation | Optional host / planned | https://firecracker-microvm.github.io/ |
| `wasmi` | Embedded WebAssembly interpreter (bundled crate) | Bundled | https://github.com/wasmi-labs/wasmi |

---

## 2. Build from Source (Rust + Node)

```bash
git clone https://github.com/keyexchange/octopai.git
cd octopai

# 1. Build the React 19 Studio static bundle (outputs web/dist/)
# web/package-lock.json is intentionally gitignored; web/package.json pins exact
# versions (you may run `npm ci` if you generate a public lockfile).
npm --prefix web install --no-audit --no-fund
npm --prefix web run build

# 2. Build octopai-node and octopai-cli
cargo build --release --workspace

# 3. Verify binaries
./target/release/octopai-node --version
./target/release/octopai-cli --version

# 4. Run locally on 127.0.0.1:8080
./target/release/octopai-node --config config/local_mesh.toml
```

### `octopai-node` CLI Flags

CLI flags are applied **after** TOML and `OCTOPAI_*` environment overrides (`Code defaults < TOML file < OCTOPAI_* env < CLI flags`):

| Flag | Env Equivalent | Purpose |
|---|---|---|
| `--config <path>` | `OCTOPAI_CONFIG` | Path to a TOML configuration file |
| `--bind <addr:port>` | `OCTOPAI_BIND` | Override listen socket address (for example `127.0.0.1:8443`) |
| `--node-id <id>` | `OCTOPAI_NODE_ID` | Override node identifier |
| `--data-dir <dir>` | `OCTOPAI_DATA_DIR` | Override SQLite WAL data directory |
| `--tls-cert <path>` | `OCTOPAI_TLS_CERT` | Override PEM TLS certificate chain path |
| `--tls-key <path>` | `OCTOPAI_TLS_KEY` | Override PEM TLS private key path |
| `--version` / `--help` | — | Print binary version or usage help |

### Single-Binary + Static Bundle Layout

To copy a built release to a server without Rust or Node.js installed, place the binaries in `/usr/local/bin`, configuration in `/etc/octopai`, static assets in `/opt/octopai`, and SQLite state in `/var/lib/octopai` (matching `config/production.toml` and `deploy/octopai.service`):

```bash
sudo mkdir -p /usr/local/bin /etc/octopai /opt/octopai/web /opt/octopai/docs /opt/octopai/brand /var/lib/octopai
sudo cp target/release/octopai-node target/release/octopai-cli /usr/local/bin/
sudo cp -a web/dist/. /opt/octopai/web/
sudo cp -a docs/site/. /opt/octopai/docs/
sudo cp -a assets/brand/. /opt/octopai/brand/
sudo cp config/production.toml /etc/octopai/production.toml
```

At runtime, `octopai-node` serves:
- `/` and `/*` → `web/dist/` (SPA fallback to `index.html`, dotfiles blocked)
- `/docs` and `/docs/*` → `docs/site/`
- `/brand/*` → `assets/brand/`

---

## 3. Podman / Docker & Multi-Node Compose

[Podman](https://podman.io/docs/installation) (and [Podman Compose](https://github.com/containers/podman-compose#installation)) is the **primary** container runtime for `Containerfile` and `compose.yaml`. [Docker](https://docs.docker.com/get-started/get-docker/) (and [Docker Compose](https://docs.docker.com/compose/install/)) is supported as a backup/fallback option.

### Single Container

```bash
# Build image with Podman (`--format docker` preserves HEALTHCHECK metadata)
podman build --format docker -f Containerfile -t octopai:2.0.0 .

# Local HTTP quickstart on loopback:
# Containerfile defaults to OCTOPAI_ENV=production, which enforces Secure cookies
# and requires OCTOPAI_MASTER_KEY. Pass development + public URL for plain local HTTP.
podman run -d --name octopai-alpha \
  -p 127.0.0.1:8080:8080 \
  -e OCTOPAI_ENV=development \
  -e OCTOPAI_PUBLIC_URL=http://127.0.0.1:8080 \
  -v octopai-alpha-data:/var/lib/octopai \
  octopai:2.0.0

# Production run (requires OCTOPAI_MASTER_KEY and TLS certs or a TLS-terminating proxy)
export OCTOPAI_MASTER_KEY="$(openssl rand -hex 32)"
podman run -d --name octopai-prod \
  -p 127.0.0.1:8443:8443 \
  -e OCTOPAI_BIND=0.0.0.0:8443 \
  -e OCTOPAI_MASTER_KEY \
  -e OCTOPAI_PUBLIC_URL=https://octopai.example.com \
  -e OCTOPAI_ALLOWED_ORIGINS=https://octopai.example.com \
  -e OCTOPAI_TLS_CERT=/etc/octopai/tls/tls.crt \
  -e OCTOPAI_TLS_KEY=/etc/octopai/tls/tls.key \
  -v /etc/octopai/tls:/etc/octopai/tls:ro,Z \
  -v octopai-prod-data:/var/lib/octopai \
  octopai:2.0.0

# Check readiness (local HTTP quickstart)
curl -sf http://127.0.0.1:8080/readyz
```

The `Containerfile` defaults to `OCTOPAI_ENV=production` and `OCTOPAI_ALLOW_PUBLIC_REGISTRATION=false`, and its `curl`-based `HEALTHCHECK` derives the port from `OCTOPAI_BIND` and probes `https://` automatically when `OCTOPAI_TLS_CERT` is set. On SELinux-enforcing Linux hosts, append `:Z` to host bind mounts. The node runs as UID/GID `10001` inside the container, so the mounted `tls.key` must be readable by that user.

The three base images in the `Containerfile` are pinned as `tag@digest`. The comment at the top of the file shows how to look up the digest when you move to a newer tag.

**Docker backup / fallback:** Replace `podman build --format docker` with `docker build` and `podman run` with `docker run` (drop `,Z` on non-SELinux hosts).

### Multi-Node Mesh with Compose

```bash
# Primary: Podman Compose
podman compose -f compose.yaml up -d

# Inspect container logs and health
podman compose -f compose.yaml ps
podman compose -f compose.yaml logs -f

# Optional: start with the adapters profile (Qdrant v1.20.4 and Ollama 0.40.25, pinned by digest)
podman compose -f compose.yaml --profile adapters up -d
```

**Docker backup / fallback:** Replace `podman compose` with `docker compose`.

The two nodes (`octopai-alpha` on port `8080`, `octopai-beta` on `8081`) start independent, each with its own identity and database. To link them, sign in to one as `admin` and register the other in the peers section of the **Protocols** view (inside the Compose network the address is `http://octopai-beta:8080` or `http://octopai-alpha:8080`). A peer link is a status probe only; tasks and events are not forwarded between nodes.

If you already ran the adapters profile with the older Qdrant `v1.13.4` image, do not point `v1.20.4` at that `qdrant_data` volume directly: Qdrant supports upgrading one minor version at a time, so either step through the minor releases in between or remove the volume and start fresh.

---

## 4. TLS 1.3 / 1.2 Setup (`rustls`)

When `OCTOPAI_TLS_CERT` and `OCTOPAI_TLS_KEY` are set (PEM format), `octopai-node` enables **TLS 1.3 / 1.2** via `rustls` and upgrades session and CSRF cookies to `__Host-octopai_session` and `__Host-octopai_csrf` with the `Secure` flag. Startup fails closed if only one of `tls.cert_path` or `tls.key_path` is set. Independently, setting `OCTOPAI_ENV=production` unconditionally enforces `Secure` `__Host-` cookies and HSTS even if TLS is terminated at a reverse proxy.

### Local Testing with a Private CA (Never Commit Keys)

```bash
mkdir -p /tmp/octopai-tls && chmod 700 /tmp/octopai-tls

# 1. Local CA
openssl req -x509 -newkey ed25519 -days 30 -nodes \
  -keyout /tmp/octopai-tls/ca.key \
  -out /tmp/octopai-tls/ca.crt \
  -subj "/CN=OctopAI Local Dev CA"

# 2. Node certificate with SAN for 127.0.0.1 and localhost
openssl req -newkey ed25519 -nodes \
  -keyout /tmp/octopai-tls/node.key \
  -out /tmp/octopai-tls/node.csr \
  -subj "/CN=127.0.0.1"
openssl x509 -req -in /tmp/octopai-tls/node.csr \
  -CA /tmp/octopai-tls/ca.crt -CAkey /tmp/octopai-tls/ca.key -CAcreateserial \
  -days 30 -out /tmp/octopai-tls/node.crt \
  -extfile <(printf "subjectAltName=IP:127.0.0.1,DNS:localhost\n")

# 3. Start node with TLS 1.3 / 1.2 on 127.0.0.1:8443 using local checkout paths
OCTOPAI_BIND="127.0.0.1:8443" \
OCTOPAI_DATA_DIR="./data" \
OCTOPAI_WEB_DIR="./web/dist" \
OCTOPAI_DOCS_DIR="./docs/site" \
OCTOPAI_BRAND_DIR="./assets/brand" \
OCTOPAI_PUBLIC_URL="https://127.0.0.1:8443" \
OCTOPAI_ALLOWED_ORIGINS="https://127.0.0.1:8443" \
OCTOPAI_TLS_CERT="/tmp/octopai-tls/node.crt" \
OCTOPAI_TLS_KEY="/tmp/octopai-tls/node.key" \
OCTOPAI_MASTER_KEY="$(openssl rand -hex 32)" \
./target/release/octopai-node --config config/production.toml

# 4. Verify with the CA certificate
curl --cacert /tmp/octopai-tls/ca.crt -sf https://127.0.0.1:8443/api/v1/status
```

In production, issue certificates from ACME / [Let's Encrypt](https://letsencrypt.org/getting-started/) or your internal PKI, store keys mode `0600` owned by `octopai:octopai` (or `0640` owned by `root:octopai`), and reload the node on rotation.

---

## 5. Configuration & Environment Variables

### `config/local_mesh.toml` vs. `config/production.toml`

| Setting | `config/local_mesh.toml` | `config/production.toml` |
|---|---|---|
| Intended use | Local development and evaluation | Hardened single-node or federated deployment |
| `node.id` / `fabric_name` | `node-alpha` / `keyexchange-local` | `octopai-prod-01` / `keyexchange-mainnet` |
| Default `node.bind` | `127.0.0.1:8080` (plain HTTP on loopback) | `127.0.0.1:8443` (TLS 1.3 / 1.2) |
| `node.data_dir` | `./data` | `/var/lib/octopai` |
| Static dirs | `./web/dist`, `./docs/site`, `./assets/brand` | `/opt/octopai/web`, `/opt/octopai/docs`, `/opt/octopai/brand` |
| `OCTOPAI_MASTER_KEY` | Optional (persists random `<data_dir>/.dev_master_key` `0600` with warning if unset) | **Required** (64 hex chars = 32 bytes; fails closed if unset) |
| TLS 1.3 / 1.2 | Off unless cert/key provided | `/etc/octopai/tls/tls.crt` & `tls.key` (or `OCTOPAI_TLS_*`) |
| Session TTL / idle | `28800` s (8 h) / `3600` s (1 h) | `14400` s (4 h) / `1800` s (30 min) |
| Rate limits (API / auth) | `240` / `30` req/min | `180` / `15` req/min |
| Public registration | `true` (isolated `ws_<id>`) | `false` (admin-provisioned users) |
| Cookies | `octopai_session`, `octopai_csrf` (`HttpOnly`, `SameSite=Lax`) | `force_secure_cookies = true` (`__Host-` + `Secure`; also forced unconditionally when `OCTOPAI_ENV=production`) |
| `working_budget_tokens` | `4096` | `8192` |
| Private upstreams | `false` | `false` (opt in only for trusted LAN services) |
| `[providers] memory_sharing` | `local_only` | `local_only` (`none`, `local_only`, or `all`) |
| `[providers] max_reference_chars` | `8000` | `8000` |
| `[providers] max_output_tokens` | `1024` | `1024` |
| `[providers] execute_timeout_secs` | `30` | `30` |
| `[providers] daily_spend_limit_usd_micros` | `0` (no limit) | `0` (no limit) |
| `[background] slots` | `16` | `16` (`1..=256`) |
| `[background] execute_timeout_secs` | `600` | `600` (`1..=3600`) |
| `[review] refund_on_reject` | `true` | `true` |
| `[review] default_reviewers` | `2` | `2` (`1..=3`) |
| `[review] timeout_secs` | `20` | `20` |
| `[trust] completed_delta` | `0.002` | `0.002` |
| `[trust] approved_delta` | `0.005` | `0.005` |
| `[trust] rejected_delta` | `-0.02` | `-0.02` |
| `[trust] free_rejections_per_day` | `3` | `3` |
| `[trust] slash_delta` | `-0.35` | `-0.35` |
| `[trust] min` | `0.10` | `0.10` |
| `[trust] max` | `0.999` | `0.999` |
| `[trust] rehabilitate_floor` | `0.80` | `0.80` |

Both `config/local_mesh.toml` and `config/production.toml` expose the `[providers]`, `[review]`, and `[trust]` sections:

```toml
[providers]
memory_sharing = "local_only"   # "none" | "local_only" | "all"
max_reference_chars = 8000
max_output_tokens = 1024
execute_timeout_secs = 30
daily_spend_limit_usd_micros = 0   # millionths of a US dollar per 24 hours; 0 = no limit

[review]
refund_on_reject = true
default_reviewers = 2           # 1..=3
timeout_secs = 20               # execute_timeout_secs + timeout_secs <= 58

[trust]
# How an arm's trust score (one input to routing) moves after each event.
# Task results count only for tasks in the default workspace; slashing counts from any workspace.
completed_delta = 0.002     # completed, not reviewed or review inconclusive
approved_delta = 0.005      # completed, reviewers approved
rejected_delta = -0.02      # reviewers rejected the answer
free_rejections_per_day = 3 # refunded rejections per agent user and arm that lower trust in 24 hours,
                            # plus one for each task that user completed on the arm
slash_delta = -0.35         # slashed for equivocation
min = 0.10                  # at startup, stored scores outside min..max are changed to fit
max = 0.999
rehabilitate_floor = 0.80   # an admin rehabilitating an arm raises it to at least this
```

### Environment Variable Reference

Environment variables override matching values from the TOML config file (invalid `OCTOPAI_*` values fail closed at startup; check `./target/release/octopai-node --help` and `config/production.toml` for exact precedence). `[background]`, `[trust]`, `[links]`, and `OCTOPAI_DAILY_SPEND_LIMIT_USD_MICROS` need `2.0.0` or later:

| Variable | Required | Example / Default | Purpose |
|---|---|---|---|
| `OCTOPAI_CONFIG` | No | `config/local_mesh.toml` | Path to TOML configuration file (alternative to `--config`) |
| `OCTOPAI_ENV` | No | `development` / `production` | Enables strict production fail-closed checks and unconditionally enforces `Secure` `__Host-` cookies and HSTS when set to `production` |
| `OCTOPAI_BIND` | No | `127.0.0.1:8080` | Socket address and port to listen on |
| `OCTOPAI_PUBLIC_URL` | No | `https://octopai.example.com` | Public base URL advertised in the A2A Agent Card and CORS self-origin |
| `OCTOPAI_NODE_ID` | No | `node-alpha` | Unique node identifier shown in `/api/v1/status` and Agent Card |
| `OCTOPAI_FABRIC_NAME` | No | `keyexchange-local` | Logical mesh/fabric name |
| `OCTOPAI_DATA_DIR` | No | `./data` (prod: `/var/lib/octopai`) | Directory holding the SQLite WAL database and node state |
| `OCTOPAI_MASTER_KEY` | **Prod: Yes** | 64 hex chars (from `openssl rand -hex 32`) | Root key for AES-256-GCM sealing of stored provider API keys |
| `OCTOPAI_TLS_CERT` | Prod: Yes* | `/etc/octopai/tls/tls.crt` | PEM certificate chain for `rustls` TLS 1.3 / 1.2 (*or terminate at proxy) |
| `OCTOPAI_TLS_KEY` | Prod: Yes* | `/etc/octopai/tls/tls.key` | PEM private key matching `OCTOPAI_TLS_CERT` |
| `OCTOPAI_ALLOW_PRIVATE_UPSTREAMS` | No | `false` | Set `true` to allow SSRF guard to reach loopback/RFC1918 upstreams (e.g., local Ollama, Qdrant, LAN peers) |
| `OCTOPAI_ALLOWED_ORIGINS` | No | `https://127.0.0.1:8443` | Comma-separated allow-listed CORS origins (never `*`) |
| `OCTOPAI_ALLOW_PUBLIC_REGISTRATION` | No | `false` | Overrides `security.allow_public_registration`. Self-service sign-up is off unless you turn it on (`config/local_mesh.toml` turns it on for local demos) |
| `OCTOPAI_MAX_REGISTERED_WORKSPACES` | No | `100` | Overrides `security.max_registered_workspaces`: registration returns `403` once this many self-registered workspaces exist |
| `OCTOPAI_FORCE_SECURE_COOKIES` | No | `false` (prod: `true`) | Forces `__Host-` + `Secure` cookies and HSTS even behind a TLS-terminating reverse proxy (already enforced when `OCTOPAI_ENV=production`) |
| `OCTOPAI_TRUSTED_PROXIES` | No | Unset | Comma-separated trusted reverse-proxy IPs whose `X-Forwarded-For` header is honored for rate limiting. Entries are IP addresses or CIDR ranges; a malformed entry stops the node at startup. A range must be written as its network address (`10.0.0.0/8`, not `10.0.0.1/8`). Non-mapped IPv6 ranges (including `::/0` and `::/64`) match IPv6 peers only and do not cover IPv4 clients; list `0.0.0.0/0` or `::ffff:0:0/96` explicitly to cover all IPv4 addresses. An IPv4-mapped entry (`::ffff:10.0.0.0/104`) needs a prefix of `/96` or longer |
| `OCTOPAI_RATE_LIMIT_PER_MINUTE` | No | `240` (prod: `180`) | Overrides `security.rate_limit_per_minute` (a non-integer or `0` stops the node at startup, matching TOML) |
| `OCTOPAI_AUTH_RATE_LIMIT_PER_MINUTE` | No | `30` (prod: `15`) | Overrides `security.auth_rate_limit_per_minute` (a non-integer or `0` stops the node at startup, matching TOML) |
| `OCTOPAI_MAX_STREAMS_TOTAL` | No | `256` | Overrides `security.max_streams_total`: most live event streams and voice sockets on the node |
| `OCTOPAI_MAX_STREAMS_PER_USER` | No | `8` | Overrides `security.max_streams_per_user`: most live event streams and voice sockets for one user |
| `OCTOPAI_MEMORY_SHARING` | No | `local_only` | Who may receive recalled workspace memories: `none`, `local_only` (default), or `all` |
| `OCTOPAI_MAX_REFERENCE_CHARS` | No | `8000` | Character budget for fenced memories plus attached `context_json` |
| `OCTOPAI_MAX_OUTPUT_TOKENS` | No | `1024` | Max output tokens per task execution call (`1..=32768`) |
| `OCTOPAI_DAILY_SPEND_LIMIT_USD_MICROS` | No | `0` | Most that model calls may cost in any 24 hours, in millionths of a US dollar. `0` means no limit. With a limit, models without a price are refused |
| `OCTOPAI_BACKGROUND_SLOTS` | No | `16` | Background tasks that may run at once (`1..=256`), separate from ordinary tasks |
| `OCTOPAI_BACKGROUND_EXECUTE_TIMEOUT_SECS` | No | `600` | Timeout for the execution call of a background task (`1..=3600`) |
| `OCTOPAI_EXECUTE_TIMEOUT_SECS` | No | `30` | Task execution LLM timeout in seconds (`execute + review <= 58`) |
| `OCTOPAI_REVIEW_REFUND_ON_REJECT` | No | `true` | Refund held KEX escrow when reviewers reject an answer |
| `OCTOPAI_REVIEW_DEFAULT_REVIEWERS` | No | `2` | Default reviewer arm count (`1..=3`) when `review: true` |
| `OCTOPAI_REVIEW_TIMEOUT_SECS` | No | `20` | Parallel reviewer LLM timeout in seconds |
| `OCTOPAI_TRUST_COMPLETED_DELTA` | No | `0.002` | Trust added when a task completes without an approving review (`0..=1`) |
| `OCTOPAI_TRUST_APPROVED_DELTA` | No | `0.005` | Trust added when reviewers approve the answer (`0..=1`) |
| `OCTOPAI_TRUST_REJECTED_DELTA` | No | `-0.02` | Trust change when reviewers reject the answer of a default-workspace task (`-1..=0`) |
| `OCTOPAI_TRUST_FREE_REJECTIONS_PER_DAY` | No | `3` | Refunded rejections that lower an arm's trust per `agent`-role user in 24 hours, plus one for each task that user completed on the arm. Paid rejections and those made with the `operator` or `admin` role always count (`0` or more) |
| `OCTOPAI_TRUST_SLASH_DELTA` | No | `-0.35` | Trust change when an arm is slashed for equivocation (`-1..=0`) |
| `OCTOPAI_TRUST_MIN` | No | `0.10` | Lowest trust score (`0..=1`, below the maximum). At startup, stored scores below it are permanently raised to it, with a warning in the log |
| `OCTOPAI_TRUST_MAX` | No | `0.999` | Highest trust score (`0..=1`). At startup, stored scores above it are permanently lowered to it, with a warning in the log |
| `OCTOPAI_TRUST_REHABILITATE_FLOOR` | No | `0.80` | Rehabilitating an arm raises its trust to at least this (between the minimum and maximum) |
| `OCTOPAI_LINKS_ENABLED` | No | `false` | Overrides `[links].enabled`; enables encrypted direct links when `true` |
| `OCTOPAI_WEB_DIR` | No | `web/dist` | Path to compiled Studio UI static files |
| `OCTOPAI_DOCS_DIR` | No | `docs/site` | Path to interactive Docs SPA |
| `OCTOPAI_BRAND_DIR` | No | `assets/brand` | Path to brand assets served under `/brand/*` |
| `OCTOPAI_URL` | No (`octopai-cli`) | `http://127.0.0.1:8080` | Base URL used by `octopai-cli` (alternative to `--url`) |
| `OCTOPAI_API_KEY` | No (`octopai-cli`) | `oct_...` | Bearer API key used by `octopai-cli` (alternative to `--api-key`; never commit) |
| `RUST_LOG` | No | `info,octopai=info` | Structured log verbosity filter |

---

## 6. systemd & Kubernetes

### systemd Service (Linux)

Start from the file layout in [section 2](#single-binary--static-bundle-layout) (binaries in `/usr/local/bin`, `production.toml` in `/etc/octopai`, static files in `/opt/octopai`). Edit `/etc/octopai/production.toml` for your host (`allowed_origins`, `public_url`, `id`), then create a dedicated `octopai` user, put `OCTOPAI_MASTER_KEY` in `/etc/octopai/octopai.env` (`0640`, `root:octopai`), make the TLS private key readable by the `octopai` group only (`0640`, `root:octopai`), and install `deploy/octopai.service`:

```bash
sudo useradd --system --home-dir /var/lib/octopai --shell /usr/sbin/nologin octopai
sudo chown -R octopai:octopai /var/lib/octopai
sudo chmod 0750 /var/lib/octopai

# Master key file: create it with tight permissions first, then write the key
sudo install -m 0640 -o root -g octopai /dev/null /etc/octopai/octopai.env
printf 'OCTOPAI_MASTER_KEY=%s\n' "$(openssl rand -hex 32)" | sudo tee /etc/octopai/octopai.env >/dev/null

# TLS files expected by production.toml: /etc/octopai/tls/tls.crt and tls.key
sudo install -d -m 0750 -o root -g octopai /etc/octopai/tls
sudo install -m 0644 -o root -g octopai /path/to/tls.crt /etc/octopai/tls/tls.crt
sudo install -m 0640 -o root -g octopai /path/to/tls.key /etc/octopai/tls/tls.key

sudo install -m 0644 deploy/octopai.service /etc/systemd/system/octopai.service
```

Keep a second copy of the master key in your secrets manager. The unit mounts `/etc/octopai` and `/opt/octopai` read-only, so both directories must exist before the service starts.

```ini
[Unit]
Description=OctopAI Distributed Cognitive Fabric Node
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=octopai
Group=octopai
EnvironmentFile=-/etc/octopai/octopai.env
ExecStart=/usr/local/bin/octopai-node --config /etc/octopai/production.toml
Restart=on-failure
RestartSec=3
TimeoutStopSec=75
LimitNOFILE=65536
WorkingDirectory=/var/lib/octopai

# Hardening
NoNewPrivileges=yes
PrivateTmp=yes
PrivateDevices=yes
PrivateIPC=yes
ProtectSystem=strict
ProtectHome=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectKernelLogs=yes
ProtectClock=yes
ProtectHostname=yes
ProtectControlGroups=yes
ProtectProc=invisible
ProcSubset=pid
ReadOnlyPaths=/etc/octopai /opt/octopai
ReadWritePaths=/var/lib/octopai
CapabilityBoundingSet=
AmbientCapabilities=
LockPersonality=yes
MemoryDenyWriteExecute=yes
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX
RestrictNamespaces=yes
RestrictRealtime=yes
RestrictSUIDSGID=yes
SystemCallArchitectures=native
SystemCallFilter=@system-service
UMask=0077

[Install]
WantedBy=multi-user.target
```

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now octopai
sudo journalctl -u octopai -f
```

### Kubernetes (StatefulSet)

Because each node owns a SQLite WAL database, signing keys, and a distinct `node_id`, deploy as a **StatefulSet** with a `ReadWriteOnce` `PersistentVolumeClaim` (never place SQLite WAL on NFS or share one database file across two pods):

```bash
# 1. Create the master-key Secret (or provision via your external secrets operator)
kubectl create secret generic octopai-secrets \
  --from-literal=master-key="$(openssl rand -hex 32)"

# 2. Create the TLS Secret mounted at /etc/octopai/tls (mode 0440 / decimal 288)
kubectl create secret tls octopai-tls \
  --cert=/path/to/tls.crt \
  --key=/path/to/tls.key

# 3. Edit OCTOPAI_PUBLIC_URL, OCTOPAI_ALLOWED_ORIGINS, and image registry prefix, then apply
kubectl apply -f deploy/kubernetes.yaml
kubectl rollout status statefulset/octopai
```

Key highlights in `deploy/kubernetes.yaml`:
- `terminationGracePeriodSeconds: 75` (exceeds the 10 s TLS connection drain plus 60 s task drain).
- `args: ["--config", "/etc/octopai/production.toml"]`, `OCTOPAI_NODE_ID` from `metadata.name`, `OCTOPAI_ALLOW_PUBLIC_REGISTRATION: "false"`.
- `startupProbe`, `livenessProbe` (`GET /healthz`), and `readinessProbe` (`GET /readyz`) with `timeoutSeconds: 3`, `failureThreshold: 3`.
- Headless `Service` (`clusterIP: None`) for StatefulSet `serviceName: octopai`, a separate `ClusterIP` `Service` (`octopai-api`), and a starter `NetworkPolicy` allowing ingress on TCP `8443` and egress.
- Scrape `GET /metrics` from an internal [Prometheus](https://prometheus.io/download/) `ServiceMonitor`.
- `automountServiceAccountToken: false`, container `resources` (requests `250m` CPU / `256Mi` memory; limits `2` CPU / `1Gi` memory), and `securityContext`: `runAsNonRoot: true`, `readOnlyRootFilesystem: true`, `allowPrivilegeEscalation: false`, `capabilities.drop: ["ALL"]`.

---

## 7. Connecting Optional External Adapters

OctopAI runs standalone without any of these services. Register optional adapters in **Settings → Providers** or via `POST /api/v1/providers` (`admin` role). Every API key is encrypted at rest with AES-256-GCM and redacted from `GET /api/v1/providers`.

> **Local/LAN note:** If the upstream runs on `127.0.0.1` or a private subnet, start `octopai-node` with `OCTOPAI_ALLOW_PRIVATE_UPSTREAMS=true`. Cloud metadata addresses (`169.254.0.0/16`, `fe80::/10`) remain blocked.

| Service | `kind` / Adapter | Typical Base URL | Notes |
|---|---|---|---|
| **Ollama** | `openai_compat` | `http://127.0.0.1:11434/v1` | Local open-weight models (no API key needed locally) |
| **`llama.cpp` server** | `openai_compat` | `http://127.0.0.1:8081/v1` | GGUF quantized models on CPU/GPU |
| **`BitNet.cpp` server** | `openai_compat` | `http://127.0.0.1:8082/v1` | 1.58-bit ternary `{-1, 0, 1}` inference server |
| **`mistral.rs` / vLLM** | `openai_compat` | `http://127.0.0.1:8000/v1` | High-throughput local/cluster serving |
| **OpenAI** | `openai_compat` | `https://api.openai.com/v1` | Requires `api_key` |
| **Anthropic** | `anthropic` | `https://api.anthropic.com` | Requires `api_key` |
| **Gemini API** | `gemini` | `https://generativelanguage.googleapis.com` | Requires `api_key` |
| **Qdrant** | `qdrant` | `http://127.0.0.1:6333` | Registration only in `v2.0.0` (live vector sync is `PLANNED`) |
| **Zenoh REST plugin** | `zenoh_rest` | `http://127.0.0.1:8001` | Registration only in `v2.0.0` (live REST forwarding is `PLANNED`) |

Example registration using an `admin` Bearer key:

```bash
curl -sf -X POST https://127.0.0.1:8443/api/v1/providers \
  -H "Authorization: Bearer $OCTOPAI_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{
    "name": "local-ollama",
    "kind": "openai_compat",
    "base_url": "http://127.0.0.1:11434/v1",
    "model": "llama3.2:3b"
  }'
```

---

## 8. Backup, Restore & Upgrades

### Safe Online Backup (SQLite WAL)

Do **not** copy only `octopai.db` while the node is running without checkpointing or using SQLite's backup API, or you may miss uncommitted WAL frames in `-wal` / `-shm`.

```bash
# 1. Verify BFT and ledger integrity before backing up
curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/bft/verify
curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/ledger/verify

# 2. Export a signed Merkle anchor checkpoint
curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" \
  http://127.0.0.1:8080/api/v1/ledger/anchor > "anchor-$(date -u +%Y%m%dT%H%M%SZ).json"

# 3. Take a consistent online SQLite snapshot (on a host with sqlite3 installed)
sqlite3 /var/lib/octopai/octopai.db ".backup '/var/backups/octopai-$(date -u +%Y%m%dT%H%M%SZ).db'"
```

> **Container note:** The minimal Alpine runtime image built by `Containerfile` omits the `sqlite3` CLI (`ca-certificates`, `curl`, and `tzdata` only). To back up a containerized node, either run `sqlite3` from the host or an ephemeral maintenance container mounting `/var/lib/octopai`, or stop the container cleanly before copying the volume directory.

Store a backup of `OCTOPAI_MASTER_KEY` separately in your secrets manager. Without it, stored provider API keys and sealed node signing keys cannot be decrypted after a restore.

### Restore Procedure

1. Stop `octopai-node` (or scale `StatefulSet/octopai` to `0` in Kubernetes) so no process holds the SQLite WAL open.
2. Remove any leftover `octopai.db-wal` and `octopai.db-shm` files from `/var/lib/octopai` so stale WAL frames are never replayed over the restored snapshot.
3. Copy the verified snapshot into `/var/lib/octopai/octopai.db` and enforce owner-only permissions (`chown octopai:octopai /var/lib/octopai/octopai.db && chmod 0600 /var/lib/octopai/octopai.db`).
4. Ensure the exact matching `OCTOPAI_MASTER_KEY` (paired with that snapshot) is present in `/etc/octopai/octopai.env` or the Kubernetes Secret.
5. Start `octopai-node` and confirm `GET /readyz` returns `ready: true`, `GET /api/v1/bft/verify` returns `valid: true`, and `GET /api/v1/ledger/verify` returns `balanced: true` and `chain_valid: true`.

### Rollback Procedure

Schema migrations in `crates/octopai-node/src/db.rs` (`migrate_v1_1`) are additive and forward-only; there is no automatic down-migration. To roll back a release cleanly:

> **From `2.0.0` back to `1.x`, always restore the backup.** `1.x` opens a database that `2.0.0` has written to, but it reports the new ledger entries as invalid and `/readyz` answers `503`, although it still accepts writes. `2.0.0` and later refuse a database from a newer data format.

1. Stop the upgraded `octopai-node`.
2. Restore the pre-upgrade SQLite backup taken before upgrading (following the Restore Procedure above, including removing `-wal`/`-shm` files).
3. Restore the previous `octopai-node` binary (or container image digest) and matching static bundles (`web/dist`, `docs/site`, `assets/brand`), then start and re-verify `/readyz`, `/api/v1/bft/verify`, and `/api/v1/ledger/verify`.

### Upgrade Procedure

1. Read [CHANGELOG.md](../CHANGELOG.md) for breaking changes and upgrade notes. From `1.1.x` to `2.0.0`, make a backup, check your config file for unknown keys and update clients that buy products. Existing ledger entries keep working. Upgrading from `1.0.x` needs extra care: a database written by `1.0.x` does not verify under `1.1.0` or later (see the `1.1.0` upgrade note), so start on a fresh database when coming from `1.0.x`. From `2.0.0` the node checks this at startup: it refuses to open a `1.0.x` database that still holds BFT blocks or spending mandates, says so in the log, and leaves the file unchanged. Databases created or already opened by `1.1.0` open normally.
2. Run the backup and verification commands above.
3. Stop `octopai-node`, replace the binary and static bundles (`web/dist`, `docs/site`, `assets/brand`), and start the new version.
4. Confirm `GET /healthz` shows the new `version`, `GET /readyz` returns `ready: true` and `ledger_balanced: true`, and `GET /api/v1/bft/verify` + `GET /api/v1/ledger/verify` both return valid.

<details>
<summary><strong>Deep Dive: Running Inside a Firecracker MicroVM or Air-Gapped Network</strong></summary>

- **Air-gapped operation:** Neither `octopai-node`, the Studio UI, nor `docs/site/` loads any external CDN scripts, fonts, or telemetry beacons. Build the container image (or vendor Cargo/npm dependencies) on a connected host, transfer the image archive, and run with zero outbound internet access.
- **Firecracker / KVM isolation:** `octopai-node` does not launch Firecracker microVMs itself in `v2.0.0` (`PLANNED` for `v2.3.x`). On Linux bare metal with `/dev/kvm`, place each `octopai-node` binary and its SQLite volume inside its own Firecracker microVM (or Incus/Proxmox VM) to combine `wasmi` software isolation with hardware virtualization.
- **Reverse proxy note:** If terminating TLS at [Caddy](https://caddyserver.com/download), [Nginx](https://nginx.org/en/download.html), or [Envoy](https://www.envoyproxy.io/docs/envoy/latest/start/install), enable WebSocket upgrades for `/api/v1/voice/ws`, disable response buffering (`proxy_buffering off`) for the SSE stream `/api/v1/events`, set `OCTOPAI_TRUSTED_PROXIES` to the proxy IP(s) if forwarding `X-Forwarded-For`, and keep `octopai-node` bound to `127.0.0.1`.

</details>
