# 📦 Installation & Operations Guide

**Author:** Prof Ash (ash@keyexchange.org) · **Version:** `1.0.1` · **License:** [Apache-2.0](../LICENSE)

> **TL;DR**
> - **Fastest local start:** Build `web/` with `npm`, build `octopai-node` with `cargo build --release --workspace`, and run `./target/release/octopai-node --config config/local_mesh.toml`.
> - **Production must-haves:** Set a 32-byte `OCTOPAI_MASTER_KEY`, enable TLS 1.3 (`OCTOPAI_TLS_CERT` and `OCTOPAI_TLS_KEY`), use a persistent volume for SQLite WAL, and complete first-run admin setup immediately.
> - **Zero mandatory dependencies:** External LLMs are optional HTTP adapters; peer nodes support registry and status probing; Qdrant and Zenoh REST are registration-only in `v1.0.1` (live sync/forwarding planned).

---

## 1. Choose a Deployment Path

```mermaid
flowchart LR
  START["Deploy OctopAI v1.0.1"] --> A["Local Dev: Cargo + Node"]
  START --> B["Single Host: Binary + systemd"]
  START --> C["Containers: Docker / Podman + Compose"]
  START --> D["Cluster: Kubernetes StatefulSet"]
  B --> TLS["TLS 1.3 + OCTOPAI_MASTER_KEY + Persistent SQLite WAL"]
  C --> TLS
  D --> TLS
```

| Requirement | Local / Evaluation | Production Node |
|---|---|---|
| CPU / RAM | 2 vCPU, 1 GB RAM (no GPU required) | 4+ vCPU, 2–4 GB RAM (size separately for any local LLM) |
| Disk | 500 MB free | SSD/NVMe with durable `fsync` for SQLite WAL |
| Rust (source build) | Rust `1.82+` (`cargo`, `rustc`) | Same (or use prebuilt `Containerfile`) |
| Node.js (UI build) | Node.js 20+ and `npm` | Build-time only; not needed at runtime |
| Network | Loopback `127.0.0.1:8080` | HTTPS `8443` (TLS 1.3) or trusted reverse proxy |

---

## 2. Build from Source (Rust + Node)

```bash
git clone https://github.com/keyexchange/octopai.git
cd octopai

# 1. Build the React 19 Studio static bundle (outputs web/dist/)
npm --prefix web ci
npm --prefix web run build

# 2. Build octopai-node and octopai-cli
cargo build --release --workspace

# 3. Verify binaries
./target/release/octopai-node --version
./target/release/octopai-cli --version

# 4. Run locally on 127.0.0.1:8080
./target/release/octopai-node --config config/local_mesh.toml
```

### Single-Binary + Static Bundle Layout

To copy a built release to a server without Rust or Node.js installed, bundle the two binaries and the three static directories:

```bash
mkdir -p /opt/octopai/bin /opt/octopai/config /var/lib/octopai
cp target/release/octopai-node target/release/octopai-cli /opt/octopai/bin/
cp -r web/dist /opt/octopai/web
cp -r docs/site /opt/octopai/docs
cp -r assets/brand /opt/octopai/brand
cp config/production.toml /opt/octopai/config/production.toml
```

At runtime, `octopai-node` serves:
- `/` and `/*` → `web/dist/` (SPA fallback to `index.html`, dotfiles blocked)
- `/docs` and `/docs/*` → `docs/site/`
- `/brand/*` → `assets/brand/`

---

## 3. Docker / Podman & Multi-Node Compose

Both **Docker** and **Podman** work with the repository's `Containerfile` and `compose.yaml`.

### Single Container

```bash
# Build image
docker build -f Containerfile -t octopai:1.0.1 .

# Generate a persistent master key (store in your secret manager)
export OCTOPAI_MASTER_KEY="$(openssl rand -hex 32)"

# Run bound to loopback for local access
docker run -d --name octopai-alpha \
  -p 127.0.0.1:8080:8080 \
  -e OCTOPAI_MASTER_KEY \
  -v octopai-alpha-data:/var/lib/octopai \
  octopai:1.0.1

# Check readiness
curl -sf http://127.0.0.1:8080/readyz
```

For rootless Podman, swap `docker` for `podman` (and `podman compose` for `docker compose`). The `Containerfile` defaults to `OCTOPAI_ENV=production`, and its `HEALTHCHECK` derives the port from `OCTOPAI_BIND` and probes `https://` automatically when `OCTOPAI_TLS_CERT` is set.

### Multi-Node Mesh with Compose

```bash
# Start the default multi-node OctopAI mesh
docker compose -f compose.yaml up -d

# Inspect container logs and health
docker compose -f compose.yaml ps
docker compose -f compose.yaml logs -f

# Optional: start with the adapters profile (pinned qdrant:v1.13.4 + ollama:0.6.2)
docker compose -f compose.yaml --profile adapters up -d
```

---

## 4. TLS 1.3 Setup (`rustls`)

When `OCTOPAI_TLS_CERT` and `OCTOPAI_TLS_KEY` are set (PEM format), `octopai-node` enables **TLS 1.3** via `rustls` and upgrades session and CSRF cookies to `__Host-octopai_session` and `__Host-octopai_csrf` with the `Secure` flag. Startup fails closed if only one of `tls.cert_path` or `tls.key_path` is set.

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

# 3. Start node with TLS 1.3 on 127.0.0.1:8443
OCTOPAI_BIND="127.0.0.1:8443" \
OCTOPAI_TLS_CERT="/tmp/octopai-tls/node.crt" \
OCTOPAI_TLS_KEY="/tmp/octopai-tls/node.key" \
OCTOPAI_MASTER_KEY="$(openssl rand -hex 32)" \
./target/release/octopai-node --config config/production.toml

# 4. Verify with the CA certificate
curl --cacert /tmp/octopai-tls/ca.crt -sf https://127.0.0.1:8443/api/v1/status
```

In production, issue certificates from ACME / Let's Encrypt or your internal PKI, store keys mode `0600`, and reload the node on rotation.

---

## 5. Configuration & Environment Variables

### `config/local_mesh.toml` vs. `config/production.toml`

| Setting | `config/local_mesh.toml` | `config/production.toml` |
|---|---|---|
| Intended use | Local development and evaluation | Hardened single-node or federated deployment |
| `node.id` / `fabric_name` | `node-alpha` / `keyexchange-local` | `octopai-prod-01` / `keyexchange-mainnet` |
| Default `node.bind` | `127.0.0.1:8080` (plain HTTP on loopback) | `127.0.0.1:8443` (TLS 1.3) |
| `node.data_dir` | `./data` | `/var/lib/octopai` |
| Static dirs | `./web/dist`, `./docs/site`, `./assets/brand` | `/opt/octopai/web`, `/opt/octopai/docs`, `/opt/octopai/brand` |
| `OCTOPAI_MASTER_KEY` | Optional (persists random `<data_dir>/.dev_master_key` `0600` with warning if unset) | **Required** (64 hex chars = 32 bytes; fails closed if unset) |
| TLS 1.3 | Off unless cert/key provided | `/etc/octopai/tls/tls.crt` & `tls.key` (or `OCTOPAI_TLS_*`) |
| Session TTL / idle | `28800` s (8 h) / `3600` s (1 h) | `14400` s (4 h) / `1800` s (30 min) |
| Rate limits (API / auth) | `240` / `30` req/min | `180` / `15` req/min |
| Public registration | `true` (isolated `ws_<id>`) | `false` (admin-provisioned users) |
| Cookies | `octopai_session`, `octopai_csrf` (`HttpOnly`, `SameSite=Lax`) | `force_secure_cookies = true` (`__Host-` + `Secure`) |
| `working_budget_tokens` | `4096` | `8192` |
| Private upstreams | `false` | `false` (opt in only for trusted LAN services) |

### Environment Variable Reference

Environment variables override matching values from the TOML config file (check `./target/release/octopai-node --help` and `config/production.toml` for the exact precedence in your build):

| Variable | Required | Example / Default | Purpose |
|---|---|---|---|
| `OCTOPAI_CONFIG` | No | `config/local_mesh.toml` | Path to TOML configuration file (alternative to `--config`) |
| `OCTOPAI_ENV` | No | `development` / `production` | Enables strict production fail-closed checks when set to `production` |
| `OCTOPAI_BIND` | No | `127.0.0.1:8080` | Socket address and port to listen on |
| `OCTOPAI_PUBLIC_URL` | No | `https://octopai.example.com` | Public base URL advertised in the A2A Agent Card |
| `OCTOPAI_NODE_ID` | No | `node-alpha` | Unique node identifier shown in `/api/v1/status` and Agent Card |
| `OCTOPAI_FABRIC_NAME` | No | `keyexchange-local` | Logical mesh/fabric name |
| `OCTOPAI_DATA_DIR` | No | `./data` (prod: `/var/lib/octopai`) | Directory holding the SQLite WAL database and node state |
| `OCTOPAI_MASTER_KEY` | **Prod: Yes** | 64 hex chars (from `openssl rand -hex 32`) | Root key for AES-256-GCM sealing of stored provider API keys |
| `OCTOPAI_TLS_CERT` | Prod: Yes* | `/etc/octopai/tls/tls.crt` | PEM certificate chain for `rustls` TLS 1.3 (*or terminate at proxy) |
| `OCTOPAI_TLS_KEY` | Prod: Yes* | `/etc/octopai/tls/tls.key` | PEM private key matching `OCTOPAI_TLS_CERT` |
| `OCTOPAI_ALLOW_PRIVATE_UPSTREAMS` | No | `false` | Set `true` to allow SSRF guard to reach loopback/RFC1918 upstreams (e.g., local Ollama, Qdrant, LAN peers) |
| `OCTOPAI_ALLOWED_ORIGINS` | No | `https://127.0.0.1:8443` | Comma-separated allow-listed CORS origins (never `*`) |
| `OCTOPAI_ALLOW_PUBLIC_REGISTRATION` | No | `true` (prod: `false`) | Overrides `security.allow_public_registration` |
| `OCTOPAI_FORCE_SECURE_COOKIES` | No | `false` (prod: `true`) | Forces `__Host-` + `Secure` cookies and HSTS even behind a TLS-terminating reverse proxy |
| `OCTOPAI_RATE_LIMIT_PER_MINUTE` | No | `240` (prod: `180`) | Overrides `security.rate_limit_per_minute` |
| `OCTOPAI_AUTH_RATE_LIMIT_PER_MINUTE` | No | `30` (prod: `15`) | Overrides `security.auth_rate_limit_per_minute` |
| `OCTOPAI_WEB_DIR` | No | `web/dist` | Path to compiled Studio UI static files |
| `OCTOPAI_DOCS_DIR` | No | `docs/site` | Path to interactive Docs SPA |
| `OCTOPAI_BRAND_DIR` | No | `assets/brand` | Path to brand assets served under `/brand/*` |
| `OCTOPAI_URL` | No (`octopai-cli`) | `http://127.0.0.1:8080` | Base URL used by `octopai-cli` (alternative to `--url`) |
| `RUST_LOG` | No | `info,octopai=info` | Structured log verbosity filter |

---

## 6. systemd & Kubernetes

### systemd Service (Linux)

Create a dedicated `octopai` user, copy `octopai-node` to `/usr/local/bin/octopai-node` and `config/production.toml` to `/etc/octopai/production.toml`, put `OCTOPAI_MASTER_KEY` in `/etc/octopai/octopai.env` (`chmod 0600`), and install `deploy/octopai.service` to `/etc/systemd/system/octopai.service`:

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
WorkingDirectory=/var/lib/octopai

# Hardening
NoNewPrivileges=yes
PrivateTmp=yes
PrivateDevices=yes
ProtectSystem=strict
ProtectHome=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectControlGroups=yes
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

- Store `OCTOPAI_MASTER_KEY` in a Kubernetes `Secret` (or external secrets operator).
- Mount TLS certs from a `kubernetes.io/tls` `Secret` into `/etc/octopai/tls` (`readOnly: true`).
- Wire `livenessProbe` to `GET /healthz` and `readinessProbe` to `GET /readyz`.
- Scrape `GET /metrics` from an internal Prometheus `ServiceMonitor`.
- Set `automountServiceAccountToken: false`, container `resources` (requests `250m` CPU / `256Mi` memory; limits `2` CPU / `1Gi` memory), and `securityContext`: `runAsNonRoot: true`, `readOnlyRootFilesystem: true`, `allowPrivilegeEscalation: false`, `capabilities.drop: ["ALL"]`.
- Apply `deploy/kubernetes.yaml` as a starting manifest, and see the deep-dive below for Linux Firecracker / KVM host isolation notes.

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
| **Qdrant** | `qdrant` | `http://127.0.0.1:6333` | Registration only in `v1.0.1` (live vector sync is `PLANNED`) |
| **Zenoh REST plugin** | `zenoh_rest` | `http://127.0.0.1:8001` | Registration only in `v1.0.1` (live REST forwarding is `PLANNED`) |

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

# 3. Take a consistent online SQLite snapshot
sqlite3 /var/lib/octopai/octopai.db ".backup '/var/backups/octopai-$(date -u +%Y%m%dT%H%M%SZ).db'"
```

Store a backup of `OCTOPAI_MASTER_KEY` separately in your secrets manager. Without it, stored provider API keys cannot be decrypted after a restore (you would need to re-enter them).

### Upgrade Procedure

1. Read [CHANGELOG.md](../CHANGELOG.md) for any breaking changes (SemVer `MAJOR` bumps only).
2. Run the backup and verification commands above.
3. Stop `octopai-node`, replace the binary and static bundles (`web/dist`, `docs/site`, `assets/brand`), and start the new version.
4. Confirm `GET /healthz` shows the new `version`, `GET /readyz` returns `ready: true` and `ledger_balanced: true`, and `GET /api/v1/bft/verify` + `GET /api/v1/ledger/verify` both return valid.

<details>
<summary><strong>Deep Dive: Running Inside a Firecracker MicroVM or Air-Gapped Network</strong></summary>

- **Air-gapped operation:** Neither `octopai-node`, the Studio UI, nor `docs/site/` loads any external CDN scripts, fonts, or telemetry beacons. Build the container image (or vendor Cargo/npm dependencies) on a connected host, transfer the image archive, and run with zero outbound internet access.
- **Firecracker / KVM isolation:** `octopai-node` does not launch Firecracker microVMs itself in `v1.0.1` (`PLANNED` for `v1.3.x`). On Linux bare metal with `/dev/kvm`, place each `octopai-node` binary and its SQLite volume inside its own Firecracker microVM (or Incus/Proxmox VM) to combine `wasmi` software isolation with hardware virtualization.
- **Reverse proxy note:** If terminating TLS at Caddy, Nginx, or Envoy, enable WebSocket upgrades for `/api/v1/voice/ws`, disable response buffering (`proxy_buffering off`) for the SSE stream `/api/v1/events`, and keep `octopai-node` bound to `127.0.0.1`.

</details>
