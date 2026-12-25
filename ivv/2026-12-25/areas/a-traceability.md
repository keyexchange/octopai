# Area A IV&V Report — Requirements & Design Traceability (OctopAI v1.1.1 / `main`)

**Audit Date:** 2026-12-25  
**Scope:** Requirements and design traceability across `README.md`, `docs/*.md`, `SECURITY.md`, `CHANGELOG.md`, `config/*.toml`, `docs/Blueprint for a Cognitive Fabric (v1).pdf`, and `img/design_v0.1.svg` mapped to Rust (`crates/*/src/`, `crates/*/tests/`) and Studio (`web/src/`) code and tests.  
**Outputs:** [traceability.csv](../traceability.csv) and this report.  
**Epistemic Tagging:** Every factual statement below is tagged `[Verified]`, `[Inferred]`, or `[Not verified: <reason>]`.

---

## 1. Executive Summary & Traceability Counts

- **[Verified]** All 65 concrete behavioral claims extracted into `ivv/2026-12-25/traceability.csv` map to exact source, implementation, and test citations observed directly in repository files:
  - **Total claims:** `65`
  - **Implemented and tested:** `48` (`73.8%`)
  - **Implemented, untested:** `4` (`6.2%`) — `SEC-05` (`main.rs` live TLS listener/timeout/conn cap), `CLI-01` (10 `octopai-cli` subcommands), `CLI-04` (`octopai-node` binary flags), `ADP-04` (`octopai-link` `ble` feature on real hardware)
  - **Partly implemented:** `8` (`12.3%`) — `BLP-01..04` (Blueprint v1 external runtimes replaced by standalone core + pluggable/planned adapters), `API-13` (error table misses 2 variants), `LIM-01` (2 MiB limit untested), `CFG-02` (`OCTOPAI_LINKS_ENABLED` missing from env table), `ADP-03` (`octopai-link` radio/Wi-Fi hardware untested)
  - **Stubbed:** `0` (`0.0%`)
  - **Missing:** `1` (`1.5%`) — `BLP-05` (Blueprint v1 `600+` agents / `90%+` retrieval / `7x` deployment / `70 credits/M records` figures, honestly reclassified as non-benchmark design targets in `docs/ARCHITECTURE.md:26`)
  - **Contradicted:** `4` (`6.2%`) — `API-12` (route count 74/75th vs 77/78), `SEC-01` ("8 Rust crates" vs 9 crates), `CLI-03` (`octopai-cli` minting admin API keys), `DOC-01` (`v1.1.1` headers on `[Unreleased]` docs)
- **[Verified]** Across all **78** HTTP/WS endpoints registered in `crates/octopai-node/src/lib.rs:31-207`, every single endpoint (`77` documented API endpoints + `GET /docs`) has corresponding integration test coverage in `crates/octopai-node/tests/*.rs`, and all core Rust crates contain substantive non-tautological unit and property-style tests.
- **[Verified]** OctopAI's documentation consistently avoids presenting `PLANNED` external adapters (`Firecracker`, `WASI 0.3`, `Kyutai`/`Pulse`/`Lightning`/`Kokoro`, `WebRTC`, live `Qdrant` sync, live `Zenoh`/`NATS`/`Iggy`/`Iroh` transport, live `Substrate` parachain relayer, `OAuth2/OIDC`, `WebAuthn`, `HIBP`, cross-node BFT) or `UNTESTED` radio/BLE hardware drivers as working features in `v1.1.1`.
- **[Not verified: Area A performed static code/test inspection only]** Actual compilation and execution of the Rust test suite (`cargo test --workspace`) and Studio Vitest suite (`npx vitest run`) are delegated to Areas B and D; this report verifies test *existence and assertion depth* from source, not test runtime pass/fail status.

---

## 2. Release-Blocker Findings

### Critical
- **[Verified]** **None.** No `Stubbed` or `PROTOTYPE` code path was found impersonating a live `IMPLEMENTED` feature in `v1.1.1` or `main`.

### High
1. **`CLI-03` — Nonexistent `octopai-cli` capability claimed in User Guide (`docs/USER_GUIDE.md:162`)**
   - **[Verified]** `docs/USER_GUIDE.md:162` states: *"admin API keys can also be minted via `octopai-cli` or `POST /api/v1/auth/api-keys` with `role: "admin"` by an admin"*.
   - **[Verified]** `crates/octopai-node/src/bin/octopai-cli.rs:33-100` defines all 11 `Command` variants (`Status`, `AgentCard`, `Arms`, `Route`, `Verify`, `ToonEncode`, `ToonDecode`, `Delta`, `KeygenMaster`, `KeygenIdentity`, `Links`). No subcommand exists to mint, list, or revoke API keys.
   - **[Verified]** Impact: Operators following `docs/USER_GUIDE.md:162` to mint an `admin` API key via `octopai-cli` will fail; only `POST /api/v1/auth/api-keys` (authenticated with an `admin` browser session, not an API key) can mint `admin` API keys (`crates/octopai-node/src/routes_auth.rs`, `docs/API_REFERENCE.md:139`).

2. **`SEC-05`, `CLI-01`, `CLI-04` — Zero automated test execution of `octopai-node` binary/TLS socket server and 10 of 11 `octopai-cli` commands**
   - **[Verified]** `crates/octopai-node/src/main.rs:57-240` implements the `rustls` TLS 1.3/1.2 acceptor (`ring` crypto provider), 10 s TLS handshake timeout, 1,024-connection semaphore, graceful shutdown `drain_tasks`, and CLI flags (`--config`, `--bind`, `--node-id`, `--data-dir`, `--tls-cert`, `--tls-key`). No integration test starts the `octopai-node` binary or performs a TLS handshake (`crates/octopai-node/tests/` runs `Router::oneshot` in-process or plaintext `TcpListener` for WebSocket tests).
   - **[Verified]** `crates/octopai-node/tests/links.rs:428-437` invokes `CARGO_BIN_EXE_octopai-cli` solely for `links` (`fleet-key`, `device-key`, `issue`). None of the 10 documented subcommands in `docs/DEVELOPER_GUIDE.md:106-119` (`status`, `agent-card`, `arms`, `route`, `verify`, `toon-encode`, `toon-decode`, `delta`, `keygen-master`, `keygen-identity`) have automated test coverage.

### Medium
3. **`DOC-01` — `v1.1.1` vs `[Unreleased]` header/feature boundary mismatch across documentation and sample configs**
   - **[Verified]** `CHANGELOG.md:16-60` and `README.md:126` state that background tasks (`POST /api/v1/tasks`), task cancellation (`POST /api/v1/tasks/{id}/cancel`), `providers.daily_spend_limit_usd_micros`, trust updates from review rejections (`[trust]`), `always_rejects` on `GET /api/v1/reviews/stats`, and direct links (`octopai-link`, `[links]`, `GET /api/v1/links`) are `[Unreleased]` on `main` and *"not yet in a numbered release"*. `docs/RADIO_LINKS.md:3` correspondingly marks its version `Unreleased`.
   - **[Verified]** Conversely, `docs/API_REFERENCE.md:3,187,190-192,366`, `docs/ARCHITECTURE.md:3`, `docs/ECONOMICS.md:3`, `docs/INSTALLATION.md:3,327-341`, `docs/PROTOCOLS.md:3`, `config/local_mesh.toml:1`, and `config/production.toml:1` carry `Version: 1.1.1` headers while documenting those `[Unreleased]` routes, TOML sections, and `OCTOPAI_*` env vars as part of the `1.1.1` surface without marking them `[Unreleased]`.

4. **`API-12` — Route count contradiction (`docs/API_REFERENCE.md:413` vs `crates/octopai-node/src/lib.rs:31-207`)**
   - **[Verified]** `docs/API_REFERENCE.md:413` claims: *"GET /docs returns a permanent redirect (308) to /docs/ (this convenience redirect is the 75th registered route and is not counted in the 74 API routes above)."*
   - **[Verified]** Counting every route row across Sections 2–9 of `docs/API_REFERENCE.md` yields **77** `(METHOD, path)` API endpoints, and `crates/octopai-node/src/lib.rs:31-207` registers **78** method+path handlers (`77` API endpoints + `GET /docs`) across `59` Axum `.route(...)` calls plus `.fallback(...)`.
   - **[Inferred]** The `74` / `75th` wording became stale when 3 `[Unreleased]` routes (`POST /api/v1/tasks`, `POST /api/v1/tasks/{id}/cancel`, `GET /api/v1/links`) were added to the tables without updating line 413 (`74 + 3 = 77`).

5. **`SEC-01` — Crate count contradiction inside `SECURITY.md` (`SECURITY.md:8` vs `SECURITY.md:41`)**
   - **[Verified]** `SECURITY.md:8` asserts `#![forbid(unsafe_code)]` *"across all 8 Rust crates"*, while `SECURITY.md:41` (`all 9 workspace crates`), `Cargo.toml:3-13` (9 workspace members including `octopai-link`), and `docs/DEVELOPER_GUIDE.md:6` (`9-crate Rust workspace`) report **9** crates.

6. **`ADP-03`, `ADP-04` — Real radio and BLE hardware untested (`docs/RADIO_LINKS.md:14-21`)**
   - **[Verified]** `crates/octopai-link/tests/{drivers,mesh}.rs` and `crates/octopai-link/src/drivers/ble.rs:482-505` thoroughly exercise loopback UDP, UDP multicast on localhost, in-memory streams, Linux PTYs, simulation fuzzing, and no-adapter BLE negative behavior, but physical Wi-Fi/Ethernet multi-host links, UDP broadcast transmission, real LoRa/900 MHz serial modems, and physical Bluetooth LE GATT transfers have never run on real hardware. (Honestly disclosed as `UNTESTED` in `docs/RADIO_LINKS.md:14-21`, `README.md:214`, and `docs/ARCHITECTURE.md:280-281`.)

### Low
7. **`API-13` — Incomplete error-code table in `docs/API_REFERENCE.md:53-71`**
   - **[Verified]** `crates/octopai-node/src/error.rs:71` defines `too_many_streams` (`429`) and `error.rs:125` defines `task_interrupted` (`409`), neither of which appears in the `docs/API_REFERENCE.md:53-71` error-code table (`429` lists only `rate_limited`; `409` lists only `task_cancelled` and `conflict`).

8. **`CLI-02` — `octopai-cli links` omitted from `docs/DEVELOPER_GUIDE.md:106-119`**
   - **[Verified]** `docs/DEVELOPER_GUIDE.md:106-119` lists 10 `octopai-cli` subcommands and omits `links` (`fleet-key`, `device-key`, `issue` at `crates/octopai-node/src/bin/octopai-cli.rs:79-119`), although `docs/RADIO_LINKS.md:32-43` documents it.

9. **`CFG-02`, `CLI-04` — Missing `OCTOPAI_LINKS_ENABLED` and `octopai-node` CLI flags in `docs/INSTALLATION.md`**
   - **[Verified]** `docs/INSTALLATION.md:302-346` omits `OCTOPAI_LINKS_ENABLED` (`crates/octopai-node/src/config.rs:759`), and `docs/INSTALLATION.md` documents only `--config`/`--version`/`--help` while omitting `--bind`, `--node-id`, `--data-dir`, `--tls-cert`, and `--tls-key` (`crates/octopai-node/src/main.rs:41-55`).

10. **`LIM-01`, `LIM-07` — Unexercised HTTP 2 MiB `413` limit and WebSocket idle/send timeouts**
    - **[Verified]** `RequestBodyLimitLayer::new(2 * 1024 * 1024)` (`crates/octopai-node/src/lib.rs:208`) and WebSocket `WS_IDLE_TIMEOUT = 60s` / `WS_SEND_TIMEOUT = 10s` (`crates/octopai-node/src/routes_protocols.rs:1386-1389`) are configured in code, but no automated test sends a `> 2 MiB` payload to assert `413` or waits for a `60 s` WS idle / `10 s` send timeout.

---

## 3. Undocumented Code Behaviour

1. **[Verified]** **Signed, attenuable `CapabilityGrant` subsystem (`crates/octopai-crypto/src/lib.rs:636-970`, `crates/octopai-crypto/tests/merkle_and_capabilities.rs:125-251`):** Implements UCAN-style Ed25519 capability delegation chains (`MAX_CAPABILITY_CHAIN_DEPTH = 8`, `octopai.cap.sign.v2` signing domain, wildcard resource attenuation, root DID trust check) with extensive tests in `octopai-crypto`, yet is never referenced in `octopai-node` or documented in `docs/ARCHITECTURE.md` / `SECURITY.md`.
2. **[Verified]** **`octopai-node` CLI override flags (`crates/octopai-node/src/main.rs:41-55,119-133`):** `--bind`, `--node-id`, `--data-dir`, `--tls-cert`, and `--tls-key` are implemented via `clap` and applied *after* `AppConfig::load` (meaning CLI flags take precedence over `OCTOPAI_*` env vars and TOML values), but only `--config` is documented in `docs/INSTALLATION.md`.
3. **[Verified]** **`OCTOPAI_LINKS_ENABLED` environment variable (`crates/octopai-node/src/config.rs:759`):** Parsed via `parse_bool_env` to override `[links] enabled`, omitted from the `docs/INSTALLATION.md:302-346` environment variable table.
4. **[Verified]** **Additional TOML configuration fields (`crates/octopai-node/src/config.rs:212-298,402-447`):** `security.stream_recheck_seconds` (default `30`), `node.public_url` (default `None`, omitted from `config/local_mesh.toml`), `security.trusted_proxies` (default `[]`, omitted from both `config/local_mesh.toml` and `config/production.toml`), `links.relay` (default `true`), `links.reliable_secs` (`1..=300`, default `5`), `[[links.udp]] cost` (default `10`), and `[[links.serial]] probe_secs` (`1..=3600`, default `30`) & `cost` (default `100`) are implemented in `config.rs` (`links.*` are partly noted in `docs/RADIO_LINKS.md` prose, while `stream_recheck_seconds`, `cost`, and `reliable_secs` bounds are absent from `docs/INSTALLATION.md` and sample `.toml` files).
5. **[Verified]** **Additional `ApiError` JSON codes (`crates/octopai-node/src/error.rs:71,125`):** `too_many_streams` (`429`) and `task_interrupted` (`409`) are emitted at runtime but missing from `docs/API_REFERENCE.md:53-71`.
6. **[Verified]** **Custom arm defaults & caps (`crates/octopai-node/src/routes_fabric.rs:146,206-215`):** `CreateArmReq` defaults `emoji` to `"🐙"` and `tier` to `"edge"`, bounds `base_cost_ukex` to `1..=100_000_000`, and caps `capabilities` at `12` entries (not detailed in `docs/API_REFERENCE.md:163`).
7. **[Verified]** **Unwired Studio API client methods (`web/src/lib/api.ts:335-380`):** Seven typed client methods (`getArmBrief`, `setArmBrief`, `setArmModel`, `listModelPrices`, `addModelPrice`, `listModelCalls`, `getReviewStats`) are implemented in `web/src/lib/api.ts` without UI callers in `web/src/views/*.tsx` or `web/src/components/*.tsx` (`CHANGELOG.md:103` explicitly defers these Studio screens to a later release; `POST /api/v1/tasks`, `POST /api/v1/tasks/{id}/cancel`, and `GET /api/v1/links` likewise have no Studio UI callers or `api.ts` methods).

---

## 4. Files Read and Reviewed

- **[Verified]** **Documentation & Configs:**
  - `README.md`, `SECURITY.md`, `CHANGELOG.md`, `Cargo.toml`
  - `docs/ARCHITECTURE.md`, `docs/PROTOCOLS.md`, `docs/API_REFERENCE.md`, `docs/ECONOMICS.md`, `docs/RADIO_LINKS.md`, `docs/USER_GUIDE.md`, `docs/DEVELOPER_GUIDE.md`, `docs/INSTALLATION.md`, `docs/RESEARCH_2026.md`
  - `docs/Blueprint for a Cognitive Fabric (v1).pdf` (all 15 pages inspected via `page_text` + `page_image`)
  - `img/design_v0.1.svg` (header/partial inspection; base64-embedded SVG diagram)
  - `config/local_mesh.toml`, `config/production.toml`
- **[Verified]** **Rust Implementation (`crates/`):**
  - `crates/octopai-node/src/{lib.rs,main.rs,config.rs,error.rs,state.rs,links.rs,routes_auth.rs,routes_exchange.rs,routes_fabric.rs,routes_protocols.rs,routes_quality.rs,pipeline.rs,db.rs,bin/octopai-cli.rs}`
  - `crates/octopai-crypto/src/lib.rs`, `crates/octopai-codec/src/lib.rs`, `crates/octopai-bft/src/lib.rs`, `crates/octopai-ledger/src/lib.rs`, `crates/octopai-memory/src/lib.rs`, `crates/octopai-sandbox/src/lib.rs`, `crates/octopai-fabric/src/lib.rs`
  - `crates/octopai-link/src/{lib.rs,limits.rs,frame.rs,packet.rs,cert.rs,link.rs,mesh.rs,node.rs,engine.rs,drivers/udp.rs,drivers/stream.rs,drivers/ble.rs}`
- **[Verified]** **Tests & Studio UI:**
  - `crates/octopai-node/tests/{api_integration.rs,functional_all_routes.rs,session_csrf.rs,background_tasks.rs,answer_accounting.rs,node_hardening.rs,links.rs,limits_and_lifecycle.rs,regression_security.rs,task_pipeline.rs}`
  - `crates/octopai-crypto/tests/merkle_and_capabilities.rs`, `crates/octopai-link/tests/{drivers.rs,mesh.rs}`, `crates/octopai-link/src/{node_tests.rs,engine_tests.rs}`
  - `web/src/{App.tsx,lib/api.ts,lib/presets.ts,lib/theme.ts,lib/sse.ts}` and `web/src/views/{FabricView.tsx,RouterView.tsx,ProtocolsView.tsx,SettingsView.tsx,SandboxView.tsx}`, plus test index across `web/src/__tests__/*.ts(x)`.

---

## 5. Explicit `Not verified` Register

1. **[Not verified: Area A static audit scope]** Runtime execution of Rust unit/integration tests (`145`+ tests in `crates/`) and Studio Vitest suites (`101` tests in `web/src/__tests__/`) — runtime execution and coverage percentages belong to Areas B and D (`ivv/2026-12-25/logs/b-*` and `d-*`).
2. **[Not verified: No hardware or live TLS binary test harness]** Physical radio modems (LoRa, 900 MHz serial), physical Bluetooth LE adapters (`octopai-link` `ble` feature), multi-machine Wi-Fi/UDP broadcast/multicast, live `octopai-node` TLS 1.3/1.2 socket handshakes (`main.rs`), and interactive execution of the 10 non-`links` `octopai-cli` subcommands (`octopai-cli.rs`).
3. **[Not verified: No live LLM/external broker execution]** Real upstream calls against external OpenAI, Anthropic, Gemini, Ollama, `llama.cpp`, `BitNet.cpp`, `mistral.rs`, or `vLLM` servers (node tests use local mock HTTP providers on `127.0.0.1`).
4. **[Not verified: Partial SVG inspection]** `img/design_v0.1.svg` was inspected only in its initial 46 KB slice (early Mermaid concept diagram with embedded fonts); current architecture is governed by `docs/ARCHITECTURE.md` and `docs/Blueprint for a Cognitive Fabric (v1).pdf`.
5. **[Not verified: Live browser DOM / screen-reader rendering]** Interactive Studio rendering, contrast, and assistive-technology navigation in a live browser (`web/`).
