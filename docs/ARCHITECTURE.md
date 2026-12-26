# Architecture: The 5-Tier Cognitive Fabric

**Authors:** [Ash Mozano](https://github.com/amozano) and [Lars Mæhlum](https://github.com/maehluml) · **Version:** `1.1.1` · **License:** [Apache-2.0](../LICENSE)

> **TL;DR**
> - OctopAI replaces brittle `O(N×M)` point-to-point agent-to-tool wiring with a **5-tier `O(N+M)` Cognitive Fabric** running inside a single safe-Rust binary (`octopai-node`) backed by SQLite WAL.
> - Eight autonomous arm actors coordinate through a multi-objective router and a **Tendermint/Simplex-inspired BFT** engine (`n = 8, f = 2, quorum = 6`) with Ed25519 votes, ML-DSA-65 block checkpoints, and automatic equivocation slashing.
> - Every component below carries an explicit `IMPLEMENTED` or `PLANNED` status, separating built-in `v1.1.1` code from optional external services and future roadmap items.

---

## 1. Evolution from the March 2026 Blueprint

The original 15-slide [Blueprint for a Cognitive Fabric (v1)](Blueprint%20for%20a%20Cognitive%20Fabric%20%28v1%29.pdf) (March 2026) sketched an open-source, edge-native AI stack designed around three goals: `O(N+M)` integration scaling, a **300 ms conversational latency design budget**, and zero-copy context with nested isolation.

In `v1.1.1` (December 2026), OctopAI keeps the 5-tier model and sharpens it so a single node runs immediately without bootstrapping a JVM Kafka cluster, a separate [Substrate](https://docs.polkadot.com/develop/parachains/install-polkadot-sdk/) chain, or a Linux-only hypervisor—while keeping clean adapters for external infrastructure.

| Tier | Blueprint v1 (Mar 2026) | OctopAI `v1.1.1` (Dec 2026) | Why It Evolved |
|---|---|---|---|
| **5. Interface** | Web/CLI/API, Pulse STT, Lightning TTS | React 19 + Vite + Tailwind v4 Studio, Axum 0.8 + `rustls` TLS 1.3 / 1.2, SSE, 16 kHz PCM WebSocket budgeter, `octopai-cli`, Docs SPA | Strict-CSP UI and real-time audio/turn budgeter; STT/TTS stays pluggable |
| **4. Reasoning & Memory** | ZeroClaw, Rig, GraphBit, Qdrant, Letta | 8-arm `O(N+M)` router, 3-tier OS-paged memory (Working / Semantic / Archival), optional LLM adapters + [Qdrant](https://qdrant.tech/documentation/guides/installation/) registration | Standalone out of the box; connects to local or cloud LLMs when configured |
| **3. Context & Codecs** | MCP, A2A, TOON, Graphlink | MCP `2026-07-28` stateless JSON-RPC 2.0, A2A `1.0`, lossless TOON 1.0, Graphlink v2 (`f32`/`i8`/`bit1` + `lz4_flex` + BLAKE3) | Tracks 2026 open standards with verifiable byte and distortion metrics |
| **2. Mesh & Consensus** | Kafka, NATS, Zenoh, Malachite | WAL-backed [Zenoh](https://zenoh.io/docs/getting-started/installation/)-style key-expression mesh, HTTPS peer registry & status probing, OctopAI-BFT (Tendermint/Simplex-inspired), `zenoh_rest` registration | Pure Rust, zero JVM broker dependency, deterministic finality |
| **1. Sandbox & Ledger** | Firecracker, WasmEdge, wasmCloud, Substrate | [`wasmi`](https://github.com/wasmi-labs/wasmi) fuel-metered Wasm sandbox, KeyExchange `i128` double-entry ledger (`x402` + AP2), [SQLite](https://www.sqlite.org/download.html) WAL, Substrate Merkle anchor export | Zero `unsafe` in workspace crates, exact integer accounting, hybrid PQ crypto |

> **Note on Blueprint targets:** The Blueprint's `300 ms` voice loop (`150 ms STT + 50 ms reasoning + 100 ms TTS`), `600+` concurrent agents, `90%+` retrieval accuracy, `7×` faster deployment, and `70 credits/M records` figures are **architectural design targets**, not claimed `v1.1.1` benchmark results (there is no load/benchmark harness in the repository). Measure your own node using `/api/v1/status`, `/api/v1/voice/probe`, and `/metrics`.
>
> **Release scope:** This document covers `1.1.1` plus `[Unreleased]` features on `main` (background tasks, configurable `[trust]` updates, `octopai-link` direct links, and server-enforced `x402` challenges); see [CHANGELOG.md](../CHANGELOG.md).
>
> **Library primitives not yet wired into HTTP routes:** `crates/octopai-crypto` also includes tested UCAN-style signed, expiring, attenuable `CapabilityGrant` delegation chains (`MAX_CAPABILITY_CHAIN_DEPTH = 8`); HTTP route integration for capability grants is `PLANNED`.

---

## 2. `O(N+M)` Routing Math & Task Lifecycle

In a legacy point-to-point setup, connecting `N` agents/models to `M` tools/data sources requires up to `N × M` bespoke integrations. Through OctopAI's shared MCP `2026-07-28` / A2A `1.0` fabric, each agent and each tool implements one standard connector: `N + M` total.

| Agents (`N`) | Tools (`M`) | Legacy `N × M` | Fabric `N + M` | Connectors Avoided |
|---|---|---|---|---|
| 4 | 4 | 16 | 8 | 50.0% |
| 8 | 12 | 96 | 20 | 79.2% |
| 20 | 30 | 600 | 50 | 91.7% |
| 50 | 100 | 5,000 | 150 | 97.0% |

*(Exact algebraic comparison; explore arbitrary `N` and `M` in the [Interactive Docs SPA](site/index.html#charts).)*

### Lifecycle of a Routed Task (`POST /api/v1/tasks/route`)

The pipeline (`crates/octopai-node/src/pipeline.rs`) follows a **record first, settle after** pattern and runs on its own Tokio task, so a caller disconnect or the 60 s HTTP timeout cannot leave money stranded.

```mermaid
sequenceDiagram
  participant C as Caller
  participant P as Pipeline (octopai-node)
  participant DB as SQLite (one transaction per step)
  participant A as Selected Arm / Provider
  participant RV as Reviewer Arms (optional)
  participant B as BFT (octopai-bft)

  C->>P: POST /api/v1/tasks/route
  P->>P: 1. Score eligible arms (5 components)
  P->>DB: 2. Reserve: escrow hold + mandate reservation + running task + started model call
  P->>A: 3. Execute with the arm's brief, memories and context as fenced reference data
  P->>DB: 4. Record usage and real cost (or failure + refund)
  opt review == true and a model is connected
    P->>RV: 5. 1-3 reviewers in parallel, each with a job
    RV-->>P: approve / reject + reason (signed by the reviewer arm key)
  end
  P->>DB: 6. One transaction: BFT block over provenance (+ review digest), escrow release or void, arm stats, final task record
  P-->>C: 7. 201 TaskRecord + SSE broadcast
```

At node start, `recover_interrupted_tasks` refunds every escrow still `pending`, marks `running` tasks `interrupted`, and closes out `started` model calls as `interrupted` (usage unknown). Escrows resolve exactly once: a stale task that finishes after recovery cannot settle or refund again.

**What the vote means.** The eight validators sign a hash of `task_id:provenance_hash[:review_digest]`. That proves the record (prompt, arm, output, and reviews) has not been changed. It does not read or judge the answer, and because all eight arms run inside one process under one operator, it is not independent fault tolerance in the distributed-systems sense. Answer quality comes only from the optional review step:

- Reviewers are other healthy arms. Arms whose default model differs from the executor's are preferred, because a model tends to agree with itself; if every reviewer shares the executor's model, the task record carries a warning.
- Jobs are assigned in order: `answers_question`, `fact_check`, `policy_check`.
- Policy is `any_reject`: one rejection rejects the answer; all-approve approves; anything else (unparseable or failed reviewer calls) is `inconclusive`. Output that cannot be parsed is never treated as approval.
- Without a connected model the review status is `not_reviewed`, never `approved`.
- A rejected answer has `status: "rejected"`. With `review.refund_on_reject = true` (default) the fee is refunded; the provider cost of the extra calls is still recorded in `model_calls`.
- Reviews are signed by the reviewer arm key, stored append-only in `task_reviews`, and their digest is included in the BFT payload. `GET /api/v1/reviews/stats` shows each reviewer's reject rate and flags reviewers that never reject or always reject.
- Reviews move the answering arm's trust score: an approval raises it slightly, a rejection lowers it (see `trust_component` below).
  - Only tasks in the default workspace change trust through their result. Tasks from any workspace can still affect the shared arms in two ways: an arm caught equivocating is slashed, which lowers its trust, and completed tasks count towards the arm's average latency, which routing uses.
  - A rejection that is refunded costs the caller nothing. For callers with the `agent` role, only a limited number of refunded rejections lower an arm's trust: in any 24 hours, `trust.free_rejections_per_day` (default `3`) plus one for each task the same user completed on that arm. A user's API keys share that user's allowance. Rejections that are paid for, and those made with the `operator` or `admin` role, always count. For an API key the key's own role decides, so an `agent` key is limited even if an admin owns it.
  - An arm slashed during its own task does not also get the increase for completing it.
  - At startup, stored trust scores outside `trust.min` and `trust.max` are permanently changed to the nearest bound, and the node logs a warning with the number of arms changed.

The task record keeps these separate: `integrity.signed` / `integrity.bft_committed` (record integrity) versus `review.status` / `integrity.reviewed` (answer quality).

**Background tasks.** `POST /api/v1/tasks` runs the same pipeline without a waiting caller. Every running task, background or not, has a stop signal. Requests to cancel only send that signal; the task itself drops its model call, refunds the fee, and writes the final record. With a single writer, a cancel that races with completion still leaves one consistent result.

**Arm briefs and models.** Each arm has a versioned, append-only brief (`purpose`, `refuse`, `good_result`) that becomes its system prompt, and an optional default provider and model, so simple work can go to a cheap model. Each task records the brief version and hash and the model used (`model.source`: `request`, `arm_default`, or `local_kernel`).

**Grounding.** Recalled memories (relevance at least 0.15, top 3) and any `context_json` are sent inside a `<reference_material>` block, labeled as data rather than instructions and capped at `providers.max_reference_chars`. Memories go to external models only when `providers.memory_sharing` allows (`none`, `local_only` (default: loopback and private networks, except Ollama cloud models, whose names end in `:cloud` or `-cloud`), or `all`). `context_json` is always sent because the caller attached it.

Each candidate arm receives a `CandidateScore` combining five normalized components weighted by the chosen `strategy` (`balanced`, `lowest_latency`, `lowest_cost`, `highest_trust`, `privacy_first`):

- `capability_component` — match against requested or inferred capability.
- `trust_component` — arm `trust_score` in `[0, 1]`. It rises a little when a default-workspace task completes (more when reviewers approved the answer) and falls when reviewers reject an answer, within the limits described above, or the arm is slashed. Provider failures and missed quorums do not change it. The amounts and bounds are set in the `[trust]` config section. Trust is one of five components, so a few rejections rarely outweigh a strong capability match; `highest_trust` reacts the most.
- `latency_component` — observed arm responsiveness (neutral when no prior runs exist).
- `cost_component` — inverse of `base_cost_ukex` relative to budget.
- `locality_component` — tier preference (`edge` / `enclave` / `core` / `cloud`).

Quarantined arms, arms with an `open` circuit breaker, or arms exceeding `max_budget_ukex` are marked `eligible: false` with a plain `exclusion_reason`.

---

## 3. The 8-Arm Actor Model

Each node bootstraps 8 persistent arm actors with distinct Ed25519 keys, `did:key` identifiers, `acct:arm-<slug>` wallets (`25.00 KEX` initial balance, `10.00 KEX` bonded stake), and a three-state circuit breaker (`closed` → `open` → `half_open`).

| Arm | Tier | Role | Default Responsibility |
|---|---|---|---|
| `arm-coral` (Coral) | `core` | `reason` | Structured reasoning, planning, summarization, analysis |
| `arm-nori` (Nori) | `edge` | `memory` | 3-tier indexing, recall, RAG context assembly |
| `arm-vega` (Vega) | `edge` | `route` | Signal classification, topology probes, telemetry |
| `arm-kuro` (Kuro) | `enclave` | `guard` | BFT verification, policy checks, audit trails |
| `arm-saffron` (Saffron) | `core` | `ledger` | Clearing, pricing, escrow, AP2 mandate checks |
| `arm-pearl` (Pearl) | `edge` | `codec` | TOON serialization and Graphlink v2 delta coding |
| `arm-tide` (Tide) | `cloud` | `tools` | MCP `2026-07-28`, A2A `1.0`, peer registry & probing |
| `arm-ember` (Ember) | `enclave` | `sandbox` | Fuel-metered WebAssembly execution and transforms |

---

## 4. BFT Consensus State Machine & Slashing

`octopai-bft` implements a Tendermint/Simplex-inspired round-based protocol with deterministic finality (no probabilistic forks).

### Quorum Math

For `n` validators:

- Maximum tolerated Byzantine faults: `f = floor((n - 1) / 3)`
- Strict `> 2/3` supermajority quorum: `q = floor(2n / 3) + 1 = n - f`
- When `n = 3f + 1` (4, 7, 10, 13, …), `q` equals `2f + 1`.
- For OctopAI's default **`n = 8`**: `f = 2` and **`q = 6`**. Any two quorums of 6 share at least `6 + 6 - 8 = 4` validators, so at least `4 - 2 = 2` are guaranteed honest. (A quorum of 5 would overlap in only `2 = f` nodes and break safety!)

```mermaid
stateDiagram-v2
  [*] --> Propose
  Propose --> Prevote: Valid signed proposal
  Propose --> ViewChange: Leader silent / corrupt / timeout
  ViewChange --> Propose: Rotate leader (round + 1)
  Prevote --> Precommit: ">= q valid Ed25519 prevotes"
  Prevote --> Failed: "< q honest prevotes (quorum_failed)"
  Precommit --> Finalized: ">= q valid Ed25519 precommits + ML-DSA-65 checkpoint"
  Precommit --> Failed: "< q honest precommits"
  Finalized --> [*]
  Failed --> [*]
```

### Equivocation Detection & Slashing

If a validator emits two distinct, validly signed votes for the same `(height, view, phase)`:
1. The engine constructs a cryptographic **equivocation proof** (`SlashEvent`) containing both conflicting signed votes.
2. The validator's bonded stake is slashed atomically into `acct:slash-pool` via a double-entry ledger transaction.
3. The arm's `status` transitions to `quarantined` and its trust score drops until an `admin` explicitly rehabilitates it.

Every finalized block carries a BLAKE3 `prev_hash`, a Quorum Certificate of `>= q` Ed25519 signatures, and a node-level **FIPS 204 ML-DSA-65** checkpoint signature. `GET /api/v1/bft/verify` replays and verifies the full chain from genesis.

---

## 5. 3-Tier OS-Paged Memory

Modeled on CPU cache / RAM / disk paging (and inspired by Letta and Qdrant in the Blueprint):

```mermaid
flowchart LR
  IN["New Memory Item"] --> W["Tier 1: Working (token-budgeted)"]
  W -- "Auto-evict on overflow / page-out" --> S["Tier 2: Semantic (256-d + 1-bit + lexical)"]
  S -- "Page-in on demand" --> W
  S -- "Page-out (TOON + LZ4)" --> A["Tier 3: Archival (compressed cold store)"]
  A -- "Page-in (decompress)" --> S
```

- **Deterministic local encoder:** Produces 256-dimensional vectors and a packed 256-bit (32-byte) sign-bit binary code with zero external API calls.
- **Hybrid retrieval:** Optional 1-bit Hamming-distance prefilter narrows candidates quickly (inspired by binary quantization / RaBitQ ideas), followed by dense cosine similarity combined with lexical scoring.
- **Archival compression:** Serializes items as TOON and compresses with `lz4_flex`, storing exact `archival_saved_bytes`.

---

## 6. TOON & Graphlink v2 Internals

- **TOON 1.0 (Token-Oriented Object Notation):** Turns verbose JSON—especially arrays of uniform objects—into compact, indentation-based tabular lines while keeping lossless round-trip decoding.
- **Graphlink v2:** Computes `delta[i] = current[i] - baseline[i]`, prunes entries with `|delta[i]| <= epsilon` (and honors optional `max_keep_ratio`), encodes surviving `(index, value)` pairs in `f32` (32-bit float), `i8` (scaled 8-bit symmetric integer), or `bit1` (1-bit sign + scale), compresses the payload with `lz4_flex`, and seals it with a BLAKE3 digest. See [PROTOCOLS.md](PROTOCOLS.md) for the wire layout and formulas.

---

## 7. `wasmi` Fuel-Metered Sandbox

`octopai-sandbox` embeds `wasmi` (pure-Rust WebAssembly interpreter, no JIT, no `unsafe` in our workspace):

1. **Admission gate:** Rejects payloads `> 256 KiB`, missing `\0asm\x01\0\0\0`, invalid Wasm bytecode, or **any** import declaration.
2. **Execution envelope:** Every call specifies `fuel_limit` (100 to 5,000,000) and `max_memory_pages` (1 to 64, 64 KiB/page). Values outside these ranges are refused.
3. **Deterministic trapping:** Exhausting fuel returns `status: "out_of_fuel"`; `unreachable` or divide-by-zero returns `status: "trapped"`. The host Tokio runtime never hangs or crashes.

---

## 8. SQLite WAL Data Model

All durable node state lives in a single SQLite database in **Write-Ahead Logging (WAL)** mode with parameterized queries and `workspace_id` scoping.

```mermaid
erDiagram
  USERS ||--o{ SESSIONS : owns
  USERS ||--o{ API_KEYS : mints
  WORKSPACES ||--o{ USERS : scopes
  WORKSPACES ||--o{ TASKS : contains
  WORKSPACES ||--o{ MEMORIES : contains
  ARMS ||--o{ TASKS : executes
  ARMS ||--o{ BFT_SLASHES : penalized_in
  BFT_BLOCKS ||--o{ TASKS : finalizes
  ACCOUNTS ||--o{ LEDGER_ENTRIES : debits_credits
  ACCOUNTS ||--o{ MANDATES : bounds
  ACCOUNTS ||--o{ ESCROWS : locks
  PRODUCTS ||--o{ PURCHASES : settles
  PRODUCTS }o--o{ PRODUCTS : parent_lineage
```

Key tables in `crates/octopai-node/src/db.rs` (29 total) cover node metadata (`node_meta`), identity (`users`, `sessions`, `api_keys`), fabric (`arms`, `arm_briefs`, `tasks`, `task_reviews`, `a2a_tasks`, `peers`, `providers`, `mcp_servers`, `mesh_events`), real cost (`model_calls`, `model_prices`), consensus (`bft_blocks`, `bft_slashes`), codecs & memory (`codec_history`, `memories`), compute (`wasm_modules`, `wasm_runs`), economics (`accounts`, `ledger_entries`, `escrows`, `mandates`, `products`, `purchases`, `x402_challenges`), and governance (`audit_log`).

**Append-only tables.** SQLite triggers reject `UPDATE` and `DELETE` on `ledger_entries`, `bft_blocks`, `model_prices`, `arm_briefs`, and `task_reviews`, and on `model_calls` rows once they leave `started`. Corrections are new, opposite entries. The triggers stop accidental damage from a future bug; they do not stop someone with direct database access, which is what the hash chains and `GET /api/v1/ledger/verify` (signature, chain, and balance-replay checks) are for.

---

## 9. Direct Links Between Devices

`octopai-link` carries encrypted messages between enrolled devices over several links at once. It is separate from the HTTPS API and off by default in the node.

```mermaid
flowchart TB
  APP["Application or octopai-node events"]
  MESH["Mesh: queues, probes, acknowledgements"]
  NODE["Node: certificates, sessions, relay rules (no I/O, no clock)"]
  PKT["Packets: splitting, reassembly, stream framing"]
  UDP["UDP"]
  SER["Byte streams and serial ports"]
  BLE["Bluetooth LE (untested)"]

  APP --> MESH
  MESH --> NODE
  MESH --> PKT
  PKT --> UDP
  PKT --> SER
  PKT --> BLE
```

| Decision | Reason |
|---|---|
| Noise `KK` instead of TLS | Radios lose packets and give no reliable stream. Two short messages are enough, since both keys are known from the certificates |
| Sessions in a state machine without I/O or clock | Every order of events can be tested, and time can be made up |
| Several live sessions per peer | When both sides start at once, neither has to guess which session the other kept |
| Encryption when a message leaves the queue | A removed device gets nothing that was still waiting, and counters follow the order of sending |
| COBS framing on byte streams | A zero byte always marks a packet's start, so noise costs at most the packets it touches |
| Settings per link | A check every second is right for Wi-Fi and far too much for LoRa |

Links change nothing in consensus, the ledger or the task pipeline. See [RADIO_LINKS.md](RADIO_LINKS.md) for use, limits and what has been tested.

---

## 10. Component Status Matrix

Rows use `IMPLEMENTED` or `PLANNED` (no `PROTOTYPE` stubs ship in `octopai-node` `v1.1.1`). `UNTESTED` marks a driver that is written but has never run on its hardware.

| Component | Tier | Scope | Status |
|---|---|---|---|
| React 19 Studio UI (9 views, dark/light, strict CSP) | 5 | Built-in (`web/`) | `IMPLEMENTED` |
| Interactive Docs SPA (`/docs/`, offline-ready) | 5 | Built-in (`docs/site/`) | `IMPLEMENTED` |
| Axum 0.8 + `rustls` TLS 1.3 / 1.2 + SSE + `octopai-cli` | 5 | Built-in (`octopai-node`) | `IMPLEMENTED` |
| 16 kHz PCM WebSocket, RMS/ZCR VAD & 300 ms budgeter | 5 | Built-in (`octopai-node`, `octopai-fabric`) | `IMPLEMENTED` |
| External STT/TTS engines (Kyutai, Pulse, Lightning, Kokoro) | 5 | Optional external service | `PLANNED` |
| WebRTC duplex audio transport | 5 | Roadmap (`v1.2.x`) | `PLANNED` |
| 8-arm router, 5 strategies, circuit breakers, local kernels | 4 | Built-in (`octopai-fabric`) | `IMPLEMENTED` |
| 3-tier OS-paged memory + hybrid search + TOON/LZ4 archival | 4 | Built-in (`octopai-memory`) | `IMPLEMENTED` |
| LLM adapters (`openai_compat`, `anthropic`, `gemini`) | 4 | Optional external adapter | `IMPLEMENTED` |
| Qdrant provider registration (no outbound vector sync yet) | 4 | Registry only (`octopai-node`) | `IMPLEMENTED` |
| Live Qdrant vector sync & query bridge | 4 | Roadmap (`v1.3.x`) | `PLANNED` |
| MCP `2026-07-28` stateless server + external server registry | 3 | Built-in (`octopai-fabric`, `octopai-node`) | `IMPLEMENTED` |
| A2A `1.0` Agent Card + JSON-RPC 2.0 handler | 3 | Built-in (`octopai-fabric`, `octopai-node`) | `IMPLEMENTED` |
| TOON 1.0 & Graphlink v2 (`f32`, `i8`, `bit1`) | 3 | Built-in (`octopai-codec`) | `IMPLEMENTED` |
| WAL-backed key-expression mesh & HTTPS peer status probing | 2 | Built-in (registry + `/api/v1/status`) | `IMPLEMENTED` |
| Direct links over UDP and byte streams, with relaying and event forwarding (off by default) | 2 | Built-in (`octopai-link`, `octopai-node`); tested on loopback, in-memory streams and pseudo-terminals | `IMPLEMENTED` |
| Serial radios (LoRa, 900 MHz) through the byte-stream driver | 2 | Built-in (`octopai-link`); no modem tested yet | `UNTESTED` |
| Bluetooth LE driver | 2 | Optional `ble` feature of `octopai-link`; not in `octopai-node` | `UNTESTED` |
| Zenoh REST provider registration (no outbound forwarding yet) | 2 | Registry only (`octopai-node`) | `IMPLEMENTED` |
| Live Zenoh REST forwarding & cross-node task forwarding | 2 | Roadmap (`v1.3.x`) | `PLANNED` |
| Native Zenoh / [NATS](https://docs.nats.io/running-a-nats-service/introduction/installation) / [Apache Iggy](https://iggy.rs/) / Iroh broker transport | 2 | Roadmap (`v1.3.x`) | `PLANNED` |
| OctopAI-BFT (local validator arms, slashing, ML-DSA-65 QC) | 2 | Built-in (`octopai-bft`) | `IMPLEMENTED` |
| Cross-node distributed BFT validator sets over mTLS | 2 | Roadmap (`v1.3.x`) | `PLANNED` |
| `wasmi` fuel-metered Wasm sandbox (4 built-ins + upload) | 1 | Built-in (`octopai-sandbox`) | `IMPLEMENTED` |
| WASI 0.3 component model & [Firecracker](https://firecracker-microvm.github.io/) microVM host | 1 | Roadmap (`v1.4.x`) | `PLANNED` |
| KeyExchange `i128` ledger, escrow, AP2, `x402`, 5% royalties | 1 | Built-in (`octopai-ledger`) | `IMPLEMENTED` |
| Substrate / Polkadot-SDK Merkle anchor export | 1 | Built-in export (`GET /api/v1/ledger/anchor`) | `IMPLEMENTED` |
| Live Substrate / Polkadot-SDK parachain relayer | 1 | Roadmap (`v1.4.x`) | `PLANNED` |
| Auth, Argon2id, RBAC, CSRF, AES-256-GCM, audit log | 1–5 | Built-in (`octopai-crypto`, `octopai-node`) | `IMPLEMENTED` |
| OAuth2/OIDC SSO, WebAuthn MFA, live HIBP check | 5 | Roadmap (`v1.2.x`) | `PLANNED` |

<details>
<summary><strong>Deep Dive: Single-Node BFT vs. Multi-Node Federation in v1.1.1</strong></summary>

In `v1.1.1`, each `octopai-node` runs its own 8-arm BFT validator set in-process using 8 distinct Ed25519 keypairs, real signature verification, real equivocation proofs, and real stake slashing. Multiple `octopai-node` instances federate over HTTPS via `/api/v1/peers`, `/.well-known/agent-card.json`, `/a2a`, and `/mcp`.

In-process BFT protects against faulty/compromised arm logic, enforces deterministic auditability, and lets operators run fault-injection drills with zero cluster overhead—but all 8 arms on one node still share one OS process and host failure domain. Cross-node BFT consensus across physically separate hosts over mTLS is `PLANNED` for `v1.3.x`.

</details>
