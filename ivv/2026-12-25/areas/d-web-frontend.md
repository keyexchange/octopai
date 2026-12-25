# Area D IV&V Audit — Web Frontend (`web/`)

**Scope:** OctopAI v1.1.1 Studio Web UI (`web/`)  
**Audit Date:** 2026-12-25  
**VCS Baseline:** Working copy `oxtqokts` (`45fbfc0d`, parent `yqsltrxv` `6aa7596a`), verified unchanged by audit (`logs/d-jj-before.log`, `logs/d-jj-after-ci.log`)  
**Rule Compliance:** Audit-only; no tracked files modified; `web/package-lock.json` and `web/node_modules/` untouched in VCS.

---

## 1. Executive Summary & Build/Test Gates

| Check | Command | Result | Evidence Log | Status Tag |
|---|---|---|---|---|
| Dependency install (`npm ci`) | `cd web && npm ci` | Passed (`added 230 packages in 18s`, `EXIT=0`) using local gitignored `web/package-lock.json` | [d-npm-ci.log](../logs/d-npm-ci.log) | **Verified** |
| TypeScript check | `cd web && npm run typecheck` (`tsc --noEmit`) | Passed (`0` errors, `EXIT=0`) | [d-typecheck.log](../logs/d-typecheck.log), [d-post-ci-verify.log](../logs/d-post-ci-verify.log) | **Verified** |
| Production build | `cd web && npm run build` (`tsc --noEmit && vite build`) | Passed in `1.20s` (pre-`ci`) / `1.12s` (post-`ci`), `EXIT=0`; emits to gitignored `web/dist/` | [d-build.log](../logs/d-build.log), [d-dist-files.log](../logs/d-dist-files.log) | **Verified** |
| Unit & functional tests + coverage | `cd web && npx vitest run --coverage` | `12` test files passed, `101` tests passed, `0` failed, `EXIT=0` (2 React `act(...)` stderr warnings in `regressions-v1-1-1.test.tsx`) | [d-vitest.log](../logs/d-vitest.log), [d-post-ci-verify.log](../logs/d-post-ci-verify.log) | **Verified** |
| XSS & unsafe sink scan | `grep -rnE` on `web/src/` and `web/index.html` | `0` unsafe sinks (only 2 test assertions in `lib.test.ts` testing rejection of `javascript:`) | [d-xss-scan.log](../logs/d-xss-scan.log) | **Verified** |
| Secrets, internal hosts & local path scan | `grep -rnE` on `web/src/`, `web/dist/`, `web/public/`, `web/index.html`, `web/package.json` | `0` matches (`EXIT=1`) | [d-secrets-scan.log](../logs/d-secrets-scan.log), [d-public-scan.log](../logs/d-public-scan.log) | **Verified** |
| No-fake-data / synthetic telemetry scan | `grep -rnE` on `web/src/` excluding `__tests__` | `0` mock/random/demo literals (`Math.sin` used solely for ring geometry in `format.ts:62`) | [d-mock-scan.log](../logs/d-mock-scan.log) | **Verified** |
| WCAG contrast token check | Computed luminance ratios on `web/src/index.css` dark & light palettes | All primary/muted/accent tokens `>= 5.47:1` (light) and `>= 6.55:1` (dark) | [d-contrast.log](../logs/d-contrast.log) | **Verified** |

**Overall Coverage Summary (`web/coverage/coverage-summary.json`, `logs/d-vitest.log`):**
- **Statements:** `98.42%` (`8956 / 9099`) — **Verified**
- **Branches:** `88.48%` (`2512 / 2839`) — **Verified**
- **Functions:** `85.46%` (`388 / 454`) — **Verified**
- **Lines:** `98.42%` (`8956 / 9099`) — **Verified**

---

## 2. Findings

No **Critical** or **High** defects were observed in `web/`. Below are the **Medium** and **Low** findings.

### Medium

1. **Gitignored `web/package-lock.json` resolves against internal registry (`http://<internal-npm-proxy>`)** — **Verified**
   - **Location:** [web/package.json](../../../web/package.json#L1-L42), [.gitignore](../../../.gitignore#L10-L12)
   - **Observation:** `web/package.json` pins exact versions (0 `^` or `~` ranges across 6 `dependencies` and 11 `devDependencies`). `.gitignore:12` excludes `web/package-lock.json`. On this workstation, an untracked `web/package-lock.json` is present locally (`165,889` bytes, `294` `"resolved"` URLs pointing to `http://<internal-npm-proxy>/npm/...`, and `web/node_modules/.package-lock.json` has `230` entries from the same proxy, per `logs/d-lockfile-urls.log` and `logs/d-node-modules-lock.log`).
   - **Impact:** `npm ci` passes on this workstation (`logs/d-npm-ci.log`, `EXIT=0`), **Inferred:** in a clean external clone without `web/package-lock.json`, `npm ci` will fail until a public-registry lockfile is generated via `npm install`. Keeping `web/package-lock.json` excluded is intentional per `AGENTS.md` to prevent committing non-public registry URLs.

2. **Seven quality/cost API methods in `web/src/lib/api.ts` have zero Studio UI callers** — **Verified**
   - **Location:** [api.ts](../../../web/src/lib/api.ts#L335-L380), [routes_quality.rs](../../../crates/octopai-node/src/routes_quality.rs#L48-L355)
   - **Observation:** `api.getArmBrief`, `api.setArmBrief`, `api.setArmModel`, `api.listModelPrices`, `api.addModelPrice`, `api.listModelCalls`, and `api.getReviewStats` match backend routes in `routes_quality.rs` and are exercised in `functional-shell-and-api.test.tsx`, but `logs/d-quality-usage.log` confirms zero callers across `App.tsx`, `components/*.tsx`, and `views/*.tsx`. Similarly, backend routes `POST /api/v1/tasks` (`submit_task`), `POST /api/v1/tasks/{id}/cancel` (`cancel_task`), and `GET /api/v1/links` (`links_status`) have no `api.ts` wrappers or UI controls.
   - **Impact:** Operators cannot edit arm briefs, set per-arm default models, register model price tables (required by the backend for non-`"unknown"` USD cost calculations), or view reviewer calibration stats from the Studio UI without calling the REST API directly.

3. **Voice WebSocket (`ProtocolsView.tsx`) lets non-operators send `turn` frames and hides `{ type: "error" }` frames from the alert banner** — **Verified**
   - **Location:** [ProtocolsView.tsx](../../../web/src/views/ProtocolsView.tsx#L318-L334), [ProtocolsView.tsx](../../../web/src/views/ProtocolsView.tsx#L773-L780), [routes_protocols.rs](../../../crates/octopai-node/src/routes_protocols.rs#L1486-L1522)
   - **Observation:** The backend `/api/v1/voice/ws` route allows `Role::Viewer` to connect, but rejects `{ type: "turn" }` frames with `{ type: "error", code: "forbidden", message: "Operator role is required to submit voice turns." }` when `user_role < Role::Operator`. In `ProtocolsView.tsx:774`, `"HTTP Probe"` is disabled when `!isOperator`, whereas `"Send WS Turn"` (`line 778`) is only disabled when `wsState !== 'open'`. Furthermore, `ws.onmessage` (`lines 318-334`) pushes error frames into `wsMessages` without updating `errMsg` or `notify()`.
   - **Impact:** A `viewer` or `agent` clicking `"Send WS Turn"` gets a silent failure unless they scroll down to inspect the raw JSON `WebSocket frames received` block.

### Low

4. **Missing initial loading indicators on `SettingsView`, `ProtocolsView`, `RouterView`, and `FabricView` task chart; coupled `Promise.all` in `SettingsView` admin load** — **Verified**
   - **Location:** [SettingsView.tsx](../../../web/src/views/SettingsView.tsx#L113-L136), [ProtocolsView.tsx](../../../web/src/views/ProtocolsView.tsx#L134-L169), [RouterView.tsx](../../../web/src/views/RouterView.tsx#L167-L187), [FabricView.tsx](../../../web/src/views/FabricView.tsx#L88-L96)
   - **Observation:** While `ConsensusView`, `MemoryView`, `SandboxView`, and `ExchangeView` show `<LoadingBlock />` during initial fetches, `SettingsView`, `ProtocolsView`, `RouterView`, and `FabricView` (task chart) have no loading state and briefly render empty-state messages (`"Not configured"`, `"No API keys yet"`, `"Agent card unavailable"`, `"No mesh events yet"`, `"No runs yet"`) while the `GET` request is in flight. In `SettingsView.tsx:129`, `loadAdmin` uses `Promise.all([api.listUsers(), api.getAudit()])`, so if `/api/v1/audit` fails while `/api/v1/admin/users` succeeds, neither list updates.

5. **Silent no-op on empty required inputs in four secondary forms & missing RBAC disabled hints** — **Verified**
   - **Location:** [SettingsView.tsx](../../../web/src/views/SettingsView.tsx#L148), [SettingsView.tsx](../../../web/src/views/SettingsView.tsx#L179), [ProtocolsView.tsx](../../../web/src/views/ProtocolsView.tsx#L196), [ProtocolsView.tsx](../../../web/src/views/ProtocolsView.tsx#L234)
   - **Observation:** `handleAddProvider`, `handleCreateKey`, `handleRegisterMcp`, and `handleAddPeer` return early without calling `setErrMsg` when required text inputs are blank. Additionally, disabled action buttons for insufficient roles lack explanatory `"Requires ... role"` text in `FabricView.tsx:266-286`, `ExchangeView.tsx:425,498,595,650`, and `SandboxView.tsx:311-318` (unlike `RouterView`, `ConsensusView`, `MemoryView`, `ProtocolsView`, and `SettingsView` provider form).

6. **Client-side KEX minimum allows `1–99` ukex on product publish** — **Verified**
   - **Location:** [ExchangeView.tsx](../../../web/src/views/ExchangeView.tsx#L183), [routes_exchange.rs](../../../crates/octopai-node/src/routes_exchange.rs#L519)
   - **Observation:** `ExchangeView.tsx:183` only checks `priceUkex <= 0`, whereas `routes_exchange.rs:519` requires `base_price_ukex >= 100` (`0.0001` KEX). Entering `0.000001`–`0.000099` KEX triggers a server 400 error that is properly displayed in `pubErr`.

7. **React `act(...)` warning in Vitest test & unexercised inline `onChange` handlers** — **Verified**
   - **Location:** [regressions-v1-1-1.test.tsx](../../../web/src/__tests__/regressions-v1-1-1.test.tsx#L156-L195), `logs/d-vitest.log`
   - **Observation:** The test `'gives tab lists one tab stop, arrow-key movement, and a labelled panel'` logs two `An update to CodecsView inside a test was not wrapped in act(...)` warnings on stderr because `CodecsView`'s mount `loadHistory()` resolves asynchronously after the synchronous assertions complete. Separately, function coverage in `ExchangeView.tsx` (`62.00%`) and `SettingsView.tsx` (`66.66%`) reflects unexercised inline `onChange`/cancel callbacks.

---

## 3. API Parity Table (`web/src/lib/api.ts` vs `crates/octopai-node/src/`)

All active UI API calls match the backend routes in HTTP method (`GET`/`POST` only), path, query parameters, request payload, and response shape (**Verified**).

| Client Call (`web/src/lib/api.ts`) | Method & Path | Backend Handler (`crates/octopai-node/src/`) | Parity / Notes |
|---|---|---|---|
| `getStatus()` | `GET /api/v1/status` | `routes_auth::status` (`state.rs:1071`) | **Verified** exact field parity (`NodeStatus`) |
| `getAgentCard()` | `GET /.well-known/agent-card.json` | `routes_auth::agent_card` (`routes_auth.rs:163`) | **Verified** |
| `getCsrf()` | `GET /api/v1/auth/csrf` | `routes_auth::csrf_token` (`routes_auth.rs:173`) | **Verified** `{ csrf_token }` |
| `getMe()` | `GET /api/v1/auth/me` | `routes_auth::me` (`routes_auth.rs:249`) | **Verified** `{ authenticated, setup_required, user }` |
| `setup(input)` | `POST /api/v1/auth/setup` | `routes_auth::setup` (`routes_auth.rs:344`) | **Verified** `{ username, display_name, password }` -> `{ user, csrf_token }` |
| `login(input)` | `POST /api/v1/auth/login` | `routes_auth::login` (`routes_auth.rs:420`) | **Verified** `{ username, password }` -> `{ user, csrf_token }` |
| `register(input)` | `POST /api/v1/auth/register` | `routes_auth::register` (`routes_auth.rs:514`) | **Verified** `{ username, display_name, password }` -> `{ user, csrf_token }` |
| `logout()` | `POST /api/v1/auth/logout` | `routes_auth::logout` (`routes_auth.rs:647`) | **Verified** `{ ok: true }` |
| `changePassword(input)` | `POST /api/v1/auth/password` | `routes_auth::change_password` (`routes_auth.rs:677`) | **Verified** `{ current_password, new_password }` -> `{ user, csrf_token }` |
| `listApiKeys()` | `GET /api/v1/auth/api-keys` | `routes_auth::list_api_keys` (`routes_auth.rs:747`) | **Verified** returns `{ keys }`, unwrapped by `unwrapList` |
| `createApiKey(input)` | `POST /api/v1/auth/api-keys` | `routes_auth::create_api_key` (`routes_auth.rs:818`) | **Verified** returns flat key object; `unwrapItem` falls back to root |
| `revokeApiKey(id)` | `POST /api/v1/auth/api-keys/{id}/revoke` | `routes_auth::revoke_api_key` (`routes_auth.rs:892`) | **Verified** `{ ok, id }` |
| `listUsers()` | `GET /api/v1/admin/users` | `routes_auth::admin_list_users` (`routes_auth.rs:924`) | **Verified** `{ users }` |
| `createUser(input)` | `POST /api/v1/admin/users` | `routes_auth::admin_create_user` (`routes_auth.rs:958`) | **Verified** `{ user }` |
| `deactivateUser(id)` | `POST /api/v1/admin/users/{id}/deactivate` | `routes_auth::admin_deactivate_user` (`routes_auth.rs:1049`) | **Verified** `{ ok, id }` |
| `getAudit()` | `GET /api/v1/audit` | `routes_auth::audit_log` (`routes_auth.rs:1084`) | **Verified** `{ entries }` |
| `getArms()` | `GET /api/v1/arms` | `routes_fabric::list_arms` (`routes_fabric.rs:34`) | **Verified** `{ arms, quorum }` |
| `setArmFault(id, input)` | `POST /api/v1/arms/{id}/fault` | `routes_fabric::set_arm_fault` (`routes_fabric.rs:51`) | **Verified** `{ fault_mode, rehabilitate? }` -> `{ arm }` |
| `createArm(input)` | `POST /api/v1/arms` | `routes_fabric::create_arm` (`routes_fabric.rs:125`) | **Verified** `{ arm }` |
| `getArmBrief`, `setArmBrief`, `setArmModel`, `listModelPrices`, `addModelPrice`, `listModelCalls`, `getReviewStats` | `GET`/`POST /api/v1/arms/{id}/{brief,model}`, `/api/v1/model-prices`, `/api/v1/model-calls`, `/api/v1/reviews/stats` | `routes_quality::*` (`routes_quality.rs:48-355`) | **Verified** API parity matches; **no UI callers** (Finding #2) |
| `routeTask(input)` | `POST /api/v1/tasks/route` | `routes_fabric::route_task` (`routes_fabric.rs:283`) | **Verified** `{ task, candidates, bft_round, compression, settlement }` |
| `previewRoute(input)` | `POST /api/v1/tasks/preview-route` | `routes_fabric::preview_route` (`routes_fabric.rs:264`) | **Verified** `{ inferred_capability, strategy, candidates }` |
| `listTasks(limit)` | `GET /api/v1/tasks?limit=N` | `routes_fabric::list_tasks` (`routes_fabric.rs:321`) | **Verified** `{ tasks, total }` |
| `getTask(id)` | `GET /api/v1/tasks/{id}` | `routes_fabric::get_task` (`routes_fabric.rs:347`) | **Verified** `{ task, candidates, bft_round }` |
| *(No client wrapper)* | `POST /api/v1/tasks`, `POST /api/v1/tasks/{id}/cancel`, `GET /api/v1/links` | `routes_fabric::{submit_task, cancel_task}`, `routes_protocols::links_status` | Backend-only; not wired in Studio UI (**Verified**) |
| `getBftStatus()` | `GET /api/v1/bft/status` | `routes_fabric::bft_status` (`routes_fabric.rs:372`) | **Verified** `{ height, head_hash, protocol, validators, quorum, recent_blocks, slashing_evidence }` |
| `proposeBlock(input)` | `POST /api/v1/bft/propose` | `routes_fabric::bft_propose` (`routes_fabric.rs:400`) | **Verified** `{ committed, block, round, new_slashes }` |
| `verifyBft()` | `GET /api/v1/bft/verify` | `routes_fabric::bft_verify` (`routes_fabric.rs:451`) | **Verified** `{ valid, blocks_checked, signatures_verified, head_hash, issues }` |
| `encodeToon(data)` | `POST /api/v1/codec/toon/encode` | `routes_fabric::toon_encode` (`routes_fabric.rs:495`) | **Verified** |
| `decodeToon(toon)` | `POST /api/v1/codec/toon/decode` | `routes_fabric::toon_decode` (`routes_fabric.rs:519`) | **Verified** |
| `compressGraphlink(input)` | `POST /api/v1/codec/graphlink/compress` | `routes_fabric::graphlink_compress_route` (`routes_fabric.rs:542`) | **Verified** |
| `contextDelta(input)` | `POST /api/v1/codec/graphlink/context-delta` | `routes_fabric::graphlink_context_delta` (`routes_fabric.rs:572`) | **Verified** |
| `getCodecHistory()` | `GET /api/v1/codec/history` | `routes_fabric::codec_history` (`routes_fabric.rs:599`) | **Verified** `{ runs }` unwrapped by `unwrapList` |
| `listMemory()` | `GET /api/v1/memory` | `routes_fabric::list_memory` (`routes_fabric.rs:699`) | **Verified** `{ items, stats }` |
| `createMemory(input)` | `POST /api/v1/memory` | `routes_fabric::create_memory` (`routes_fabric.rs:869`) | **Verified** `{ item, evicted_to_semantic }` |
| `searchMemory(input)` | `POST /api/v1/memory/search` | `routes_fabric::search_memory` (`routes_fabric.rs:928`) | **Verified** `{ results, elapsed_us, candidates_scanned }` |
| `pageMemory(id, target_tier)` | `POST /api/v1/memory/{id}/page` | `routes_fabric::page_memory` (`routes_fabric.rs:965`) | **Verified** |
| `deleteMemory(id)` | `POST /api/v1/memory/{id}/delete` | `routes_fabric::delete_memory` (`routes_fabric.rs:1022`) | **Verified** `{ ok, id }` |
| `getSandboxModules()` | `GET /api/v1/sandbox/modules` | `routes_fabric::sandbox_modules` (`routes_fabric.rs:1042`) | **Verified** `{ modules, recent_runs }` |
| `executeSandbox(input)` | `POST /api/v1/sandbox/execute` | `routes_fabric::sandbox_execute` (`routes_fabric.rs:1165`) | **Verified** `{ run }` |
| `uploadSandbox(input)` | `POST /api/v1/sandbox/upload` | `routes_fabric::sandbox_upload` (`routes_fabric.rs:1184`) | **Verified** `{ module }` |
| `getLedgerOverview()` | `GET /api/v1/ledger/overview` | `routes_exchange::ledger_overview` (`routes_exchange.rs:38`) | **Verified** `{ accounts, entries, mandates, invariant, escrows }` |
| `transfer(input)` | `POST /api/v1/ledger/transfer` | `routes_exchange::ledger_transfer` (`routes_exchange.rs:90`) | **Verified** `{ entry }` |
| `verifyLedger()` | `GET /api/v1/ledger/verify` | `routes_exchange::ledger_verify` (`routes_exchange.rs:199`) | **Verified** |
| `getLedgerAnchor()` | `GET /api/v1/ledger/anchor` | `routes_exchange::ledger_anchor` (`routes_exchange.rs:208`) | **Verified** |
| `createMandate(input)` | `POST /api/v1/ledger/mandates` | `routes_exchange::create_mandate` (`routes_exchange.rs:240`) | **Verified** `{ mandate }` |
| `revokeMandate(id)` | `POST /api/v1/ledger/mandates/{id}/revoke` | `routes_exchange::revoke_mandate` (`routes_exchange.rs:333`) | **Verified** `{ ok, id }` |
| `listProducts()` | `GET /api/v1/marketplace/products` | `routes_exchange::list_products` (`routes_exchange.rs:473`) | **Verified** `{ products }` |
| `publishProduct(input)` | `POST /api/v1/marketplace/products` | `routes_exchange::create_product` (`routes_exchange.rs:510`) | **Verified** `{ product }` |
| `accessProduct(id, tok?)` | `GET /api/v1/marketplace/products/{id}/access` | `routes_exchange::access_product` (`routes_exchange.rs:647`) | **Verified** handles HTTP `200` & `402` (`PAYMENT-REQUIRED` / `PAYMENT-SIGNATURE` / `X-Payment`) |
| `purchaseProduct(id, input)` | `POST /api/v1/marketplace/products/{id}/purchase` | `routes_exchange::purchase_product` (`routes_exchange.rs:744`) | **Verified** `{ receipt, payment_token, content, entry }` |
| `getMeshEvents(keyExpr, limit)` | `GET /api/v1/mesh/events?limit=&key_expr=` | `routes_protocols::mesh_events` (`routes_protocols.rs:54`) | **Verified** `{ events, topics }` |
| `publishMesh(input)` | `POST /api/v1/mesh/publish` | `routes_protocols::mesh_publish` (`routes_protocols.rs:124`) | **Verified** `{ event }` |
| `EventSource('/api/v1/events')` | `GET /api/v1/events` | `routes_protocols::sse_events` (`routes_protocols.rs:163`) | **Verified** events `mesh`, `task`, `bft`, `ledger`, `heartbeat` |
| `getMcpCatalog()` | `GET /api/v1/mcp/catalog` | `routes_protocols::mcp_catalog` (`routes_protocols.rs:212`) | **Verified** `{ tools, resources, prompts, external_servers }` |
| `registerMcpServer(input)` | `POST /api/v1/mcp/servers` | `routes_protocols::create_mcp_server` (`routes_protocols.rs:251`) | **Verified** `{ server }` |
| `callMcp(method, params, threadId?)` | `POST /mcp` | `routes_protocols::mcp_endpoint` (`routes_protocols.rs:367`) | **Verified** sends/reads `MCP-Protocol-Version: 2026-07-28` and `MCP-Thread-Id` |
| `callA2a(method, params)` | `POST /a2a` | `routes_protocols::a2a_endpoint` (`routes_protocols.rs:804`) | **Verified** JSON-RPC 2.0 `message/send` |
| `listPeers()` | `GET /api/v1/peers` | `routes_protocols::list_peers` (`routes_protocols.rs:1049`) | **Verified** `{ peers }` |
| `addPeer(input)` | `POST /api/v1/peers` | `routes_protocols::create_peer` (`routes_protocols.rs:1087`) | **Verified** `{ peer }` |
| `probePeer(id)` | `POST /api/v1/peers/{id}/probe` | `routes_protocols::probe_peer` (`routes_protocols.rs:1121`) | **Verified** |
| `listProviders()` | `GET /api/v1/providers` | `routes_protocols::list_providers` (`routes_protocols.rs:1199`) | **Verified** `{ providers }` |
| `addProvider(input)` | `POST /api/v1/providers` | `routes_protocols::create_provider` (`routes_protocols.rs:1244`) | **Verified** `{ provider }` |
| `deleteProvider(id)` | `POST /api/v1/providers/{id}/delete` | `routes_protocols::delete_provider` (`routes_protocols.rs:1325`) | **Verified** `{ ok, id }` |
| `probeVoice(input)` | `POST /api/v1/voice/probe` | `routes_protocols::voice_probe` (`routes_protocols.rs:1405`) | **Verified** |
| `WebSocket(buildVoiceWsUrl())` | `GET /api/v1/voice/ws` | `routes_protocols::voice_ws` (`routes_protocols.rs:1420`) | **Verified** (binary PCM + JSON `turn`; see Finding #3 for `error` frame UX) |

---

## 4. Coverage Breakdown & Uncovered Regions

Data from [coverage-summary.json](../../../web/coverage/coverage-summary.json), [d-vitest.log](../logs/d-vitest.log), and [d-uncovered.log](../logs/d-uncovered.log) (**Verified**):

| File | % Stmts | % Branch | % Funcs | % Lines | Uncovered Lines / Regions |
|---|---:|---:|---:|---:|---|
| `src/App.tsx` | 95.16 | 87.28 | 83.33 | 95.16 | `136-141` (`dismissToast`), `149-150` (toast auto-expire), `156-160` (`flashMood`), `173-179` (pulse timer clear), `191-192` (`refreshStatus` catch), `273-275`, `536-538`, `701` |
| `src/components/ArmInspectorDrawer.tsx` | 99.57 | 94.23 | 100.00 | 99.57 | `76` (fault mode `'none'` toast message branch) |
| `src/components/AuthScreen.tsx` | 100.00 | 95.55 | 100.00 | 100.00 | Branch-only on `117`, `144-155` |
| `src/components/CommandPalette.tsx` | 98.95 | 93.75 | 100.00 | 98.95 | `137`, `210` |
| `src/components/ErrorBoundary.tsx` | 97.72 | 85.71 | 100.00 | 97.72 | `50` |
| `src/components/FabricMap.tsx` | 99.63 | 96.29 | 100.00 | 99.63 | `73` |
| `src/components/Modal.tsx` | 96.35 | 86.00 | 87.50 | 96.35 | `27-28` (`hasOpenDialog`), `54-55` (empty container focus fallback), `71-73` (non-top-dialog early return) |
| `src/components/Primitives.tsx` | 99.19 | 98.78 | 100.00 | 99.19 | `291-292` (`CopyButton` timer cleanup on unmount) |
| `src/components/ToastHost.tsx` | 100.00 | 100.00 | 100.00 | 100.00 | None |
| `src/lib/api.ts` | 100.00 | 97.28 | 100.00 | 100.00 | Branch-only (`134`, `216`, `238`, `610`) |
| `src/lib/format.ts` | 100.00 | 98.91 | 100.00 | 100.00 | Branch-only (`130`, `297`, `357`) |
| `src/lib/presets.ts` | 100.00 | 100.00 | 100.00 | 100.00 | None |
| `src/lib/sse.ts` | 100.00 | 98.70 | 100.00 | 100.00 | Branch-only (`42`) |
| `src/lib/theme.ts` | 100.00 | 100.00 | 100.00 | 100.00 | None |
| `src/lib/types.ts` | — | — | — | — | Type-only declarations (`0` runtime lines) |
| `src/views/CodecsView.tsx` | 100.00 | 90.43 | 85.71 | 100.00 | Uncalled `onClick`/`onChange` handlers (`495`, `669-688` branches) |
| `src/views/ConsensusView.tsx` | 98.19 | 84.29 | 85.00 | 98.19 | `134`, `215`, `336-343` (fallback validator table interaction), `662` |
| `src/views/ExchangeView.tsx` | 98.07 | 81.66 | 62.00 | 98.07 | `228-233`, `482-484`, `488`, `628`, `866-868`, `974`, `1015`, `1018`; 19 uncalled inline input `onChange`/cancel handlers |
| `src/views/FabricView.tsx` | 97.72 | 76.36 | 100.00 | 97.72 | `179`, `195`, `204`, `218`, `229`, `236`, `252`, `319`, `384`, `497` |
| `src/views/MemoryView.tsx` | 97.08 | 84.07 | 90.00 | 97.08 | `118`, `133-136`, `437-442`, `496`, `513`, `538` |
| `src/views/ProtocolsView.tsx` | 98.24 | 86.23 | 71.79 | 98.24 | `193`, `238`, `333-334`, `348-349`, `355`, `394-396`, `590`, `637`; 11 uncalled callbacks (`rec.onerror`, input handlers) |
| `src/views/RouterView.tsx` | 98.34 | 82.37 | 77.27 | 98.34 | `104-106`, `185-187`, `655`, `658-660`, `785`, `796`, `806` |
| `src/views/SandboxView.tsx` | 97.51 | 88.19 | 80.00 | 97.51 | `68-69`, `147`, `201-203`, `373-375`, `450`, `465`, `537` |
| `src/views/SettingsView.tsx` | 99.15 | 80.24 | 66.66 | 99.15 | `171`, `347`, `475`, `583`, `785`, `812`; 13 uncalled inline form input handlers |

---

## 5. Files Reviewed

**Web Configuration & Build (`web/`):**
- [package.json](../../../web/package.json), [vite.config.ts](../../../web/vite.config.ts), [tsconfig.json](../../../web/tsconfig.json), [index.html](../../../web/index.html), [dist/index.html](../../../web/dist/index.html), [.gitignore](../../../.gitignore)

**Web Source (`web/src/`):**
- [main.tsx](../../../web/src/main.tsx), [App.tsx](../../../web/src/App.tsx), [index.css](../../../web/src/index.css), [vite-env.d.ts](../../../web/src/vite-env.d.ts)
- `lib/`: [api.ts](../../../web/src/lib/api.ts), [format.ts](../../../web/src/lib/format.ts), [presets.ts](../../../web/src/lib/presets.ts), [sse.ts](../../../web/src/lib/sse.ts), [theme.ts](../../../web/src/lib/theme.ts), [types.ts](../../../web/src/lib/types.ts)
- `components/`: [ArmInspectorDrawer.tsx](../../../web/src/components/ArmInspectorDrawer.tsx), [AuthScreen.tsx](../../../web/src/components/AuthScreen.tsx), [CommandPalette.tsx](../../../web/src/components/CommandPalette.tsx), [ErrorBoundary.tsx](../../../web/src/components/ErrorBoundary.tsx), [FabricMap.tsx](../../../web/src/components/FabricMap.tsx), [Modal.tsx](../../../web/src/components/Modal.tsx), [Primitives.tsx](../../../web/src/components/Primitives.tsx), [ToastHost.tsx](../../../web/src/components/ToastHost.tsx)
- `views/`: [CodecsView.tsx](../../../web/src/views/CodecsView.tsx), [ConsensusView.tsx](../../../web/src/views/ConsensusView.tsx), [ExchangeView.tsx](../../../web/src/views/ExchangeView.tsx), [FabricView.tsx](../../../web/src/views/FabricView.tsx), [MemoryView.tsx](../../../web/src/views/MemoryView.tsx), [ProtocolsView.tsx](../../../web/src/views/ProtocolsView.tsx), [RouterView.tsx](../../../web/src/views/RouterView.tsx), [SandboxView.tsx](../../../web/src/views/SandboxView.tsx), [SettingsView.tsx](../../../web/src/views/SettingsView.tsx)
- `__tests__/` (inspected directly): [setup.ts](../../../web/src/__tests__/setup.ts), [helpers.ts](../../../web/src/__tests__/helpers.ts), [api.test.ts](../../../web/src/__tests__/api.test.ts), [vite-security.test.ts](../../../web/src/__tests__/vite-security.test.ts), [regressions-v1-1-1.test.tsx](../../../web/src/__tests__/regressions-v1-1-1.test.tsx), [ivv-regressions.test.tsx](../../../web/src/__tests__/ivv-regressions.test.tsx), [functional-error-states.test.tsx](../../../web/src/__tests__/functional-error-states.test.tsx) (all 12 test files executed via Vitest)

**Backend Cross-Check Sources (`crates/octopai-node/src/`, `crates/octopai-fabric/src/`, `crates/octopai-bft/src/`):**
- [lib.rs](../../../crates/octopai-node/src/lib.rs), [routes_auth.rs](../../../crates/octopai-node/src/routes_auth.rs), [routes_fabric.rs](../../../crates/octopai-node/src/routes_fabric.rs), [routes_exchange.rs](../../../crates/octopai-node/src/routes_exchange.rs), [routes_protocols.rs](../../../crates/octopai-node/src/routes_protocols.rs), [routes_quality.rs](../../../crates/octopai-node/src/routes_quality.rs), [state.rs](../../../crates/octopai-node/src/state.rs), [pipeline.rs](../../../crates/octopai-node/src/pipeline.rs), [db.rs](../../../crates/octopai-node/src/db.rs)
