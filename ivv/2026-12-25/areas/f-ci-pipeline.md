# Area F IV&V Audit: CI Pipeline (`.github/workflows/ci.yml`)

**Target:** OctopAI `v1.1.1` (`<repo-root>`)
**Audit Date:** 2026-12-25
**Scope:** `.github/workflows/ci.yml` cross-referenced against `AGENTS.md`, `Cargo.toml`, `Cargo.lock`, `crates/octopai-bft/Cargo.toml`, `crates/octopai-link/Cargo.toml`, `crates/octopai-node/Cargo.toml`, `web/package.json`, `web/vite.config.ts`, `web/tsconfig.json`, `Containerfile`, `Makefile`, `.containerignore`, `.dockerignore`, `.gitignore`, `compose.yaml`, `deploy/kubernetes.yaml`, `CONTRIBUTING.md`, `SECURITY.md`, `CHANGELOG.md`, `README.md`, and `docs/site/`.

---

## Executive Summary & Verdict

- **Overall CI Hygiene & Core Checks:** **PASS WITH GAPS** (**Verified**). All core build, lint, test, and syntax checks defined in `.github/workflows/ci.yml` pass when reproduced locally inside isolated Podman containers (`localhost/octopai-link-dev:1` with Rust `1.100.1`, `docker.io/library/node:22.24.0-alpine3.24`, and `docker.io/library/rust:1.89-alpine3.22`), with one environment-specific difference: `test ! -e web/package-lock.json` exits `1` on the host working tree because an untracked, gitignored `web/package-lock.json` (pointing to an internal proxy `http://<internal-npm-proxy>/...`) exists on disk, whereas a clean checkout has no tracked `web/package-lock.json` (**Verified**).
- **Adverse Findings Disclosed Up Front:**
  1. **[HIGH] Vulnerability auditing is bypassed in CI and fails when run locally** (**Verified**): `.github/workflows/ci.yml:88` runs `npm install --no-audit --no-fund`, and CI runs neither `cargo audit` / `cargo deny` nor `npm audit`. Independent execution in Podman fails (`EXIT=1`) for both: `cargo audit` reports **1 vulnerability** (`curve25519-dalek` `4.1.3`, `RUSTSEC-2026-0620`) and **1 unmaintained warning** (`chrono` `0.4.46`, `RUSTSEC-2026-0543`); `npm audit` reports **10 vulnerabilities** (5 moderate, 3 high, 2 critical) across devDependencies (`tinypool`, `tar`, `parse5`/`jsdom`, `@vitest/mocker`, `glob`, `minimatch`).
  2. **[HIGH] Container builds, `musl` targets, compose, and Kubernetes manifests are unverified by CI** (**Verified**): CI never builds `Containerfile`, never targets `*-unknown-linux-musl` (`alpine3.24`), and never validates `compose.yaml` or `deploy/kubernetes.yaml`. `CHANGELOG.md:110` explicitly notes the full container image, Compose stack, and Kubernetes manifest have not been built or run.
  3. **[MEDIUM] Release version lockstep, coverage thresholds, MSRV (`1.89`), and `unsafe_code`/`build.rs` invariants have zero CI enforcement** (**Verified**): CI will pass despite version drift across `VERSION`/`Cargo.toml`/`web/package.json`/manifests/docs, arbitrary test coverage drops (`web/vite.config.ts:79-88` sets no `thresholds` and Rust runs no coverage tool), MSRV regressions against `rust-version = "1.89"` (`Cargo.toml:18`), or new `build.rs` / per-crate lint opt-outs.
  4. **[MEDIUM] `cargo test` emits an unpromoted Cargo manifest warning and `web` builds without a lockfile** (**Verified**): `cargo test --workspace --locked` warns `unused dependency serde_json` on `crates/octopai-bft/Cargo.toml:18` (used only in `#[cfg(test)]`), which `cargo clippy -- -D warnings` does not fail on; `web` installs unpinned transitive npm dependencies on every CI run because `web/package-lock.json` is banned (`ci.yml:117`).
  5. **[LOW] Platform & matrix asymmetries** (**Verified**): `windows-latest` skips `rustfmt`, `clippy`, and `cargo build --release --locked --bins` (`ci.yml:34,39,43,50`); `bluetooth` checks only `-p octopai-link --all-features` rather than `--workspace --all-features`; `hygiene` uses the runner's unpinned default `cargo` for a `version = 4` `Cargo.lock` (`ci.yml:121`); Node is pinned only to floating major `"22"` (`ci.yml:84`); and macOS (`darwin`) is untested.

---

## 1. Complete Inventory of `.github/workflows/ci.yml`

- **Workflow Metadata** (**Verified**, `ci.yml:1-17`):
  - `name`: `CI` (`ci.yml:1`).
  - `on`: `push` to `branches: [main]` and `pull_request` targeting `branches: [main]` (`ci.yml:3-7`). No `workflow_dispatch`, `schedule`, or tag trigger.
  - `permissions`: `contents: read` at workflow level (`ci.yml:9-10`).
  - `concurrency`: `group: ${{ github.workflow }}-${{ github.ref }}`, `cancel-in-progress: ${{ github.ref != 'refs/heads/main' }}` (`ci.yml:12-14`).
  - `env`: `CARGO_TERM_COLOR: always` (`ci.yml:16-17`).

| Job ID | Name | Runner / Matrix | Step # | Step / Action | Exact Command / Inputs | Condition | Source |
|---|---|---|---|---|---|---|---|
| `rust` | `Rust (${{ matrix.os }})` | `ubuntu-latest`, `windows-latest` (`fail-fast: false`) | 1 | `actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1` (`# v7.0.1`) | Default checkout | Always | `ci.yml:20-27` |
| `rust` | `Rust (${{ matrix.os }})` | `ubuntu-latest`, `windows-latest` | 2 | `dtolnay/rust-toolchain@d915a31d3cb64096b97269d1c7dd6373c82e7d31` (`# master`) | `toolchain: 1.100.1`; `components: 'rustfmt,clippy'` on Ubuntu, `''` on Windows | Always | `ci.yml:31-34` |
| `rust` | `Rust (${{ matrix.os }})` | `ubuntu-latest`, `windows-latest` | 3 | `Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0` (`# v2.9.3`) | Default inputs | Always | `ci.yml:36` |
| `rust` | `Rust (${{ matrix.os }})` | `ubuntu-latest` only | 4 | Check formatting | `cargo fmt --all -- --check` | `matrix.os == 'ubuntu-latest'` | `ci.yml:38-40` |
| `rust` | `Rust (${{ matrix.os }})` | `ubuntu-latest` only | 5 | Run Clippy | `cargo clippy --workspace --all-targets --locked -- -D warnings` | `matrix.os == 'ubuntu-latest'` | `ci.yml:42-44` |
| `rust` | `Rust (${{ matrix.os }})` | `ubuntu-latest`, `windows-latest` | 6 | Run workspace tests | `cargo test --workspace --locked` | Always | `ci.yml:46-47` |
| `rust` | `Rust (${{ matrix.os }})` | `ubuntu-latest` only | 7 | Build release binaries | `cargo build --release --locked --bins` | `matrix.os == 'ubuntu-latest'` | `ci.yml:49-51` |
| `bluetooth` | `Bluetooth driver compiles` | `ubuntu-latest` | 1 | `actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1` (`# v7.0.1`) | Default checkout | Always | `ci.yml:55-59` |
| `bluetooth` | `Bluetooth driver compiles` | `ubuntu-latest` | 2 | `dtolnay/rust-toolchain@d915a31d3cb64096b97269d1c7dd6373c82e7d31` (`# master`) | `toolchain: 1.100.1`; `components: clippy` | Always | `ci.yml:61-64` |
| `bluetooth` | `Bluetooth driver compiles` | `ubuntu-latest` | 3 | `Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0` (`# v2.9.3`) | Default inputs | Always | `ci.yml:66` |
| `bluetooth` | `Bluetooth driver compiles` | `ubuntu-latest` | 4 | Install D-Bus headers | `sudo apt-get update && sudo apt-get install -y --no-install-recommends libdbus-1-dev pkg-config` | Always | `ci.yml:68-69` |
| `bluetooth` | `Bluetooth driver compiles` | `ubuntu-latest` | 5 | Run Clippy and tests with the ble feature | `cargo clippy -p octopai-link --all-targets --all-features --locked -- -D warnings` and `cargo test -p octopai-link --all-features --locked` | Always | `ci.yml:71-74` |
| `web` | `Web and docs site` | `ubuntu-latest` | 1 | `actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1` (`# v7.0.1`) | Default checkout | Always | `ci.yml:76-80` |
| `web` | `Web and docs site` | `ubuntu-latest` | 2 | `actions/setup-node@8fccf151e3ba8038c300f83b40c8fd1e94f9c5ce` (`# v7.2.0`) | `node-version: "22"` | Always | `ci.yml:82-84` |
| `web` | `Web and docs site` | `ubuntu-latest` | 3 | Install web dependencies | `npm install --no-audit --no-fund` (`working-directory: web`) | Always | `ci.yml:86-88` |
| `web` | `Web and docs site` | `ubuntu-latest` | 4 | Typecheck | `npm run typecheck` (`working-directory: web`) | Always | `ci.yml:90-92` |
| `web` | `Web and docs site` | `ubuntu-latest` | 5 | Build | `npm run build` (`working-directory: web`) | Always | `ci.yml:94-96` |
| `web` | `Web and docs site` | `ubuntu-latest` | 6 | Run tests with coverage | `npx vitest run --coverage` (`working-directory: web`) | Always | `ci.yml:98-100` |
| `web` | `Web and docs site` | `ubuntu-latest` | 7 | Check docs site syntax | `node --check docs/site/data.js` and `node --check docs/site/app.js` | Always | `ci.yml:102-105` |
| `hygiene` | `Repository hygiene` | `ubuntu-latest` | 1 | `actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1` (`# v7.0.1`) | Default checkout | Always | `ci.yml:107-111` |
| `hygiene` | `Repository hygiene` | `ubuntu-latest` | 2 | Check container ignore parity | `diff -u .containerignore .dockerignore` | Always | `ci.yml:113-114` |
| `hygiene` | `Repository hygiene` | `ubuntu-latest` | 3 | Check web/package-lock.json is not tracked | `test ! -e web/package-lock.json` | Always | `ci.yml:116-117` |
| `hygiene` | `Repository hygiene` | `ubuntu-latest` | 4 | Check Cargo.lock matches manifests | `cargo metadata --locked --format-version 1 > /dev/null` | Always | `ci.yml:119-121` |

---

## 2. Parity Comparison: CI vs `AGENTS.md` and `Makefile`

### 2.1 Pre-Push Commands in `AGENTS.md`

| `AGENTS.md` Pre-Push Command | `Makefile` Equivalent | CI Status | Exact Location & Notes |
|---|---|---|---|
| `cargo fmt --all -- --check` | `make lint` (`Makefile:49`) | **Enforced** (Ubuntu) | `ci.yml:40`. **Verified**. |
| `cargo clippy --workspace --all-targets -- -D warnings` | `make lint` (`Makefile:50`, adds `--locked`) | **Enforced** (Ubuntu, stricter with `--locked`) | `ci.yml:44` (`cargo clippy --workspace --all-targets --locked -- -D warnings`). **Verified**. |
| `cargo test --workspace --locked` | `make test-rust` (`Makefile:38`) | **Enforced** (Ubuntu & Windows) | `ci.yml:47`. **Verified**. |
| `cd web && npm run typecheck && npm run build && npx vitest run --coverage` | `make lint` (`typecheck`), `make build-web` (`build`), `make test-web` (`vitest --coverage`) | **Enforced** (Ubuntu) | `ci.yml:90-100`. Note `web/package.json:14` `build` runs `tsc --noEmit && vite build`, repeating `typecheck`. **Verified**. |
| `node --check docs/site/data.js && node --check docs/site/app.js` | `make lint` (`Makefile:52`) | **Enforced** (Ubuntu) | `ci.yml:103-105`. **Verified**. |

### 2.2 `AGENTS.md` & Release-Quality Requirements NOT Enforced by CI

| Requirement | Policy / Release Source | Gap in `.github/workflows/ci.yml` | Verification Status |
|---|---|---|---|
| SemVer 2.0.0 lockstep across `VERSION`, `Cargo.toml`, `web/package.json`, `Containerfile`, `compose.yaml`, `deploy/kubernetes.yaml`, `Makefile`, `README.md`, `CHANGELOG.md`, `docs/`, `docs/site/` | `AGENTS.md:23` | No version consistency check in CI. (Manual scan in `logs/f-docs-and-versions.log` shows `1.1.1` aligned across `VERSION`, `Cargo.toml`, `web/package.json`, `Containerfile`, `compose.yaml`, `deploy/kubernetes.yaml`, `Makefile`, `README.md`, `CHANGELOG.md`, and `docs/`/`docs/site/`.) | **Verified** |
| `unsafe_code = "forbid"` in all crates and zero `build.rs` scripts | `AGENTS.md:24`, `Cargo.toml:26` | No CI check verifies every crate inherits `[lints] workspace = true` or blocks adding a `build.rs` file. (Manual check confirmed 0 `build.rs` files currently exist across `crates/`.) | **Verified** |
| `npm audit` / Rust advisory checks | `CONTRIBUTING.md:72` | CI runs `npm install --no-audit --no-fund` (`ci.yml:88`) and omits `cargo audit` / `cargo deny` / `npm audit`. Local checks fail with 1 Rust advisory (`RUSTSEC-2026-0620`) and 10 npm advisories. | **Verified** |
| Container build & `musl` target (`Containerfile`, `make image`, `make test-rust-podman`) | `AGENTS.md:14-18`, `Containerfile`, `Makefile:40-43,57-61` | CI never runs `podman build` / `docker build`, never tests `*-unknown-linux-musl` (`alpine3.24`), and never validates `compose.yaml` or `deploy/kubernetes.yaml`. | **Verified** |
| Public-registry-only `web/package-lock.json` exception | `AGENTS.md:25` | `ci.yml:117` enforces `test ! -e web/package-lock.json`, banning all lockfiles rather than checking registry URLs; also fails if run on a local working tree containing a gitignored lockfile. | **Verified** |
| Coverage regression gate (Rust & Web) | Release quality | `web/vite.config.ts:79-88` configures V8 coverage reporting with zero `thresholds`; Rust runs no `cargo-llvm-cov` or coverage tool. | **Verified** |
| MSRV compatibility (`rust-version = "1.89"`) | `Cargo.toml:18`, `CONTRIBUTING.md:45` | CI only tests Rust `1.100.1`. (Local `docker.io/library/rust:1.89-alpine3.22` check passes `cargo check --workspace --locked`.) | **Verified** |
| `cargo doc` / Rustdoc link integrity & Cargo manifest warnings | Release quality | CI runs no `cargo doc --no-deps`; `cargo test` warning `unused dependency serde_json` (`crates/octopai-bft/Cargo.toml:18`) does not fail CI. | **Verified** |
| Workspace-wide `--all-features` & Windows `clippy`/`fmt`/release build | Release quality | `ci.yml:34,39,43,50` restricts `rustfmt`, `clippy`, and `build --release` to `ubuntu-latest`; `ci.yml:73-74` restricts `--all-features` to `-p octopai-link`. | **Verified** |
| Brand asset sync (`make sync-brand`) & Docs SPA runtime tests | `Makefile:70-76` | CI checks only JS syntax (`node --check`) on `data.js` and `app.js`, not asset parity or runtime behavior. | **Verified** |

---

## 3. Regression Sensitivity Matrix

| Scenario | Would CI Fail? | Exact `ci.yml:line` (or Absence) | Nuances / Blind Spots Verified |
|---|---|---|---|
| **(a) Clippy warning** | **Yes** (partial) | `ci.yml:42-44` (`cargo clippy --workspace --all-targets --locked -- -D warnings`); `ci.yml:73` (`cargo clippy -p octopai-link --all-targets --all-features --locked -- -D warnings`) | **Verified:** Default-feature workspace code on Ubuntu and `octopai-link --all-features` fail. **Blind spots:** Windows-only `#[cfg(windows)]` code (`if: matrix.os == 'ubuntu-latest'` at `ci.yml:43`; currently 0 `cfg.*windows` blocks exist in `crates/`), optional features on non-`octopai-link` crates (`ci.yml:73`), and Cargo manifest warnings such as `unused_dependencies` (`crates/octopai-bft/Cargo.toml:18` warns in `f-test.log` while `f-clippy.log` exits `0`). |
| **(b) Formatting change** | **Yes** | `ci.yml:38-40` (`cargo fmt --all -- --check`) | **Verified:** `--all` checks every crate in the workspace regardless of platform (`if: matrix.os == 'ubuntu-latest'` avoids duplicate runs, not missed files). Note: `web/` and `docs/site/` have no formatter check in CI. |
| **(c) Failing test (unit/integration/web)** | **Yes** | `ci.yml:46-47` (`cargo test --workspace --locked`), `ci.yml:74` (`cargo test -p octopai-link --all-features --locked`), `ci.yml:98-100` (`npx vitest run --coverage`) | **Verified:** Fails on any non-ignored Rust unit/integration/doc test on Ubuntu or Windows, BLE compilation tests, or Vitest suite failure. **Blind spots:** `#[ignore]` tests (1 ignored in `octopai-link`: `engine::tests::how_slow_a_link_can_be`), live Bluetooth/radio hardware tests (comment at `ci.yml:53-54`), and `docs/site/` runtime tests. |
| **(d) Coverage drop** | **No** | Absence in `ci.yml` and `web/vite.config.ts:79-88` | **Verified:** `npx vitest run --coverage` (`ci.yml:100`) prints the V8 coverage table (`98.4%` stmts/lines currently) with no `coverage.thresholds` configured in `web/vite.config.ts:79-88`. Rust has no `cargo-llvm-cov` or coverage step in `ci.yml`. |
| **(e) Version mismatch** | **No** | Absence in `ci.yml` | **Verified:** No step compares `VERSION` against `Cargo.toml`, `web/package.json`, `Containerfile`, `compose.yaml`, `deploy/kubernetes.yaml`, `Makefile`, `README.md`, `CHANGELOG.md`, or `docs/site/data.js`. |
| **(f) Vulnerable dependency** | **No** | Absence in `ci.yml`; suppressed at `ci.yml:88` (`npm install --no-audit --no-fund`) | **Verified:** Neither `cargo audit` / `cargo deny` nor `npm audit` is executed. Local diagnostic run (`logs/f-extra-audits.log`) exits `1` on both (`RUSTSEC-2026-0620` in `curve25519-dalek 4.1.3`, plus 10 npm advisories including 2 critical in `tinypool` and 3 high in `parse5`/`tar`). |
| **(g) Broken container build** | **No** | Absence in `ci.yml` | **Verified:** Only `diff -u .containerignore .dockerignore` runs (`ci.yml:114`). `Containerfile` (3-stage `node:22.24.0-alpine3.24` -> `rust:1.100.1-alpine3.24` -> `alpine:3.24.4`), `compose.yaml`, and `deploy/kubernetes.yaml` are never built or validated by CI. |

---

## 4. Supply Chain & GitHub Actions Security Audit

| Control | Status | Details & Evidence | Verification |
|---|---|---|---|
| **Full 40-char commit SHA pinning** | **PASS** | All 8 `uses:` entries across 4 unique actions use full 40-char hex SHAs: <br>• `actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1` (`# v7.0.1`) — matches tag `refs/tags/v7.0.1` (`2026-07-17T18:45:11Z`).<br>• `dtolnay/rust-toolchain@d915a31d3cb64096b97269d1c7dd6373c82e7d31` (`# master`) — matches commit `Add 1.100.1 patch release` (`2026-12-10T02:04:27Z`); comment at `ci.yml:29` explains why `master` is pinned instead of mutable toolchain branches.<br>• `Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0` (`# v2.9.3`) — matches annotated tag `refs/tags/v2.9.3` target (`2026-10-20T13:45:46Z`).<br>• `actions/setup-node@8fccf151e3ba8038c300f83b40c8fd1e94f9c5ce` (`# v7.2.0`) — matches tag `refs/tags/v7.2.0` (`2026-12-02T02:44:01Z`). | **Verified** (`logs/f-actions-sha.log`) |
| **Least-privilege `permissions`** | **PASS** | Workflow-level `permissions: contents: read` (`ci.yml:9-10`) applies to all 4 jobs; no job elevates permissions. | **Verified** |
| **Safe triggers (`pull_request_target` / `workflow_run`)** | **PASS** | Triggers are `push` (`main`) and `pull_request` (`main`) only (`ci.yml:3-7`). No `pull_request_target` or `workflow_run`. | **Verified** |
| **Untrusted `${{ github.event.* }}` interpolation** | **PASS** | Zero `${{ github.event.* }}` expressions appear anywhere in `ci.yml`. Only `${{ github.workflow }}`, `${{ github.ref }}` (in `concurrency`), and `${{ matrix.os }}` are used. | **Verified** |
| **Secrets scoping** | **PASS** | Zero `${{ secrets.* }}` references exist in `ci.yml`. | **Verified** |
| **Cache poisoning & dependency lockfile integrity** | **PASS (Cache) / MEDIUM (npm)** | `Swatinem/rust-cache` (`ci.yml:36,66`) inherits GitHub Actions branch-scoped cache isolation (PR runs cannot write to `main`'s cache scope). **Inferred** based on standard GitHub Actions cache scoping (live GitHub runner behavior not directly observed).<br>`web` runs `npm install --no-audit --no-fund` without a lockfile (`ci.yml:88,117`). While `web/package.json` pins exact direct dependency versions, transitive npm packages resolve dynamically on every CI run without checksum pinning (`npm ci`). | **Inferred** (GitHub cache scoping) / **Verified** (no `package-lock.json` or `npm ci`) |

---

## 5. Toolchain Parity

| Toolchain / Target | `.github/workflows/ci.yml` | `Cargo.toml` / `web/package.json` | `Containerfile` / `Makefile` | Docs (`CONTRIBUTING.md`, `docs/`) | Parity Verdict |
|---|---|---|---|---|---|
| **Rust version** | `1.100.1` (`ci.yml:33,63`); `hygiene` uses runner default `cargo` (`ci.yml:121`) for `Cargo.lock` `version = 4` | `rust-version = "1.89"` (`Cargo.toml:18`) | `rust:1.100.1-alpine3.24` (`Containerfile:26`, `Makefile:7`) | `1.89+` (`CONTRIBUTING.md:45`, `docs/INSTALLATION.md:29`) | **Partial parity** (**Verified**): CI `1.100.1` matches `Containerfile`/`Makefile`, but `1.89` MSRV is untested in CI and `hygiene` does not pin Rust `1.100.1`. |
| **Rust targets & components** | `ubuntu-latest` (`glibc`, `rustfmt,clippy`, release bins); `windows-latest` (`msvc`, omits `rustfmt,clippy` and release build); `bluetooth` (`-p octopai-link --all-features`) | `octopai-node` uses `octopai-link` with `serial-port` (`crates/octopai-node/Cargo.toml:36`) | `musl` target (`alpine3.24`) | `make test-rust-podman` uses `alpine3.24` (`musl`) | **Gap** (**Verified**): Windows skips `clippy`/`fmt`/release build; `musl` and `darwin` are untested in CI. |
| **Node.js version** | `"22"` floating major (`ci.yml:84`) | No `"engines"` field in `web/package.json` | `node:22.24.0-alpine3.24` pinned by digest (`Containerfile:18`) | `20.19+ or 22.12+` (`CONTRIBUTING.md:46`, `docs/site/data.js:204`) | **Minor drift** (**Verified**): CI uses floating `"22"` vs pinned `22.24.0` in `Containerfile`; `web/package.json` declares no `engines`; host runs `v26.15.1`. |

---

## 6. Local CI Reproduction in Podman & Host Diagnostics

All Rust steps ran inside `localhost/octopai-link-dev:1` (`rustc 1.100.1 (20ddd0171 2026-11-25)`, `cargo 1.100.1 (3acc79c0c 2026-11-05)`, `dbus-1 1.16.6`) with `<repo-root>` mounted read-only (`/workspace:ro`) and `CARGO_TARGET_DIR=/tmp/ivv-target-f` (host `target/` untouched). Web steps ran inside `docker.io/library/node:22.24.0-alpine3.24@sha256:c61d3350ca158f233d0089b94230c2225bbad04cf25d7c7b9f7dd1a113ff8a75` (`node v22.24.0`, `npm 10.9.9`) on an isolated `/tmp/ivv-web-f` copy excluding host `node_modules/`, `dist/`, `coverage/`, and `package-lock.json` (with `--dns 1.1.1.1` because default Podman Alpine musl DNS returned `EAI_AGAIN` for `registry.npmjs.org`).

| Log File | Reproduced Command / Check | Result & Counts | Exit Code | Status |
|---|---|---|---|---|
| `ivv/2026-12-25/logs/f-fmt.log` | `cargo fmt --all -- --check` (`octopai-link-dev:1`) | Clean formatting across workspace | `EXIT=0` | **Verified** |
| `ivv/2026-12-25/logs/f-clippy.log` | `cargo clippy --workspace --all-targets --locked -- -D warnings` (`octopai-link-dev:1`) | Clean dev-target lint check (42.00s) | `EXIT=0` | **Verified** |
| `ivv/2026-12-25/logs/f-test.log` | `cargo test --workspace --locked` (`octopai-link-dev:1`) | 33 suites: **310 passed, 0 failed, 1 ignored** (`how_slow_a_link_can_be`). Emits 1 Cargo manifest warning: `unused dependency serde_json` (`crates/octopai-bft/Cargo.toml:18`). | `EXIT=0` | **Verified** |
| `ivv/2026-12-25/logs/f-build-release.log` | `cargo build --release --locked --bins` (`octopai-link-dev:1`) | Compiled `octopai-node` and `octopai-cli` (`release` profile, 8m 21s) | `EXIT=0` | **Verified** |
| `ivv/2026-12-25/logs/f-bluetooth.log` | `cargo clippy -p octopai-link --all-targets --all-features --locked -- -D warnings` & `cargo test -p octopai-link --all-features --locked` (`octopai-link-dev:1`) | Clippy clean; 4 suites: **104 passed, 0 failed, 1 ignored** (`how_slow_a_link_can_be`) | `EXIT=0` | **Verified** |
| `ivv/2026-12-25/logs/f-web.log` | `npm install --no-audit --no-fund`, `npm run typecheck`, `npm run build`, `npx vitest run --coverage`, `node --check docs/site/data.js`, `node --check docs/site/app.js` (`node:22.24.0-alpine3.24`) | 231 packages installed; `tsc` + Vite build (`1668 modules`, 3.38s); Vitest **12 files, 101 passed** (`98.4%` stmts/lines, `88.36%` branch, `85.46%` funcs); Docs JS syntax clean | `EXIT=0` (all 6) | **Verified** |
| `ivv/2026-12-25/logs/f-hygiene.log` | `diff -u .containerignore .dockerignore`; `test ! -e web/package-lock.json`; `jj file list web/package-lock.json`; `cargo metadata --locked --format-version 1 > /dev/null` | `.containerignore` == `.dockerignore` (`EXIT=0`); `cargo metadata --locked` (`EXIT=0`); `web/package-lock.json` is untracked in `jj`, **present on host** (`.gitignore:11`), so `test ! -e` fails locally (`EXIT=1`) while passing on clean checkout | `EXIT=0` / `1` (host lockfile) | **Verified** |
| `ivv/2026-12-25/logs/f-actions-sha.log` | GitHub API lookup for all 4 `uses:` action SHAs & tags | All 4 SHAs exist and match commented tags / `master` commit | `EXIT=0` | **Verified** |
| `ivv/2026-12-25/logs/f-docs-and-versions.log` | Version parity scan & host `node --check docs/site/{data,app}.js` | `1.1.1` aligned across `VERSION`, manifests, docs, and `docs/site/` | `EXIT=0` | **Verified** |
| `ivv/2026-12-25/logs/f-extra-audits.log` | Diagnostic `cargo audit`, `npm audit`, and host `web/package-lock.json` URL inspection (not in CI) | `cargo audit`: `RUSTSEC-2026-0620` (`curve25519-dalek 4.1.3`) + `RUSTSEC-2026-0543` (`chrono 0.4.46`); `npm audit`: 10 vulnerabilities (5 mod, 3 high, 2 crit); host lockfile uses `http://<internal-npm-proxy>/...` | `CARGO_AUDIT_EXIT=1`, `NPM_AUDIT_EXIT=1` | **Verified** |
| `ivv/2026-12-25/logs/f-msrv-and-allfeatures.log` | `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` (`octopai-link-dev:1`); initial `rust:1.89-alpine3.22` without `musl-dev` | Workspace `--all-features` clippy passes; `rust:1.89-alpine3.22` without `musl-dev` failed linking `crti.o` (`EXIT=101`) | `CLIPPY=0`, `MSRV_NO_MUSL=101` | **Verified** |
| `ivv/2026-12-25/logs/f-msrv-189.log` | `cargo check --workspace --locked` in `docker.io/library/rust:1.89-alpine3.22` (`rustc 1.89.0`) with `musl-dev` | Workspace compiles against declared MSRV `1.89` on `musl` | `EXIT=0` | **Verified** |

**Not verified items (with reason):**
- Live GitHub Actions runner execution on `windows-latest` (`x86_64-pc-windows-msvc`) and `ubuntu-latest` (`x86_64-unknown-linux-gnu`) — **Not verified** (local audit ran in `aarch64` Linux containers on macOS; no live GitHub Actions workflow run was triggered).
- Live Bluetooth adapter tests (`crates/octopai-link`) — **Not verified** (no physical BLE adapter attached in containers or CI).
- Full `Containerfile` image build (`podman build --format docker -t octopai:1.1.1 -f Containerfile .`) — **Not verified** (out of Area F CI-reproduction scope; Stage 1 `web` and Stage 2 `release` commands were verified separately).

---

## 7. Files Reviewed

- `<repo-root>/.github/workflows/ci.yml`
- `<repo-root>/AGENTS.md`
- `<repo-root>/Cargo.toml`
- `<repo-root>/Cargo.lock`
- `<repo-root>/crates/octopai-bft/Cargo.toml`
- `<repo-root>/crates/octopai-link/Cargo.toml`
- `<repo-root>/crates/octopai-node/Cargo.toml`
- `<repo-root>/web/package.json`
- `<repo-root>/web/vite.config.ts`
- `<repo-root>/web/tsconfig.json`
- `<repo-root>/Containerfile`
- `<repo-root>/Makefile`
- `<repo-root>/.containerignore`
- `<repo-root>/.dockerignore`
- `<repo-root>/.gitignore`
- `<repo-root>/VERSION`
- `<repo-root>/compose.yaml`
- `<repo-root>/deploy/kubernetes.yaml`
- `<repo-root>/deploy/octopai.service`
- `<repo-root>/CONTRIBUTING.md`
- `<repo-root>/SECURITY.md`
- `<repo-root>/CHANGELOG.md`
- `<repo-root>/README.md`
- `<repo-root>/docs/site/data.js`
