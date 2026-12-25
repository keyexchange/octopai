# Area I IV&V Audit: Versioning and Repository Hygiene

- **Target:** OctopAI (`VERSION` `1.1.1`) at `<repo-root>`
- **Audit Date:** 2026-12-25
- **VCS State Observed:** `jj` working copy `@` = `oxtqokts` (`c89ec41b`, *"docs: describe radio links, their limits and what has been tested"*), stacked on `yqsltrxv`..`488c9b1a` (`octopai-link` series) over `main` bookmark `qltqzpty` (`968db885`).
- **Evidence Logs:**
  - [i-tracked-files.log](../logs/i-tracked-files.log)
  - [i-jj-log.log](../logs/i-jj-log.log)
  - [i-jj-all-revs.log](../logs/i-jj-all-revs.log)
  - [i-jj-release-commits.log](../logs/i-jj-release-commits.log)
  - [i-jj-post111-commits.log](../logs/i-jj-post111-commits.log)
  - [i-jj-earlier-releases.log](../logs/i-jj-earlier-releases.log)
  - [i-hygiene-scan.log](../logs/i-hygiene-scan.log)
  - [i-jj-diff-scan.log](../logs/i-jj-diff-scan.log)
  - [i-version-grep.log](../logs/i-version-grep.log)
  - [i-code-versions.log](../logs/i-code-versions.log)
  - [i-stale-10x.log](../logs/i-stale-10x.log)
  - [i-copy-and-links.log](../logs/i-copy-and-links.log)
  - [i-plain-copy.log](../logs/i-plain-copy.log)
  - [i-dom-hygiene.log](../logs/i-dom-hygiene.log)
  - [i-crate-and-mcp-refs.log](../logs/i-crate-and-mcp-refs.log)
  - [i-eight-crate-refs.log](../logs/i-eight-crate-refs.log)
  - [i-envvars.log](../logs/i-envvars.log)

---

## Executive Summary

- **Verified:** All canonical version anchors (`VERSION`, `Cargo.toml`, `Cargo.lock` for all 9 `octopai-*` crates, `web/package.json`, `Containerfile`, `compose.yaml`, `deploy/kubernetes.yaml`, `Makefile`, `assets/brand/svg/logo-wordmark-*.svg`, `crates/octopai-fabric/src/lib.rs`, and all 32 `web/src/` header comments) consistently declare `1.1.1`.
- **Verified:** Across all 44 `jj` revisions (excluding `ivv/` created for this audit in working copy `@`), there are **zero** tracked `.env` files, **zero** leaked private keys/API tokens/passwords, **zero** corporate internal hostnames or internal registry URLs, and **zero** local `/Users/...` or `/home/...` filesystem paths.
- **Verified:** Brand assets across `assets/brand/`, `web/public/brand/`, `docs/site/assets/brand/` (37 files each), `web/public/favicon.ico`, and `web/public/site.webmanifest` have 100% SHA-256 parity. `.containerignore` and `.dockerignore` are byte-for-byte identical. `LICENSE` is Apache-2.0 and matches all crate and package metadata.
- **Verified (Adverse Findings):** There are **2 High**, **5 Medium**, and **4 Low** findings. Most stem from post-`1.1.1` features (`octopai-link`, background tasks, `[trust]` config, session-bound CSRF, `.github/workflows/ci.yml`, `fips204`/`rusqlite` upgrades) landing on `main` and `@` while `VERSION` remains `1.1.1`, leaving `CHANGELOG.md [Unreleased]`, route/crate counts (`74` vs `77`, `8` vs `9`), `docs/site/data.js` (`trust.rejected_delta` `-0.05` vs `-0.02`, missing `codes`/`curl` on 2 endpoints), and `docs/DEVELOPER_GUIDE.md` out of sync. In addition, `ivv/` is not in `.gitignore` and is auto-tracked in `jj` working copy `@` with local `$HOME/...` paths inside `ivv/prompt_2026-12-25.md` and `ivv/2026-12-25/plan.md`.
- **Not verified:** Runtime execution of `octopai-node --version` / `octopai-cli --version` and container image builds were not executed in this documentation/hygiene audit (out of Area I static audit scope).

---

## Findings

### High

#### I-H1: `CHANGELOG.md [Unreleased]` and `[1.1.1]` `Not in This Release` contradict post-`1.1.1` commits on `main`
- **Status:** **Verified**
- **Evidence:** [CHANGELOG.md](../../../CHANGELOG.md#L16-L55), [CHANGELOG.md](../../../CHANGELOG.md#L102), [i-jj-all-revs.log](../logs/i-jj-all-revs.log), [i-jj-post111-commits.log](../logs/i-jj-post111-commits.log), [README.md](../../../README.md#L282)
- **Details:** Comparing `CHANGELOG.md` against `jj` commits after `v1.1.1` (`150b7078`) shows multiple merged changes on `main` missing from `CHANGELOG.md` `[Unreleased]`:
  1. `bc4d1ce8` (*"fix(auth): bind CSRF tokens to server-side sessions"*) implemented `sessions.csrf_hash` in `db.rs`, `routes_auth.rs`, and `state.rs`. `README.md:282` lists `session-bound CSRF tokens` under `Unreleased (on main)`, while `CHANGELOG.md [Unreleased]` omits it and `CHANGELOG.md:102` still states under `Not in This Release` that binding the CSRF token to the session was left for a later release (historically true at `v1.1.1`, not surfaced as resolved in `[Unreleased]`).
  2. `a959e58f` and `abb2005f` added `.github/workflows/ci.yml` (Rust Linux/Windows, web, docs site, hygiene checks), raised `terminationGracePeriodSeconds` / `TimeoutStopSec` to `75s`, set `octopai-tls` `defaultMode: 288`, and added `crates/octopai-crypto/tests/merkle_and_capabilities.rs`. `README.md:282` lists `CI on Linux and Windows`, while `CHANGELOG.md [Unreleased]` omits all of these.
  3. `21656f78` upgraded `fips204` (`0.4.6` -> `0.5.2`), `rusqlite` (`0.32.1` -> `0.44.0`, bundling SQLite `>= 3.54.0`), and removed `rustls-pemfile` (`2.2.0`) in favor of `rustls::pki_types::pem::PemObject`. None of this appears in `CHANGELOG.md [Unreleased]`.
  4. `c879bb6e` aligned non-Gemini model ID validation across `create_provider` and `set_arm_model`, tightened `RateLimiter` O(1) active-window eviction, and refreshed built-in Wasm modules on startup; `c879bb6e` modified `CHANGELOG.md` only minimally and left these items unrecorded in `[Unreleased]`.
- **Inferred:** Version files (`VERSION`, `Cargo.toml`, `web/package.json`) remain at `1.1.1` because `1.2.0` has not been cut yet; before cutting `1.2.0`, `[Unreleased]` must be reconciled with `jj log` since `150b7078` and all versioned files bumped in lockstep per `AGENTS.md`.

#### I-H2: `ivv/` is not gitignored and is auto-tracked in `jj` working copy `@` with local `$HOME/...` paths
- **Status:** **Verified**
- **Evidence:** [.gitignore](../../../.gitignore#L1-L38), `jj status` output, [i-hygiene-scan.log](../logs/i-hygiene-scan.log#L520-L574), [i-jj-diff-scan.log](../logs/i-jj-diff-scan.log)
- **Details:** `.gitignore` ignores `archive` only in `.containerignore`/`.dockerignore` (not `.gitignore`), and does not exclude `ivv/`. Because Jujutsu auto-tracks non-ignored files in `@` (`oxtqokts`), `ivv/prompt_2026-12-25.md`, `ivv/2026-12-25/plan.md`, and audit outputs/logs are currently staged in `@`. `ivv/prompt_2026-12-25.md` and `ivv/2026-12-25/plan.md` contain `$HOME/...` local paths, which would leak host paths into VCS history if `@` (`oxtqokts`) is committed directly to `main` without excluding or removing `ivv/`. Excluding `ivv/`, all 44 `jj` revisions have 0 secret/PII/local-path hits (`i-jj-diff-scan.log`).

---

### Medium

#### I-M1: Docs SPA `CONFIG_VARS` reports wrong `trust.rejected_delta` (`-0.05` vs `-0.02`) and omits `trust.free_rejections_per_day`
- **Status:** **Verified**
- **Evidence:** [docs/site/data.js](../../../docs/site/data.js#L740), [docs/site/data.js](../../../docs/site/data.js#L761), [crates/octopai-node/src/config.rs](../../../crates/octopai-node/src/config.rs#L154-L155), [config/local_mesh.toml](../../../config/local_mesh.toml#L76-L77), [config/production.toml](../../../config/production.toml#L83-L84), [docs/INSTALLATION.md](../../../docs/INSTALLATION.md#L262-L263)
- **Details:** Commit `1e8d6b53` changed the default `trust.rejected_delta` from `-0.05` to `-0.02` and added `trust.free_rejections_per_day = 3`. While `docs/site/data.js:740` (`OCTOPAI_TRUST_REJECTED_DELTA`) and `docs/site/data.js:741` (`OCTOPAI_TRUST_FREE_REJECTIONS_PER_DAY`) were updated, line `761` in `CONFIG_VARS` still reads `["trust.rejected_delta", "-0.05", "-0.05", ...]` and the TOML row for `trust.free_rejections_per_day` is missing.

#### I-M2: Stale "8-crate" and "74 API routes" counts across `SECURITY.md`, `docs/API_REFERENCE.md`, and `docs/site/index.html`
- **Status:** **Verified**
- **Evidence:** [SECURITY.md](../../../SECURITY.md#L8), [SECURITY.md](../../../SECURITY.md#L54), [docs/site/index.html](../../../docs/site/index.html#L97), [docs/site/index.html](../../../docs/site/index.html#L601), [docs/site/index.html](../../../docs/site/index.html#L833), [docs/API_REFERENCE.md](../../../docs/API_REFERENCE.md#L413), [crates/octopai-node/src/lib.rs](../../../crates/octopai-node/src/lib.rs#L30-L206), [docs/site/data.js](../../../docs/site/data.js#L466-L639)
- **Details:**
  - `SECURITY.md:8` says `across all 8 Rust crates` whereas `SECURITY.md:54`, `README.md:294`, `CONTRIBUTING.md:71`, and `docs/DEVELOPER_GUIDE.md:5` say `9` crates (including `octopai-link`).
  - `docs/site/index.html:601` says `8-Crate Workspace, MCP, A2A & Wasm Actors` and `docs/site/index.html:833` says `8 Rust Crates` on the Explorer tab, while `docs/site/data.js` `CRATES` (and the Explorer header tally rendered by `docs/site/app.js:1671`) reports `9 crates`.
  - `docs/site/index.html:97` (`Browse 74 API Routes ↓`) and `docs/API_REFERENCE.md:413` (`this convenience redirect is the 75th registered route and is not counted in the 74 API routes above`) are stale: `crates/octopai-node/src/lib.rs` registers **77** distinct `(METHOD, PATH)` API/protocol endpoints across 67 non-redirect `.route()` calls (plus `GET /docs` = 78 handlers total), and `docs/site/data.js` `ENDPOINTS` lists all **77** routes (`POST /api/v1/tasks`, `POST /api/v1/tasks/{id}/cancel`, and `GET /api/v1/links` brought the count from 74 to 77).

#### I-M3: Two `ENDPOINTS` entries in `docs/site/data.js` omit `codes` and `curl`, rendering empty/broken blocks in Docs SPA
- **Status:** **Verified**
- **Evidence:** [docs/site/data.js](../../../docs/site/data.js#L568-L569), [docs/site/app.js](../../../docs/site/app.js#L1703-L1706), [docs/site/app.js](../../../docs/site/app.js#L81-L89)
- **Details:** `POST /api/v1/tasks` (`docs/site/data.js:568`) and `POST /api/v1/tasks/{id}/cancel` (`docs/site/data.js:569`) omit `codes` and `curl` fields. In `docs/site/app.js:1703-1706`, `el("code", { text: e.codes })` skips `undefined`, leaving an empty `HTTP codes:` value, and `makeCodeBlock("curl", e.curl)` renders an empty `<pre><code>` block whose `Copy` button invokes `navigator.clipboard.writeText(undefined)`.

#### I-M4: `docs/DEVELOPER_GUIDE.md` contains stale test-matrix claim and omits `octopai-cli links` subcommands
- **Status:** **Verified**
- **Evidence:** [docs/DEVELOPER_GUIDE.md](../../../docs/DEVELOPER_GUIDE.md#L79-L92), [docs/DEVELOPER_GUIDE.md](../../../docs/DEVELOPER_GUIDE.md#L253), [crates/octopai-codec/src/lib.rs](../../../crates/octopai-codec/src/lib.rs#L1878), [crates/octopai-node/src/bin/octopai-cli.rs](../../../crates/octopai-node/src/bin/octopai-cli.rs#L78-L115), [CHANGELOG.md](../../../CHANGELOG.md#L98)
- **Details:**
  - `docs/DEVELOPER_GUIDE.md:253` still says `There are no fuzz or property-based tests yet.`, even though `v1.1.1` added seeded `xorshift64*` property tests in `crates/octopai-codec/src/lib.rs:1878` (noted in `CHANGELOG.md:98`).
  - `docs/DEVELOPER_GUIDE.md:79-92` documents 10 `octopai-cli` subcommands (`status` through `keygen-identity`) but omits `links` (`fleet-key`, `device-key`, `issue`) implemented in `octopai-cli.rs:78-115`.

#### I-M5: `OCTOPAI_LINKS_ENABLED` and `task_cancelled` / `too_many_streams` missing from reference tables
- **Status:** **Verified**
- **Evidence:** [crates/octopai-node/src/config.rs](../../../crates/octopai-node/src/config.rs), [.env.example](../../../.env.example#L76), [docs/INSTALLATION.md](../../../docs/INSTALLATION.md#L302-L347), [docs/site/data.js](../../../docs/site/data.js#L700-L767), [docs/site/data.js](../../../docs/site/data.js#L815-L830), [docs/API_REFERENCE.md](../../../docs/API_REFERENCE.md#L62), [crates/octopai-node/src/error.rs](../../../crates/octopai-node/src/error.rs#L66-L120)
- **Details:**
  - `OCTOPAI_LINKS_ENABLED` is implemented in `config.rs` and `.env.example:76` but missing from both `docs/INSTALLATION.md` env-var reference and `docs/site/data.js` `CONFIG_VARS`.
  - `docs/site/data.js` `ERROR_CODES` (`lines 815-830`) omits `task_cancelled` (`HTTP 409`) and `too_many_streams` (`HTTP 429`), both present in `error.rs` and `docs/API_REFERENCE.md`.

---

### Low

#### I-L1: `docs/RADIO_LINKS.md` header says `Version: Unreleased` while other docs with unreleased `[links]` edits say `Version: 1.1.1`
- **Status:** **Verified**
- **Evidence:** [docs/RADIO_LINKS.md](../../../docs/RADIO_LINKS.md#L3), [docs/API_REFERENCE.md](../../../docs/API_REFERENCE.md#L3), [docs/ARCHITECTURE.md](../../../docs/ARCHITECTURE.md#L3), [docs/PROTOCOLS.md](../../../docs/PROTOCOLS.md#L3), [SECURITY.md](../../../SECURITY.md#L3)
- **Details:** `docs/RADIO_LINKS.md:3` marks itself `Version: Unreleased`, whereas `API_REFERENCE.md`, `ARCHITECTURE.md`, `PROTOCOLS.md`, `SECURITY.md`, and `README.md` all document `[links]` / `octopai-link` (and background tasks / `[trust]`) under `Version: 1.1.1`. (`README.md:124` and `README.md:282` properly clarify that background tasks/cancel/daily spend limit/trust-from-reviews/CI are unreleased on `main`, though the `octopai-link` rows in `README.md:213-214` do not carry the same `(unreleased on main)` note.)

#### I-L2: Minor third-party tool link omissions in `CONTRIBUTING.md` and secondary Markdown docs
- **Status:** **Verified**
- **Evidence:** [CONTRIBUTING.md](../../../CONTRIBUTING.md#L20), [docs/INSTALLATION.md](../../../docs/INSTALLATION.md#L455), [i-copy-and-links.log](../logs/i-copy-and-links.log)
- **Details:** `README.md`, `CONTRIBUTING.md`, `docs/INSTALLATION.md`, `docs/DEVELOPER_GUIDE.md`, and `docs/site/index.html` link primary tools (`Podman`, `Podman Compose`, `Docker`, `Docker Compose`, `Rust`, `Node.js`, `npm`, `Git`, `Jujutsu`, `SQLite`, `Ollama`, `llama.cpp`, `BitNet.cpp`, `mistral.rs`, `vLLM`, `LM Studio`, `Qdrant`, `Zenoh`, `NATS`, `Apache Iggy`, `Substrate`, `Firecracker`, `wasmi`, `wat2wasm`, `cargo-llvm-cov`). Minor omissions: `CONTRIBUTING.md:20` mentions `curl` without a link (linked in `README.md` & `INSTALLATION.md`), and `crates/octopai-link` optional dependencies `btleplug`, `bluer`, and `serial2-tokio` have no repository/crate links in Markdown docs (`snow` is linked in `SECURITY.md:107`).

#### I-L3: Minor `CONTRIBUTING.md` command/file drift
- **Status:** **Verified**
- **Evidence:** [CONTRIBUTING.md](../../../CONTRIBUTING.md#L124), [CONTRIBUTING.md](../../../CONTRIBUTING.md#L127), [AGENTS.md](../../../AGENTS.md#L32)
- **Details:** `CONTRIBUTING.md:124` PR checklist writes `cargo test --workspace` without `--locked` (unlike line 58 and `AGENTS.md:32`), and `CONTRIBUTING.md:127` refers to `docs/site/index.html` for endpoint updates when endpoints actually live in `docs/site/data.js`.

#### I-L4: Untracked local `web/package-lock.json` contains internal proxy URL (`<internal-npm-proxy>`)
- **Status:** **Verified**
- **Evidence:** [i-tracked-files.log](../logs/i-tracked-files.log), [.gitignore](../../../.gitignore#L12), [.containerignore](../../../.containerignore#L14), [.dockerignore](../../../.dockerignore#L14), [.github/workflows/ci.yml](../../../.github/workflows/ci.yml#L117-L118), [i-stale-10x.log](../logs/i-stale-10x.log)
- **Details:** `web/package-lock.json` exists on disk locally and references `http://<internal-npm-proxy>/...`. It is **not** tracked in `jj`, is excluded in `.gitignore`, `.containerignore`, and `.dockerignore`, and CI fails if it is ever added (`test ! -e web/package-lock.json`). Keep it untracked or regenerate strictly against `https://registry.npmjs.org` per `AGENTS.md:27`.

---

## Version Consistency Matrix (`1.1.1`)

| File / Surface | Observed Value | Status | Verification |
|---|---|---|---|
| `VERSION` | `1.1.1` | Consistent | **Verified** (`VERSION:1`) |
| `Cargo.toml` (`[workspace.package]`) | `version = "1.1.1"`, `rust-version = "1.89"`, `license = "Apache-2.0"` | Consistent | **Verified** (`Cargo.toml:16-23`) |
| `Cargo.toml` (`[workspace.dependencies]`) | All 8 internal `octopai-*` deps = `"1.1.1"` | Consistent | **Verified** (`Cargo.toml:33-40`) |
| `crates/*/Cargo.toml` (all 9 crates) | `version.workspace = true`, `rust-version.workspace = true`, `license.workspace = true` | Consistent | **Verified** (`crates/*/Cargo.toml`) |
| `Cargo.lock` | All 9 `octopai-*` packages = `"1.1.1"` | Consistent | **Verified** (`Cargo.lock:1852-1993`) |
| `web/package.json` | `"version": "1.1.1"`, description `"OctopAI v1.1.1 ..."` | Consistent | **Verified** (`web/package.json:3,6`) |
| `Containerfile` | `octopai:1.1.1` comments, `rust:1.100.1-alpine3.24@...`, Rust `1.89+` comment | Consistent | **Verified** (`Containerfile:6,9,26-27`) |
| `compose.yaml` | `image: octopai:1.1.1` (`alpha` & `beta`) | Consistent | **Verified** (`compose.yaml:29,56`) |
| `deploy/kubernetes.yaml` | `app.kubernetes.io/version: "1.1.1"`, `image: octopai:1.1.1` | Consistent | **Verified** (`deploy/kubernetes.yaml:7,30-31`) |
| `deploy/octopai.service` | No hardcoded version (uses `production.toml`) | Consistent | **Verified** (`deploy/octopai.service:1-48`) |
| `Makefile` | `# OctopAI v1.1.1`, `VERSION := $(shell cat VERSION)`, `RUST_IMAGE` matches `Containerfile` | Consistent | **Verified** (`Makefile:1,4,7`) |
| `config/local_mesh.toml`, `config/production.toml`, `.env.example` | `# OctopAI v1.1.1` header | Consistent | **Verified** (line 1 of each) |
| `README.md` | `v1.1.1` badge/text/footer; `Unreleased (on main)` roadmap row | Consistent (with unreleased note) | **Verified** (`README.md:17,282,328`) |
| `CHANGELOG.md` | `Version: 1.1.1`; `[Unreleased]` + `[1.1.1]`..`[1.0.0]` | Stale `[Unreleased]` vs `jj log` (Finding I-H1) | **Verified** (`CHANGELOG.md:3,16-140`) |
| `CONTRIBUTING.md` | `Version: 1.1.1`, Rust `1.89+` | Consistent | **Verified** (`CONTRIBUTING.md:3,43`) |
| `SECURITY.md` | `Version: 1.1.1`, `1.1.x` supported; says `8 Rust crates` on line 8 | Stale crate count (Finding I-M2) | **Verified** (`SECURITY.md:3,8,17,54`) |
| `AGENTS.md` | No version string; SemVer lockstep rule matches files | Consistent | **Verified** (`AGENTS.md:25`) |
| `docs/{API_REFERENCE,ARCHITECTURE,DEVELOPER_GUIDE,ECONOMICS,INSTALLATION,PROTOCOLS,RESEARCH_2026,USER_GUIDE}.md` | `Version: 1.1.1` | Consistent | **Verified** (line 3 of each) |
| `docs/RADIO_LINKS.md` | `Version: Unreleased` | Differs from sibling docs (Finding I-L1) | **Verified** (`docs/RADIO_LINKS.md:3`) |
| `docs/site/index.html`, `app.js`, `data.js`, `styles.css` | `v1.1.1` headers/titles/labels; `74 API Routes`, `8-Crate`/`8 Rust Crates` | Stale counts & `rejected_delta` (Findings I-M1, I-M2) | **Verified** (`docs/site/*`) |
| `crates/octopai-fabric/src/lib.rs`, `octopai-node` | `OCTOPAI_VERSION = env!("CARGO_PKG_VERSION")`, test asserts `"1.1.1"` | Consistent | **Verified** (`crates/octopai-fabric/src/lib.rs:25,1926`) |
| `web/src/` (all 32 files) | `// OctopAI v1.1.1` header comments; `vite-security.test.ts` checks `semverGte(pkg.version, '1.1.1')` | Consistent | **Verified** (`i-code-versions.log`) |
| `assets/brand/site.webmanifest`, `web/public/site.webmanifest` | No version field (standard manifest), identical SHA-256 | Consistent | **Verified** |
| `assets/brand/svg/logo-wordmark-{dark,light}.svg` (+ synced copies) | `Cognitive Fabric · v1.1.1` | Consistent | **Verified** (line 154 of each) |

---

## Hygiene, License, Brand & Copy Quality Checks

1. **Secrets, PII, Hostnames, Registries, Local Paths:**
   - **Verified:** All 259 tracked files (`jj file list`) and all 44 `jj` revisions (excluding `ivv/`) contain 0 private keys, 0 API/cloud/GitHub tokens, 0 `.env` files (`.env.example` only), 0 non-public registry URLs (`Cargo.lock` uses `crates.io-index` only), 0 local `/Users/...` or `/home/...` paths, and 0 Google-internal hostnames (`.internal` hits in `crates/octopai-fabric/src/lib.rs:643,649,1735,1760` are SSRF blocklist rules and unit tests for `metadata.google.internal`).
   - **Verified:** Public maintainer attribution uses `Ash Mozano` (`ash@keyexchange.org`, `https://github.com/amozano`) and `Lars Mæhlum` (`https://github.com/maehluml`). In `jj` commit metadata, `<redacted-email>` / `32810362+amozano@users.noreply.github.com` and `<redacted-email>` / `420629+maehluml@users.noreply.github.com` appear as historical GitHub/author committers (`i-jj-all-revs.log`).
2. **License & Attribution:**
   - **Verified:** `LICENSE` contains the full Apache-2.0 text. `Cargo.toml`, all 9 `crates/*/Cargo.toml`, `web/package.json`, `Containerfile`, `README.md`, `AGENTS.md`, `SECURITY.md`, `CONTRIBUTING.md`, `docs/*.md`, `docs/site/*`, and `web/src/*` carry consistent `Apache-2.0` and author attribution.
3. **Brand Asset Parity (`make sync-brand`):**
   - **Verified:** All 37 files under `assets/brand/` match `web/public/brand/` and `docs/site/assets/brand/` by SHA-256 (`0` diffs). `web/public/favicon.ico` and `web/public/site.webmanifest` match `assets/brand/favicon.ico` and `assets/brand/site.webmanifest`.
4. **Plain Copy & UI Hygiene:**
   - **Verified:** Zero AI-slop hype words (`seamless`, `comprehensive`, `holistic`, `leverage`, `robust`, `cutting-edge`, etc.), zero leaked database/ticket internals (`sys_*`, `alm_*`, `DFR-*`, `b/*`), zero `innerHTML`/`dangerouslySetInnerHTML`/`eval()`, and zero auth tokens in `localStorage`/`sessionStorage` (`web/src/lib/theme.ts` and `docs/site/app.js` store UI theme only). `check_plain_copy.py` exited `0` (`12 file(s) scanned, 0 finding(s)`).
   - **Verified:** `docs/site/data.js:13-125` (`ARMS`) and `web/src/views/SettingsView.tsx:100,238` retain arm/custom-arm emoji fields (`🧠`..`🔥`, `'🐙'`), while `NAV_ITEMS` and Studio shell navigation have zero decorative emojis (enforced by `web/src/__tests__/vite-security.test.ts:52-74`).

---

## Files Reviewed

- **Root & Config:** `VERSION`, `Cargo.toml`, `Cargo.lock`, `Containerfile`, `compose.yaml`, `Makefile`, `LICENSE`, `README.md`, `CHANGELOG.md`, `CONTRIBUTING.md`, `SECURITY.md`, `AGENTS.md`, `.env.example`, `.gitignore`, `.containerignore`, `.dockerignore`, `.github/workflows/ci.yml`, `config/local_mesh.toml`, `config/production.toml`, `deploy/kubernetes.yaml`, `deploy/octopai.service`
- **Rust Workspace:** All 9 `crates/*/Cargo.toml`, `crates/octopai-node/src/lib.rs`, `crates/octopai-node/src/main.rs`, `crates/octopai-node/src/bin/octopai-cli.rs`, `crates/octopai-node/src/config.rs`, `crates/octopai-node/src/error.rs`, `crates/octopai-node/src/routes_auth.rs`, `crates/octopai-node/src/routes_protocols.rs`, `crates/octopai-node/src/state.rs`, `crates/octopai-fabric/src/lib.rs`, `crates/octopai-codec/src/lib.rs` (plus automated full-tree scan across all `crates/` source/tests)
- **Web Studio & Brand:** `web/package.json`, `web/index.html`, `web/src/App.tsx`, `web/src/views/SettingsView.tsx`, `web/src/__tests__/vite-security.test.ts` (plus automated scan across all 32 `web/src/` files and SHA-256 hash comparison across all 37 `assets/brand/`, `web/public/brand/`, and `docs/site/assets/brand/` files)
- **Documentation & Docs SPA:** `docs/API_REFERENCE.md`, `docs/ARCHITECTURE.md`, `docs/DEVELOPER_GUIDE.md`, `docs/ECONOMICS.md`, `docs/INSTALLATION.md`, `docs/PROTOCOLS.md`, `docs/RADIO_LINKS.md`, `docs/RESEARCH_2026.md`, `docs/USER_GUIDE.md`, `docs/site/index.html`, `docs/site/data.js`, `docs/site/app.js`, `docs/site/styles.css`
- **Archive & VCS:** `archive/*`, all 44 `jj` revisions via `jj log` / `jj show` / `jj diff`
