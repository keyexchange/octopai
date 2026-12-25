# Area H IV&V Audit — Deployment & Operations (`OctopAI v1.1.1`)

- **Audit Date:** 2026-12-25
- **Scope:** `deploy/kubernetes.yaml`, `deploy/octopai.service`, `config/local_mesh.toml`, `config/production.toml`, `.env.example`, `SECURITY.md`, operational paths in `crates/octopai-node/src/` (and supporting checks in `crates/octopai-bft/src/lib.rs`, `crates/octopai-crypto/src/lib.rs`, `crates/octopai-fabric/src/lib.rs`, `crates/octopai-sandbox/src/lib.rs`, `Containerfile`, `compose.yaml`, `Makefile`, `Cargo.toml`, `docs/INSTALLATION.md`, `docs/RADIO_LINKS.md`, `CHANGELOG.md`).
- **Evidence Standard:** Every statement is tagged **Verified** (observed directly in repository files or saved logs), **Inferred** (derived from inspected source/manifests without live cluster/systemd execution), or **Not verified** (with explicit reason).

---

## Executive Summary

- **Kubernetes (`deploy/kubernetes.yaml`):** **Verified** valid multi-document YAML syntax (4 documents) via PyYAML `yaml.safe_load_all` ([h-k8s-validate.log](../logs/h-k8s-validate.log)); schema validation via `kubectl`/`kubeconform` is **Not verified** (`kubectl` and `kubeconform` are not installed on the host and no k8s validator image is cached in Podman). Hardening posture is strong (`StatefulSet`, `runAsNonRoot: true`, UID/GID `10001`, `readOnlyRootFilesystem: true`, `drop: ["ALL"]`, `automountServiceAccountToken: false`, `RuntimeDefault` seccomp, `terminationGracePeriodSeconds: 75`), and `replicas: 1` forms a valid BFT quorum because all 8 BFT arms run in-process. Key gaps: scaling `replicas > 1` behind `Service/octopai-api` splits isolated SQLite/ledger/session state across independent pods (High), `NetworkPolicy` allows unrestricted ingress on TCP `8443` including unauthenticated `/metrics` and unrestricted egress (Medium), and `/readyz` shares the API rate-limit bucket (Medium).
- **systemd (`deploy/octopai.service`):** **Verified** by inspection against `Containerfile` and `docs/INSTALLATION.md`. Uses dedicated `octopai:octopai` user, strict filesystem/syscall/capability hardening, `TimeoutStopSec=75`, and matching binary/config/asset paths. Live systemd unit execution on Linux is **Not verified** (macOS host).
- **Configuration & `.env.example` Parity:** **Verified** programmatically ([h-config-parity.log](../logs/h-config-parity.log)) and by line-by-line review of `crates/octopai-node/src/config.rs`, `main.rs`, and `bin/octopai-cli.rs`. Zero dead/ignored TOML keys in `local_mesh.toml` or `production.toml`; all 44 `OCTOPAI_*` environment variables and `RUST_LOG` in `.env.example` match live code. `production.toml` contains zero dev shortcuts (loopback bind, TLS enabled, `allow_public_registration = false`, `force_secure_cookies = true`, fail-closed `OCTOPAI_MASTER_KEY`). Minor parity gap: `security.stream_recheck_seconds` (plus `memory.*`, `voice.*`, and `[links]` subfields) lack `OCTOPAI_*` env overrides, and `stream_recheck_seconds` is omitted from both TOML files.
- **Operability & `SECURITY.md`:** **Verified** graceful `SIGINT`/`SIGTERM` draining, SQLite WAL `0600`/`0700` permissions, crash recovery (`recover_interrupted_tasks`), `1.0.x` refusal guard (`refuse_unmigrated_1_0_database`), and degraded provider/peer/link isolation. Gaps: `tracing-subscriber` compiles `"json"` but `main.rs` emits plain text only; `/metrics` is unauthenticated and queries SQLite synchronously on async threads; `Containerfile` lacks `sqlite3` for the documented online backup command, and restore/rollback procedures are undocumented; `SECURITY.md` TL;DR says `8` Rust crates while the threat table says `9`.

---

## Findings

| ID | Severity | Area | Summary | Location |
|---|---|---|---|---|
| H-01 | High | Kubernetes | Scaling `StatefulSet/octopai` beyond 1 replica creates isolated independent nodes behind a shared `ClusterIP` Service (`octopai-api`), splitting sessions, CSRF, users, and ledgers | `deploy/kubernetes.yaml:11`, `deploy/kubernetes.yaml:144-154` |
| H-02 | Medium | Kubernetes | `NetworkPolicy` allows unrestricted ingress on TCP `8443` (exposing unauthenticated `/metrics` and `/api/v1/admin/*`) and unrestricted egress (`egress: - {}`) | `deploy/kubernetes.yaml:156-174`, `crates/octopai-node/src/routes_auth.rs:76` |
| H-03 | Medium | Operability / K8s | `/readyz` and `/metrics` are subject to `security_middleware` rate limiting (`180 req/min` prod), and `/metrics` runs 8 synchronous SQLite `COUNT(*)` queries on async worker threads | `crates/octopai-node/src/state.rs:1597-1627`, `crates/octopai-node/src/routes_auth.rs:76-119` |
| H-04 | Medium | Operability | Backup/restore & rollback gap: `Containerfile` omits `sqlite3` CLI required by `docs/INSTALLATION.md` backup steps; no built-in backup/restore CLI/API; no documented restore or rollback runbook | `Containerfile:37`, `docs/INSTALLATION.md:458-493`, `crates/octopai-node/src/db.rs:527-687` |
| H-05 | Medium | Operability | `tracing-subscriber` `"json"` feature and `tower-http` `"trace"` feature are enabled in `Cargo.toml`, but `main.rs` never enables JSON output and `build_router` has no HTTP request trace layer | `Cargo.toml:76,78`, `crates/octopai-node/src/main.rs:121-125`, `crates/octopai-node/src/lib.rs:28-218` |
| H-06 | Low | `SECURITY.md` | TL;DR claims `#![forbid(unsafe_code)]` across `8 Rust crates` while threat table states `9 workspace crates` (actual: 9 crates); reporting uses plain email only (no PGP key or GitHub advisory link) | `SECURITY.md:8,25-33,56`, `Cargo.toml:3-13` |
| H-07 | Low | Config / K8s | `security.stream_recheck_seconds` is omitted from both TOML files and `.env.example` (no env override); `memory.*`, `voice.*`, and `[links]` subfields also cannot be overridden via env in K8s (no ConfigMap mount) | `crates/octopai-node/src/config.rs:475,525-764`, `deploy/kubernetes.yaml:33-60` |
| H-08 | Low | K8s / systemd | K8s pod resource limits (`2` CPU / `1Gi`) are half of `docs/INSTALLATION.md` prod guidance (`4+` vCPU / `2-4 GB`), image `octopai:1.1.1` is unqualified/unpinned by digest, `/tmp` `emptyDir` lacks `noexec`; `octopai.service` uses optional `EnvironmentFile=-` and `PrivateDevices=yes` blocks future `[links.serial]` | `deploy/kubernetes.yaml:31,71-77,121-123`, `docs/INSTALLATION.md:25`, `deploy/octopai.service:10,21` |
| H-09 | Low | Operability | Graceful shutdown drains connections and tasks but does not run an explicit `PRAGMA wal_checkpoint(TRUNCATE)` before exit | `crates/octopai-node/src/main.rs:264-272` |

### Detailed Finding Notes

#### H-01 (High) — Multi-Replica Hazard on `StatefulSet/octopai` + `Service/octopai-api`
- **Verified:** `deploy/kubernetes.yaml:11` sets `replicas: 1` on `kind: StatefulSet` with `volumeClaimTemplates` (`ReadWriteOnce`, `10Gi` at lines `124-130`) and `OCTOPAI_NODE_ID` bound to `metadata.name` (`deploy/kubernetes.yaml:41-43`).
- **Verified:** In `crates/octopai-bft/src/lib.rs:3-18` and `crates/octopai-node/src/db.rs:766-800`, all 8 BFT validator arms (`CANONICAL_ARMS`) run in-process within a single node's SQLite database; `compose.yaml:12-14` and `docs/INSTALLATION.md:174` confirm peer links are status probes only and do not replicate tasks, users, sessions, or ledger entries.
- **Inferred:** `replicas: 1` satisfies BFT `3f+1` quorum (`n=8, f=2, q=6`). However, if an operator increases `replicas` to `2` or `3` expecting cluster HA or distributed BFT, each pod will initialize an independent database and `Service/octopai-api` (`deploy/kubernetes.yaml:144-154`) will route client requests across unrelated node states, breaking login sessions, CSRF cookies, and ledger continuity. Additionally, with `replicas: 1` and no `PodDisruptionBudget`, voluntary node drains cause downtime.

#### H-02 (Medium) — Permissive `NetworkPolicy` Ingress & Egress
- **Verified:** `deploy/kubernetes.yaml:156-174` defines `NetworkPolicy/octopai` with `ingress: [{ ports: [{ protocol: TCP, port: 8443 }] }]` (no `from` selector, permitting any source IP or pod) and `egress: [{}]` (unrestricted outbound traffic).
- **Verified:** `crates/octopai-node/src/routes_auth.rs:76-152` serves `GET /metrics` without calling `authenticate()`. `SECURITY.md:129` instructs operators to place `/metrics` and `/api/v1/admin/*` behind network ACLs or internal ingress.
- **Inferred:** Applying `deploy/kubernetes.yaml` as shipped exposes unauthenticated node counters (`/metrics`) to every pod and ingress path able to reach port `8443`, and relies solely on application-layer SSRF checks (`crates/octopai-fabric/src/lib.rs:600-885`) rather than cluster-level egress restriction.

#### H-03 (Medium) — Rate Limiting on `/readyz` & `/metrics`; Sync SQLite in `/metrics`
- **Verified:** `crates/octopai-node/src/state.rs:1597-1627` sets `is_rate_limited_route` to `true` for `path == "/readyz"` and `path == "/metrics"`, applying `security.rate_limit_per_minute` (`180` in `config/production.toml:26`). By contrast, `/healthz` is excluded from rate limiting.
- **Verified:** `crates/octopai-node/src/routes_auth.rs:76-119` (`metrics`) acquires `state.db.lock()` directly in the `async fn` and executes 8 `SELECT COUNT(*)` / `MAX(height)` queries without `tokio::task::spawn_blocking`, whereas `readyz` (`routes_auth.rs:58-63`) and `status` (`routes_auth.rs:156`) offload blocking SQLite work to `spawn_blocking`.
- **Inferred:** Behind a shared proxy or NAT without `OCTOPAI_TRUSTED_PROXIES`, API traffic sharing a bucket with kubelet `/readyz` or Prometheus `/metrics` scrapes can trigger `429 Too Many Requests` and mark the pod unready.

#### H-04 (Medium) — Backup/Restore Tooling & Rollback Runbook Gaps
- **Verified:** `docs/INSTALLATION.md:458-475` documents online backup via `sqlite3 /var/lib/octopai/octopai.db ".backup ..."`, while `Containerfile:37` installs only `ca-certificates curl tzdata` (no `sqlite` package). Neither `crates/octopai-node/src/bin/octopai-cli.rs` nor `crates/octopai-node/src/lib.rs` implements a backup or restore subcommand/endpoint.
- **Verified:** `docs/INSTALLATION.md:458-493` and `CHANGELOG.md` contain no restore procedure (e.g., removing stale `-wal`/`-shm` files before restoring `.db`, setting `0600` permissions, and pairing with `OCTOPAI_MASTER_KEY`) and no rollback procedure for schema upgrades (`db.rs:527-687` implements additive `migrate_v1_1` only).

#### H-05 (Medium) — Unused Structured JSON Logging & HTTP Trace Features
- **Verified:** `Cargo.toml:78` enables `tracing-subscriber = { version = "0.3", features = ["env-filter", "json"] }` and `Cargo.toml:76` enables `tower-http` `"trace"`.
- **Verified:** `crates/octopai-node/src/main.rs:121-125` initializes `tracing_subscriber::fmt().with_env_filter(...).init()` with no `.json()` formatter branch or env/config toggle, and `crates/octopai-node/src/lib.rs:28-218` does not mount `tower_http::trace::TraceLayer`.

#### H-06 (Low) — `SECURITY.md` Crate Count Drift & Reporting Channels
- **Verified:** `SECURITY.md:8` states `#![forbid(unsafe_code)] across all 8 Rust crates`, whereas `SECURITY.md:56` states `all 9 workspace crates; zero build.rs scripts`. `Cargo.toml:3-13` lists 9 crates (`octopai-link` is the 9th), and all 9 enforce `#![forbid(unsafe_code)]` with zero `build.rs` scripts.
- **Verified:** `SECURITY.md:25-33` provides a usable private reporting channel (`ash@keyexchange.org`, 48h initial ack, 5 business-day triage, 90-day disclosure window), but omits a PGP key and GitHub Private Vulnerability Reporting URL.

#### H-07 (Low) — Configuration Env Override & ConfigMap Gaps
- **Verified:** `crates/octopai-node/src/config.rs:475` defines `SecurityConfig::stream_recheck_seconds` (default `30`, validated `1..=3600` at `config.rs:789`), which is omitted from `config/local_mesh.toml`, `config/production.toml`, `.env.example`, and `AppConfig::apply_env()`.
- **Verified:** `memory.working_budget_tokens`, `voice.*` (`budget_ms`, `stt_budget_ms`, `reason_budget_ms`, `tts_budget_ms`), and `[links]` subfields (other than `links.enabled` via `OCTOPAI_LINKS_ENABLED`) have no `OCTOPAI_*` env overrides in `config.rs:525-764`, and `deploy/kubernetes.yaml` mounts no ConfigMap over `/etc/octopai/production.toml` (baked into the image at `Containerfile:48`).

#### H-08 (Low) — Manifest Sizing, Image Pinning, `emptyDir`, and systemd Edge Cases
- **Verified:** `deploy/kubernetes.yaml:71-77` caps pod resources at `cpu: "2", memory: "1Gi"`, below `docs/INSTALLATION.md:25` production sizing (`4+ vCPU, 2–4 GB RAM`). `deploy/kubernetes.yaml:31` references `image: octopai:1.1.1` without registry prefix or `@sha256:` digest, and `tmp` `emptyDir` (`deploy/kubernetes.yaml:121-123`) has `sizeLimit: 64Mi` without `noexec` (unlike `compose.yaml:53`).
- **Verified:** `deploy/octopai.service:10` uses `EnvironmentFile=-/etc/octopai/octopai.env` (leading `-` suppresses missing-file failure; `octopai-node` still fails closed in `production` mode when `OCTOPAI_MASTER_KEY` is missing). `deploy/octopai.service:21` sets `PrivateDevices=yes`, which blocks serial ports if `[links.serial]` is enabled later.

#### H-09 (Low) — No Explicit WAL Checkpoint on Shutdown
- **Verified:** `crates/octopai-node/src/main.rs:235-272` catches `SIGINT`/`SIGTERM`, closes SSE/WS/links via `state.begin_shutdown()`, waits up to `10s` for TLS connections, and calls `state.drain_tasks(task_drain)`. It does not run `PRAGMA wal_checkpoint(TRUNCATE)` before `main()` exits; if `drain_tasks` times out (`unfinished > 0`) or a detached Tokio task still holds `Arc<AppState>`, uncommitted WAL frames rely on `recover_interrupted_tasks` at next start (`db.rs:149-158`).

---

## 1. Kubernetes Manifest Audit (`deploy/kubernetes.yaml`)

- **Validation Status:**
  - `kubectl`, `kubeconform`, `kubeval`, and `yamllint` are not installed on the host and no k8s schema validator image exists in local Podman storage (**Not verified** for K8s OpenAPI schema conformance; see [h-k8s-validate.log](../logs/h-k8s-validate.log)).
  - **Verified:** Python `yaml.safe_load_all` parsed all 4 YAML documents without syntax errors (`StatefulSet/octopai`, `Service/octopai`, `Service/octopai-api`, `NetworkPolicy/octopai`).

| Audit Dimension | Manifest Setting (`deploy/kubernetes.yaml`) | Verification Result & Notes | Status |
|---|---|---|---|
| Image tag vs `VERSION` | `image: octopai:1.1.1` (`L31`), `app.kubernetes.io/version: "1.1.1"` (`L7`) | Matches `VERSION` (`1.1.1`); unqualified image name, not digest-pinned (`H-08`) | **Verified** |
| `imagePullPolicy` | `IfNotPresent` (`L32`) | Appropriate for local/custom builds; mutable remote tags risk stale caches | **Verified** |
| Resources | Requests `250m` CPU / `256Mi` RAM; Limits `2` CPU / `1Gi` RAM (`L71-77`) | Present; below `docs/INSTALLATION.md:25` prod recommendation (`4+` vCPU / `2-4 GB`) (`H-08`) | **Verified** |
| Probes vs real routes | `startupProbe` (`/healthz`), `livenessProbe` (`/healthz`), `readinessProbe` (`/readyz`) on `https` (`8443`) (`L78-104`) | Both routes exist (`lib.rs:32-33`); `/readyz` checks DB `SELECT 1`, BFT quorum, and `fast_ledger_health()`, returning `200`/`503` (`routes_auth.rs:46-74`); `/readyz` is rate-limited (`H-03`) | **Verified** |
| `securityContext` | Pod: `runAsNonRoot: true`, `runAsUser/Group/fsGroup: 10001`, `RuntimeDefault` seccomp (`L20-27`); Container: `allowPrivilegeEscalation: false`, `readOnlyRootFilesystem: true`, `capabilities.drop: ["ALL"]` (`L61-65`), `automountServiceAccountToken: false` (`L18`) | Matches UID/GID `10001` in `Containerfile:38-41`; strong least-privilege posture | **Verified** |
| Secrets & ConfigMaps | `OCTOPAI_MASTER_KEY` via `secretKeyRef: octopai-secrets/master-key` (`L51-56`); TLS via `secretName: octopai-tls` with `defaultMode: 288` (`0440`) (`L116-120`); no ConfigMap | `0440` + `fsGroup: 10001` allows non-root read of `tls.key`; `production.toml` baked in image, placeholder `octopai.example.com` in env (`L44-47`) (`H-07`) | **Verified** |
| `NetworkPolicy` | Ingress TCP `8443` (any `from`); Egress `{}` (`L156-174`) | Over-permissive ingress exposes unauthenticated `/metrics`; unrestricted egress (`H-02`) | **Verified** |
| Replicas vs BFT quorum & StatefulSet | `kind: StatefulSet`, `replicas: 1` (`L2,11`) | `1` pod forms valid BFT quorum (`n=8, f=2, q=6` in-process); scaling `>1` breaks session/ledger unity (`H-01`) | **Verified** / **Inferred** |
| Persistent storage | `volumeClaimTemplates`: `ReadWriteOnce`, `10Gi` mounted at `/var/lib/octopai` (`L106-107,124-130`); `/tmp` `emptyDir` `64Mi` (`L112-113,121-123`) | Correct for SQLite WAL; `StatefulSet` preserves identity and per-pod PVC | **Verified** |
| Update strategy / PDB | `updateStrategy` omitted (defaults to `RollingUpdate`); no `PodDisruptionBudget` | Acceptable at `replicas: 1`; no PDB means voluntary drains cause outage (`H-01`) | **Verified** |
| Service vs Container ports | Container `https: 8443` (`OCTOPAI_BIND=0.0.0.0:8443`); `Service/octopai` (headless `443 -> https`); `Service/octopai-api` (`ClusterIP 443 -> https`) (`L34-40,132-154`) | Ports align cleanly; headless service matches `serviceName: octopai` | **Verified** |
| Graceful termination | `terminationGracePeriodSeconds: 75` (`L19`) | Exceeds `10s` TLS drain + `52s` default (`60s` max) task drain (`main.rs:166-173,236-239`) | **Verified** |

---

## 2. systemd Unit Audit (`deploy/octopai.service`)

- **Runtime Execution:** **Not verified** (audited on macOS; no Linux `systemd` host in scope).
- **Directive Audit (Verified against `deploy/octopai.service`, `Containerfile`, `Makefile`, `docs/INSTALLATION.md:107-112,366-428`):**
  - `User=octopai`, `Group=octopai` (`L8-9`), `WorkingDirectory=/var/lib/octopai` (`L16`), `UMask=0077` (`L44`).
  - `ExecStart=/usr/local/bin/octopai-node --config /etc/octopai/production.toml` (`L11`): Matches `Containerfile:43,48` and `docs/INSTALLATION.md:107-112`. Note that `Makefile` `build-rust` (`Makefile:31-32`) builds `target/release/octopai-node` and `octopai-cli` with no `install` target; copying files to `/usr/local/bin`, `/opt/octopai`, and `/etc/octopai` is manual.
  - `EnvironmentFile=-/etc/octopai/octopai.env` (`L10`): Optional `-` prefix means missing env file won't abort systemd directly, though `octopai-node` fails closed on missing `OCTOPAI_MASTER_KEY` in production (`H-08`).
  - `Restart=on-failure`, `RestartSec=3`, `TimeoutStopSec=75`, `LimitNOFILE=65536` (`L12-15`): `TimeoutStopSec=75` safely covers the node's `10s` TLS drain + up to `60s` task drain.
  - Hardening (`L19-43`): `NoNewPrivileges=yes`, `PrivateTmp=yes`, `PrivateDevices=yes`, `PrivateIPC=yes`, `ProtectSystem=strict`, `ProtectHome=yes`, `ProtectKernelTunables=yes`, `ProtectKernelModules=yes`, `ProtectKernelLogs=yes`, `ProtectClock=yes`, `ProtectHostname=yes`, `ProtectControlGroups=yes`, `ProtectProc=invisible`, `ProcSubset=pid`, `ReadOnlyPaths=/etc/octopai /opt/octopai`, `ReadWritePaths=/var/lib/octopai`, empty `CapabilityBoundingSet=` / `AmbientCapabilities=`, `LockPersonality=yes`, `MemoryDenyWriteExecute=yes`, `RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX`, `RestrictNamespaces=yes`, `RestrictRealtime=yes`, `RestrictSUIDSGID=yes`, `SystemCallArchitectures=native`, `SystemCallFilter=@system-service`.
  - **Inferred compatibility checks:** `wasmi` in `crates/octopai-sandbox/src/lib.rs` is a pure-Rust interpreter with no JIT (`SECURITY.md:136`), compatible with `MemoryDenyWriteExecute=yes`. Port `8443` requires no capabilities (`CapabilityBoundingSet=` safe). However, `ReadOnlyPaths=/etc/octopai /opt/octopai` requires both paths to exist prior to unit start (`docs/INSTALLATION.md:382`), and `PrivateDevices=yes` will block `/dev/tty*` if `[links.serial]` is enabled later (`H-08`).

---

## 3. Config & `.env.example` Key Parity

**Verified** via `tomllib` + source scan ([h-config-parity.log](../logs/h-config-parity.log)) and direct inspection of `crates/octopai-node/src/config.rs`, `main.rs`, and `bin/octopai-cli.rs`.

- **Dead / Ignored Keys:** **0** in `config/local_mesh.toml`, `config/production.toml`, and `.env.example`.
- **Production Safety Check (`config/production.toml`):** **Verified** safe baseline — `environment = "production"`, `bind = "127.0.0.1:8443"`, `allowed_origins = ["https://octopai.example.com"]` (placeholder domain; no `*`), `allow_private_upstreams = false`, `allow_public_registration = false`, `force_secure_cookies = true`, `[tls]` cert and key both configured, `links.enabled = false`, and `OCTOPAI_MASTER_KEY` required at startup (no default key/password). Note `daily_spend_limit_usd_micros = 0` (unlimited by default; operators using paid APIs should set an explicit cap).
- **Precedence (`config.rs:514-764`, `main.rs:128-144`):** **Verified** `Code Defaults < TOML file < OCTOPAI_* Env Vars < CLI Flags` (`--config`/`OCTOPAI_CONFIG`, `--bind`, `--node-id`, `--data-dir`, `--tls-cert`, `--tls-key`), followed by fail-closed `cfg.validate()`.

### Complete Config & Environment Variable Parity Table

| Section / Key | `local_mesh.toml` | `production.toml` | `.env.example` | Code (`config.rs` / `main.rs` / `cli`) |
|---|---|---|---|---|
| `[node].id` | `"node-alpha"` | `"octopai-prod-01"` | `OCTOPAI_NODE_ID` | `NodeConfig.id`, `--node-id` |
| `[node].fabric_name` | `"keyexchange-local"` | `"keyexchange-mainnet"` | `OCTOPAI_FABRIC_NAME` | `NodeConfig.fabric_name` |
| `[node].environment` | `"development"` | `"production"` | `OCTOPAI_ENV` | `NodeConfig.environment` |
| `[node].bind` | `"127.0.0.1:8080"` | `"127.0.0.1:8443"` | `OCTOPAI_BIND` | `NodeConfig.bind`, `--bind` |
| `[node].public_url` | *(omitted -> `None`)* | *(commented)* | `OCTOPAI_PUBLIC_URL` *(commented)* | `NodeConfig.public_url` |
| `[node].data_dir` | `"./data"` | `"/var/lib/octopai"` | `OCTOPAI_DATA_DIR` | `NodeConfig.data_dir`, `--data-dir` |
| `[node].web_dir` | `"./web/dist"` | `"/opt/octopai/web"` | `OCTOPAI_WEB_DIR` *(commented)* | `NodeConfig.web_dir` |
| `[node].docs_dir` | `"./docs/site"` | `"/opt/octopai/docs"` | `OCTOPAI_DOCS_DIR` *(commented)* | `NodeConfig.docs_dir` |
| `[node].brand_dir` | `"./assets/brand"` | `"/opt/octopai/brand"` | `OCTOPAI_BRAND_DIR` *(commented)* | `NodeConfig.brand_dir` |
| `[security].allowed_origins` | `["http://127.0.0.1:8080", ...]` | `["https://octopai.example.com"]` | `OCTOPAI_ALLOWED_ORIGINS` *(commented)* | `SecurityConfig.allowed_origins` |
| `[security].trusted_proxies` | *(omitted -> `[]`)* | *(omitted -> `[]`)* | `OCTOPAI_TRUSTED_PROXIES` *(commented)* | `SecurityConfig.trusted_proxies` |
| `[security].session_ttl_seconds` | `28800` | `14400` | *(TOML/default only)* | `SecurityConfig.session_ttl_seconds` |
| `[security].session_idle_seconds` | `3600` | `1800` | *(TOML/default only)* | `SecurityConfig.session_idle_seconds` |
| `[security].rate_limit_per_minute` | `240` | `180` | `OCTOPAI_RATE_LIMIT_PER_MINUTE` *(commented)* | `SecurityConfig.rate_limit_per_minute` |
| `[security].auth_rate_limit_per_minute` | `30` | `15` | `OCTOPAI_AUTH_RATE_LIMIT_PER_MINUTE` *(commented)* | `SecurityConfig.auth_rate_limit_per_minute` |
| `[security].allow_private_upstreams` | `false` | `false` | `OCTOPAI_ALLOW_PRIVATE_UPSTREAMS` | `SecurityConfig.allow_private_upstreams` |
| `[security].allow_public_registration` | `true` | `false` | `OCTOPAI_ALLOW_PUBLIC_REGISTRATION` *(commented)* | `SecurityConfig.allow_public_registration` |
| `[security].max_registered_workspaces` | `100` | `100` | `OCTOPAI_MAX_REGISTERED_WORKSPACES` *(commented)* | `SecurityConfig.max_registered_workspaces` |
| `[security].force_secure_cookies` | *(omitted -> `false`)* | `true` | `OCTOPAI_FORCE_SECURE_COOKIES` *(commented)* | `SecurityConfig.force_secure_cookies` |
| `[security].max_streams_total` | `256` | `256` | `OCTOPAI_MAX_STREAMS_TOTAL` *(commented)* | `SecurityConfig.max_streams_total` |
| `[security].max_streams_per_user` | `8` | `8` | `OCTOPAI_MAX_STREAMS_PER_USER` *(commented)* | `SecurityConfig.max_streams_per_user` |
| `[security].stream_recheck_seconds` | **Omitted** (`30` default) | **Omitted** (`30` default) | **No env var** (`H-07`) | `SecurityConfig.stream_recheck_seconds` |
| `[tls].cert_path` | *(commented)* | `"/etc/octopai/tls/tls.crt"` | `OCTOPAI_TLS_CERT` *(commented)* | `TlsConfig.cert_path`, `--tls-cert` |
| `[tls].key_path` | *(commented)* | `"/etc/octopai/tls/tls.key"` | `OCTOPAI_TLS_KEY` *(commented)* | `TlsConfig.key_path`, `--tls-key` |
| `[memory].working_budget_tokens` | `4096` | `8192` | **No env var** (`H-07`) | `MemoryConfig.working_budget_tokens` |
| `[voice].{budget,stt,reason,tts}_ms` | `300, 150, 50, 100` | `300, 150, 50, 100` | **No env vars** (`H-07`) | `VoiceConfig.*` |
| `[providers].memory_sharing` | `"local_only"` | `"local_only"` | `OCTOPAI_MEMORY_SHARING` *(commented)* | `ProvidersConfig.memory_sharing` |
| `[providers].max_reference_chars` | `8000` | `8000` | `OCTOPAI_MAX_REFERENCE_CHARS` *(commented)* | `ProvidersConfig.max_reference_chars` |
| `[providers].max_output_tokens` | `1024` | `1024` | `OCTOPAI_MAX_OUTPUT_TOKENS` *(commented)* | `ProvidersConfig.max_output_tokens` |
| `[providers].execute_timeout_secs` | `30` | `30` | `OCTOPAI_EXECUTE_TIMEOUT_SECS` *(commented)* | `ProvidersConfig.execute_timeout_secs` |
| `[providers].daily_spend_limit_usd_micros` | `0` | `0` | `OCTOPAI_DAILY_SPEND_LIMIT_USD_MICROS` *(commented)* | `ProvidersConfig.daily_spend_limit_usd_micros` |
| `[background].slots` | `16` | `16` | `OCTOPAI_BACKGROUND_SLOTS` *(commented)* | `BackgroundConfig.slots` |
| `[background].execute_timeout_secs` | `600` | `600` | `OCTOPAI_BACKGROUND_EXECUTE_TIMEOUT_SECS` *(commented)* | `BackgroundConfig.execute_timeout_secs` |
| `[review].refund_on_reject` | `true` | `true` | `OCTOPAI_REVIEW_REFUND_ON_REJECT` *(commented)* | `ReviewConfig.refund_on_reject` |
| `[review].default_reviewers` | `2` | `2` | `OCTOPAI_REVIEW_DEFAULT_REVIEWERS` *(commented)* | `ReviewConfig.default_reviewers` |
| `[review].timeout_secs` | `20` | `20` | `OCTOPAI_REVIEW_TIMEOUT_SECS` *(commented)* | `ReviewConfig.timeout_secs` |
| `[trust].completed_delta` | `0.002` | `0.002` | `OCTOPAI_TRUST_COMPLETED_DELTA` *(commented)* | `TrustConfig.completed_delta` |
| `[trust].approved_delta` | `0.005` | `0.005` | `OCTOPAI_TRUST_APPROVED_DELTA` *(commented)* | `TrustConfig.approved_delta` |
| `[trust].rejected_delta` | `-0.02` | `-0.02` | `OCTOPAI_TRUST_REJECTED_DELTA` *(commented)* | `TrustConfig.rejected_delta` |
| `[trust].free_rejections_per_day` | `3` | `3` | `OCTOPAI_TRUST_FREE_REJECTIONS_PER_DAY` *(commented)* | `TrustConfig.free_rejections_per_day` |
| `[trust].slash_delta` | `-0.35` | `-0.35` | `OCTOPAI_TRUST_SLASH_DELTA` *(commented)* | `TrustConfig.slash_delta` |
| `[trust].min` | `0.10` | `0.10` | `OCTOPAI_TRUST_MIN` *(commented)* | `TrustConfig.min` |
| `[trust].max` | `0.999` | `0.999` | `OCTOPAI_TRUST_MAX` *(commented)* | `TrustConfig.max` |
| `[trust].rehabilitate_floor` | `0.80` | `0.80` | `OCTOPAI_TRUST_REHABILITATE_FLOOR` *(commented)* | `TrustConfig.rehabilitate_floor` |
| `[links].enabled` | `false` | `false` | `OCTOPAI_LINKS_ENABLED` *(commented)* | `LinksConfig.enabled` |
| `[links].{device_key_file, ...}` | *(commented)* | *(commented)* | **No env vars** (`H-07`) | `LinksConfig.*`, `UdpLinkConfig`, `SerialLinkConfig` |
| *(Env/CLI only)* | N/A | N/A | `OCTOPAI_CONFIG` *(commented)* | `Cli.config` (`main.rs:39`) |
| *(Env only)* | N/A | N/A | `OCTOPAI_MASTER_KEY` *(commented)* | `AppConfig::resolve_master_key()` (`config.rs:856`) |
| *(CLI Env only)* | N/A | N/A | `OCTOPAI_URL`, `OCTOPAI_API_KEY` *(commented)* | `octopai-cli.rs:26,30` |
| *(Logging Env)* | N/A | N/A | `RUST_LOG=info,octopai=info` | `EnvFilter::try_from_default_env()` (`main.rs:123`) |

---

## 4. Operability Audit

| Topic | Observed Implementation & Behavior | Status |
|---|---|---|
| **Logging & secret redaction** | `tracing_subscriber::fmt()` with `EnvFilter` (`RUST_LOG`, default `info,octopai=info`) (`main.rs:121-125`). No JSON log output despite `json` feature in `Cargo.toml:78` (`H-05`). No `TraceLayer` for HTTP access logs. Verified across all `tracing::` calls in `crates/octopai-node/src/` that passwords, `OCTOPAI_MASTER_KEY`, session tokens, and provider API keys are never logged. | **Verified** |
| **Metrics (`/metrics`)** | `GET /metrics` (`lib.rs:34`, `routes_auth.rs:76-152`) returns 9 Prometheus `text/plain; version=0.0.4` gauges/counters (`octopai_uptime_seconds`, `octopai_arms_healthy`, `octopai_tasks_total`, `octopai_bft_height`, `octopai_bft_slashes_total`, `octopai_ledger_entries_total`, `octopai_memory_items_total`, `octopai_wasm_runs_total`, `octopai_marketplace_products_total`). Unauthenticated, rate-limited, and queries SQLite synchronously on async threads (`H-02`, `H-03`). No HTTP latency/status, active stream, USD spend, or `[links]` metrics. | **Verified** |
| **Graceful shutdown** | `shutdown_signal()` handles `SIGINT` (`ctrl_c`) and `SIGTERM` (`main.rs:98-116`). Calls `state.begin_shutdown()` (closes SSE, WS, `[links]`, and stops background tasks with `StopReason::Shutdown`), drains TLS connections up to `10s` (`main.rs:236`), and calls `state.drain_tasks(task_drain)` (`execute_timeout_secs + review.timeout_secs + 2`s, `main.rs:166-173,264`). No explicit `wal_checkpoint` before exit (`H-09`). | **Verified** |
| **Data directory layout** | `data_dir` (`0700` on Unix) holds `octopai.db`, `octopai.db-wal`, and `octopai.db-shm` (all `0600`, `db.rs:76-123`). Non-production runs without `OCTOPAI_MASTER_KEY` also write `<data_dir>/.dev_master_key` (`0600`, `config.rs:869-907`). | **Verified** |
| **Backup & restore** | `docs/INSTALLATION.md:458-475` documents `sqlite3 .backup` + `/api/v1/bft/verify`, `/api/v1/ledger/verify`, `/api/v1/ledger/anchor`, and saving `OCTOPAI_MASTER_KEY`. Neither `octopai-cli` nor `octopai-node` implements backup/restore; `Containerfile` lacks `sqlite3`; restore procedure is undocumented (`H-04`). | **Verified** |
| **Upgrade & rollback** | `db.rs:163-687` runs idempotent DDL + `migrate_v1_1` (`add_column_if_missing`, append-only triggers) and stamps `node_meta.data_format = "2"`. `refuse_unmigrated_1_0_database()` (`db.rs:495-520`) refuses `1.0.x` DBs containing `bft_blocks` or `mandates` read-only without mutating disk. No rollback guide or down-migration exists (`H-04`). | **Verified** |
| **Peer / provider / link down** | **Peers:** `probe_peer` (`routes_protocols.rs:956-1035`) times out at `5s` and sets `peers.status = 'unreachable'` without affecting local tasks. **LLM providers:** `pipeline.rs:1340-1370` aborts the task cleanly via `abort_reserved_task()`, refunding escrow/mandate and recording failed `model_calls`; failed reviewer calls degrade to `abstain` (`pipeline.rs:1639-1657`). **Direct `[links]`:** UDP bind/key errors fail loudly at startup (`links.rs:136-156`), while missing serial ports retry later; unreachable peers drop events after per-peer `IN_FLIGHT=256` cap without blocking healthy peers (`links.rs:416-439`, `docs/RADIO_LINKS.md:107,120-124`). | **Verified** |

---

## 5. `SECURITY.md` Verification

- **Reporting Process (`SECURITY.md:7,25-33`):** Usable email contact (`ash@keyexchange.org`), clear scope/triage timelines (48h ack, 5 business days triage, 90-day disclosure window), and credit policy; lacks PGP key and GitHub Private Advisory link (`H-06`). **Verified**.
- **Security Posture Claims vs Code:**

| `SECURITY.md` Claim | Code Evidence | Status |
|---|---|---|
| `#![forbid(unsafe_code)]` in all 9 workspace crates; zero `build.rs` (`L56`) vs `8 Rust crates` (`L8`) | All 9 `crates/*/src/lib.rs` (and `octopai-node/src/main.rs`) contain `#![forbid(unsafe_code)]`; zero `build.rs` files (`H-06`) | **Verified** (with `L8` typo) |
| Argon2id (`19 MiB, t=2, p=1`), 12–256 char policy, bounded 10,000-bucket limiter, `/64` IPv6, `OCTOPAI_TRUSTED_PROXIES`, password change ends sessions & keys (`L57`) | `octopai-crypto/src/lib.rs:535-605` (`Params::new(19_456, 2, 1, None)`, 12–256 chars); `state.rs:106-215,1538-1627`; `routes_auth.rs:647-664` | **Verified** |
| BLAKE3-hashed opaque session tokens, `HttpOnly`, `SameSite=Lax`, `Path=/`, `__Host-` + `Secure` over HTTPS, logout invalidates all sessions (`L58`) | `routes_auth.rs:289-330,581-598`; `state.rs:782-795,1480-1525` | **Verified** |
| CSRF `GET /api/v1/auth/csrf`, `X-CSRF-Token` on cookie `POST`, `voice/ws` fails closed (`403`) on missing/cross-origin `Origin` (`L59`) | `routes_auth.rs:169-250`; `state.rs:1388-1400`; `routes_protocols.rs:1343-1366` | **Verified** |
| Strict CSP header (`L60`) | Exact CSP string verified in `state.rs:1656-1662`; `web/` DOM call audit (`innerHTML`, etc.) is **Not verified** here (covered by Area D) | **Verified** (header) / **Not verified** (`web/` DOM) |
| `X-Frame-Options: DENY`, `nosniff`, `no-referrer`, `Permissions-Policy`, `COOP: same-origin`, `Cache-Control: no-store` on API responses (`L61`) | `state.rs:1636-1673` | **Verified** |
| 100% parameterized SQLite queries & generic error JSON (`L62`) | `db.rs` uses `params![...]` (only static column/table identifiers formatted internally); `error.rs:106-142` | **Verified** |
| RBAC (`admin > operator > agent > viewer`), `workspace_id` checks, `ws_<id>` isolation (`L63`) | `state.rs:34-57`; `routes_auth.rs:509-578` | **Verified** |
| Canonical path-boundary static serving, dotfiles blocked (`L64`) | `routes_protocols.rs:1577-1668` (`safe_resolve`) | **Verified** |
| Wasm `\0asm\x01\0\0\0`, 256 KiB cap, `wasmi`, 0 host imports, fuel + page cap (`L65`) | `octopai-sandbox/src/lib.rs:24-30,86-101` | **Verified** |
| BFT Ed25519 votes, `>2/3` quorum (`6/8`), equivocation slash to `acct:slash-pool`, quarantine (`L66`) | `octopai-bft/src/lib.rs:105-120,335-465`; `state.rs:845-925` | **Verified** |
| SSRF DNS pinning (`resolve_to_addrs`), redirect block, metadata/private IP block, Gemini model regex (`L68`) | `octopai-fabric/src/lib.rs:600-885`; `state.rs:107-120` | **Verified** |
| AES-256-GCM sealed provider keys, `has_api_key`/`key_hint` only, excluded from `/api/v1/audit` (`L69`) | `routes_protocols.rs:1049-1237` | **Verified** |
| Hybrid Ed25519 + ML-DSA-65 signatures (`L70`) | `octopai-bft/src/lib.rs:367-390`; `db.rs:690-721` | **Verified** |
| `[links]` Noise `KK`, 600 events/min/device, `role=node`, default workspace (`L71-72`) | `crates/octopai-node/src/links.rs:36,463-513`; Noise `KK` implementation in `crates/octopai-link` internals **Not verified** here (covered by Area B) | **Verified** (`links.rs`) / **Not verified** (`octopai-link`) |

---

## Files Reviewed & Artifacts

- **Manifests, Configs, & Docs:** `deploy/kubernetes.yaml`, `deploy/octopai.service`, `config/local_mesh.toml`, `config/production.toml`, `.env.example`, `SECURITY.md`, `Containerfile`, `compose.yaml`, `Makefile`, `Cargo.toml`, `VERSION`, `.github/workflows/ci.yml`, `CHANGELOG.md`, `docs/INSTALLATION.md`, `docs/RADIO_LINKS.md`.
- **Rust Source:** `crates/octopai-node/Cargo.toml`, `crates/octopai-node/src/config.rs`, `crates/octopai-node/src/main.rs`, `crates/octopai-node/src/lib.rs`, `crates/octopai-node/src/links.rs`, `crates/octopai-node/src/state.rs`, `crates/octopai-node/src/db.rs`, `crates/octopai-node/src/error.rs`, `crates/octopai-node/src/routes_auth.rs`, `crates/octopai-node/src/routes_fabric.rs`, `crates/octopai-node/src/routes_protocols.rs`, `crates/octopai-node/src/pipeline.rs`, `crates/octopai-node/src/bin/octopai-cli.rs`, `crates/octopai-bft/src/lib.rs`, `crates/octopai-crypto/src/lib.rs`, `crates/octopai-fabric/src/lib.rs`, `crates/octopai-sandbox/src/lib.rs`.
- **Saved Logs:**
  - [h-k8s-validate.log](../logs/h-k8s-validate.log)
  - [h-config-parity.log](../logs/h-config-parity.log)
  - [h-ops-checks.log](../logs/h-ops-checks.log)
