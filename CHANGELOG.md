# 📋 Changelog

**Author:** Prof Ash (ash@keyexchange.com) · **Version:** `1.0.0` · **License:** [Apache-2.0](LICENSE)

All notable changes to **OctopAI** are recorded in this file. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning 2.0.0](https://semver.org/spec/v2.0.0.html).

> **TL;DR**
> - **`1.0.0` (2026-12-15)** is the first complete, standalone release of OctopAI, turning the March 2026 [Blueprint for a Cognitive Fabric (v1)](docs/Blueprint%20for%20a%20Cognitive%20Fabric%20(v1).pdf) into an 8-crate safe-Rust workspace, `octopai-node`, `octopai-cli`, React 19 Studio UI, and offline-capable interactive documentation SPA.
> - Optional external runtimes (Firecracker host orchestration, native Zenoh/NATS/Iggy transports, live Substrate parachain submission, external STT/TTS, OAuth2/OIDC, WebAuthn MFA) remain clearly scoped as `PLANNED` on the post-`1.0.0` roadmap.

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
  - Stateless **MCP `2026-07-28`** JSON-RPC 2.0 endpoint (`/mcp`) with 8 built-in tools, resources, prompts, `MCP-Protocol-Version`, and `MCP-Thread-Id` (MRTR) echo, plus SSRF-checked external MCP server registration.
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
