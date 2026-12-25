# Area E IV&V Audit — Docs Site (`docs/site/`)

**Target:** OctopAI `v1.1.1` (`docs/site/`)  
**Audit Date:** 2026-12-25  
**VCS State:** `jj` working copy `oxtqokts` (`922c05c9`), parent `yqsltrxv` (`6aa7596a`) — **Verified** (`jj status`)  
**Scope:** `docs/site/index.html`, `docs/site/styles.css`, `docs/site/data.js`, `docs/site/app.js`, and `docs/site/assets/brand/*`, cross-checked against `README.md`, `CHANGELOG.md`, `SECURITY.md`, `docs/*.md`, `crates/`, `config/`, `deploy/`, `Cargo.toml`, `VERSION`, `Makefile`, `Containerfile`, and `compose.yaml`.

---

## Executive Summary

- **Syntax & JS Runtime:** `node --check docs/site/data.js` and `node --check docs/site/app.js` both exited `0` with zero errors (**Verified**: `logs/e-node-check-data.log`, `logs/e-node-check-app.log`). In a clean Node DOM shim test, `data.js` and `app.js` initialized with `0` uncaught errors, switched across all 6 Explorer tabs, and executed TOON/math functions cleanly (**Verified**: `logs/e-js-runtime.log`).
- **XSS & CSP Hygiene:** `docs/site/app.js` has `0` occurrences of `innerHTML`, `outerHTML`, `insertAdjacentHTML`, `document.write`, `eval(`, `new Function`, `location.hash`, or `location.search`, and constructs all DOM/SVG nodes via `createElement`, `createElementNS`, `textContent`, `setAttribute`, and `replaceChildren` (**Verified**: `logs/e-code-verify.log`, `docs/site/app.js:19-60`). `docs/site/styles.css` has `0` external `url(...)` or `@import` directives (**Verified**: `logs/e-misc-checks.log`).
- **Brand Asset Parity:** All 37 tracked files in `assets/brand/` and `docs/site/assets/brand/` match byte-for-byte on SHA-256 (**Verified**: `logs/e-brand-parity.log`).
- **Findings Count:** **0 Critical**, **2 High**, **6 Medium**, **6 Low**. The main defects are documentation-vs-code mismatches in `docs/site/data.js` and `docs/site/index.html` (an invalid Bearer `curl` example on API key revocation that returns `403`, a stale `trust.rejected_delta` value, missing `codes`/`curl` fields on background task routes, stale `74` routes / `8` crates counts in `index.html`, and stale `CONFIG_VARS` / `ERROR_CODES` entries).

---

## Findings

### High

1. **[High] Invalid Bearer `curl` example and missing `403` restriction on API key management** — `docs/site/data.js:556-557`
   - **Observation:** `POST /api/v1/auth/api-keys/{id}/revoke` (`docs/site/data.js:557`) documents `codes: "200, 401, 404"` and `curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/auth/api-keys/<id>/revoke'`. Neither `POST /api/v1/auth/api-keys` (`data.js:556`) nor `POST /api/v1/auth/api-keys/{id}/revoke` (`data.js:557`) states that Bearer API-key authentication is forbidden.
   - **Verification:** **Verified** against `crates/octopai-node/src/routes_auth.rs:809-817,824,894` (`refuse_api_key_auth` returns `403 Forbidden` whenever `user.via_bearer` is true) and `docs/API_REFERENCE.md:139-140` ("Needs a signed-in session: a request authenticated with an API key gets 403"). Running the documented `curl` command fails with HTTP `403`.

2. **[High] Stale `trust.rejected_delta` default in `CONFIG_VARS`** — `docs/site/data.js:761`
   - **Observation:** `CONFIG_VARS` lists `["trust.rejected_delta", "-0.05", "-0.05", "TOML trust change on reviewer rejection (-1..=0)"]` (`docs/site/data.js:761`), whereas `OCTOPAI_TRUST_REJECTED_DELTA` on `docs/site/data.js:740` lists `-0.02`.
   - **Verification:** **Verified** against `crates/octopai-node/src/config.rs:154` (`rejected_delta: -0.02`), `config/local_mesh.toml:75` (`rejected_delta = -0.02`), `config/production.toml:82` (`rejected_delta = -0.02`), and `CHANGELOG.md:27` ("drops by `0.02`").

### Medium

3. **[Medium] Missing `codes` and `curl` fields on background task endpoints cause empty DOM blocks** — `docs/site/data.js:568-569`, `docs/site/app.js:81-87,1715-1718`
   - **Observation:** `POST /api/v1/tasks` (`data.js:568`) and `POST /api/v1/tasks/{id}/cancel` (`data.js:569`) omit `codes` and `curl` properties. When rendered in `app.js:1715-1718`, `el("code", { text: e.codes })` produces an empty `<code></code>` after `HTTP codes: `, and `makeCodeBlock("curl", undefined)` produces an empty `<pre><code></code></pre>` whose Copy button passes `undefined` to `navigator.clipboard.writeText(text)` (`app.js:71`).
   - **Verification:** **Verified** in `logs/e-cross-check.log`, `logs/e-js-runtime.log`, `crates/octopai-node/src/routes_fabric.rs:300-328` (`submit_task` returns `202`/`200`, `cancel_task` returns `200`/`403`/`404`/`409`), and `docs/API_REFERENCE.md:179-180`.

4. **[Medium] Stale API route count (`74`) and crate count (`8`) in static HTML** — `docs/site/index.html:97,601,833`
   - **Observation:** `docs/site/index.html:97` links to `Browse 74 API Routes ↓`; `docs/site/index.html:601` titles Section 06 `8-Crate Workspace, MCP, A2A & Wasm Actors`; and `docs/site/index.html:833` labels the Explorer tab `8 Rust Crates`. Meanwhile `app.js:1668` dynamically sets `#ep-tally-tag` to `77 routes · 9 crates`.
   - **Verification:** **Verified** against `crates/octopai-node/src/lib.rs:31-202` (77 API `(method, path)` routes excluding `GET /docs`, 78 total routes), `docs/site/data.js` (`ENDPOINTS.length === 77`, `CRATES.length === 9`), `Cargo.toml:2-12` (9 workspace member crates including `octopai-link`), and `docs/DEVELOPER_GUIDE.md:7` ("9-crate Rust workspace").

5. **[Medium] Incorrect `local_mesh.toml` value for `security.allow_public_registration`** — `docs/site/data.js:753`
   - **Observation:** `CONFIG_VARS` lists `["security.allow_public_registration", "false", "false", ...]` (`docs/site/data.js:753`), implying `config/local_mesh.toml` sets it to `false`.
   - **Verification:** **Verified** against `config/local_mesh.toml:24` (`allow_public_registration = true`), `config/production.toml:31` (`allow_public_registration = false`), and `CHANGELOG.md:57` ("`config/local_mesh.toml` still turns it on for local development"). Note: `OCTOPAI_ALLOW_PUBLIC_REGISTRATION` (`data.js:720`) accurately reflects the Rust `SecurityConfig::default()` (`false` in `crates/octopai-node/src/config.rs:462`), whereas the TOML table column header is specifically `local_mesh.toml` (`app.js:1786`).

6. **[Medium] Incorrect `production.toml` value for `OCTOPAI_TRUSTED_PROXIES`** — `docs/site/data.js:723`
   - **Observation:** `CONFIG_VARS` lists `["OCTOPAI_TRUSTED_PROXIES", "Unset", "127.0.0.1,::1", ...]` (`docs/site/data.js:723`).
   - **Verification:** **Verified** against `config/production.toml` (does not set `trusted_proxies`) and `crates/octopai-node/src/config.rs:456` (`trusted_proxies: Vec::new()`, i.e. unset by default).

7. **[Medium] `UNTESTED` matrix status has no filter control and renders with `PLANNED` styling** — `docs/site/index.html:879-884`, `docs/site/app.js:1803`, `docs/site/data.js:790`
   - **Observation:** `data.js:790` marks `"Serial radios (LoRa, 900 MHz) and Bluetooth LE for direct links"` as `"UNTESTED"`, matching `docs/ARCHITECTURE.md:274-275`. However, `docs/site/index.html:879-884` only offers `All`, `IMPLEMENTED`, and `PLANNED` filter buttons under `#matrix-filters`, so `UNTESTED` rows cannot be filtered directly, and `docs/site/app.js:1803` applies `tag-plan` to every status other than `IMPLEMENTED`.
   - **Verification:** **Verified** in `docs/site/index.html:879-884`, `docs/site/data.js:790`, and `docs/site/app.js:1803`.

8. **[Medium] Missing active error codes in `ERROR_CODES`** — `docs/site/data.js:806-820`
   - **Observation:** `ERROR_CODES` lists 15 rows, omitting `too_many_streams` (HTTP `429`), `task_cancelled` (HTTP `409`), and `task_interrupted` (HTTP `409`), and `rate_limited` (`data.js:818`) does not mention stream caps.
   - **Verification:** **Verified** against `crates/octopai-node/src/error.rs:64-126` (`too_many_streams`, `StopReason::Cancelled` -> `task_cancelled`, `StopReason::Shutdown` -> `task_interrupted`) and `docs/API_REFERENCE.md:53,365`.

### Low

9. **[Low] `OCTOPAI_LINKS_ENABLED` and `[links]` / `[background]` / `[review]` / `[providers]` / `trust.free_rejections_per_day` TOML keys absent from `CONFIG_VARS`** — `docs/site/data.js:710-765`
   - **Observation:** `OCTOPAI_LINKS_ENABLED` (`crates/octopai-node/src/config.rs:759`) is not in `CONFIG_VARS`, and while `OCTOPAI_TRUST_FREE_REJECTIONS_PER_DAY`, `OCTOPAI_BACKGROUND_*`, `OCTOPAI_REVIEW_*`, and `OCTOPAI_MEMORY_SHARING` env vars are documented, their corresponding TOML keys (`links.*`, `background.*`, `review.*`, `providers.*`, `trust.free_rejections_per_day`) are absent from the TOML section of `CONFIG_VARS`.
   - **Verification:** **Verified** in `logs/e-code-verify.log` and `crates/octopai-node/src/config.rs:50-235,759`.

10. **[Low] `[Unreleased]` features presented under `v1.1.1` label** — `docs/site/index.html:6,35,88`, `docs/site/data.js:1,512-521,568-569,731-765`
    - **Observation:** `docs/site/` stamps every heading and metadata banner as `v1.1.1` while documenting `[Unreleased]` features (`octopai-link`, `GET /api/v1/links`, `POST /api/v1/tasks`, `POST /api/v1/tasks/{id}/cancel`, `[trust]`, `OCTOPAI_DAILY_SPEND_LIMIT_USD_MICROS`, `always_rejects`). By contrast, `CHANGELOG.md:17-66` and `README.md:116` mark these as `[Unreleased]` on `main`, and `docs/RADIO_LINKS.md:3` labels itself `Version: Unreleased`.
    - **Verification:** **Verified** across `docs/site/index.html`, `docs/site/data.js`, `CHANGELOG.md:17-66`, `README.md:116`, and `docs/RADIO_LINKS.md:3`.

11. **[Low] Minor metadata omissions on `ENDPOINTS` entries** — `docs/site/data.js:548,609,611,612,614`
    - **Observation:**
      - `GET /api/v1/events` (`data.js:611`): `desc` omits `link` from the event types list (`mesh, task, bft, ledger, heartbeat`) and `codes` omits `429` (`too_many_streams`).
      - `GET /api/v1/voice/ws` (`data.js:612`): `codes` omits `429` (`too_many_streams`).
      - `POST /mcp` (`data.js:614`): `codes` omits `202` (notifications), and `desc` omits `2025-11-25` handshake fallback for `initialize` (`routes_protocols.rs:384-428`).
      - `GET /api/v1/marketplace/products` (`data.js:607`): `req` says `"None"`, omitting `?limit=` (default `100`, max `200`, `routes_exchange.rs:394`).
      - `GET /api/v1/auth/csrf` (`data.js:548`): `desc` does not mention that when a session cookie is present, the token is bound to that session (`routes_auth.rs:177-227`).
    - **Verification:** **Verified** against `crates/octopai-node/src/routes_protocols.rs`, `routes_exchange.rs`, `routes_auth.rs`, and `docs/API_REFERENCE.md`.

12. **[Low] `Open Studio →` link uses root-relative `href="/"` when opened offline** — `docs/site/index.html:57`
    - **Observation:** `<a class="btn btn-sm btn-primary" href="/">Open Studio →</a>` works when served at `/docs/` by `octopai-node`, but resolves to filesystem root `file:///` when `docs/site/index.html` is opened standalone from disk.
    - **Verification:** **Verified** by inspection of `docs/site/index.html:57` (behavior under `file://` **Inferred** from standard browser URL resolution).

13. **[Low] Search index matches internal JSON keys and clears `#ep-query`** — `docs/site/app.js:1885-1895,1949-1959`
    - **Observation:** `EXPLORER_INDEX` uses `JSON.stringify(rows).toLowerCase()`, so searches for JSON property names (e.g. `"curl"`, `"invariants"`, `"summary"`) match the Explorer section. Additionally, clearing `#global-search` sets `epQuery.value = ""` and re-renders `#explorer-body`, overwriting any filter previously entered directly in `#ep-query`.
    - **Verification:** **Verified** in `docs/site/app.js:1885-1895,1956-1959`.

14. **[Low] Duplicate `.sec-heading` CSS rule** — `docs/site/styles.css:1612-1616`
    - **Observation:** Inside `@media (max-width: 900px)`, `.sec-heading` repeats lines `840-844` verbatim with misaligned indentation.
    - **Verification:** **Verified** in `docs/site/styles.css:840-844,1612-1616`.

---

## Verification of Technical Claims in `data.js` and `index.html`

| Claim / Component | Source in `docs/site/` | Code / Doc Cross-Check | Status |
|---|---|---|---|
| Version `1.1.1` (`2026-12-23`) | `index.html:6,35,88`, `data.js:1` | `VERSION`, `Cargo.toml:16`, `web/package.json:3`, `CHANGELOG.md:8` | **Verified** (with `[Unreleased]` scope caveat in Finding 10) |
| 8 Canonical Arms (`arm-coral`..`arm-ember`), 25 KEX / 10 KEX stake, base costs | `index.html:124`, `data.js:8-127` | `crates/octopai-fabric/src/lib.rs:64-156`, `crates/octopai-node/src/db.rs:743-764` | **Verified** |
| BFT `n = 8, f = 2, q = 6`, `2.00 KEX` slash, in-process 8-arm set | `index.html:114,132`, `data.js:500` | `crates/octopai-bft/src/lib.rs:11-31,100-115` | **Verified** |
| 300 ms voice loop (`150/50/100 ms`) labeled as Blueprint design budget, not benchmark | `index.html:138,440` | `docs/ARCHITECTURE.md:27`, `crates/octopai-node/src/config.rs:495-503` | **Verified** |
| Ledger `i128`, `1 KEX = 1,000,000 ukex`, `MAX_SAFE_AMOUNT_UKEX = 1e15`, `5%` royalty, dynamic pricing | `index.html:144,724-740`, `app.js:1609-1641` | `crates/octopai-ledger/src/lib.rs:24-28,390-419` | **Verified** |
| TOON `1.0` encoder rules (sorted code-point keys, `fmtF64`, `RUST_F64_RE`, `RUST_TRIM_RE`) | `app.js:1102-1365` | `crates/octopai-codec/src/lib.rs:146-350` | **Verified** (depth cap `MAX_TOON_DEPTH = 128` omitted in JS) |
| Graphlink v2 `GLK2` 26-byte header & `f32`/`i8`/`bit1` formulas | `data.js:625-641`, `app.js:1488-1534` | `crates/octopai-codec/src/lib.rs:782-920` | **Verified** |
| `wasmi` `0.40` sandbox: 4 built-ins, `<= 256 KiB`, zero host imports | `index.html:643`, `data.js:516` | `crates/octopai-sandbox/src/lib.rs:1-28` | **Verified** |
| `octopai-link` scope & limits (loopback/streams/pty tested, no radio HW tested, BLE untested, off by default, non-PQ Noise `KK`) | `data.js:522-529,789-790` | `docs/RADIO_LINKS.md:1-150`, `crates/octopai-link/`, `crates/octopai-node/src/config.rs:220-260` | **Verified** |
| Crate dependencies & versions (`ed25519-dalek`, `fips204`, `snow`, `rusqlite`, `axum`, `wasmi`, etc.) | `data.js:468-538` | `Cargo.toml:30-82`, `crates/*/Cargo.toml` | **Verified** (`logs/e-deep-audit.log`) |
| `deploy/octopai.service` parity with `INSTALL_TABS.systemd.code` | `data.js:295-339` | `deploy/octopai.service:1-48` | **Verified** (exact match in `logs/e-code-verify.log`) |
| Optional adapters (`openai_compat`, `anthropic`, `gemini`; `qdrant`/`zenoh_rest` registry-only) | `index.html:356-361`, `data.js:783,791` | `crates/octopai-node/src/routes_protocols.rs:1164-1255`, `crates/octopai-fabric/src/lib.rs` | **Verified** |
| Test counts / coverage claims | `docs/site/` | No unverified test counts or coverage percentages appear in `docs/site/` | **Verified** |

---

## Link, Selector & Brand Asset Audit

### Internal Links, Anchors, Selectors & Local Assets

| Target / Reference | Source | Result | Status |
|---|---|---|---|
| `./styles.css`, `./data.js`, `./app.js` | `docs/site/index.html:16-18` | All 3 files exist under `docs/site/` (`logs/e-cross-check.log`) | **Verified** |
| `./assets/brand/*` (`og-card.jpg`, `favicon.svg`, `favicon-32x32.png`, `favicon.ico`, `apple-touch-icon.png`, `hero-dark.jpg`, `hero-light.jpg`, `otti-mascot.jpg`, `svg/logo-mark.svg`, `svg/arm-*.svg`) | `index.html`, `data.js`, `app.js` | All referenced paths exist on disk (`logs/e-cross-check.log`, `logs/e-app-logic.log`) | **Verified** |
| Brand asset parity (`assets/brand/` vs `docs/site/assets/brand/`) | 37 tracked files in each tree | `37 / 37` SHA-256 hashes match (`logs/e-brand-parity.log`) | **Verified** |
| `#` Anchor links (`10` unique targets) & `aria-controls` (`9` targets) | `docs/site/index.html` | `0` missing target IDs (`logs/e-cross-check.log`) | **Verified** |
| `document.getElementById(...)` calls (`94` unique IDs) | `docs/site/app.js` | `0` missing HTML IDs out of `115` IDs (`logs/e-cross-check.log`) | **Verified** |
| `<a href="/">Open Studio →</a>` | `docs/site/index.html:57` | Resolves to Studio when served by `octopai-node`; resolves to `file:///` offline | **Verified** (path) / **Inferred** (offline behavior) |
| `/api/v1/status` | `docs/site/app.js:255` | Handled gracefully with offline banner on `file://` or failed fetch (`app.js:244-260`) | **Verified** |

### External URLs

All external URLs in `docs/site/index.html` (41 unique external URLs), `docs/site/data.js` (including `github.com/keyexchange/octopai.git`, `github.com/amozano`, `github.com/maehluml`, and documentation example domains `octopai.example.com`, `mcp.example.com`, `peer.example.com`), and `docs/site/app.js` (`http://www.w3.org/2000/svg` SVG namespace, `github.com/amozano`, `github.com/maehluml`) were extracted into `logs/e-cross-check.log`.
- **Syntax/scheme:** **Verified** (valid `http:`/`https:` URLs, `rel="noopener noreferrer"` on external links in `index.html`).
- **Live HTTP reachability:** **Not verified** (live outbound HTTP requests to external sites were not performed in this offline audit).

---

## Files Reviewed & Artifacts Produced

### Files Reviewed (Read-Only)
- `docs/site/index.html` (lines 1–902)
- `docs/site/data.js` (lines 1–838)
- `docs/site/app.js` (lines 1–2074)
- `docs/site/styles.css` (lines 1–1685)
- `docs/site/assets/brand/site.webmanifest` and all 37 files in `docs/site/assets/brand/` & `assets/brand/` (via SHA-256)
- `VERSION`, `Cargo.toml`, `web/package.json`, `Makefile`, `Containerfile`, `compose.yaml`
- `config/local_mesh.toml`, `config/production.toml`, `deploy/octopai.service`, `deploy/kubernetes.yaml`
- `README.md`, `CHANGELOG.md`, `SECURITY.md`
- `docs/API_REFERENCE.md`, `docs/ARCHITECTURE.md`, `docs/DEVELOPER_GUIDE.md`, `docs/ECONOMICS.md`, `docs/PROTOCOLS.md`, `docs/RADIO_LINKS.md`, `docs/RESEARCH_2026.md`, `docs/USER_GUIDE.md`
- `crates/octopai-node/src/lib.rs`, `config.rs`, `error.rs`, `db.rs` (lines checked), `routes_auth.rs`, `routes_fabric.rs`, `routes_quality.rs`, `routes_exchange.rs`, `routes_protocols.rs`, `bin/octopai-cli.rs`
- `crates/octopai-fabric/src/lib.rs`, `crates/octopai-bft/src/lib.rs`, `crates/octopai-ledger/src/lib.rs`, `crates/octopai-codec/src/lib.rs`, `crates/octopai-sandbox/src/lib.rs`

### Audit Logs & Report Written
- `<repo-root>/ivv/2026-12-25/areas/e-docs-site.md`
- `<repo-root>/ivv/2026-12-25/logs/e-node-check-data.log`
- `<repo-root>/ivv/2026-12-25/logs/e-node-check-app.log`
- `<repo-root>/ivv/2026-12-25/logs/e-brand-parity.log`
- `<repo-root>/ivv/2026-12-25/logs/e-code-scan.log`
- `<repo-root>/ivv/2026-12-25/logs/e-cross-check.log`
- `<repo-root>/ivv/2026-12-25/logs/e-deep-audit.log`
- `<repo-root>/ivv/2026-12-25/logs/e-code-verify.log`
- `<repo-root>/ivv/2026-12-25/logs/e-app-logic.log`
- `<repo-root>/ivv/2026-12-25/logs/e-js-runtime.log`
- `<repo-root>/ivv/2026-12-25/logs/e-misc-checks.log`
- `<repo-root>/ivv/2026-12-25/logs/e-line-refs.log`
