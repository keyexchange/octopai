# OctopAI User Guide

**Authors:** [Ash Mozano](https://github.com/amozano) and [Lars Mæhlum](https://github.com/maehluml) · **Version:** `1.1.1` · **License:** [Apache-2.0](../LICENSE)

> **TL;DR**
> - Open `http://127.0.0.1:8080` (or `https://127.0.0.1:8443` with TLS 1.3 / 1.2) and create your first `admin` account (12+ character password).
> - **OctopAI Studio** has **9 views**: Fabric, Router, Consensus, Codecs, Memory, Sandbox, Exchange, Protocols & Voice Loop, and Settings.
> - Everything works locally right after boot. Until you connect an external LLM in **Settings**, tasks run on deterministic local arm kernels labeled `local-kernel:<arm>`, and empty latency charts say `No runs yet`.
> - Need the interactive visual portal? Open `/docs/` on your running node or [site/index.html](site/index.html).

---

## 1. First-Run Setup

When `octopai-node` starts against a fresh SQLite database, it creates the 8 canonical arms, generates Ed25519 and FIPS 204 ML-DSA-65 keys, and writes the signed genesis ledger entries (`100.00 KEX` in `acct:operator`, plus `25.00 KEX` per arm with `10.00 KEX` bonded stake).

```mermaid
flowchart LR
  A["Start octopai-node"] --> B["Open Studio in Browser"]
  B --> C{"setup_required?"}
  C -- "Yes (0 users)" --> D["Create First Admin (12+ chars)"]
  C -- "No" --> E["Sign In or Register Workspace"]
  D --> F["Fabric Overview (8/8 Arms Healthy)"]
  E --> F
```

1. **Launch the node** using the [Installation Guide](INSTALLATION.md).
2. **Open Studio** at `http://127.0.0.1:8080` (or your HTTPS URL).
3. **Create the first admin** (`POST /api/v1/auth/setup`): choose a username, display name, and a strong password of 12–256 characters (common weak passwords are rejected). This setup screen locks permanently (`409 Conflict`) after the first user is created.
4. **Optional team accounts:**
   - **Self-registration** creates an `operator` inside a brand-new isolated workspace (`ws_<id>`) with its own wallet. It is off by default; the node operator turns it on with `security.allow_public_registration = true` and limits it with `security.max_registered_workspaces` (default 100).
   - **Admin-created accounts** (in **Settings**) join the admin's workspace with an explicit role: `admin`, `operator`, `agent`, or `viewer`.
5. **Pick your theme:** Switch between **Pelagic Twilight** (dark) and **Alabaster Reef** (light) in the top bar.

> **Tip:** Signing out invalidates **all** active sessions for your account across browsers, and changing your password invalidates every other active session. Changing your password also revokes all of your API keys, so create new ones afterwards. API keys are created and revoked from a signed-in session, not with another API key.

---

## 2. The 9 Studio Views

| # | View | What You Do Here | Minimum Role (Write) |
|---|---|---|---|
| 1 | **Fabric** | Watch the live 8-arm map, quorum readiness, ledger balance, and SSE event feed | `viewer` (read), `admin` (add arm) |
| 2 | **Router** | Preview scores and route tasks across arms with strategy, BFT, compression, and budget controls | `agent` |
| 3 | **Consensus** | Propose BFT rounds, run Byzantine fault drills, inspect slashing proofs, verify the chain | `operator` (`admin` to rehabilitate) |
| 4 | **Codecs** | Encode/decode TOON, compress vectors and text diffs with Graphlink v2, review run history | `operator` |
| 5 | **Memory** | Store, search (hybrid dense + 1-bit + lexical), and page items across Working, Semantic, and Archival tiers | `agent` (`operator` to delete) |
| 6 | **Sandbox** | Run the 4 built-in WebAssembly modules, test fuel exhaustion, and upload custom `.wasm` files | `operator` |
| 7 | **Exchange** | Inspect double-entry accounts, transfer KEX, issue AP2 mandates, publish/buy `x402` products, export anchors | `agent` (market), `operator` (ledger/mandates) |
| 8 | **Protocols & Voice Loop** | Test MCP `2026-07-28`, A2A `1.0`, mesh pub/sub, peer probes, and the 300 ms voice-loop budgeter | `agent` (`/mcp`, `/a2a`), `operator` (mesh/probes/voice), `admin` (servers/peers) |
| 9 | **Settings** | Manage LLM/Qdrant/Zenoh providers, API keys, users, password, and the audit log | `admin` (providers/users/audit) |

### 2.1 Fabric (Live 8-Arm Map)

The landing view shows **Otti** and the eight arms: **Coral** (reason), **Nori** (memory), **Vega** (route), **Kuro** (guard), **Saffron** (ledger), **Pearl** (codec), **Tide** (tools), and **Ember** (sandbox).

- **Arm status:** Each arm shows `healthy`, `busy`, `degraded`, or `quarantined`, its circuit breaker (`closed`, `open`, `half_open`), trust score (`0.00–1.00`), wallet balance, bonded stake, and `did:key` identity.
- **Quorum indicator:** Displays `n`, `f`, `required`, and `can_finalize`. On a default 8-arm node, `n = 8`, `f = 2`, and `required = 6`.
- **Live stream:** Connects to `GET /api/v1/events` (Server-Sent Events) for real-time `mesh`, `task`, `bft`, `ledger`, and `heartbeat` updates.
- **Idle telemetry:** Before your first routed task, `p50`, `p95`, `p99`, and `last` latency are `null` and display `No runs yet`.

### 2.2 Router (Task Dispatch & Scoring)

Send a prompt or structured JSON context through the multi-objective router:

1. Enter your **prompt** and optionally pick a **capability** (leave blank to auto-infer).
2. Choose a **routing strategy**:
   - `balanced` — blends capability match, trust, latency, cost, and locality.
   - `lowest_latency` — favors the fastest responsive arm.
   - `lowest_cost` — favors the lowest `base_cost_ukex` (for example Pearl at `350` ukex or Vega at `400` ukex).
   - `highest_trust` — favors arms with the strongest trust score: few rejected answers and a clean BFT record.
   - `privacy_first` — favors local `edge` and `enclave` arms over `cloud` tiers.
3. Click **Preview Route** to inspect every arm's `CandidateScore` (and any `exclusion_reason`) with **zero ledger charge**.
4. Toggle **Require BFT** (runs a signed consensus round over the task provenance record before finalizing), **Compress Payload** (encodes `context_json` or the task envelope with TOON), and optional **Review answer before the vote** (asks other arms to approve or reject the answer with signed reasons; requires an LLM provider), set `max_budget_ukex`, and optionally attach an **AP2 mandate** or **preferred provider**.
5. Submit to watch the 6-stage timing breakdown (`route_ms`, `memory_ms`, `execute_ms`, `review_ms`, `bft_ms`, `settle_ms`), `execution_engine` tag, TOON output, escrow settlement, and hybrid Ed25519 + ML-DSA-65 provenance signature.

### 2.3 Consensus & Byzantine Fault Drills

OctopAI lets you safely test what happens when an arm misbehaves—without guessing.

```mermaid
sequenceDiagram
  participant U as Operator
  participant N as octopai-node
  participant H as Honest Arms (6+)
  participant F as Faulty Arm (equivocate)
  participant S as acct:slash-pool

  U->>N: POST /api/v1/bft/propose (inject_faults)
  N->>H: Propose → Prevote → Precommit
  N->>F: Propose
  F-->>N: Two conflicting signed votes
  N->>N: Verify Ed25519 sigs & build equivocation proof
  N->>S: Slash bonded stake & quarantine faulty arm
  H-->>N: >= 6 valid Precommits (Quorum Certificate)
  N-->>U: Finalized block + ML-DSA-65 checkpoint + SlashEvent
```

- **Fault modes** (`POST /api/v1/arms/{id}/fault` or per-round `inject_faults`):
  - `none` — normal honest participation.
  - `silent` — drops votes (simulates crash or network partition).
  - `corrupt` — sends an invalid/corrupted vote payload (rejected by verification).
  - `equivocate` — signs conflicting votes at the same height and round (triggers **equivocation proof**, **automatic stake slashing** to `acct:slash-pool`, and **quarantine**).
- **Try the threshold:** With `n = 8`, inject faults on **1 or 2** arms and watch the block still finalize (`6/8` quorum met). Inject faults on **3** arms and watch the round safely refuse to commit (`quorum_failed`) instead of finalizing untrusted state.
- **Recover an arm:** An `admin` can clear the fault mode (`"none"`) and pass `"rehabilitate": true` to lift quarantine and reset the circuit breaker.
- **Verify the chain:** Click **Verify Chain** (`GET /api/v1/bft/verify`) to re-check every block hash, parent link, Ed25519 quorum certificate, and ML-DSA-65 signature from genesis to head.

### 2.4 Codecs (TOON & Graphlink v2)

- **TOON Workbench:** Paste any JSON object or array of uniform records. Click **Encode** to see the TOON output, exact UTF-8 byte counts, estimated token savings, and a `roundtrip_lossless` check. Click **Decode** to convert TOON back to JSON.
- **Graphlink v2 Vector Delta:** Provide `baseline` and `current` numeric vectors, an `epsilon` pruning threshold, an optional `max_keep_ratio`, and a quantization mode (`f32`, `i8`, or `bit1`). Inspect `compressed_bytes`, `sparsity_pct`, `cosine_similarity`, `rmse`, `max_abs_error`, and the `blake3` digest.
- **Context Delta:** Paste two versions of a text document. The node embeds both with its deterministic local 256-d encoder and reports both vector-delta stats and added/removed/unchanged text segments plus `semantic_drift`.
- **History:** Charts recent real compression runs stored on your node (`GET /api/v1/codec/history`).

### 2.5 Memory (3-Tier OS-Paged Store)

OctopAI separates memory into three tiers modeled on operating-system paging:

| Tier | Purpose | Storage & Behavior |
|---|---|---|
| **Working** | Active, high-salience context | Bounded by `working_budget_tokens`; overflowing items automatically evict to Semantic and are returned in `evicted_to_semantic` |
| **Semantic** | Fast searchable long-term recall | Indexed with 256-d local embeddings, 1-bit binary signatures, and lexical tokens |
| **Archival** | Cold, compact retention | Stored as TOON + LZ4 compressed bytes; tracks exact `archival_saved_bytes` |

- **Hybrid search:** Enter a query, choose `top_k`, filter by tiers, and optionally toggle **1-bit binary prefilter** to inspect `score`, `cosine`, `lexical`, `hamming_similarity`, and `candidates_scanned`.
- **Manual paging:** Move any item between `working`, `semantic`, and `archival` with one click (`POST /api/v1/memory/{id}/page`).
- **Qdrant badge:** Shows `Not configured` unless you register a `qdrant` provider in **Settings** (registration only in `v1.1.1`; live vector sync is planned).

### 2.6 Sandbox (Fuel-Metered WebAssembly)

Run deterministic, zero-I/O WebAssembly actors inside `wasmi`:

| Built-in Module | Exported Functions | Good For |
|---|---|---|
| `octo-math` | `fibonacci(n) -> i64`, `gcd(a, b) -> i32`, `dot_i32(a, b, c, d) -> i32` | Deterministic arithmetic & fuel scaling |
| `octo-score` | `route_score(trust_bp, speed_bp, cost_bp) -> i32` | Basis-point routing kernel checks |
| `octo-hash` | `fnv1a_step(state, byte) -> i32`, `mix32(x) -> i32` | Fast non-cryptographic mixing |
| `octo-spin-guard` | `infinite_loop(n) -> i32` | Proving runaway code stops cleanly with `out_of_fuel` |

- Set `fuel_limit` (for example `50000`) and `max_memory_pages` (each Wasm page is 64 KiB; `4` pages = 256 KiB). The allowed ranges are 100 to 5,000,000 fuel and 1 to 64 pages.
- **Upload custom `.wasm`:** Up to `256 KiB`, base64-encoded. The server checks the `\0asm\x01\0\0\0` header, rejects any module declaring host imports, validates with `wasmi`, and displays exported signatures and the BLAKE3 digest.

### 2.7 Exchange (Ledger, AP2 Mandates & `x402` Marketplace)

- **Ledger & Invariant:** View every account, active 2-phase escrow, and journal entry. Run **Verify Ledger** (`GET /api/v1/ledger/verify`) to confirm `total_debits_ukex == total_credits_ukex`, BLAKE3 hash-chain integrity, and Ed25519 signatures.
- **Transfers:** Send exact micro-KEX between accounts with a memo and optional `mandate_id`.
- **AP2 Mandates:** Create a signed spending cap (`max_total_ukex`, `max_per_tx_ukex`, `allowed_categories`, `ttl_seconds`) for an agent or workflow. Revoke it anytime with one click.
- **Marketplace & `x402`:** Publish a **Value-Add Product** (optionally linking `parent_product_ids` for lineage). Attempting to access an unpurchased product returns HTTP `402 Payment Required` with a `PAYMENT-REQUIRED` challenge containing a single-use `nonce` (10-minute expiry, bound to your user, workspace, product, and quoted price). Clicking **Purchase & Open** (or **Pay & Open** from the 402 dialog) sends that `nonce` as `x402_nonce` to settle atomically: it checks your balance and AP2 mandate, consumes the nonce in the same transaction as the ledger entries (rejecting with `409` if the price rose after the challenge so you are never charged more than quoted, and opening the confirmation dialog in Studio if the card price became stale), pays a **5% royalty split** to parent producers, updates the dynamic price, and returns the content plus a reusable `payment_token`.
- **Merkle Anchor Export:** Download a hybrid-signed (Ed25519 + ML-DSA-65) checkpoint from `GET /api/v1/ledger/anchor` for external Substrate/Polkadot-SDK anchoring.

### 2.8 Protocols & Voice Loop

- **MCP `2026-07-28`:** Browse the 8 built-in tools, resources, and prompts, run JSON-RPC 2.0 calls with `MCP-Thread-Id`, or register an external HTTP MCP server (`admin`, SSRF-checked).
- **A2A `1.0`:** Inspect `/.well-known/agent-card.json` and send `message/send`, `tasks/get`, or `tasks/cancel` requests to `/a2a`.
- **Mesh Pub/Sub:** Publish JSON to a key expression such as `octopai/fabric/alerts/edge` and filter events using `*` (single segment) and `**` (zero or more segments).
- **Peers:** Register remote `octopai-node` URLs (`admin`) and click **Probe** (`operator+`) to fetch their live `/api/v1/status` health and latency.
- **Voice Loop (300 ms Design Budget):** Connect to `/api/v1/voice/ws` to stream 16 kHz 16-bit mono PCM audio (seeing live RMS energy and zero-crossing VAD) or send a text turn (also available via `POST /api/v1/voice/probe`). Compare your real stage timings against the **300 ms design budget** (`150 ms STT + 50 ms reason + 100 ms TTS`). External STT/TTS engines are not bundled in `v1.1.1`.

### 2.9 Settings

- **Providers (`admin`):** Connect optional LLM adapters (`openai_compat` for Ollama, `llama.cpp`, `BitNet.cpp`, `mistral.rs`, vLLM, OpenAI; `anthropic`; `gemini`) or register `qdrant` / `zenoh_rest` endpoints (registration only in `v1.1.1`; live sync and forwarding are planned). API keys are encrypted with AES-256-GCM; after saving, you only ever see `has_api_key` and a masked hint like `••••1234`.
- **API Keys:** Mint scoped `oct_...` Bearer keys (`viewer`, `agent`, or `operator` in Studio; `admin` API keys can be minted via `POST /api/v1/auth/api-keys` with `role: "admin"` using a signed-in admin browser session — API keys cannot create or revoke API keys, and keys can never exceed your own role). Copy the key immediately—it is displayed once and stored only as a BLAKE3 hash.
- **Users (`admin`):** Create workspace users and deactivate accounts (immediately revoking all sessions and API keys).
- **Audit Log (`admin`):** Review security and administrative events with zero secrets logged.

---

## 3. Keyboard Shortcuts

| Shortcut | Where | Action |
|---|---|---|
| `Cmd/Ctrl+K` | Studio | Open or close the command palette |
| `1`–`9` | Studio (when not typing in a field) | Jump directly to Studio views 1 through 9 |
| `/` | Docs SPA (and search-enabled views) | Focus the instant search box |
| `Esc` | Modals, drawers, search | Close active dialog/drawer or clear search focus |
| `Tab` / `Shift+Tab` | Everywhere | Move keyboard focus across interactive controls |
| `Enter` / `Space` | Accordions, tabs, buttons | Toggle section or activate control |

---

## 4. Troubleshooting

| Symptom | Likely Cause | Fix |
|---|---|---|
| `403 csrf_failed` on `POST` | Missing or stale `X-CSRF-Token` header when using cookies | Fetch `GET /api/v1/auth/csrf` and send `X-CSRF-Token`, or authenticate with `Authorization: Bearer oct_...` (Bearer takes precedence over a session cookie and skips CSRF) |
| `409 conflict` on `/api/v1/auth/setup` | An admin user already exists | Sign in via `/api/v1/auth/login` or register a separate workspace |
| `405 Method Not Allowed` | Sent `PUT`, `PATCH`, `DELETE`, or `TRACE` | Use `POST` endpoints (for example `/api/v1/memory/{id}/delete`) |
| `quorum_failed` on task or BFT round | 3 or more of the 8 arms are faulty, silent, or quarantined | Check **Consensus**, clear fault modes, and have an `admin` rehabilitate quarantined arms |
| `mandate_exceeded` | Spend exceeds `max_per_tx_ukex`, `max_total_ukex`, category, or TTL | Issue a new AP2 mandate or lower `max_budget_ukex` |
| Provider/peer URL rejected | SSRF guard blocks private/loopback IPs by default | For local Ollama/Qdrant/peers, set `OCTOPAI_ALLOW_PRIVATE_UPSTREAMS=true` and restart |
| `out_of_fuel` in Sandbox | Wasm module exceeded `fuel_limit` (or looped forever) | Increase `fuel_limit` for legitimate work, or inspect the module for unbounded loops |
| Latency shows `No runs yet` | Zero finished tasks are recorded in the persisted SQLite `tasks` table (running, failed, and interrupted rows are excluded) | Route at least one task in **Router**; OctopAI never invents placeholder latency |
| Docs SPA says `Offline — open from a running OctopAI node...` | Opened `docs/site/index.html` directly via `file://` or node is stopped | Open `http://127.0.0.1:8080/docs/` while `octopai-node` is running |

---

## 5. FAQ

<details>
<summary><strong>Does OctopAI ship with an LLM or require a GPU?</strong></summary>

No. OctopAI is a routing, consensus, memory, sandbox, and accounting fabric—it does not bundle model weights and runs comfortably on CPU-only hardware. Without a configured provider, tasks execute on deterministic local arm kernels tagged `local-kernel:<arm>`. To use a neural LLM, attach Ollama, `llama.cpp`, `BitNet.cpp`, `mistral.rs`, vLLM, OpenAI, Anthropic, or Gemini in **Settings → Providers**.

</details>

<details>
<summary><strong>Is KEX a public cryptocurrency?</strong></summary>

In `v1.1.1`, KEX (KeyExchange Credit, `1 KEX = 1,000,000 ukex`) is an internal, exact-integer double-entry accounting unit maintained by your node's SQLite-backed ledger. You can export hybrid-signed Merkle checkpoints (`GET /api/v1/ledger/anchor`) for external Substrate/Polkadot-SDK anchoring, which is `PLANNED` as a live relayer in a future release.

</details>

<details>
<summary><strong>Why is the BFT quorum 6 instead of 5 for 8 arms?</strong></summary>

For `n = 8`, `f = floor((8 - 1) / 3) = 2`. Two subsets of size 5 inside 8 nodes can overlap in only `5 + 5 - 8 = 2` nodes—which could both be Byzantine! Requiring a strict `> 2/3` supermajority of `q = floor(2n / 3) + 1 = 6` guarantees every two quorums overlap in at least `6 + 6 - 8 = 4` arms (at least 2 honest arms), while still finalizing when 2 arms are offline or faulty.

</details>

<details>
<summary><strong>Can two teams share one OctopAI node safely?</strong></summary>

Yes. Users who register through `POST /api/v1/auth/register` receive their own isolated `ws_<id>` workspace and wallet, and every query checks `workspace_id` and role permissions on the server. For strict regulatory or hardware-level isolation between hostile tenants, run separate `octopai-node` instances inside separate VMs or Firecracker microVMs.

</details>
