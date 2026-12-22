# Changelog

**Author:** Prof Ash (ash@keyexchange.org) · **Version:** `1.1.0` · **License:** [Apache-2.0](LICENSE)

All notable changes to **OctopAI** are recorded in this file. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning 2.0.0](https://semver.org/spec/v2.0.0.html).

> **TL;DR**
> - **`1.1.0` (2026-12-22)** introduces detached task execution with crash recovery, atomic mandate reservations, fenced reference grounding, dated real-USD cost tracking, versioned append-only arm briefs, optional parallel multi-arm answer review, broad security and IV&V hardening, updated dependencies (`vite` `7.3.8`, `vitest`, `react` `19.1.10`, `lz4_flex` `0.11.7`), and Podman-first documentation and manifests.
> - **`1.0.1` (2026-12-17)** is a security, correctness, UI accessibility, documentation, and deployment hardening patch release across the 8-crate Rust workspace (source edits in 6 crates; `octopai-memory` and `octopai-sandbox` version-bumped in lockstep), the React 19 Studio UI, the Docs SPA, and container/systemd/Kubernetes manifests.
> - **`1.0.0` (2026-12-15)** is the first complete, standalone release of OctopAI, turning the March 2026 [Blueprint for a Cognitive Fabric (v1)](docs/Blueprint%20for%20a%20Cognitive%20Fabric%20%28v1%29.pdf) into an 8-crate safe-Rust workspace, `octopai-node`, `octopai-cli`, React 19 Studio UI, and offline-capable interactive documentation SPA.
> - Optional external runtimes (Firecracker host orchestration, native Zenoh/NATS/Iggy transports, live Substrate parachain submission, external STT/TTS, OAuth2/OIDC, WebAuthn MFA) remain clearly scoped as `PLANNED` on the post-`1.0.0` roadmap.

---

## [1.1.0] - 2026-12-22

Improvements adopted from a review comparing OctopAI with the *virtual-company* experiment (real-cost tracking and independent checking of work), paired with security, IV&V, frontend, container, and documentation hardening.

### Security & IV&V Hardening

- **Codec & cryptography:** Added TOON decoder OOM and recursion-depth guards, enforced `CapabilityGrant` root trust and delegation checks, updated Merkle trees to RFC 6962 odd-node promotion, and upgraded `lz4_flex` to `0.11.7` (CVE-2026-32829).
- **Consensus & tenancy:** Made BFT nested-transaction slashing atomic, fixed BFT quorum downgrade handling, and tightened multi-tenant isolation checks.
- **Network & TLS:** Added bounded upstream reads alongside SSRF validation, added a TLS handshake timeout, guarded `X-Forwarded-For` behind `OCTOPAI_TRUSTED_PROXIES`, and made cookie-authenticated `voice_ws` upgrades fail closed when `Origin` is missing.
- **Frontend & dependencies:** Upgraded `vite` to `7.3.8` (CVE-2026-140097), upgraded `vitest` and `@vitest/coverage-v8` to `3.2.7`, upgraded `react` and `react-dom` to `19.1.10`, improved WCAG 2.2 AA contrast and keyboard accessibility, fixed the SSE envelope parser, and fixed Anthropic and Gemini URL presets (removing duplicate `/v1` and `/v1beta` segments).
- **Containers & docs:** Added synchronized `.containerignore` and `.dockerignore`, pinned explicit base image tags and added `curl`-based `HEALTHCHECK` in `Containerfile`, switched documentation and Compose workflows to Podman-first (Docker as backup) with official tool download links, replaced `npm ci` references with `npm install --no-audit --no-fund` (with `web/package-lock.json` gitignored), and tightened systemd and Kubernetes manifests.
- **Upgrade note (`1.0.x` -> `1.1.0`):** Cryptographic domain/digest hardening (`octopai.bft.valset.v2`, `octopai.cap.sign.v2` with `trusted_root_dids`, `workspace_id` in mandate signatures, and RFC 6962 odd-node Merkle promotion) means pre-`1.1.0` persisted BFT blocks, mandates, and odd-leaf Merkle proofs do not verify under `1.1.0`; start from a fresh SQLite database when upgrading from `1.0.x`.

### Bug Fixes

- **Spending mandates hold under concurrency:** Task fees are now reserved against the mandate when they go into escrow, in the same SQLite transaction as the check, using a guarded `UPDATE`. Previously the spend was recorded only after the model call returned, so parallel tasks all saw the old total; five parallel tasks against a one-task mandate all passed (6,000 of 1,200 ukex). Failed, rejected, and quorum-failed tasks give the reservation back. Transfers and purchases use the same guarded update, and the transfer path is now one transaction.
- **No more money stuck in escrow:** The task pipeline runs on its own Tokio task, so a caller disconnect or the 60 s HTTP timeout no longer abandons a held fee. At startup, `recover_interrupted_tasks` refunds every `pending` escrow, marks `running` tasks `interrupted`, and closes `started` model calls. Escrows resolve exactly once, so a stale task finishing after recovery cannot pay out or refund twice.
- **Atomic, loud settlement:** BFT block, escrow release/void, arm stats, and the final task record are written in one transaction. Ledger, escrow, and mandate errors on money paths are no longer silently ignored; if settlement fails, the hold is refunded immediately.
- **Failed tasks leave a record:** A `running` task row is written with the hold, and failed provider calls end as `failed` tasks with the error, instead of leaving no trace.
- **Unknown provider fails loudly:** An unknown `preferred_provider_id` returns `404` instead of silently running the local kernel.

### Answer Quality

- **Memories and context reach the model:** Recalled memories and `context_json` are sent to external models inside a fenced `<reference_material>` block, labeled as data rather than instructions and size-capped. New `[providers] memory_sharing` setting (`none`, `local_only` (default), `all`) controls whether private memories may go to cloud providers.
- **Distinct arms:** Each arm has a versioned, append-only brief (purpose, what to refuse, what a good result looks like) used as its system prompt, plus an optional default provider and model. Task records show the brief version and model used.
- **Optional review step (`"review": true`):** One to three other arms review the answer with specific jobs (answers the question, fact check, policy check), preferring reviewers on a different model. Any rejection marks the task `rejected` with visible reasons (refunded by default). Reviews are signed by the reviewer arm key, stored append-only, and included in the BFT payload. Without a model the result is `not_reviewed`, never `approved`. `GET /api/v1/reviews/stats` tracks reject rates and flags reviewers that never reject.

### Real Cost Tracking

- Every external call is recorded in `model_calls` (written as `started` before the call) with provider, model, provider-reported tokens (`null` when unreported), latency, status, and cost. Real cost uses an operator-entered, append-only, dated price list (`/api/v1/model-prices`) and is shown next to, and separate from, the KEX fee. Gemini calls now send `maxOutputTokens`.

### Ledger Safety

- SQLite triggers make `ledger_entries`, `bft_blocks`, `model_prices`, `arm_briefs`, and `task_reviews` append-only, and freeze `model_calls` rows once completed.

### Hardening from independent verification

- **Any failure after the hold refunds it:** errors during usage recording, review setup, review persistence, or settlement now close open model calls, refund the escrow and mandate reservation, and finalize the task as `failed` in one transaction. Previously only provider errors and settlement errors did. Provider failures now also count toward the arm's `tasks_failed` statistic (routing scores are unaffected).
- **Prompt fences:** memories, attached context, the prompt, and the answer under review have `<reference_material>`, `<task>`, and `<answer>` tags neutralized case-insensitively, including closing and attribute forms.
- **Provider checks:** only `openai_compat`, `anthropic`, and `gemini` providers can execute tasks or be set as an arm's default; a registry-only provider (`qdrant`, `zenoh_rest`) is rejected before any fee is held. Gemini model overrides are validated. Deleting a provider clears it from any arm that used it.
- **Mandate guard:** the reservation `UPDATE` also enforces `max_per_tx_ukex` and uses overflow-free arithmetic.
- **Privacy:** the AWS IPv6 metadata address `fd00:ec2::254` is never treated as a local provider for memory sharing.
- **Status latency:** `GET /api/v1/status` latency percentiles use the 500 most recent finished tasks and ignore running, failed, and interrupted rows.
- **Environment overrides:** `OCTOPAI_MEMORY_SHARING`, `OCTOPAI_MAX_REFERENCE_CHARS`, `OCTOPAI_MAX_OUTPUT_TOKENS`, `OCTOPAI_EXECUTE_TIMEOUT_SECS`, `OCTOPAI_REVIEW_REFUND_ON_REJECT`, `OCTOPAI_REVIEW_DEFAULT_REVIEWERS`, `OCTOPAI_REVIEW_TIMEOUT_SECS`. Invalid values stop startup with the variable named.
- **Protocols and Studio:** the MCP `octopai_route_task` schema lists all task fields (including `review`), A2A artifacts include `review_status`, and the Studio shows running and interrupted tasks with the right colors, the brief and model used, real usage, and integrity versus review.

### Documentation

- README, Architecture, Economics, and API Reference now say that consensus protects the integrity of the record, not the quality of the answer, and that all eight arms run in one process. They also document the review step, the real-cost model, mandate reservation, and recovery, rename "tamper-evident audit log" wording to plain "audit log" in current docs, and clarify `rustls` TLS 1.3 / 1.2 support.

---

## [1.0.1] — 2026-12-17

### Security Fixes

- **BFT Chain Verification:** `verify_chain` now binds each block's validator count and sorted validator-set hash into the block header (keeping historical blocks valid when new arms are added at runtime while rejecting forged quorums), checks every vote's height, view, phase, and block hash against the block header, and retains backward-compatible verification for legacy blocks.
- **DNS-Pinned SSRF Guard:** Outbound requests for external LLM providers and peer probes now pin validated DNS answers to the HTTP client, disable redirects, normalize trailing-dot hostnames, block `0.0.0.0/8`, cloud-metadata IPs (`169.254.0.0/16`, `100.100.100.200`, `fd00:ec2::254` even via DNS when private upstreams are enabled), documentation, benchmarking, and reserved ranges, and unwrap IPv4-mapped/compatible IPv6, NAT64 (`64:ff9b::/96`), 6to4 (`2002::/16`), and Teredo (`2001::/32`) addresses to reject disallowed embedded IPv4 targets.
- **WebSocket Cross-Origin Protection:** Cookie-authenticated upgrades to `GET /api/v1/voice/ws` now validate the `Origin` header against the configured allow-list and reject cross-origin upgrades with `403 Forbidden` (while continuing to allow same-origin cookie and Bearer-token upgrades).
- **Gemini Model ID Validation:** `POST /api/v1/providers` and outbound Gemini calls now restrict `model` identifiers to 1–128 ASCII characters in `[A-Za-z0-9._-]` without `..`, returning `400 Bad Request` on invalid values.
- **Strict Ed25519 & `octopai-crypto` Library API Hardening:** Classical signature verification now uses strict Ed25519 validation (`verify_strict`). In the `octopai-crypto` library API, added `verify_hybrid_strict` (binding the expected classical public key alongside ML-DSA-65) and hardened `CapabilityGrant::verify`/`attenuate` to reject `..` path traversal and already-expired attenuations.
- **RBAC & x402 Purchase Verification:** `POST /api/v1/codec/*` and `POST /api/v1/voice/probe` now enforce `operator+` access, `GET /api/v1/marketplace/products/{id}/access` verifies that a payment receipt's `entry_hash` exists in recorded `purchases`, and `tasks/cancel` scopes updates by `workspace_id`.

### Correctness Fixes

- **Ledger Journal Replay, Atomic Purchases & Mandates:** `verify_ledger` now replays every signed journal entry to verify each account balance matches the journal, `check_mandate` rejects non-positive spend amounts and bounds, and marketplace purchases wrap payment, royalty splits, mandate/sales updates, and receipt creation in a single atomic SQLite transaction so any failure rolls back completely.
- **Graphlink v2 Decompression:** `graphlink_decompress` now rejects duplicate indices, `u32` varint overflows, non-finite `f32` deltas, and oversized declared LZ4 lengths.
- **Configuration Validation:** Startup now fails closed when only one of `tls.cert_path` or `tls.key_path` is configured, and wires `OCTOPAI_FORCE_SECURE_COOKIES` and `OCTOPAI_AUTH_RATE_LIMIT_PER_MINUTE`.
- **Quorum Arithmetic:** `compute_quorum` now uses `u128` intermediate arithmetic so extreme `usize` validator counts cannot overflow.

### Studio UI Fixes

- **Role Gating:** Disabled MCP/A2A submit actions for `viewer` roles and gated Codecs and HTTP Voice Probe actions to `operator+` roles with clear role-requirement hints.
- **Auth & Session Hygiene:** Password rotation now updates the in-memory CSRF token, `accessProduct` triggers the unauthorized handler on `401`, SSE reconnects with exponential backoff on unexpected close, and ephemeral view state resets cleanly on sign-out or user switch.
- **Accessibility & Precision:** Added keyboard focus traps and return-focus restoration to modals, drawers, and the command palette; enabled keyboard activation on table rows and SVG arm nodes; rewrote compact micro-KEX formatting with `BigInt`; fixed status pill polarity for voided escrows, expired mandates, unreachable peers, and failed quorum audits; and fixed singular/plural count labels.

### Documentation Corrections

- Aligned all 67 API routes, request/response schemas, HTTP error codes, `POST /api/v1/peers/{id}/probe` behavior, escrow reserve semantics, TOON alphabetical key ordering, and MCP `2026-07-28` Multi Round-Trip Requests (MRTR) terminology with the Rust implementation.
- Documented `OCTOPAI_FORCE_SECURE_COOKIES`, `OCTOPAI_AUTH_RATE_LIMIT_PER_MINUTE`, partial-TLS fail-closed startup, DNS-pinned SSRF, cross-origin WebSocket rejection, Gemini model ID validation, strict Ed25519, and `x402` purchase-table verification across Markdown guides and the Docs SPA.
- Updated the author and security-contact email to `ash@keyexchange.org` across workspace metadata, runtime status, CLI metadata, Studio UI, configs, and documentation, and tracked `docs/Blueprint for a Cognitive Fabric (v1).pdf`.

### Deployment Hardening

- **`Containerfile`:** Defaults `OCTOPAI_ENV=production` and updates `HEALTHCHECK` to derive the port from `OCTOPAI_BIND` and probe HTTPS when `OCTOPAI_TLS_CERT` is set.
- **`compose.yaml`:** Pinned optional adapter images to `qdrant:v1.13.4` and `ollama:0.6.2` with `no-new-privileges` and loopback port bindings.
- **Kubernetes & systemd:** Added `automountServiceAccountToken: false` and CPU/memory resource requests/limits to `deploy/kubernetes.yaml`, and added `PrivateDevices`, kernel/cgroup protection, `RestrictRealtime`, `RestrictSUIDSGID`, and `UMask=0077` to `deploy/octopai.service`.

---

## [1.0.0] — 2026-12-15

### Added

- **Workspace & Safety:** Eight-crate Rust workspace (`octopai-crypto`, `octopai-codec`, `octopai-bft`, `octopai-ledger`, `octopai-memory`, `octopai-sandbox`, `octopai-fabric`, `octopai-node`) enforcing `#![forbid(unsafe_code)]` and zero `build.rs` scripts, backed by SQLite WAL.
- **Cryptography & Identity (`octopai-crypto`):** Hybrid Ed25519 + FIPS 204 ML-DSA-65 signatures, `did:key` identities, BLAKE3 hashing and Merkle trees, Argon2id password hashing with unique 16-byte CSPRNG salts, AES-256-GCM secret sealing for provider keys, attenuable capability tokens, and constant-time comparisons.
- **8-Arm Cognitive Fabric & Router (`octopai-fabric`):** Eight canonical autonomous arm actors (Coral, Nori, Vega, Kuro, Saffron, Pearl, Tide, Ember) with persistent wallets and bonded stake, custom arm registration, five routing strategies (`balanced`, `lowest_latency`, `lowest_cost`, `highest_trust`, `privacy_first`), dry-run route preview, per-arm circuit breakers, and explicit `execution_engine` tagging (`local-kernel:<arm>` vs. `provider:<name>`).
- **Byzantine Fault Tolerant Consensus (`octopai-bft`):** Tendermint/Simplex-inspired `Propose → Prevote → Precommit` state machine (`n = 8, f = 2, quorum = 6`), Ed25519 vote verification, view-change on faulty leaders, fault-injection drills (`equivocate`, `silent`, `corrupt`), automatic equivocation proof generation, stake slashing to `acct:slash-pool`, arm quarantine/rehabilitation, ML-DSA-65 block checkpoints, and full genesis-to-head chain verification (`GET /api/v1/bft/verify`).
- **Codecs (`octopai-codec`):** Lossless TOON 1.0 encoder/decoder with byte and estimated-token reporting, plus Graphlink v2 semantic-delta vector and context-delta compression supporting `f32`, `i8`, and `bit1` quantization, pruning, `lz4_flex` framing, BLAKE3 integrity tags, and distortion reporting (cosine similarity, RMSE, max absolute error).
- **3-Tier OS-Paged Memory (`octopai-memory`):** Working, Semantic, and Archival tiers with automatic working-budget eviction, deterministic local 256-d semantic encoder, hybrid search (dense cosine, optional 1-bit binary Hamming prefilter, and lexical scoring), explicit page-in/page-out, and TOON + LZ4 archival compression tracking.
- **WebAssembly Sandbox (`octopai-sandbox`):** Pure-Rust `wasmi` runtime with deterministic fuel metering, linear-memory page caps, zero host imports, four built-in `.wasm` modules (`octo-math`, `octo-score`, `octo-hash`, `octo-spin-guard`), and validated custom `.wasm` uploads up to 256 KiB.
- **KeyExchange.org Ledger & Marketplace (`octopai-ledger`):** Exact `i128` micro-KEX double-entry accounting (`1 KEX = 1,000,000 ukex`), signed genesis funding, 2-phase task escrow, BLAKE3 hash-chain verification, AP2 cryptographic spending mandates (create/enforce/revoke), HTTP `402 Payment Required` (`x402`) product access and atomic settlement, Value-Add Product provenance DAG with 5% parent royalty splits, dynamic scarcity pricing, and hybrid-signed Substrate/Polkadot-SDK Merkle anchor export.
- **Protocols, Mesh & Voice Loop (`octopai-node`, `octopai-fabric`):**
  - Stateless **MCP `2026-07-28`** JSON-RPC 2.0 endpoint (`/mcp`) with 8 built-in tools, resources, prompts, `MCP-Protocol-Version`, and `MCP-Thread-Id` correlation header echo, plus SSRF-checked external MCP server registration.
  - **A2A `1.0`** Agent Card (`/.well-known/agent-card.json`) and JSON-RPC 2.0 endpoint (`/a2a`) for opaque-peer task delegation.
  - Zenoh-style wildcard (`*`, `**`) WAL-backed pub/sub mesh, live Server-Sent Events (`/api/v1/events`), and SSRF-guarded HTTPS peer registry with `/api/v1/status` health probing (cross-node task/event forwarding is planned).
  - Authenticated **16 kHz 16-bit mono PCM WebSocket** (`/api/v1/voice/ws`) and HTTP probe (`POST /api/v1/voice/probe`) tracking RMS energy, zero-crossing VAD, and per-stage timing against the 300 ms Blueprint design budget (`150 ms STT + 50 ms reason + 100 ms TTS`).
  - Optional SSRF-guarded LLM provider adapters (`openai_compat` for OpenAI, Ollama, `llama.cpp`, `BitNet.cpp`, `mistral.rs`, vLLM; `anthropic`; `gemini`), plus registration-only `qdrant` and `zenoh_rest` provider entries (live vector sync and REST forwarding are planned).
- **Server, CLI & Security (`octopai-node`):** Axum 0.8 + `rustls` TLS 1.3, first-run admin setup, multi-tenant isolated self-registration, RBAC (`admin`, `operator`, `agent`, `viewer`), BLAKE3-hashed opaque sessions and `oct_...` Bearer API keys, CSRF protection, strict HTTP method allow-list (`GET`, `HEAD`, `POST`, `OPTIONS`), strict CSP and security headers, rate limiting, tamper-evident audit log, Prometheus `/metrics`, `/healthz`, `/readyz`, and `octopai-cli`.
- **Studio UI & Brand (`web/`, `assets/brand/`):** React 19 + Vite + Tailwind CSS v4 + TypeScript Studio covering 9 views (Fabric, Router, Consensus, Codecs, Memory, Sandbox, Exchange, Protocols & Voice Loop, Settings) with dark/light themes, Otti mascot artwork, and favicon suite.
- **Documentation (`docs/`, `docs/site/`):** Complete Markdown guide suite (`USER_GUIDE.md`, `INSTALLATION.md`, `DEVELOPER_GUIDE.md`, `ARCHITECTURE.md`, `API_REFERENCE.md`, `PROTOCOLS.md`, `ECONOMICS.md`, `RESEARCH_2026.md`), `SECURITY.md`, `CONTRIBUTING.md`, and an offline-capable, strict-CSP interactive HTML SPA served at `/docs/`.
- **Deployment:** `Containerfile`, multi-node `compose.yaml`, `config/local_mesh.toml`, `config/production.toml`, and `deploy/` manifests for systemd and Kubernetes.

### Changed

- Replaced the initial `v0.1-alpha` placeholder `README.md` (which referenced planned `octopai-router` and `keyexchange-node` binaries) with the unified `octopai-node` and `octopai-cli` `v1.0.0` release. The original March 2026 Blueprint PDF and `img/design_v0.1.svg` remain preserved unchanged.

### Security Notes

- Production deployments must set `OCTOPAI_MASTER_KEY` and configure TLS 1.3 (`OCTOPAI_TLS_CERT`, `OCTOPAI_TLS_KEY`) or terminate TLS at a trusted reverse proxy.
- OAuth2/OIDC SSO, WebAuthn MFA, and live HIBP k-anonymity password checks are not yet included in `1.0.0` and are tracked in [SECURITY.md](SECURITY.md) as `PLANNED`.

<details>
<summary><strong>Deep Dive: Release Evolution from Blueprint v1 to v1.0.0</strong></summary>

```mermaid
flowchart LR
  B["Mar 2026 · Blueprint v1 (PDF)"] --> R["Dec 2026 · v1.0.0 Standalone Fabric"]
  R --> N1["v1.1.x · STT/TTS, WebRTC, OIDC/MFA (PLANNED)"]
  N1 --> N2["v1.2.x · Native Zenoh/Iggy & Multi-Node BFT (PLANNED)"]
  N2 --> N3["v1.3.x · WASI 0.3, Firecracker & Parachain Relayer (PLANNED)"]
```

See [docs/RESEARCH_2026.md](docs/RESEARCH_2026.md) for the rationale behind each technology selection between March and December 2026.

</details>
