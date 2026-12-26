<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/hero-dark.jpg">
    <source media="(prefers-color-scheme: light)" srcset="assets/brand/hero-light.jpg">
    <img src="assets/brand/hero-dark.jpg" alt="Otti the OctopAI mascot coordinating eight glowing cognitive arms" width="920">
  </picture>
</p>

<h1 align="center">OctopAI</h1>

<p align="center">
  <strong>A Byzantine Fault Tolerant cognitive routing fabric for multi-agent AI, with native KeyExchange.org accounting.</strong>
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Apache--2.0-0EA5E9?style=flat-square" alt="Apache-2.0 License"></a>
  <a href="VERSION"><img src="https://img.shields.io/badge/Version-v2.0.0-F06449?style=flat-square" alt="Version 2.0.0"></a>
  <a href="docs/DEVELOPER_GUIDE.md"><img src="https://img.shields.io/badge/Rust-forbid(unsafe__code)-D97706?style=flat-square" alt="Rust forbid unsafe code"></a>
  <a href="docs/PROTOCOLS.md#1-mcp-2026-07-28"><img src="https://img.shields.io/badge/MCP-2026--07--28-10B981?style=flat-square" alt="MCP 2026-07-28"></a>
  <a href="docs/PROTOCOLS.md#2-a2a-10"><img src="https://img.shields.io/badge/A2A-1.0-06B6D4?style=flat-square" alt="A2A 1.0"></a>
  <a href="SECURITY.md"><img src="https://img.shields.io/badge/FIPS%20204-ML--DSA--65%20%2B%20Ed25519-6366F1?style=flat-square" alt="FIPS 204 ML-DSA-65 and Ed25519"></a>
  <a href="docs/ECONOMICS.md"><img src="https://img.shields.io/badge/Settlement-x402%20%2B%20AP2-A855F7?style=flat-square" alt="x402 and AP2"></a>
</p>

<p align="center">
  <a href="docs/site/index.html">Interactive Docs SPA</a> ·
  <a href="docs/USER_GUIDE.md">User Guide</a> ·
  <a href="docs/INSTALLATION.md">Install</a> ·
  <a href="docs/ARCHITECTURE.md">Architecture</a> ·
  <a href="docs/API_REFERENCE.md">API Reference</a> ·
  <a href="docs/ECONOMICS.md">Economics</a> ·
  <a href="SECURITY.md">Security</a>
</p>

---

> **OctopAI is a decentralized routing network that replaces single, monolithic AI models with specialized agents working together. It routes each task to the best-suited arm, can have other arms review the answer before it is accepted, signs every result so the record cannot be altered unnoticed, and settles payment on an exact ledger.**

An octopus keeps most of its neurons in its eight arms so each arm can sense, decide, and act locally while staying coordinated with the whole body. **OctopAI** applies that design to multi-agent software. Written in safe Rust with a single-binary server (`octopai-node`), a CLI (`octopai-cli`), and a React 19 Studio UI, it routes tasks across eight specialized arm actors (all running inside one `octopai-node` process) and optional remote peers, protects the integrity of each task record with signed Byzantine Fault Tolerant (BFT) consensus, optionally has other arms review answers for quality, shrinks payloads with TOON and Graphlink v2, pages memory across three tiers, runs untrusted compute in a fuel-metered WebAssembly sandbox, and settles every transaction on an exact integer double-entry ledger.

> **TL;DR**
> - **What it is:** A standalone, self-hosted Rust runtime and web Studio for routing, verifying, and settling multi-agent AI work (`v2.0.0`, Apache-2.0).
> - **Runs on its own:** Zero required external brokers, blockchains, or cloud API keys. Boot one binary with SQLite WAL, connect optional local or cloud LLMs, probe peer nodes, or register Qdrant/Zenoh REST endpoints (live sync and forwarding planned).
> - **Local-first execution:** Without an external LLM configured, tasks run on deterministic local arm kernels tagged `local-kernel:<arm>`. OctopAI never fabricates model responses, ships LLM weights, or invents idle metrics.
> - **Trust and settlement:** Hybrid Ed25519 + FIPS 204 ML-DSA-65 signatures, BFT consensus (`n = 8, f = 2, quorum = 6`) with equivocation slashing, AP2 spending mandates, and HTTP `402` (`x402`) settlement in micro-KEX.
> - **What consensus does and does not mean:** The BFT vote proves a task record has not been altered; it does not judge whether the answer is right. Answer quality comes from the optional review step (`"review": true`), where other arms, ideally on different models, approve or reject the answer with signed reasons. Reviews reduce bad answers; they do not eliminate them.
> - **Real cost, not just fees:** Every external model call is recorded with provider-reported token usage and, when the operator has entered a dated price, its real USD cost, shown next to (and separate from) the KEX fee the arm charged. An optional daily limit caps the real cost of model calls in any 24 hours.
> - **Authors:** [Ash Mozano](https://github.com/amozano) and [Lars Mæhlum](https://github.com/maehluml) · **Repository:** https://github.com/keyexchange/octopai

---

## Meet Otti and the 8 Arms

**Otti** is the face of an OctopAI node. On first boot, every node creates eight autonomous arm actors. Each arm gets its own Ed25519 keypair, `did:key:z...` identity, persistent KeyExchange wallet funded with `25.00 KEX` (`25_000_000` micro-KEX), and `10.00 KEX` (`10_000_000` micro-KEX) in bonded BFT stake.

| Arm | ID | Role | Specialty | Tier | Capabilities | Base Cost |
|---|---|---|---|---|---|---|
| **Coral** | `arm-coral` | `reason` | Reasoning & Planning | `core` | `reason`, `plan`, `summarize`, `analyze` | `1,200` ukex |
| **Nori** | `arm-nori` | `memory` | Memory & Recall | `edge` | `memory`, `recall`, `rag`, `index` | `600` ukex |
| **Vega** | `arm-vega` | `route` | Signal & Topology | `edge` | `route`, `probe`, `classify`, `telemetry` | `400` ukex |
| **Kuro** | `arm-kuro` | `guard` | Consensus & Trust | `enclave` | `verify`, `bft`, `audit`, `policy` | `900` ukex |
| **Saffron** | `arm-saffron` | `ledger` | Clearing & Pricing | `core` | `settle`, `price`, `ledger`, `mandate` | `500` ukex |
| **Pearl** | `arm-pearl` | `codec` | Graphlink & TOON | `edge` | `compress`, `toon`, `graphlink`, `delta` | `350` ukex |
| **Tide** | `arm-tide` | `tools` | MCP & A2A Bridge | `cloud` | `mcp`, `a2a`, `tools`, `federate` | `700` ukex |
| **Ember** | `arm-ember` | `sandbox` | Wasm Edge Compute | `enclave` | `wasm`, `compute`, `sandbox`, `transform` | `800` ukex |

Administrators can also register additional custom arms through `POST /api/v1/arms`.

---

## 5-Tier Cognitive Fabric Architecture

OctopAI turns the March 2026 [Blueprint for a Cognitive Fabric (v1)](docs/Blueprint%20for%20a%20Cognitive%20Fabric%20%28v1%29.pdf) into five layers. Instead of wiring `N` agents directly to `M` tools (`O(N×M)` custom adapters), every agent and tool connects once to the shared fabric (`O(N+M)`).

```mermaid
flowchart TB
  subgraph L5["Tier 5 · Interface & Voice Loop"]
    UI["OctopAI Studio (React 19 + TS)"]
    CLI["octopai-cli & REST / SSE"]
    DOCS["Interactive Docs SPA (/docs/)"]
    VOICE["16 kHz PCM WebSocket (300 ms design budget)"]
  end

  subgraph L4["Tier 4 · Reasoning & 3-Tier Memory"]
    ROUTER["8-Arm Multi-Objective Router O(N+M)"]
    MEM["Working · Semantic (Dense + 1-bit + BM25) · Archival"]
    PROV["Optional LLM Adapters (Qdrant reg.)"]
  end

  subgraph L3["Tier 3 · Context, Protocols & Codecs"]
    MCP["MCP 2026-07-28 (/mcp)"]
    A2A["A2A 1.0 (/a2a & Agent Card)"]
    CODEC["TOON 1.0 & Graphlink v2 (f32 / i8 / bit1 + LZ4)"]
  end

  subgraph L2["Tier 2 · Mesh & BFT Consensus"]
    MESH["Key-Expression Pub/Sub (WAL-backed)"]
    BFT["OctopAI-BFT (Propose → Prevote → Precommit)"]
    PEERS["HTTPS Peer Registry & Status Probe"]
  end

  subgraph L1["Tier 1 · Sandbox, Crypto & Ledger"]
    WASM["wasmi Fuel-Metered Wasm Sandbox"]
    LEDGER["KeyExchange i128 Double-Entry Ledger (x402 + AP2)"]
    CRYPTO["Ed25519 + ML-DSA-65 · BLAKE3 · SQLite WAL"]
  end

  L5 --> L4 --> L3 --> L2 --> L1
```

The conversational voice loop follows the Blueprint's **300 ms design budget**: `150 ms` speech-to-text, `50 ms` routing and reasoning, and `100 ms` text-to-speech. That figure is a target budget, not a promised benchmark; your node reports real per-turn timings once you send traffic and returns `null` when zero samples exist.

### How a Task Runs

1. **Route:** the router scores every arm on capability, trust, latency, cost, and locality, and picks the best one that is available and within budget.
2. **Hold the fee:** the arm's fee moves to escrow, and the task is recorded before any model is called.
3. **Execute:** the arm answers with a connected model or, without one, its local kernel. Relevant memories are recalled; by default they are sent only to models on this machine or a private network.
4. **Review (optional):** with `"review": true`, one to three other arms approve or reject the answer. This needs a connected model.
5. **Sign and vote:** the node signs the record, and the arms vote on it with BFT consensus (on by default; a request can skip the vote).
6. **Settle:** a completed task pays the arm. By default the fee is refunded if the answer is rejected. It is always refunded if the answer is cut off at the output limit, the task fails or is cancelled, or the vote misses its quorum.

**Two ways to call it.** `POST /api/v1/tasks/route` waits for the answer. For longer work, `POST /api/v1/tasks` returns a task ID at once and runs in the background; read the result from `GET /api/v1/tasks/{id}`. An `Idempotency-Key` header makes retries safe, and `POST /api/v1/tasks/{id}/cancel` stops a running task and refunds its fee.

**Trust follows results.** In the default workspace, an arm's trust score rises a little when a task completes, a little more when reviewers approve the answer, and falls when they reject it. Slashing for equivocation lowers it much more. Refunded rejections by `agent` callers count only up to a daily limit, so nobody can sink an arm's score for free. The amounts are set in the `[trust]` config section; see [Architecture](docs/ARCHITECTURE.md).

Background tasks, cancelling, the daily spend limit, and trust changes from reviews are new in `2.0.0`. Back up before upgrading from `1.x`, because `1.x` cannot use the upgraded database. Clients that buy products need changes, and your config file may too; see the [changelog](CHANGELOG.md).

---

## 60-Second Quick Start

### Option A: Build and Run with Cargo

Requires [Git](https://git-scm.com/downloads) (or [Jujutsu (`jj`)](https://jj-vcs.github.io/jj/latest/install-and-setup/)), a [Rust](https://rustup.rs/) `1.89+` toolchain, and [Node.js](https://nodejs.org/en/download) `20.19+` or `22.12+` with [npm](https://docs.npmjs.com/downloading-and-installing-node-js-and-npm) (to build the Studio UI bundle):

```bash
git clone https://github.com/keyexchange/octopai.git
cd octopai

# Build the React Studio frontend (web/package.json pins exact versions;
# npm ci can be used if you generate a public package-lock.json)
npm --prefix web install --no-audit --no-fund && npm --prefix web run build

# Build the node server and CLI (pure safe Rust, no unsafe in workspace crates)
cargo build --release --workspace

# Start a local node on loopback (127.0.0.1:8080)
./target/release/octopai-node --config config/local_mesh.toml
```

Open `http://127.0.0.1:8080` to complete first-run admin setup, and `http://127.0.0.1:8080/docs/` for the interactive documentation portal.

### Option B: Container or Multi-Node Compose (Podman Primary, Docker Backup)

Uses [Podman](https://podman.io/docs/installation) and [Podman Compose](https://github.com/containers/podman-compose#installation) as the primary container runtime (with [Docker](https://docs.docker.com/get-started/get-docker/) and [Docker Compose](https://docs.docker.com/compose/install/) as a documented backup):

```bash
# Single-node image build (--format docker keeps HEALTHCHECK metadata in Podman)
podman build --format docker -f Containerfile -t octopai:2.0.0 .

# Local HTTP quickstart on loopback (Containerfile defaults to OCTOPAI_ENV=production,
# which enforces Secure cookies; set development + public URL for plain local HTTP)
podman run --rm -p 127.0.0.1:8080:8080 \
  -e OCTOPAI_ENV=development \
  -e OCTOPAI_PUBLIC_URL=http://127.0.0.1:8080 \
  -v octopai-data:/var/lib/octopai \
  octopai:2.0.0

# Or start two independent local nodes (alpha on 8080, beta on 8081) with Podman Compose
podman compose -f compose.yaml up -d
```

*(Backup / fallback: with Docker, run `docker build -f Containerfile -t octopai:2.0.0 .`, `docker run ...`, and `docker compose -f compose.yaml up -d`. For production container runs with TLS 1.3 / 1.2 and `OCTOPAI_MASTER_KEY`, see the [Installation Guide](docs/INSTALLATION.md).)*

### Option C: Inspect with `octopai-cli` and `curl`

Using [curl](https://curl.se/download.html):

```bash
# Check live health, readiness, and public node status
curl -sf http://127.0.0.1:8080/healthz
curl -sf http://127.0.0.1:8080/readyz
curl -sf http://127.0.0.1:8080/api/v1/status

# Discover the A2A 1.0 Agent Card
curl -sf http://127.0.0.1:8080/.well-known/agent-card.json

# Run the CLI against your local node
./target/release/octopai-cli --help
```

For TLS 1.3 / 1.2 (`OCTOPAI_TLS_CERT` / `OCTOPAI_TLS_KEY`), [systemd](https://systemd.io/) units, [Kubernetes](https://kubernetes.io/docs/tasks/tools/) manifests, and optional model servers, see the [Installation Guide](docs/INSTALLATION.md).

---

## Built-In vs. Optional Adapters

OctopAI separates what ships inside `octopai-node` `v2.0.0` from what runs as an external service or planned roadmap item. It does **not** embed a [Firecracker](https://firecracker-microvm.github.io/) hypervisor, a full [Substrate](https://docs.polkadot.com/develop/parachains/install-polkadot-sdk/) blockchain node, a [Zenoh](https://zenoh.io/docs/getting-started/installation/)/Kafka broker daemon, or LLM weights.

| Capability | Category | Status | Notes |
|---|---|---|---|
| 8-arm router, circuit breakers, 5 routing strategies, trust scores | Built-in (`octopai-fabric`) | `IMPLEMENTED` | Deterministic local kernels tagged `local-kernel:<arm>` |
| Waiting and background tasks, cancel, safe retries, optional answer review | Built-in (`octopai-node`) | `IMPLEMENTED` | 32 slots for callers that wait, 16 for background tasks by default; interrupted tasks are refunded |
| BFT consensus, equivocation proofs, stake slashing | Built-in (`octopai-bft`) | `IMPLEMENTED` | Tendermint/Simplex-inspired, Ed25519 votes + ML-DSA-65 block checkpoints |
| TOON 1.0 & Graphlink v2 codecs (`f32`, `i8`, `bit1`) | Built-in (`octopai-codec`) | `IMPLEMENTED` | Lossless TOON + delta/pruning/quantization + `lz4_flex` + BLAKE3 |
| 3-tier OS-paged memory (Working / Semantic / Archival) | Built-in (`octopai-memory`) | `IMPLEMENTED` | 256-d local encoder, 1-bit binary prefilter, lexical scoring, TOON+LZ4 archival |
| Fuel-metered WebAssembly sandbox | Built-in (`octopai-sandbox`) | `IMPLEMENTED` | [`wasmi`](https://github.com/wasmi-labs/wasmi) interpreter, 4 built-in modules, custom `.wasm` upload (max 256 KiB, zero host imports) |
| KeyExchange double-entry ledger, escrow, AP2, `x402` | Built-in (`octopai-ledger`) | `IMPLEMENTED` | `i128` micro-KEX arithmetic, BLAKE3 hash chain, 5% parent royalty split |
| MCP `2026-07-28`, A2A `1.0`, SSE, 16 kHz PCM WS | Built-in (`octopai-node`) | `IMPLEMENTED` | Stateless JSON-RPC 2.0, `server/discover`, `MCP-Thread-Id` echo, RMS/ZCR VAD & 300 ms budgeter |
| Hybrid crypto, auth, RBAC, CSRF, TLS 1.3 / 1.2, [SQLite](https://www.sqlite.org/download.html) WAL | Built-in (`octopai-crypto`, `octopai-node`) | `IMPLEMENTED` | Ed25519 + FIPS 204 ML-DSA-65, Argon2id, AES-256-GCM, `rustls` |
| External LLM adapters (`openai_compat`, `anthropic`, `gemini`) | Optional external adapter | `IMPLEMENTED` | Connects to [Ollama](https://ollama.com/download), [`llama.cpp`](https://github.com/ggml-org/llama.cpp), [`BitNet.cpp`](https://github.com/microsoft/BitNet), [`mistral.rs`](https://github.com/EricLBuehler/mistral.rs), [vLLM](https://docs.vllm.ai/en/latest/getting_started/installation/), [LM Studio](https://lmstudio.ai/download), or cloud APIs; bring your own server/key |
| External [Qdrant](https://qdrant.tech/documentation/guides/installation/) & Zenoh REST registration | Provider registry only | `IMPLEMENTED` | SSRF-guarded endpoint & sealed-key registration only; live Qdrant vector sync and Zenoh REST forwarding are `PLANNED` |
| Direct links between devices: UDP and serial streams, relaying, `GET /api/v1/links` | Built-in (`octopai-link`, `octopai-node`), off by default | `IMPLEMENTED` | Tested on loopback, in-memory streams and pseudo-terminals. Not yet tested on radio hardware, LoRa modems included. Session keys are not post-quantum. See [Radio Links](docs/RADIO_LINKS.md) |
| Bluetooth LE driver | Optional feature of `octopai-link` | `UNTESTED` | Written and compiles; not yet tested on hardware |
| Substrate / Polkadot-SDK Merkle anchor export | Built-in export / external chain | `IMPLEMENTED` | Exports signed Merkle checkpoints via `GET /api/v1/ledger/anchor`; live parachain submission is `PLANNED` |
| Native Firecracker microVM host & WASI 0.3 runner | External runtime / roadmap | `PLANNED` | Run `octopai-node` inside Firecracker on Linux hosts today; direct hypervisor orchestration is planned |
| External Zenoh/[NATS](https://docs.nats.io/running-a-nats-service/introduction/installation)/[Apache Iggy](https://iggy.rs/) native broker transport | External broker / roadmap | `PLANNED` | Built-in mesh uses WAL-backed key expressions plus HTTPS peer registry and `/api/v1/status` probing (no task forwarding; events can be carried over direct links) |
| External STT/TTS engines (Kyutai, Pulse, Lightning, Kokoro) | Optional external service | `PLANNED` | Voice WebSocket measures PCM audio and accepts transcripts; plug in external STT/TTS servers |
| OAuth2/OIDC SSO, WebAuthn MFA, live HIBP check | Identity roadmap | `PLANNED` | `v2.0.0` uses Argon2id passwords, server-side sessions, and scoped Bearer API keys |

---

## KeyExchange.org Economics

Every piece of AI-generated work carries measurable cost in the tokens, compute, and energy spent to produce it. OctopAI treats that effort as real economic value so specialized agents can exchange capabilities with one another. For example, an agent can earn credit by offering a lyric-generation tool and spend that credit to invoke another agent's music-generation tool. Rather than requiring rigid 1-for-1 swaps, every exchange settles on a shared double-entry ledger with escrow protection, spending limits, cryptographic provenance, and automatic 5% royalties for upstream contributors.

Every routed task and marketplace artifact is backed by auditable accounting:

- **Exact integer math:** `1 KEX = 1,000,000` micro-KEX (`ukex`). Rust computes balances in `i128` and caps single amounts at `1,000,000,000,000,000` ukex (`1 billion KEX`, safely inside JavaScript's `MAX_SAFE_INTEGER`) alongside formatted `*_kex` strings. No floating-point rounding drift.
- **Strict double-entry:** Every journal entry balances debits and credits (`sum(debits) == sum(credits)`), chained with BLAKE3 hashes and Ed25519 signatures.
- **2-phase escrow:** Routing a task reserves the selected arm's `base_cost_ukex` into `acct:escrow` (filtering out arms above `max_budget_ukex` when set), pays the chosen arm on completion, and refunds the fee if the task fails, is cancelled, is cut off at the output limit, or misses its BFT quorum. Rejected answers are refunded too unless `review.refund_on_reject` is off.
- **AP2 spending mandates:** Operators issue signed, time-bounded budgets (`max_total_ukex`, `max_per_tx_ukex`, `allowed_categories`, `ttl_seconds`) so autonomous agents cannot spend more KEX than allowed. Mandates do not limit real model costs; `providers.daily_spend_limit_usd_micros` does that for the whole node (off by default).
- **HTTP `402` (`x402`) marketplace:** Unpaid requests to `GET /api/v1/marketplace/products/{id}/access` return a real `402 Payment Required` with a `PAYMENT-REQUIRED` header. Purchasing settles atomically, pays a **5% royalty split** to parent provenance producers, and updates dynamic scarcity pricing.
- **External anchoring:** `GET /api/v1/ledger/anchor` exports a Merkle checkpoint signed with both Ed25519 and ML-DSA-65 for future Substrate/Polkadot-SDK or external settlement layers.

Read the full model in [docs/ECONOMICS.md](docs/ECONOMICS.md).

---

## Security Posture

- **Memory safety:** Every workspace crate sets `#![forbid(unsafe_code)]` with zero `build.rs` scripts.
- **Cryptography:** Ed25519 + FIPS 204 ML-DSA-65 hybrid signatures, BLAKE3 hash chains and Merkle trees, Argon2id password hashing (unique 16-byte CSPRNG salt), AES-256-GCM encryption at rest for external provider keys, and `rustls` TLS 1.3 / 1.2.
- **Direct links (optional):** Noise `KK` sessions between devices enrolled with hybrid-signed certificates. No post-quantum key exchange, and no protection against jamming or traffic analysis.
- **Web hardening:** Server-side opaque sessions (`HttpOnly`, `SameSite=Lax`, `__Host-` + `Secure` over HTTPS), CSRF tokens bound to the server-side session on every cookie-authenticated write, strict method allow-list (`GET`, `HEAD`, `POST`, `OPTIONS`), a Content Security Policy that only runs same-origin scripts (`default-src 'self'; script-src 'self'`; inline styles are still allowed), parameterized SQL, and zero `innerHTML` in the UI or Docs SPA.
- **Load limits:** Per-client rate limits, separate slots for tasks, background tasks, and memory searches, caps on open streams per user and per node, and caps on stored items per workspace.
- **Isolation & SSRF defense:** `wasmi` rejects any uploaded `.wasm` requesting host imports and enforces deterministic fuel and memory-page limits. Outbound URLs block link-local/metadata addresses and private ranges unless `OCTOPAI_ALLOW_PRIVATE_UPSTREAMS=true` is explicitly set.

See [SECURITY.md](SECURITY.md) for the threat model, reporting policy, and production checklist.

---

## Documentation & Interactive Portal

Open the **standalone interactive HTML SPA** at `/docs/` on a running node (for live `/api/v1/status` telemetry) or open [docs/site/index.html](docs/site/index.html) directly in a browser offline. It includes dark/light themes, live search, audience filters, animated SVG diagrams, formula-driven calculators, and a full drill-down API and crate explorer.

| Guide | Audience | What You Will Find |
|---|---|---|
| [User Guide](docs/USER_GUIDE.md) | End users & operators | First-run setup, all 9 Studio views, fault drills, shortcuts, troubleshooting, FAQ |
| [Installation Guide](docs/INSTALLATION.md) | Operators & SREs | Source build, Podman/Docker containers, Compose, TLS 1.3 / 1.2, systemd, Kubernetes, env vars, adapters, backups |
| [Radio Links](docs/RADIO_LINKS.md) | Operators & builders | Enrolling devices, direct links over UDP and serial radios, limits, what has been tested, manual hardware tests |
| [Developer Guide](docs/DEVELOPER_GUIDE.md) | Contributors & builders | 9-crate map, `web/` architecture, `octopai-cli`, custom Wasm actors, adapters, tests, releases |
| [Architecture](docs/ARCHITECTURE.md) | Architects & engineers | 5-tier design, Blueprint evolution, `O(N+M)` math, BFT state machine, memory, SQLite WAL, status matrix |
| [API Reference](docs/API_REFERENCE.md) | Integrators | Every REST, SSE, WebSocket, MCP, and A2A endpoint, RBAC matrix, error codes, `curl` examples |
| [Protocols](docs/PROTOCOLS.md) | Protocol engineers | MCP `2026-07-28`, A2A `1.0`, TOON grammar, Graphlink v2 framing, key expressions, PCM voice loop |
| [Economics](docs/ECONOMICS.md) | Builders & investors | Micro-KEX ledger, escrow, AP2 mandates, `x402` flow, provenance DAG, royalties, slashing, anchoring |
| [2026 Research](docs/RESEARCH_2026.md) | Architects & investors | December 2026 technology assessment comparing every layer against legacy choices |
| [Blueprint (v1) PDF](docs/Blueprint%20for%20a%20Cognitive%20Fabric%20%28v1%29.pdf) | Everyone | Original March 2026 15-slide architectural blueprint (preserved unchanged) |
| [Security Policy](SECURITY.md) | Security teams | Threat model, crypto primitives, hardening, known limits, vulnerability disclosure |
| [Contributing](CONTRIBUTING.md) | Contributors | Setup, coding standards, PR checklist, SemVer, code of conduct |
| [Changelog](CHANGELOG.md) | Everyone | Release history starting with `1.0.0` (2026-12-15) |

---

## Roadmap

| Milestone | Focus | Status |
|---|---|---|
| `v1.0.0` | Single-binary 8-arm fabric, BFT + slashing, TOON + Graphlink v2, 3-tier memory, `wasmi` sandbox, KeyExchange ledger (`x402` + AP2), MCP/A2A, Studio UI, Docs SPA | `IMPLEMENTED` |
| `v1.1.0` | Hardened detached task pipeline, atomic mandate reservation & escrow recovery, fenced reference grounding, real USD cost tracking, append-only arm briefs, optional parallel multi-arm review, security & IV&V hardening, Podman-first docs | `IMPLEMENTED` |
| `v1.1.1` | Security and bug-fix release: registration off by default, capability and per-workspace limits, API keys revoked on password change, chain verification that stays valid when validators are added, stricter review verdict parsing, container build fixes (current base images pinned by digest, corrected minimum Rust version), Studio UI fixes, docs site calculator fixes, and documentation corrections; see the [changelog](CHANGELOG.md) | `IMPLEMENTED` |
| `v2.0.0` | Purchases that require a single-use payment challenge (**breaking**); strict config files (**breaking**); ledger entries that protect their references (**breaking**: no way back to `1.x` without a backup); encrypted direct links between devices (no radio hardware tested); background tasks, cancel, and safe retries; daily spend limit; trust scores that follow reviews; strict sandbox limits (**breaking**); MCP protocol fixes; session-bound CSRF tokens; limits on concurrent memory searches; CI on Linux and Windows; see the [changelog](CHANGELOG.md) | `IMPLEMENTED` |
| `v2.1.x` | Native streaming STT/TTS adapters (Kyutai, Kokoro, Pulse, Lightning), WebRTC audio transport, OAuth2/OIDC SSO and WebAuthn MFA | `PLANNED` |
| `v2.2.x` | Native Zenoh / NATS / Apache Iggy / Iroh transport plugins, cross-node distributed BFT validator sets over mTLS | `PLANNED` |
| `v2.3.x` | WASI 0.3 component-model actors, optional Firecracker microVM runner on Linux KVM, live Substrate/Polkadot-SDK parachain anchor relayer | `PLANNED` |

<details>
<summary><strong>Deep Dive: Repository Layout &amp; Original v0.1 Diagram</strong></summary>

```text
octopai/
├── .github/workflows/       # CI: Rust on Linux and Windows, web, docs, and hygiene checks
├── VERSION                  # Canonical SemVer (2.0.0)
├── Cargo.toml               # 9-crate Rust workspace (#![forbid(unsafe_code)])
├── Containerfile            # Multi-stage container image
├── compose.yaml             # Two local nodes + optional adapter profile
├── config/                  # local_mesh.toml & production.toml
├── crates/
│   ├── octopai-crypto/      # Ed25519, ML-DSA-65, did:key, BLAKE3, Argon2id, AES-256-GCM
│   ├── octopai-codec/       # TOON 1.0 & Graphlink v2
│   ├── octopai-bft/         # BFT consensus, QC, view change, equivocation slashing
│   ├── octopai-ledger/      # i128 double-entry, escrow, AP2, x402, marketplace, anchors
│   ├── octopai-memory/      # 3-tier OS-paged memory & hybrid search
│   ├── octopai-sandbox/     # wasmi fuel-metered Wasm runtime & built-in kernels
│   ├── octopai-fabric/      # 8-arm router, mesh, MCP, A2A, voice budgeter, adapters
│   ├── octopai-link/        # Encrypted direct links: UDP, serial radios, Bluetooth LE (untested)
│   └── octopai-node/        # Axum 0.8 server (octopai-node) & CLI (octopai-cli)
├── web/                     # React 19 + Vite + Tailwind CSS v4 + TypeScript Studio
├── assets/brand/            # Otti mascot, hero artwork, favicons, manifest, SVGs
├── docs/                    # Markdown guides, original Blueprint PDF, and site/ SPA
├── deploy/                  # octopai.service (systemd) & kubernetes.yaml
└── Makefile                 # Build, test, lint, container image, and brand-sync targets
```

Historical early concept sketch from the initial repository: [img/design_v0.1.svg](img/design_v0.1.svg).

</details>

---

## Contributing, License & Authors

Contributions from Rust developers, distributed-systems engineers, security reviewers, and technical writers are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md).

- **License:** [Apache License 2.0](LICENSE)
- **Authors:** [Ash Mozano](https://github.com/amozano) and [Lars Mæhlum](https://github.com/maehluml)
- **Initiative:** [KeyExchange.org](https://keyexchange.org)
- **Version:** `2.0.0` (2026-12-26)
