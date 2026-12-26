# Developer Guide

**Authors:** [Ash Mozano](https://github.com/amozano) and [Lars Mæhlum](https://github.com/maehluml) · **Version:** `2.0.0` · **License:** [Apache-2.0](../LICENSE)

> **TL;DR**
> - OctopAI is an **9-crate [Rust](https://rustup.rs/) workspace** (`#![forbid(unsafe_code)]`, zero `build.rs`) paired with a **React 19 + Vite + Tailwind CSS v4 + TypeScript** Studio (`web/`, requires [Node.js](https://nodejs.org/en/download) `20.19+` or `22.12+` and [npm](https://docs.npmjs.com/downloading-and-installing-node-js-and-npm)) and a zero-dependency **Docs SPA** (`docs/site/`).
> - Two binaries ship from `crates/octopai-node`: `octopai-node` (Axum 0.8 + `rustls` TLS 1.3 / 1.2 + [SQLite](https://www.sqlite.org/download.html) WAL) and `octopai-cli`.
> - Extend OctopAI with **custom Wasm actors** (zero host imports, `<= 256 KiB`), **custom arms** (`POST /api/v1/arms`), **MCP/A2A tools**, or **SSRF-guarded provider adapters**.

---

## 1. Workspace Crate Map

Every crate in `crates/` enforces `#![forbid(unsafe_code)]` and avoids `build.rs` build scripts for fast, auditable, reproducible compilation.

```mermaid
flowchart TB
  NODE["octopai-node (Axum 0.8 · TLS 1.3 / 1.2 · SQLite WAL · CLI)"]
  FAB["octopai-fabric (8-Arm Router · Mesh · MCP · A2A · Voice · Adapters)"]
  BFT["octopai-bft (Consensus · QC · Slashing)"]
  LED["octopai-ledger (i128 · Escrow · AP2 · x402 · Market)"]
  MEM["octopai-memory (3-Tier Paging · Hybrid Search)"]
  SBX["octopai-sandbox (wasmi · Fuel · Built-in Kernels)"]
  LNK["octopai-link (Direct Links · Sessions · Relaying)"]
  COD["octopai-codec (TOON 1.0 · Graphlink v2)"]
  CRY["octopai-crypto (Ed25519 · ML-DSA-65 · BLAKE3 · Argon2id · AES-GCM)"]

  NODE --> FAB
  NODE --> BFT
  NODE --> LED
  NODE --> MEM
  NODE --> SBX
  NODE --> LNK
  NODE --> COD
  NODE --> CRY
  FAB --> COD
  FAB --> CRY
  BFT --> CRY
  LED --> CRY
  MEM --> COD
  SBX --> CRY
  LNK --> CRY
```

| Crate | Path | Responsibility | Status |
|---|---|---|---|
| `octopai-crypto` | `crates/octopai-crypto` | Ed25519, FIPS 204 ML-DSA-65 hybrid signatures, `did:key`, BLAKE3 + Merkle trees, Argon2id, AES-256-GCM sealing, attenuable capability tokens, CSPRNG, constant-time equality | `IMPLEMENTED` |
| `octopai-codec` | `crates/octopai-codec` | Lossless TOON 1.0 encoder/decoder, Graphlink v2 vector & context-delta codec (`f32`, `i8`, `bit1`, `lz4_flex`, BLAKE3), byte & token telemetry | `IMPLEMENTED` |
| `octopai-bft` | `crates/octopai-bft` | `Propose` / `Prevote` / `Precommit` state machine, fast-path QC, view change, equivocation detection, slashing proofs, Merkle-linked block chain | `IMPLEMENTED` |
| `octopai-ledger` | `crates/octopai-ledger` | `i128` micro-KEX double-entry ledger, 2-phase escrow, AP2 mandates, `x402` challenge/verify, Value-Add Product marketplace, provenance DAG, dynamic pricing, Merkle anchor export | `IMPLEMENTED` |
| `octopai-memory` | `crates/octopai-memory` | 3-tier OS-paged memory (Working / Semantic / Archival), 256-d deterministic encoder, 1-bit binary prefilter, lexical + cosine hybrid search, TOON+LZ4 paging | `IMPLEMENTED` |
| `octopai-sandbox` | `crates/octopai-sandbox` | [`wasmi`](https://github.com/wasmi-labs/wasmi) fuel-metered Wasm runtime, linear-memory page limiter, 4 built-in `.wasm` kernels, custom `.wasm` validator/runner | `IMPLEMENTED` |
| `octopai-fabric` | `crates/octopai-fabric` | 8-arm registry, 5-strategy `O(N+M)` router, circuit breakers, Zenoh-style key-expression mesh, MCP `2026-07-28` hub, A2A `1.0` handler, 300 ms voice-loop budgeter, SSRF-guarded adapters | `IMPLEMENTED` |
| `octopai-link` | `crates/octopai-link` | Direct links between enrolled devices: certificates, Noise sessions, relaying, packets, UDP and byte-stream drivers. The `ble` feature adds a Bluetooth LE driver that has not been tested on hardware | `IMPLEMENTED` (Bluetooth `UNTESTED`) |
| `octopai-node` | `crates/octopai-node` | `octopai-node` HTTP/TLS/SSE/WS server, SQLite WAL persistence, auth/RBAC/CSRF/rate-limit/CSP, static serving, and `octopai-cli` binary | `IMPLEMENTED` |

---

## 2. Frontend & Docs SPA Architecture

### OctopAI Studio (`web/`)

- **Stack:** React 19, Vite, Tailwind CSS v4, TypeScript (strict mode).
- **Theme:** Pelagic Twilight (dark) and Alabaster Reef (light), sharing brand artwork from `assets/brand/` (served at `/brand/*`).
- **Security rules:**
  - All API calls use `HttpOnly` session cookies plus `X-CSRF-Token` (fetched from `GET /api/v1/auth/csrf`) on `POST` requests. Never store session tokens or API keys in `localStorage` or `sessionStorage`.
  - Rely on React JSX auto-escaping; never use `dangerouslySetInnerHTML`, `innerHTML`, `eval`, or `alert()`/`confirm()`/`prompt()`.
  - Render `null` telemetry values honestly (e.g., `No runs yet`), never `0` or placeholder curves.

```bash
# Run frontend dev server (proxies or points to local octopai-node on 127.0.0.1:8080)
npm --prefix web run dev

# Type-check, test, and build production bundle
npm --prefix web run typecheck
npm --prefix web test
npm --prefix web run build
```

### Interactive Docs SPA (`docs/site/`)

- **Zero build step, zero external CDNs:** Plain `index.html`, `styles.css`, `data.js`, and `app.js`.
- **Strict CSP:** No inline `<script>`, no inline `on*=` handlers, and all dynamic DOM/SVG built via `document.createElement`, `document.createElementNS`, `textContent`, `setAttribute`, and `replaceChildren`.
- **Live node hook:** Calls `fetch('/api/v1/status')` when served over HTTP(S) from `octopai-node`; displays an explicit offline message when opened as a standalone file.

---

## 3. CLI (`octopai-cli`)

`octopai-cli` talks to a running `octopai-node` over HTTP or HTTPS (accepting an optional `oct_...` API key for authenticated commands) and also includes offline codec and key-generation utilities:

```bash
cargo build --bin octopai-cli
./target/debug/octopai-cli --help
```

| Subcommand | Mode | Purpose |
|---|---|---|
| `status` | Online | Print live node status from `/api/v1/status` |
| `agent-card` | Online | Print the node's A2A `1.0` Agent Card |
| `arms` | Online (auth) | List registered arms and BFT quorum |
| `route <prompt> [--strategy ...] [--no-bft]` | Online (auth) | Route a cognitive task through the fabric |
| `verify` | Online (auth) | Verify the BFT chain and KeyExchange ledger invariants |
| `toon-encode <json>` | Offline | Encode a JSON string to TOON `1.0` |
| `toon-decode <toon>` | Offline | Decode a TOON `1.0` string back to JSON |
| `delta <previous> <current> [--mode i8]` | Offline | Compute a Graphlink v2 semantic context delta |
| `keygen-master` | Offline | Generate a fresh 32-byte (64-hex) `OCTOPAI_MASTER_KEY` |
| `keygen-identity` | Offline | Generate and print a hybrid Ed25519 + ML-DSA-65 public identity |
| `links fleet-key` | Offline | Create an Ed25519 + ML-DSA-65 fleet keypair (`0600` private key + public JSON) for `octopai-link` |
| `links device-key` | Offline | Create an X25519 device keypair (`0600`) for direct links |
| `links issue` | Offline | Sign an expiring device certificate with the fleet key |

---

## 4. Writing & Uploading a Custom Wasm Actor

`octopai-sandbox` accepts any valid WebAssembly 1.0 binary (`\0asm\x01\0\0\0`) up to **256 KiB** with **zero host imports**.

### Step 1: Write a tiny `no_std` Rust actor

```rust
// src/lib.rs — compile as crate-type = ["cdylib"] for wasm32-unknown-unknown
#![no_std]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}

/// Computes a weighted basis-point priority score in [0, 10_000].
#[no_mangle]
pub extern "C" fn priority_bp(urgency: i32, trust: i32, cost_penalty: i32) -> i32 {
    let raw = urgency.saturating_mul(5)
        .saturating_add(trust.saturating_mul(3))
        .saturating_sub(cost_penalty.saturating_mul(2))
        / 8;
    raw.clamp(0, 10_000)
}
```

### Step 2: Compile to `wasm32-unknown-unknown`

```bash
rustup target add wasm32-unknown-unknown
rustc --target wasm32-unknown-unknown --crate-type=cdylib -O \
  -C panic=abort -C strip=symbols \
  src/lib.rs -o priority.wasm

# Confirm magic header and size (must be <= 262,144 bytes)
wc -c priority.wasm
```

*(Alternatively, assemble a tiny `.wat` module with [`wat2wasm`](https://github.com/WebAssembly/wabt/releases).)*

### Step 3: Upload and Execute via API

```bash
WASM_B64="$(base64 < priority.wasm | tr -d '\n')"

# Upload (requires operator+ role)
curl -sf -X POST http://127.0.0.1:8080/api/v1/sandbox/upload \
  -H "Authorization: Bearer $OCTOPAI_API_KEY" \
  -H "Content-Type: application/json" \
  -d "{\"name\":\"priority-kernel\",\"description\":\"Weighted basis-point scorer\",\"wasm_b64\":\"${WASM_B64}\"}"

# Execute using the returned module id
curl -sf -X POST http://127.0.0.1:8080/api/v1/sandbox/execute \
  -H "Authorization: Bearer $OCTOPAI_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{
    "module_id": "<returned-id>",
    "function": "priority_bp",
    "args": [8000, 9500, 1200],
    "fuel_limit": 50000,
    "max_memory_pages": 2
  }'
```

If your module imports `wasi_snapshot_preview1` or `env.*`, upload is **rejected** by design so actors cannot touch files, sockets, clocks, or host memory.

---

## 5. Adding a Custom Arm or Provider Adapter

### Register a Custom Arm at Runtime

Admins can add a new arm without recompiling:

```bash
curl -sf -X POST http://127.0.0.1:8080/api/v1/arms \
  -H "Authorization: Bearer $OCTOPAI_ADMIN_KEY" \
  -H "Content-Type: application/json" \
  -d '{
    "name": "Kelp",
    "emoji": "K",
    "role": "bio",
    "specialty": "Sensor & Time-Series Triage",
    "accent": "#14B8A6",
    "tier": "edge",
    "capabilities": ["timeseries", "anomaly", "classify"],
    "base_cost_ukex": 450
  }'
```

*(Optionally include `"endpoint_url"` for a remote arm endpoint, subject to SSRF validation.)*

### Add a New Provider Adapter in Rust

1. Define the provider kind and config validation in `crates/octopai-fabric`.
2. Route all outbound HTTP calls through the shared SSRF-checking URL validator (allow `http`/`https` only; block `169.254.0.0/16`, `fe80::/10`, `::1`, and private IPs unless `OCTOPAI_ALLOW_PRIVATE_UPSTREAMS=true`).
3. Encrypt credentials with `octopai-crypto` AES-256-GCM before inserting into SQLite; never serialize plaintext keys back in `GET /api/v1/providers`.
4. Return `execution_engine: "provider:<name>"` on successful task runs and map upstream failures to `error.code = "upstream_error"`.
5. Add tests for SSRF blocking, secret masking, timeout handling, and RBAC (`admin` required).

---

## 6. Running Tests, Lints, Security & Coverage

```bash
# 1. Rust formatting, strict Clippy, and all unit/integration/invariant tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked

# 2. Run a single crate's tests
cargo test -p octopai-bft
cargo test -p octopai-ledger
cargo test -p octopai-codec

# 3. Frontend type-check, unit/coverage tests, and dependency audit
npm --prefix web run typecheck
npm --prefix web run test -- --coverage
npm --prefix web audit --audit-level=high

# 4. Docs SPA syntax check
node --check docs/site/data.js
node --check docs/site/app.js

# 5. CLI smoke check (reads OCTOPAI_URL, default http://127.0.0.1:8080, and optional OCTOPAI_API_KEY)
OCTOPAI_URL=http://127.0.0.1:8080 ./target/release/octopai-cli status

# 6. Optional: Rust coverage (with cargo-llvm-cov: https://github.com/taiki-e/cargo-llvm-cov#installation)
cargo llvm-cov --workspace --summary-only
```

### What the Test Matrix Covers

| Layer | Key Invariants Verified |
|---|---|
| **Unit & Invariant** | TOON lossless round-trip; Graphlink v2 `f32`/`i8`/`bit1` decode & BLAKE3 check; `i128` ledger `sum(debits) == sum(credits)` and overflow rejection; 5% royalty rounding |
| **Consensus** | `n = 8, f = 2, q = 6` commit with 0/1/2 faults; safe stall on 3 faults; equivocation proof + slash + quarantine; view change; genesis-to-head verify |
| **Sandbox** | Built-in kernel outputs; `octo-spin-guard` deterministic `out_of_fuel`; memory-page cap; bad magic & host-import rejection; `> 256 KiB` rejection |
| **Security** | Auth bypass, RBAC & cross-workspace IDOR, CSRF enforcement, CSWSH `403` on voice WS, method allow-list (`405` on `TRACE`/`PUT`/`DELETE`), rate limiting, DNS-pinned SSRF blocking, Gemini model ID validation, strict Ed25519, path traversal, `x402` purchase-verified payment tokens, AP2 mandate caps |
| **Integration** | In-process router tests that call every route without opening a socket (`crates/octopai-node/tests/`); task pipeline, escrow recovery, review, and cost-tracking tests against a fake model server on `127.0.0.1`; Vitest component/view tests on Studio |

Not covered by automated tests: live radio/BLE hardware (`octopai-link`), multi-host network links, and the container image locally on Santa-restricted hosts (CI builds the container image on Linux). `octopai-codec` includes deterministic seeded (`xorshift64*`) property-style randomized roundtrip, bit-flip, and truncation tests for TOON and Graphlink v2, though no continuous `cargo-fuzz` harness is configured yet.

---

## 7. SemVer & Release Checklist

OctopAI uses strict **SemVer 2.0.0** (`MAJOR.MINOR.PATCH`).

- [ ] Bump version in lockstep across `VERSION`, `Cargo.toml` (workspace package version and the internal crate entries), `Cargo.lock` (the nine `octopai-*` packages), `web/package.json`, `Containerfile`, `compose.yaml`, `Makefile`, `deploy/kubernetes.yaml`, `config/*.toml`, `.env.example`, `README.md`, `CHANGELOG.md`, `SECURITY.md`, `CONTRIBUTING.md`, `docs/*.md`, `docs/site/`, the `// OctopAI vX.Y.Z` header comments under `web/src/`, the version assertion in the `octopai-fabric` tests (`crates/octopai-fabric/src/lib.rs`), and the wordmark SVGs under `assets/brand/svg/` (then run `make sync-brand`).
- [ ] If `Cargo.lock` changed, check that `rust-version` in `Cargo.toml` and the Rust image in `Containerfile` and `Makefile` are still at or above the highest `rust-version` any locked dependency declares.
- [ ] Add a dated section to [CHANGELOG.md](../CHANGELOG.md) summarizing `Added`, `Changed`, `Fixed`, and `Security` items.
- [ ] Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`, `web/` build + tests, and `node --check` on `docs/site/*.js`.
- [ ] Build the `Containerfile` image (with [Podman](https://podman.io/docs/installation) or [Docker](https://docs.docker.com/get-started/get-docker/) backup) and smoke-test `/healthz`, `/readyz`, `/api/v1/status`, `/api/v1/bft/verify`, `/api/v1/ledger/verify`, and `/docs/` over TLS 1.3 / 1.2 on `127.0.0.1`.
- [ ] Verify no secrets, test certificates, or local paths are tracked.
- [ ] Tag `vX.Y.Z` and publish release notes.

<details>
<summary><strong>Deep Dive: Minimal Hand-Written WAT Actor Example</strong></summary>

If you want to test `POST /api/v1/sandbox/upload` without installing the Rust Wasm target, write `add.wat` and compile with [`wat2wasm`](https://github.com/WebAssembly/wabt/releases) (see [Installation Guide](INSTALLATION.md#prerequisites--external-tools) for full tool links, including [Podman](https://podman.io/docs/installation), [Docker](https://docs.docker.com/get-started/get-docker/), [`cargo-llvm-cov`](https://github.com/taiki-e/cargo-llvm-cov#installation), and [Jujutsu (`jj`)](https://jj-vcs.github.io/jj/latest/install-and-setup/)):

```wat
(module
  (func (export "add_i32") (param $a i32) (param $b i32) (result i32)
    local.get $a
    local.get $b
    i32.add))
```

```bash
wat2wasm add.wat -o add.wasm
base64 < add.wasm | tr -d '\n'
```

Because it has no `(import ...)` section and no linear memory, it passes validation immediately and executes in a handful of `wasmi` fuel units.

</details>
