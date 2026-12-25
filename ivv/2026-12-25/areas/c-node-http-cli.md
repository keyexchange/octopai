# Area C IV&V Audit — Node Server, HTTP API, and CLI (`octopai-node` & `octopai-cli`)

**Scope:** OctopAI `v1.1.1` (`crates/octopai-node`, `crates/octopai-fabric`, `crates/octopai-crypto`, `docs/API_REFERENCE.md`, `docs/USER_GUIDE.md`, `docs/DEVELOPER_GUIDE.md`, `docs/INSTALLATION.md`, `docs/site/data.js`, `README.md`, `config/local_mesh.toml`, `config/production.toml`)
**Auditor:** Area C IV&V Auditor
**Date:** 2026-12-25

---

## Executive Summary

- **Overall Assessment (Verified):** `octopai-node` and `octopai-cli` implement a hardened Axum 0.8 + `rustls` TLS 1.3/1.2 HTTP server with strong authentication, session-bound CSRF protection, SSRF DNS-pinning, canonical path-boundary static serving, bounded sliding-window rate limiting, and fail-closed production startup checks. No Critical or High security vulnerabilities were found in the inspected code paths.
- **Route Parity (Verified):** All **77** API routes plus **`GET /docs`** (**78** explicit `.route(...)` entries, plus **1** static `fallback`) in `crates/octopai-node/src/lib.rs` match `docs/API_REFERENCE.md` and `docs/site/data.js` in method, path, and role requirements. Minor documentation discrepancies were identified (stale route count `74`/`75` vs `77`/`78`, `docs/USER_GUIDE.md` claiming `octopai-cli` can mint `admin` API keys, `docs/DEVELOPER_GUIDE.md` omitting the `links` CLI subcommand, and minor error-code table omissions).
- **Live & Automated Verification (Verified):**
  - Containerized debug build (`cargo build --locked --bins` in `docker.io/library/rust:1.100.1-alpine3.24` with `CARGO_TARGET_DIR=/tmp/ivv-target-c`) succeeded (`EXIT=0`, `c-build.log`).
  - `cargo test -p octopai-node --locked --lib --bins -j 1` passed (`13 passed; 0 failed`, `c-cargo-test.log`), and `--test functional_all_routes --test regression_security --test session_csrf -j 1` passed (`1 + 18 + 4 = 23 passed; 0 failed`, `c-cargo-test.log`). *(Note: running `cargo test -p octopai-node` with default parallel linking jobs OOM-killed `ld` (`SIGKILL`, `EXIT=101`) inside the container VM until constrained to `-j 1`.)*
  - Live `octopai-node` tests (`c-quickstart.log`, `c-live-node.log`, `c-ratelimit.log`) and `octopai-cli` tests (`c-cli.log`) verified verbatim quickstart `curl` examples, `OCTOPAI_ENV=production` fail-closed guards and `Secure` `__Host-` cookies, `x402` HTTP `402`, AP2 mandates, background tasks, CSRF/Bearer rules, method allow-listing, CORS, path traversal, and rate limiting.
  - **Not verified:** Live external LLM inference calls (`openai_compat`, `anthropic`, `gemini`) against external APIs, live WebSocket PCM frame streaming over `ws://`, and live multi-node UDP/serial `[links]` traffic (verified only via static inspection and `cargo test` unit/integration tests where applicable).

---

## 1. Findings Summary

| ID | Severity | Status | Summary | Location |
|---|---|---|---|---|
| C-01 | Low | **Verified** | `PurchaseReq.x402_nonce` is dead code (`#[allow(dead_code)]`) and is never validated or bound to the `402` challenge nonce | `crates/octopai-node/src/routes_exchange.rs:713-717` |
| C-02 | Low | **Verified** | `POST /api/v1/auth/password` allows Bearer API-key authentication (`require_csrf_for_cookie = true` skips CSRF for Bearer) and issues a new browser session cookie in response, whereas `api-keys` create/revoke explicitly reject Bearer via `refuse_api_key_auth` | `crates/octopai-node/src/routes_auth.rs:733-795`, `829-842` |
| C-03 | Low | **Verified** | `Vary: Origin` header is emitted only when `Origin` matches `allowed_origins`, omitted on disallowed-origin or no-origin responses | `crates/octopai-node/src/state.rs:1666-1695` |
| C-04 | Low | **Verified** | `docs/USER_GUIDE.md` claims "`admin` API keys can also be minted via `octopai-cli`", which has no API-key minting subcommand; `docs/DEVELOPER_GUIDE.md` omits `octopai-cli links` | `docs/USER_GUIDE.md:162`, `docs/DEVELOPER_GUIDE.md:97-108`, `crates/octopai-node/src/bin/octopai-cli.rs:36-74` |
| C-05 | Low | **Verified** | `docs/API_REFERENCE.md` footer states `GET /docs` is the "75th registered route" and "74 API routes above", whereas `lib.rs` now registers **78** routes (**77** API routes + `GET /docs`) | `docs/API_REFERENCE.md:417`, `crates/octopai-node/src/lib.rs:28-199` |
| C-06 | Informational | **Verified** | `docs/API_REFERENCE.md` §1 error table omits `task_interrupted` (`409`) and `too_many_streams` (`429`, though `too_many_streams` is documented in §11); `create_arm`, `create_peer`, `create_provider`, `delete_provider`, `create_mcp_server`, `set_arm_brief`, `set_arm_model`, `add_model_price` enforce `Role::Admin` without an explicit `workspace_id == DEFAULT_WORKSPACE` guard (relying on `Role::Admin` existing only in `ws_default`) | `crates/octopai-node/src/error.rs:64-70,120-132`, `docs/API_REFERENCE.md:47-72`, `crates/octopai-node/src/routes_protocols.rs:254,978,1145` |

### Finding Details

#### C-01 (Low) — `PurchaseReq.x402_nonce` Accepted Without Validation
- **Status:** **Verified** (`routes_exchange.rs:713-717`)
- **Evidence:** `PurchaseReq` defines `#[allow(dead_code)] pub x402_nonce: Option<String>` and `purchase_product` never reads or verifies `req.x402_nonce` against the `X402Challenge` nonce issued by `GET /api/v1/marketplace/products/{id}/access`.
- **Impact:** Any authenticated `agent+` caller who can debit `buyer_account_id` can call `POST /api/v1/marketplace/products/{id}/purchase` directly without first fetching or presenting a valid `402` challenge nonce (`x402_nonce` in `docs/API_REFERENCE.md:335` is cosmetic).

#### C-02 (Low) — `change_password` Accepts Bearer API Keys and Mints Browser Session Cookies
- **Status:** **Verified** (`routes_auth.rs:733-795`, `routes_auth.rs:829-838`)
- **Evidence:** `create_api_key` and `revoke_api_key` call `refuse_api_key_auth(&user)?` so a leaked `oct_...` Bearer token cannot manage API keys. `change_password` calls `authenticate(&state, &headers, Role::Viewer, true)?` without `refuse_api_key_auth`, and ends with `issue_session_response(&state, &user, StatusCode::OK)`, returning `Set-Cookie` session and CSRF cookies.
- **Impact:** Mitigated because `change_password` requires `current_password` and immediately revokes all existing sessions and API keys; however, `docs/API_REFERENCE.md:131` documents `viewer+ + CSRF` (implying session+CSRF) and allowing a stateless Bearer credential to mint a cookie session is inconsistent with `api-keys` hardening.

#### C-03 (Low) — `Vary: Origin` Omitted When `Origin` Is Absent or Disallowed
- **Status:** **Verified** (`state.rs:1666-1695`, live test `c-live-node.log`)
- **Evidence:** In `apply_security_headers`, `h.insert(header::VARY, HeaderValue::from_static("Origin"))` runs only inside `if allowed { ... }`. Live output for `GET /api/v1/status` with `Origin: https://evil.example` showed `ACAO=None Vary=None`.
- **Impact:** Minimal because `/api/*`, `/mcp`, and `/a2a` (except `/api/v1/events`) emit `Cache-Control: no-store`. For cacheable static endpoints (`/docs/*`, `/brand/*`, `/`), emitting `Vary: Origin` consistently prevents shared proxy cache mismatch if an allowed origin ever caches a response.

#### C-04 (Low) — CLI Documentation Mismatches
- **Status:** **Verified** (`docs/USER_GUIDE.md:162`, `docs/DEVELOPER_GUIDE.md:97-108`, `crates/octopai-node/src/bin/octopai-cli.rs:36-74`, `c-cli.log`)
- **Evidence:**
  1. `docs/USER_GUIDE.md:162` states: "`admin` API keys can also be minted via `octopai-cli` or `POST /api/v1/auth/api-keys`". `octopai-cli.rs` has no `api-keys` or `auth` subcommand.
  2. `docs/DEVELOPER_GUIDE.md:97-108` lists 10 `octopai-cli` subcommands and omits `links` (`fleet-key`, `device-key`, `issue`), which is present in `octopai-cli --help` (`c-cli.log`) and documented in `docs/RADIO_LINKS.md`.
  3. Live test confirmed `octopai-cli health` does not exist (`error: unrecognized subcommand 'health'`, `EXIT=2`, `c-cli.log`); node health is inspected via `octopai-cli status` or `curl /healthz` & `/readyz`.

#### C-05 (Low) — Stale Route Count in `docs/API_REFERENCE.md`
- **Status:** **Verified** (`docs/API_REFERENCE.md:417`, `crates/octopai-node/src/lib.rs:28-199`)
- **Evidence:** `docs/API_REFERENCE.md:417` states `GET /docs` "is the 75th registered route and is not counted in the 74 API routes above." Programmatic extraction from `lib.rs` shows **78** registered `GET`/`POST` routes (**77** API routes + `GET /docs`), plus **1** static `fallback`. The 3 added routes (`POST /api/v1/tasks`, `POST /api/v1/tasks/{id}/cancel`, `GET /api/v1/links`) are already in the §5 and §11 tables of `docs/API_REFERENCE.md` and `docs/site/data.js`, so only the prose summary count is stale.

#### C-06 (Informational) — Error Table & Workspace Defense-in-Depth
- **Status:** **Verified** (`crates/octopai-node/src/error.rs:64-70,120-132`, `docs/API_REFERENCE.md:47-72`, `routes_protocols.rs:254,978,1145`)
- **Evidence:**
  - `ApiError::too_many_streams` (`429`, `too_many_streams`) is documented in §11 of `docs/API_REFERENCE.md` but omitted from §1's summary error table; `From<StopReason>` (`409`, `task_interrupted`) is not listed in §1's error table.
  - Admin endpoints (`create_arm`, `create_mcp_server`, `create_peer`, `create_provider`, `delete_provider`, `set_arm_brief`, `set_arm_model`, `add_model_price`) check `Role::Admin` without an explicit `user.workspace_id == db::DEFAULT_WORKSPACE` check. In current code (`routes_auth.rs:484,966`), public `register` creates `Role::Operator` and `admin_create_user` creates users inside `admin.workspace_id`, so `Role::Admin` only exists in `ws_default`. Adding an explicit `DEFAULT_WORKSPACE` check (matching `set_arm_fault` and `bft_propose`) would provide defense-in-depth if multi-workspace admins are ever introduced.

---

## 2. Route-by-Route Parity Matrix (`lib.rs` vs `docs/API_REFERENCE.md` & `docs/site/data.js`)

Programmatic comparison (**Verified**) of `crates/octopai-node/src/lib.rs` against `docs/API_REFERENCE.md` and `docs/site/data.js`:
- `lib.rs` registers **78** explicit method+path `.route(...)` entries (**77** API/protocol routes + `GET /docs`) and **1** `.fallback(get(static_fallback))`.
- `docs/API_REFERENCE.md` tables document all **77** API/protocol routes; `GET /docs` and static fallback are documented in the `<details>` block at lines 417–420.
- `docs/site/data.js` (`ENDPOINTS`) documents all **77** API/protocol routes.
- `README.md` (`curl` examples) and `routes_auth.rs` both use `/.well-known/agent-card.json` (**Verified**; `/.well-known/agent.json` is not registered and returns `404`).

| # | Method | Path | Handler (`routes_*`) | Code Role / Guards | `API_REFERENCE.md` Parity |
|---|---|---|---|---|---|
| 1 | `GET` | `/healthz` | `routes_auth::healthz` | Public (unthrottled) | Match |
| 2 | `GET` | `/readyz` | `routes_auth::readyz` | Public (rate-limited; 200/503) | Match |
| 3 | `GET` | `/metrics` | `routes_auth::metrics` | Public (rate-limited; Prometheus text) | Match |
| 4 | `GET` | `/.well-known/agent-card.json` | `routes_auth::agent_card` | Public (A2A 1.0 Card) | Match |
| 5 | `GET` | `/api/v1/status` | `routes_auth::status` | Public (rate-limited) | Match |
| 6 | `GET` | `/api/v1/auth/csrf` | `routes_auth::csrf_token` | Public | Match |
| 7 | `GET` | `/api/v1/auth/me` | `routes_auth::me` | Public (optional auth) | Match |
| 8 | `POST` | `/api/v1/auth/setup` | `routes_auth::setup` | Public + CSRF (first user only, 409 after) | Match |
| 9 | `POST` | `/api/v1/auth/login` | `routes_auth::login` | Public + CSRF | Match |
| 10 | `POST` | `/api/v1/auth/register` | `routes_auth::register` | Public + CSRF (if `allow_public_registration`) | Match |
| 11 | `POST` | `/api/v1/auth/logout` | `routes_auth::logout` | `Viewer+` + CSRF (or Bearer) | Match |
| 12 | `POST` | `/api/v1/auth/password` | `routes_auth::change_password` | `Viewer+` + CSRF (also accepts Bearer; see C-02) | Minor note (C-02) |
| 13 | `GET` | `/api/v1/auth/api-keys` | `routes_auth::list_api_keys` | `Viewer+` | Match |
| 14 | `POST` | `/api/v1/auth/api-keys` | `routes_auth::create_api_key` | `Viewer+` + CSRF + session-only (`refuse_api_key_auth`) | Match |
| 15 | `POST` | `/api/v1/auth/api-keys/{id}/revoke` | `routes_auth::revoke_api_key` | `Viewer+` + CSRF + session-only (`refuse_api_key_auth`) | Match |
| 16 | `GET` | `/api/v1/admin/users` | `routes_auth::admin_list_users` | `Admin` | Match |
| 17 | `POST` | `/api/v1/admin/users` | `routes_auth::admin_create_user` | `Admin` + CSRF | Match |
| 18 | `POST` | `/api/v1/admin/users/{id}/deactivate` | `routes_auth::admin_deactivate_user` | `Admin` + CSRF | Match |
| 19 | `GET` | `/api/v1/audit` | `routes_auth::audit_log` | `Admin` | Match |
| 20 | `GET` | `/api/v1/arms` | `routes_fabric::list_arms` | `Viewer+` | Match |
| 21 | `POST` | `/api/v1/arms` | `routes_fabric::create_arm` | `Admin` + CSRF | Match |
| 22 | `POST` | `/api/v1/arms/{id}/fault` | `routes_fabric::set_arm_fault` | `Operator+` (`Admin` if `rehabilitate`) + CSRF + `ws_default` | Match |
| 23 | `GET` | `/api/v1/arms/{id}/brief` | `routes_quality::get_arm_brief` | `Viewer+` | Match |
| 24 | `POST` | `/api/v1/arms/{id}/brief` | `routes_quality::set_arm_brief` | `Admin` + CSRF | Match |
| 25 | `POST` | `/api/v1/arms/{id}/model` | `routes_quality::set_arm_model` | `Admin` + CSRF | Match |
| 26 | `GET` | `/api/v1/model-prices` | `routes_quality::list_model_prices` | `Viewer+` | Match |
| 27 | `POST` | `/api/v1/model-prices` | `routes_quality::add_model_price` | `Admin` + CSRF | Match |
| 28 | `GET` | `/api/v1/model-calls` | `routes_quality::list_model_calls` | `Viewer+` | Match |
| 29 | `GET` | `/api/v1/reviews/stats` | `routes_quality::review_stats` | `Viewer+` | Match |
| 30 | `GET` | `/api/v1/tasks` | `routes_fabric::list_tasks` | `Viewer+` | Match |
| 31 | `POST` | `/api/v1/tasks` | `routes_fabric::submit_task` | `Agent+` + CSRF (202 new / 200 idempotent) | Match |
| 32 | `POST` | `/api/v1/tasks/{id}/cancel` | `routes_fabric::cancel_task` | `Agent+` (owner or `Operator+`) + CSRF | Match |
| 33 | `GET` | `/api/v1/tasks/{id}` | `routes_fabric::get_task` | `Viewer+` | Match |
| 34 | `POST` | `/api/v1/tasks/route` | `routes_fabric::route_task` | `Agent+` + CSRF (201) | Match |
| 35 | `POST` | `/api/v1/tasks/preview-route` | `routes_fabric::preview_route` | `Viewer+` + CSRF | Match |
| 36 | `GET` | `/api/v1/bft/status` | `routes_fabric::bft_status` | `Viewer+` | Match |
| 37 | `POST` | `/api/v1/bft/propose` | `routes_fabric::bft_propose` | `Operator+` + CSRF + `ws_default` | Match |
| 38 | `GET` | `/api/v1/bft/verify` | `routes_fabric::bft_verify` | `Viewer+` | Match |
| 39 | `POST` | `/api/v1/codec/toon/encode` | `routes_fabric::toon_encode` | `Operator+` + CSRF | Match |
| 40 | `POST` | `/api/v1/codec/toon/decode` | `routes_fabric::toon_decode` | `Operator+` + CSRF | Match |
| 41 | `POST` | `/api/v1/codec/graphlink/compress` | `routes_fabric::graphlink_compress_route` | `Operator+` + CSRF | Match |
| 42 | `POST` | `/api/v1/codec/graphlink/context-delta` | `routes_fabric::graphlink_context_delta` | `Operator+` + CSRF | Match |
| 43 | `GET` | `/api/v1/codec/history` | `routes_fabric::codec_history` | `Viewer+` | Match |
| 44 | `GET` | `/api/v1/memory` | `routes_fabric::list_memory` | `Viewer+` | Match |
| 45 | `POST` | `/api/v1/memory` | `routes_fabric::create_memory` | `Agent+` + CSRF | Match |
| 46 | `POST` | `/api/v1/memory/search` | `routes_fabric::search_memory` | `Viewer+` + CSRF | Match |
| 47 | `POST` | `/api/v1/memory/{id}/page` | `routes_fabric::page_memory` | `Agent+` + CSRF | Match |
| 48 | `POST` | `/api/v1/memory/{id}/delete` | `routes_fabric::delete_memory` | `Operator+` + CSRF | Match |
| 49 | `GET` | `/api/v1/sandbox/modules` | `routes_fabric::sandbox_modules` | `Viewer+` | Match |
| 50 | `POST` | `/api/v1/sandbox/execute` | `routes_fabric::sandbox_execute` | `Operator+` + CSRF | Match |
| 51 | `POST` | `/api/v1/sandbox/upload` | `routes_fabric::sandbox_upload` | `Operator+` + CSRF | Match |
| 52 | `GET` | `/api/v1/ledger/overview` | `routes_exchange::ledger_overview` | `Viewer+` | Match |
| 53 | `POST` | `/api/v1/ledger/transfer` | `routes_exchange::ledger_transfer` | `Operator+` + CSRF | Match |
| 54 | `GET` | `/api/v1/ledger/verify` | `routes_exchange::ledger_verify` | `Viewer+` | Match |
| 55 | `GET` | `/api/v1/ledger/anchor` | `routes_exchange::ledger_anchor` | `Viewer+` | Match |
| 56 | `POST` | `/api/v1/ledger/mandates` | `routes_exchange::create_mandate` | `Operator+` + CSRF | Match |
| 57 | `POST` | `/api/v1/ledger/mandates/{id}/revoke` | `routes_exchange::revoke_mandate` | `Operator+` + CSRF | Match |
| 58 | `GET` | `/api/v1/marketplace/products` | `routes_exchange::list_products` | `Viewer+` | Match |
| 59 | `POST` | `/api/v1/marketplace/products` | `routes_exchange::create_product` | `Agent+` + CSRF | Match |
| 60 | `GET` | `/api/v1/marketplace/products/{id}/access` | `routes_exchange::access_product` | `Viewer+` (200 / 402 + `PAYMENT-REQUIRED`) | Match |
| 61 | `POST` | `/api/v1/marketplace/products/{id}/purchase` | `routes_exchange::purchase_product` | `Agent+` + CSRF | Match (note C-01) |
| 62 | `GET` | `/api/v1/mesh/events` | `routes_protocols::mesh_events` | `Viewer+` | Match |
| 63 | `POST` | `/api/v1/mesh/publish` | `routes_protocols::mesh_publish` | `Operator+` + CSRF | Match |
| 64 | `GET` | `/api/v1/links` | `routes_protocols::links_status` | `Viewer+` + `ws_default` | Match |
| 65 | `GET` | `/api/v1/events` | `routes_protocols::sse_events` | `Viewer+` (stream caps enforced) | Match |
| 66 | `POST` | `/mcp` | `routes_protocols::mcp_endpoint` | `Agent+` + CSRF | Match |
| 67 | `GET` | `/api/v1/mcp/catalog` | `routes_protocols::mcp_catalog` | `Viewer+` | Match |
| 68 | `POST` | `/api/v1/mcp/servers` | `routes_protocols::create_mcp_server` | `Admin` + CSRF | Match |
| 69 | `POST` | `/a2a` | `routes_protocols::a2a_endpoint` | `Agent+` + CSRF | Match |
| 70 | `GET` | `/api/v1/peers` | `routes_protocols::list_peers` | `Viewer+` + `ws_default` | Match |
| 71 | `POST` | `/api/v1/peers` | `routes_protocols::create_peer` | `Admin` + CSRF | Match |
| 72 | `POST` | `/api/v1/peers/{id}/probe` | `routes_protocols::probe_peer` | `Operator+` + CSRF + `ws_default` | Match |
| 73 | `GET` | `/api/v1/providers` | `routes_protocols::list_providers` | `Viewer+` (empty + note outside `ws_default`) | Match |
| 74 | `POST` | `/api/v1/providers` | `routes_protocols::create_provider` | `Admin` + CSRF | Match |
| 75 | `POST` | `/api/v1/providers/{id}/delete` | `routes_protocols::delete_provider` | `Admin` + CSRF | Match |
| 76 | `POST` | `/api/v1/voice/probe` | `routes_protocols::voice_probe` | `Operator+` + CSRF | Match |
| 77 | `GET` | `/api/v1/voice/ws` | `routes_protocols::voice_ws` | `Viewer+` + `Origin` allow-list on cookie auth | Match |
| 78 | `GET` | `/docs` | `routes_protocols::docs_redirect` | Public (`308` → `/docs/`) | Match (count note C-05) |
| 79 | `GET` *(fallback)* | `/*` | `routes_protocols::static_fallback` | Public (`/docs/*`, `/brand/*`, `web/dist/` SPA, `/api/*` → 404 JSON) | Match |

---

## 3. Security Audit of HTTP Server & Middleware

1. **Authentication & RBAC (`state.rs:1443-1525`, `routes_auth.rs`):**
   - **Verified:** `authenticate` checks `Authorization: Bearer oct_...` (len ≥ 20, BLAKE3-hashed lookup, constant-time `ct_eq`, checks `u.active != 0` and `k.revoked == 0`) with precedence over session cookies. Session cookies are BLAKE3-hashed, checked for `u.active != 0`, `now < expires_at_unix`, and `now - last_seen_unix <= session_idle_seconds`, and `last_seen_unix` is updated on access.
   - **Verified:** Role ordering `Viewer (1) < Agent (2) < Operator (3) < Admin (4)` is strictly enforced. API keys cannot exceed the creator's role and cannot be created or revoked using another API key (`refuse_api_key_auth` in `routes_auth.rs:829-838`). Deactivating a user or rotating a password immediately deletes all sessions and revokes all API keys (`routes_auth.rs:770-780, 1055-1060`).
   - **Verified:** Missing-user login runs Argon2id against `dummy_password_hash()` (`routes_auth.rs:28-36, 405-410`) to equalize timing.

2. **Cookie Handling (`config.rs:837-853`, `state.rs:647-668`, `c-live-node.log`):**
   - **Verified:** `AppConfig::secure_cookies()` returns `true` whenever `tls_enabled() || security.force_secure_cookies || is_production()` (`OCTOPAI_ENV=production`).
   - **Verified:** When `secure_cookies()` is `true`, cookie names switch to `__Host-octopai_session` and `__Host-octopai_csrf`, and `format_cookie` emits `Path=/; HttpOnly; SameSite=Lax; Max-Age=...; Secure` (and `apply_security_headers` emits `Strict-Transport-Security: max-age=31536000; includeSubDomains`). Verified live both in `OCTOPAI_ENV=production` without TLS (HTTP, `c-live-node.log` Test B) and with self-signed TLS 1.3/1.2 (HTTPS/2, `c-live-node.log` Test C).

3. **CSRF Protection (`routes_auth.rs:176-237`, `state.rs:1427-1439, 1510-1515`, `session_csrf.rs`):**
   - **Verified:** `GET /api/v1/auth/csrf` validates cookie format (64 lowercase hex chars), binds/rotates `sessions.csrf_hash` in SQLite when a live session cookie is present, and sets the `HttpOnly` CSRF cookie.
   - **Verified:** Pre-auth `POST` endpoints (`setup`, `login`, `register`) verify double-submit (`X-CSRF-Token` == CSRF cookie in constant time, `>= 32` chars) and then rotate **both** session and CSRF tokens (`issue_session_response`).
   - **Verified:** All authenticated `POST` endpoints call `authenticate(..., require_csrf_for_cookie = true)`, which enforces both double-submit cookie equality AND `ct_eq(sessions.csrf_hash, blake3_hex(header_tok))` for cookie sessions (while skipping CSRF for `Bearer` M2M requests). There are no unprotected mutating `POST` routes.

4. **CORS & HTTP Method Allow-List (`state.rs:1575-1695`, `c-live-node.log`):**
   - **Verified:** Methods outside `GET`, `HEAD`, `POST`, `OPTIONS` (`PUT`, `DELETE`, `PATCH`, `TRACE`) are rejected with `405 Method Not Allowed` (`c-live-node.log`).
   - **Verified:** CORS uses a strict allow-list (`security.allowed_origins` + `effective_public_url()`, never `*`). Disallowed `OPTIONS` preflights return `403 Forbidden`; allowed `OPTIONS` return `204 No Content` with `Access-Control-Allow-Origin: <origin>`, `Access-Control-Allow-Credentials: true`, and `Vary: Origin`. Disallowed non-`OPTIONS` requests omit `Access-Control-*` headers (see C-03 regarding `Vary: Origin`).
   - **Verified:** WebSocket `/api/v1/voice/ws` enforces `Origin` presence and allow-list match on cookie-authenticated upgrades (`routes_protocols.rs:1330-1350`, `regression_security.rs:514-580`), failing closed with `403` against CSWSH.

5. **Input Validation & Request Size Limits (`lib.rs:205-210`, `routes_*.rs`, `pipeline.rs`):**
   - **Verified:** Global `RequestBodyLimitLayer::new(2 * 1024 * 1024)` (2 MiB) and `TimeoutLayer` (60 s; `config.rs:820` guarantees `execute_timeout_secs + review.timeout_secs <= 58`).
   - **Verified:** Tight per-field bounds across handlers: passwords (`12..=256` chars, `<= 1024` bytes pre-Argon2id), usernames (`3..=48` ASCII `[a-z0-9_.-]`), BFT topics (`<= 120` chars no control chars / `128` bytes), BFT payload (`<= 64,000` bytes), TOON decode (`<= 256` KiB, depth `<= 128`), Graphlink context delta (`<= 100,000` bytes), memory query (`<= 8,192` bytes) and workspace quotas (`2,000` items / `16` MiB), Wasm uploads (`<= 256` KiB, `\0asm` magic, zero host imports, max `50` per workspace), capability names (`1..=64` `[A-Za-z0-9_.-]`), and model IDs (`check_model_name`).

6. **Rate Limiting & `X-Forwarded-For` Spoofing (`state.rs:124-243, 1527-1595, 1600-1627`, `config.rs:902-984`, `c-ratelimit.log`):**
   - **Verified:** Two sliding-window limiters (`limiter` = 240/min dev, 180/min prod; `auth_limiter` = 30/min dev, 15/min prod for `POST /api/v1/auth/*` excluding `logout`) cover `/api/*`, `/mcp`, `/a2a`, `/readyz`, and `/metrics`.
   - **Verified:** Bucket table is capped at `10,000` entries; `make_room` prunes expired buckets first (5 s throttle) and then evicts 10% prioritizing expired > live-with-allowance > live-at-limit, quietest `last_seen` first.
   - **Verified:** `client_key` ignores `X-Forwarded-For` unless `peer_ip` matches `security.trusted_proxies` (validated strictly at startup via `check_trusted_proxy` for host-bit purity and IPv4-mapped prefix length `>= 96`), and buckets IPv6 per `/64`. Confirmed live in `c-ratelimit.log` (spoofed `X-Forwarded-For` headers did not bypass the `4/min` limit).

7. **Path Traversal (`routes_protocols.rs:1572-1678`, `c-live-node.log`):**
   - **Verified:** `safe_resolve` rejects `\0` and `\`, canonicalizes `root`, rejects `..` / non-normal path components and leading `.` dotfiles, canonicalizes the target file, verifies `canon.starts_with(&canon_root) && canon.is_file()`, and re-checks stripped components for dotfiles (blocking symlink escapes). Live probes (`/../etc/passwd`, `/docs/../Cargo.toml`, `/brand/../Cargo.toml`, `/.env`, `/docs/.hidden`) all returned `404` (`c-live-node.log`).

8. **SSRF, DNS Rebinding & Header Injection (`octopai-fabric/src/lib.rs:603-920, 1115-1200`):**
   - **Verified:** `validate_upstream_url` enforces `https://` (allowing `http://` only when `allow_private` is true AND destination IP is private/loopback), blocks embedded credentials, query/fragment components, cloud metadata hostnames (`169.254.169.254`, `100.100.100.200`, `metadata.google.internal`, `*.internal`), IPv6 IMDS (`fd00:ec2::254`), link-local, multicast, unspecified, reserved, `0.0.0.0/8`, NAT64, SIIT, 6to4, and Teredo.
   - **Verified:** `resolve_and_pin_client` performs DNS resolution, validates every resolved IP via `check_ip_allowed`, disables HTTP proxies (`.no_proxy()`) and redirects (`.redirect(Policy::none())`), and pins `reqwest::Client` to the validated `SocketAddr`s (`.resolve_to_addrs`) to prevent DNS-rebinding TOCTOU.
   - **Verified:** Gemini URL-path model interpolation is protected by `validate_model_id` (`[A-Za-z0-9._-]`, no `..`); CRLF/control chars in outbound headers are rejected by `reqwest`'s `HeaderValue` validation (and `Idempotency-Key` uses `HeaderValue::to_str()`).

9. **Secret Handling in Logs & Storage (`db.rs`, `config.rs`, `routes_auth.rs`, `routes_protocols.rs`, `octopai-cli.rs`):**
   - **Verified:** Passwords use Argon2id (`19 MiB, t=2, p=1`), API keys are stored BLAKE3-hashed (`prefix` only in `GET /api/v1/auth/api-keys`), provider API keys and arm seeds are AES-256-GCM encrypted with `SecretBox` using `OCTOPAI_MASTER_KEY` (masked as `has_api_key` + `key_hint` on `GET /api/v1/providers`), and audit logs never record secrets.
   - **Verified:** Production mode (`OCTOPAI_ENV=production`) fails closed at startup if `OCTOPAI_MASTER_KEY` is missing or if only one of `tls.cert_path` / `tls.key_path` is set (`c-live-node.log` Test A).
   - **Verified:** `octopai-cli` emits a stderr warning before sending an API key over plaintext `http://` to a non-loopback host (`c-cli.log`).

---

## 4. Health & Readiness Endpoints (`/healthz`, `/readyz`, `/metrics`)

- **`GET /healthz`** (`routes_auth.rs:38-45`): **Verified.** Unauthenticated, **not** rate-limited (`c-ratelimit.log`), returns `200` with `{ status: "ok", version, node_id, uptime_ms }`. Acts purely as a process liveness probe without querying SQLite.
- **`GET /readyz`** (`routes_auth.rs:47-81`, `state.rs:509-578`): **Verified.** Unauthenticated, **rate-limited** by `security_middleware` (`c-ratelimit.log`). Performs real checks:
  1. `SELECT 1` on SQLite (`db`).
  2. Computes BFT quorum readiness from live `arms` table (`bft_quorum_ready`: `quorum.can_finalize`).
  3. Runs `fast_ledger_health()` on the blocking thread pool (verifies `SUM(balance_ukex) == 0` on every call and caches full BLAKE3/Ed25519 ledger replay for `<= 60s` keyed by entry count, head hash, and accounts digest). Returns `200` when `db_ok && ledger_ok && quorum.can_finalize`, else `503 Service Unavailable`.
- **`GET /metrics`** (`routes_auth.rs:83-156`): **Verified.** Unauthenticated, **rate-limited** (`c-ratelimit.log`), returns Prometheus text exposition (`0.0.4`) directly from live SQLite `COUNT(*)`/`MAX(height)` queries and process uptime.

---

## 5. Live Containerized Execution & Cargo Test Summary

All container tests ran inside an ephemeral Podman container (`docker.io/library/rust:1.100.1-alpine3.24` with `CARGO_TARGET_DIR=/tmp/ivv-target-c`) with `<repo-root>` mounted read-only at `/workspace`; the container was removed afterward (`podman rm -f ivv-octopai-c`).

| Test Run | Log File | Result | Key Observations |
|---|---|---|---|
| Binary build (`cargo build --locked --bins`) | [c-build.log](../logs/c-build.log) | **Verified PASS (`EXIT=0`)** | Built `octopai-node` and `octopai-cli` cleanly on musl Alpine |
| Verbatim quickstart & `API_REFERENCE.md` `curl` checks | [c-quickstart.log](../logs/c-quickstart.log) | **Verified PASS (`EXIT=0`)** | All `README.md` Option C and `API_REFERENCE.md` `curl` commands succeeded; `/.well-known/agent-card.json` returned `200`, `/.well-known/agent.json` returned `404` |
| Live node, prod TLS/cookies, auth, exchange, memory, security | [c-live-node.log](../logs/c-live-node.log) | **Verified PASS (`EXIT=0`)** | Verified prod fail-closed without master key / partial TLS, `__Host-` + `Secure` + HSTS with and without TLS, Bearer blocked on key create/revoke (`403`), tenant isolation on `/api/v1/links` (`403`), background tasks + idempotency (`202`/`200`/`409`), `x402` (`402` + `PAYMENT-REQUIRED` → purchase → `200`), `405` methods, CORS `OPTIONS` `204`/`403`, path traversal `404`, logout revocation |
| Rate-limiting & `X-Forwarded-For` spoofing | [c-ratelimit.log](../logs/c-ratelimit.log) | **Verified PASS (`EXIT=0`)** | With `OCTOPAI_RATE_LIMIT_PER_MINUTE=4` and empty `trusted_proxies`, requests 5–6 with spoofed `X-Forwarded-For` returned `429`; `/metrics` returned `429`; `/healthz` stayed `200` |
| `octopai-cli` offline & online subcommands | [c-cli.log](../logs/c-cli.log) | **Verified PASS (`EXIT=0`)** | Verified `--help`, `--version`, `toon-encode`, `toon-decode`, `delta`, `keygen-master`, `keygen-identity`, `links` (`fleet-key`, `device-key`, `issue`), `status`, `agent-card`, `arms`, `route`, `verify`, non-loopback HTTP API-key warning; confirmed `octopai-cli health` does not exist (`EXIT=2`) |
| `cargo test -p octopai-node --locked` (unit + security/CSRF/route tests) | [c-cargo-test.log](../logs/c-cargo-test.log) | **Verified PASS (`EXIT=0` with `-j 1`)** | 13/13 unit tests (`--lib --bins`) + 1/1 `functional_all_routes` + 18/18 `regression_security` + 4/4 `session_csrf` passed (`36 passed, 0 failed`). Note: unthrottled parallel `cargo test` hit linker OOM (`SIGKILL`, `EXIT=101`) |

---

## 6. Files Reviewed

- `crates/octopai-node/src/main.rs`
- `crates/octopai-node/src/lib.rs`
- `crates/octopai-node/src/config.rs`
- `crates/octopai-node/src/db.rs`
- `crates/octopai-node/src/error.rs`
- `crates/octopai-node/src/links.rs`
- `crates/octopai-node/src/pipeline.rs`
- `crates/octopai-node/src/state.rs`
- `crates/octopai-node/src/routes_auth.rs`
- `crates/octopai-node/src/routes_exchange.rs`
- `crates/octopai-node/src/routes_fabric.rs`
- `crates/octopai-node/src/routes_protocols.rs`
- `crates/octopai-node/src/routes_quality.rs`
- `crates/octopai-node/src/bin/octopai-cli.rs`
- `crates/octopai-node/Cargo.toml`
- `crates/octopai-node/tests/regression_security.rs`
- `crates/octopai-node/tests/functional_all_routes.rs`
- `crates/octopai-fabric/src/lib.rs`
- `crates/octopai-crypto/src/lib.rs`
- `Cargo.toml`
- `Containerfile`
- `compose.yaml`
- `config/local_mesh.toml`
- `config/production.toml`
- `docs/API_REFERENCE.md`
- `docs/USER_GUIDE.md`
- `docs/DEVELOPER_GUIDE.md`
- `docs/INSTALLATION.md`
- `docs/site/data.js`
- `README.md`
