# Area G IV&V Audit — Build, Containers & Release (`OctopAI v1.1.1`)

- **Audit Date:** 2026-12-25
- **Scope:** [Makefile](../../../Makefile), [Containerfile](../../../Containerfile), [.containerignore](../../../.containerignore), [.dockerignore](../../../.dockerignore), [compose.yaml](../../../compose.yaml), [Cargo.toml](../../../Cargo.toml), [Cargo.lock](../../../Cargo.lock), [web/package.json](../../../web/package.json) (plus supporting checks against [VERSION](../../../VERSION), [.gitignore](../../../.gitignore), [config/production.toml](../../../config/production.toml), [crates/octopai-node/src/config.rs](../../../crates/octopai-node/src/config.rs), and [deploy/kubernetes.yaml](../../../deploy/kubernetes.yaml)).
- **Evidence Standard:** Every statement is tagged **Verified** (directly observed in files or saved logs), **Inferred** (derived from inspected source/manifests without direct execution), or **Not verified** (with explicit reason).

---

## Executive Summary

- **Adverse Findings First (Control 2 Disclosure):**
  1. **`cargo audit` / `cargo deny` FAILED (`EXIT=1`):** **Verified** `curve25519-dalek 4.1.3` (`RUSTSEC-2026-0620`, *Scalar Multiplication Arithmetic Bug in AVX-512 Backend*, fix `>=5.1.0`, pulled via `ed25519-dalek 2.2.0`) and `chrono 0.4.46` (`RUSTSEC-2026-0543`, *unmaintained*) in `Cargo.lock` ([g-cargo-audit.log](../logs/g-cargo-audit.log), [g-cargo-deny.log](../logs/g-cargo-deny.log)). Note: `RUSTSEC-2026-0620` on `4.0.0–4.1.3` requires a nightly compiler plus AVX-512 CPU runtime selection, so stable Rust `1.100.1` builds are not exposed at runtime.
  2. **`make image` Hung Under Default Podman DNS (`EXIT=124`):** **Verified** `make image` stalled >6 minutes in `Containerfile` Stage 1 (`RUN npm install --no-audit --no-fund`) because musl `getaddrinfo(AF_UNSPEC)` in `node:22.24.0-alpine3.24` failed `registry.npmjs.org` lookups with `EAI_AGAIN` against Podman's `169.254.1.1` DNS ([g-make-image.log](../logs/g-make-image.log), [g-make-image-npm-debug.log](../logs/g-make-image-npm-debug.log)). Building with `podman build --dns 8.8.8.8 --format docker -t octopai:1.1.1 -f Containerfile .` succeeded cleanly in 11m38s (`EXIT=0`, [g-podman-build-dns.log](../logs/g-podman-build-dns.log)).
  3. **`make compose-up` / `make compose-down` Failed (`EXIT=2`):** **Verified** `podman compose` failed on this macOS host with `Error: looking up compose provider failed` (neither `podman-compose` nor `docker-compose` is installed), and `compose.yaml` binds `127.0.0.1:8080`, which was already held by unrelated host container `hive-ground` ([g-compose.log](../logs/g-compose.log), [g-preflight.log](../logs/g-preflight.log)).
  4. **`npm audit` Failed on Default Corporate Proxy (`EXIT=1`) & Dev Advisories on Public Registry (`EXIT=1`):** **Verified** default `npm audit` returned HTTP `404` from `<internal-npm-proxy>` ([g-npm-audit.log](../logs/g-npm-audit.log)); against `--registry=https://registry.npmjs.org`, full `npm audit` reported 16 vulnerabilities (1 low, 6 moderate, 7 high, 2 critical) across build/test `devDependencies` ([g-npm-audit-public.log](../logs/g-npm-audit-public.log)), while `npm audit --omit=dev` reported **0 vulnerabilities** (`EXIT=0`, [g-npm-audit-prod.log](../logs/g-npm-audit-prod.log)).
- **Core Release & Runtime Verification (Passing):**
  - **Runtime Image (`octopai:1.1.1`):** **Verified** `36.5 MB` (`36,530,461` bytes), non-root `octopai:octopai` (`10001:10001`), static musl binaries (`octopai-node` `12,286,816` B, `octopai-cli` `4,141,496` B, both reporting `1.1.1`), `HEALTHCHECK` metadata preserved, and fail-closed `OCTOPAI_MASTER_KEY` enforcement in production mode ([g-image-inspect.log](../logs/g-image-inspect.log), [g-image-fs.log](../logs/g-image-fs.log), [g-prod-failclosed.log](../logs/g-prod-failclosed.log)).
  - **Isolated Two-Node Mesh:** **Verified** `octopai-alpha` (`127.0.0.1:18080`) and `octopai-beta` (`127.0.0.1:18081`) ran cleanly with `--read-only`, `--cap-drop ALL`, `--security-opt no-new-privileges:true`, passed `podman healthcheck run` (`healthy`), passed `/healthz` and `/readyz`, and completed admin setup + peer registration + live peer probe from `alpha` to `http://octopai-beta:8080` (`0.87 ms`, `status: online`, [g-two-node.log](../logs/g-two-node.log)).
  - **Clean-Checkout `--locked` Reproducibility:** **Verified** `cargo build --release --locked --bins` inside a fresh `rust:1.100.1-alpine3.24` container from `jj`-tracked files only (no `web/node_modules`, `web/dist`, or `target/`) produced binaries with **bit-for-bit identical SHA-256 hashes** to the `Containerfile` runtime image (`b90f7c9f...` for `octopai-node`, `ca71fdda...` for `octopai-cli`, [g-clean-build.log](../logs/g-clean-build.log), [g-image-bin-sha256.log](../logs/g-image-bin-sha256.log)).
  - **License Compatibility:** **Verified** zero GPL/AGPL-only or proprietary licenses across all 343 default Cargo packages, 392 all-features Cargo packages, and 224 installed web npm packages ([g-cargo-licenses.log](../logs/g-cargo-licenses.log), [g-cargo-licenses-all.log](../logs/g-cargo-licenses-all.log), [g-web-licenses.log](../logs/g-web-licenses.log)).

---

## Findings

| ID | Severity | Area | Summary | Location |
|---|---|---|---|---|
| G-01 | High | Rust Dependencies | `Cargo.lock` pins `curve25519-dalek 4.1.3` (`RUSTSEC-2026-0620`, AVX-512 scalar mul bug, fix `>=5.1.0`) and `chrono 0.4.46` (`RUSTSEC-2026-0543`, unmaintained) | [Cargo.lock](../../../Cargo.lock#L52), [Cargo.lock](../../../Cargo.lock#L35), [Cargo.toml](../../../Cargo.toml#L49-L53) |
| G-02 | Medium | Container Build / Web | `make image` fails/hangs on Podman `gvproxy` DNS (`EAI_AGAIN` in Alpine `node:22.24.0-alpine3.24` during `npm install`); no `web/package-lock.json` pins transitive npm packages in image builds | [Containerfile](../../../Containerfile#L18-L24), [Makefile](../../../Makefile#L65-L69), [.containerignore](../../../.containerignore#L15) |
| G-03 | Medium | Compose / Host Ops | `make compose-up` / `compose-down` fail without external `podman-compose` / `docker-compose`; `compose.yaml` hardcodes host port `8080` and omits `build:` / `depends_on:` on `octopai-beta` | [compose.yaml](../../../compose.yaml#L25-L77), [Makefile](../../../Makefile#L71-L77) |
| G-04 | Medium | Container Runtime Config | `Containerfile` copies `config/production.toml` to `/etc/octopai/production.toml` and sets `OCTOPAI_ENV=production`, but `ENTRYPOINT` does not pass `--config` or set `OCTOPAI_CONFIG`, so direct `podman run` falls back to `AppConfig::default()` | [Containerfile](../../../Containerfile#L48-L65), [config.rs](../../../crates/octopai-node/src/config.rs#L514-L523) |
| G-05 | Low | Ignore Files | `.containerignore` and `.dockerignore` match each other (`EXIT=0`) and exclude secrets/build artifacts, but do not exclude `ivv/`, `deploy/`, `img/`, or non-site `docs/` from the build context | [.containerignore](../../../.containerignore#L1-L42), [.dockerignore](../../../.dockerignore#L1-L42) |
| G-06 | Low | Makefile | `help` omits 3 `.PHONY` targets (`help`, `test-rust`, `test-web`); `build-rust`, `lint`, and `fmt` lack Podman variants for Santa-restricted macOS hosts; `build-web` skips `npm install` whenever `web/node_modules` exists | [Makefile](../../../Makefile#L8-L55) |
| G-07 | Low | Compose Adapters | `qdrant` and `ollama` adapter services omit `cap_drop: [ALL]` and `read_only: true`, and `ollama` stores data in `/root/.ollama` (root user) | [compose.yaml](../../../compose.yaml#L79-L100) |
| G-08 | Low | Web Audit Ergonomics | Default `npm audit` fails (`404`) against corporate `<internal-npm-proxy>`; 16 `devDependencies` advisories exist on public npm (0 runtime advisories) | [web/package.json](../../../web/package.json#L19-L39) |

### Detailed Finding Notes

#### G-01 (High) — RustSec Vulnerability & Unmaintained Crate in `Cargo.lock`
- **Verified:** Running `cargo audit` and `cargo deny check advisories licenses sources` inside `rust:1.100.1-alpine3.24` exited `1` ([g-cargo-audit.log](../logs/g-cargo-audit.log), [g-cargo-deny.log](../logs/g-cargo-deny.log)):
  - `RUSTSEC-2026-0620`: `curve25519-dalek 4.1.3` (pulled by `ed25519-dalek 2.2.0` -> `octopai-crypto 1.1.1`) — *Scalar Multiplication Arithmetic Bug in AVX-512 Backend*, solution: upgrade to `>=5.1.0` (`curve25519-dalek 5.1.0` is already present in `Cargo.lock` as a duplicate alongside `4.1.3`). For `4.0.0–4.1.3`, the advisory states the bug triggers only when compiled on nightly with runtime AVX-512 (`avx512ifma` + `avx512vl`) selection, so stable Rust `1.100.1` builds are mitigated, though the vulnerable version remains in `Cargo.lock`.
  - `RUSTSEC-2026-0543`: `chrono 0.4.46` (`unmaintained` warning across `octopai-bft`, `octopai-ledger`, `octopai-node`, `octopai-sandbox`), with no safe `chrono` upgrade available (`jiff` or `time` recommended).

#### G-02 (Medium) — `make image` Alpine DNS Hang & Unpinned Transitive npm Tree
- **Verified:** `make image` hung for >6 minutes at `Containerfile:22` (`RUN npm install --no-audit --no-fund`). Inspecting `/root/.npm/_logs/2026-12-25T20_37_06_224Z-debug-0.log` inside the active build container showed repeated `http fetch GET https://registry.npmjs.org/... attempt 1/2/3 failed with EAI_AGAIN` ([g-make-image.log](../logs/g-make-image.log), [g-make-image-npm-debug.log](../logs/g-make-image-npm-debug.log)).
- **Verified:** A direct DNS diagnostic in `node:22.24.0-alpine3.24` proved `getent hosts registry.npmjs.org` and `dns.resolve4` succeed immediately, while `dns.lookup` (`AF_UNSPEC`) fails with `EAI_AGAIN` against Podman's default `169.254.1.1` / `192.168.127.1` DNS, whereas `--dns=8.8.8.8` succeeds immediately. Re-running `podman build --dns 8.8.8.8 --format docker -t octopai:1.1.1 -f Containerfile .` completed cleanly (`EXIT=0`, [g-podman-build-dns.log](../logs/g-podman-build-dns.log)).
- **Verified:** `Containerfile:21-22` copies only `web/package.json` (`.containerignore:15` excludes `web/package-lock.json`). All 17 direct dependencies and devDependencies in [web/package.json](../../../web/package.json#L19-L39) use exact versions (no `^` or `~`), but transitive packages resolve dynamically at image build time rather than from a lockfile.

#### G-03 (Medium) — Compose Provider Failure, Port `8080` Collision & `octopai-beta` Image Dependency
- **Verified:** `make compose-up` and `make compose-down` (`Makefile:71-77`) exited `2` because `podman compose` could not find `podman-compose` or `docker-compose` on this host ([g-compose.log](../logs/g-compose.log), [g-compose-down.log](../logs/g-compose-down.log), [g-compose-version.log](../logs/g-compose-version.log)).
- **Verified:** `compose.yaml:31` binds `127.0.0.1:8080:8080` (already bound on this host by unrelated container `hive-ground`, [g-preflight.log](../logs/g-preflight.log)) with no env-var port override (e.g., `${OCTOPAI_ALPHA_PORT:-8080}:8080`).
- **Inferred:** `compose.yaml:26-29` configures `build:` on `octopai-alpha` with `image: octopai:1.1.1`, while `octopai-beta` (`compose.yaml:59`) specifies `image: octopai:1.1.1` with neither `build:` nor `depends_on: [octopai-alpha]`. On a fresh checkout where `make image` has not been run yet, parallel compose startup of `octopai-beta` can fail before `octopai-alpha` finishes building `octopai:1.1.1`.

#### G-04 (Medium) — `/etc/octopai/production.toml` Not Loaded by Container `ENTRYPOINT`
- **Verified:** `Containerfile:48` copies `config/production.toml` to `/etc/octopai/production.toml`, and `Containerfile:50-56` sets `OCTOPAI_ENV=production`, `OCTOPAI_WEB_DIR`, `OCTOPAI_DOCS_DIR`, `OCTOPAI_BRAND_DIR`, `OCTOPAI_DATA_DIR`, and `OCTOPAI_BIND`. However, `Containerfile:64` sets `ENTRYPOINT ["/usr/local/bin/octopai-node"]` with no `CMD ["--config", "/etc/octopai/production.toml"]` and no `OCTOPAI_CONFIG` env var.
- **Verified:** In [crates/octopai-node/src/config.rs](../../../crates/octopai-node/src/config.rs#L514-L523), `AppConfig::load(None)` initializes `AppConfig::default()` rather than probing `/etc/octopai/production.toml`. Consequently, direct `podman run octopai:1.1.1` (without explicit `--config /etc/octopai/production.toml`, unlike `deploy/kubernetes.yaml:33`) uses `SecurityConfig::default()` (`session_ttl_seconds = 28800`, `session_idle_seconds = 3600`, `rate_limit_per_minute = 240`, `auth_rate_limit_per_minute = 30`, `allowed_origins` containing `http://localhost:5173`) and `MemoryConfig::default()` (`4096` tokens) instead of `config/production.toml` values (`14400`, `1800`, `180`, `15`, `8192`). Note that `OCTOPAI_ENV=production` still enforces fail-closed `OCTOPAI_MASTER_KEY` ([g-prod-failclosed.log](../logs/g-prod-failclosed.log)) and `secure_cookies() == true`. Also note that setting `CMD ["--config", "/etc/octopai/production.toml"]` without changing `compose.yaml` would break `compose.yaml`, because `production.toml` enables `[tls]` paths that do not exist in the default image.

#### G-05 (Low) — `.containerignore` / `.dockerignore` Extra Build-Context Directories
- **Verified:** `diff -u .containerignore .dockerignore` returned `EXIT=0` (42 identical lines, [g-ignore-diff.log](../logs/g-ignore-diff.log)). Both files properly exclude `target` (`9.6 GB` on host), `web/node_modules` (`161 MB`), `web/dist` (`1.7 MB`), `web/package-lock.json` (`166 KB`), `.git`, `.jj`, `data`, `*.db*`, `*.sqlite*`, `*.pem`, `*.key`, `.env`, `.env.*` (preserving `!.env.example`), and `archive`.
- **Verified:** Neither ignore file excludes `ivv/` (`8.4 MB`, [g-context-check.log](../logs/g-context-check.log)), `deploy/`, `img/`, or non-site markdown under `docs/`. Because `Containerfile` uses targeted `COPY` directives rather than `COPY . .`, these files do not enter the built image, only the build context upload.

#### G-06 (Low) — `Makefile` Target Parity & Host Lockdowns
- **Verified:** `Makefile` declares 16 `.PHONY` targets ([Makefile:8](../../../Makefile#L8)), while `make help` ([g-make-help.log](../logs/g-make-help.log)) lists 13 targets (omitting `help`, `test-rust`, and `test-web`).
- **Verified:** `Makefile` follows `AGENTS.md` Podman-primary / Docker-fallback conventions (`CONTAINER_RT ?= $(shell command -v podman ... || command -v docker ...)`, `podman build --format docker`). However, only `test-rust-podman` ([Makefile:40-43](../../../Makefile#L40-L43)) and `image` ([Makefile:65-69](../../../Makefile#L65-L69)) run inside containers; `build-rust`, `lint` (`cargo fmt`/`clippy`), and `fmt` run `cargo` directly on the host, which is blocked by Google Santa Lockdown on this macOS workstation (and `make clean` was intentionally not run per host safety rules to preserve host `target/` and `web/dist/`).
- **Verified:** `build-web` ([Makefile:34](../../../Makefile#L34)) uses `[ -d node_modules ] || npm install --no-audit --no-fund`, which skips updating dependencies if `web/node_modules` already exists after `web/package.json` changes.

#### G-07 (Low) — Adapter Container Hardening in `compose.yaml`
- **Verified:** `qdrant` (`compose.yaml:79-88`) and `ollama` (`compose.yaml:90-99`) under `profiles: ["adapters"]` pin valid multi-arch `tag@sha256:...` digests ([g-image-pins.log](../logs/g-image-pins.log)) and set `security_opt: no-new-privileges:true`, but omit `cap_drop: [ALL]` and `read_only: true` (unlike `octopai-alpha` and `octopai-beta`). `ollama` also mounts `ollama_data:/root/.ollama`, assuming root inside the container. In `v1.1.1`, Qdrant is registration-only (live vector sync is `PLANNED`; [g-adapters-grep.log](../logs/g-adapters-grep.log)).

#### G-08 (Low) — Web `npm audit` Proxy Error & `devDependencies` Advisories
- **Verified:** Running `cd web && npm audit` with default host npm config fails (`EXIT=1`) against `http://<internal-npm-proxy>/npm/-/npm/v1/security/advisories/bulk` (`404 Not Found: operation is not supported`, [g-npm-audit.log](../logs/g-npm-audit.log)).
- **Verified:** Running `cd web && npm audit --registry=https://registry.npmjs.org` reports 16 advisories (1 low, 6 moderate, 7 high, 2 critical) across `@babel/core`, `@vitest/mocker`, `vitest`, `@vitest/coverage-v8`, `browserslist`, `glob`, `test-exclude`, `minimatch`, `parse5`, `jsdom`, `postcss`, `rollup`, `semver`, `tar`, `tinypool`, and `ws` ([g-npm-audit-public.log](../logs/g-npm-audit-public.log)). All 16 are build/test `devDependencies`; `npm audit --omit=dev --registry=https://registry.npmjs.org` reports **0 vulnerabilities** (`EXIT=0`, [g-npm-audit-prod.log](../logs/g-npm-audit-prod.log)).

---

## 1. `Makefile` Audit

| Target | Mode / Result | Verification & Notes | Log |
|---|---|---|---|
| `help` | Ran (`EXIT=0`) **Verified** | Prints `OctopAI v1.1.1 targets:`; lists 13 of 16 `.PHONY` targets (omits `help`, `test-rust`, `test-web`) | [g-make-help.log](../logs/g-make-help.log) |
| `build` | Static (`make -n`) **Inferred** | Chains `build-web` -> `build-rust` | [g-makefile-static.log](../logs/g-makefile-static.log) |
| `build-rust` | **Not verified** on host | Runs `cargo build --release --locked --bins` on host; skipped due to macOS Santa Lockdown (verified inside Podman via [g-clean-build.log](../logs/g-clean-build.log)) | [g-makefile-static.log](../logs/g-makefile-static.log) |
| `build-web` | Static (`make -n`) **Verified** | Uses `[ -d node_modules ] \|\| npm install --no-audit --no-fund && npm run build`; skips `npm install` when `node_modules` already exists | [g-makefile-static.log](../logs/g-makefile-static.log) |
| `test` | Static (`make -n`) **Inferred** | Chains `test-rust` -> `test-web` | [g-makefile-static.log](../logs/g-makefile-static.log) |
| `test-rust` | **Not verified** on host | Runs `cargo test --workspace --locked` on host; skipped due to Santa Lockdown (covered in Area B / Area F inside Podman) | [g-makefile-static.log](../logs/g-makefile-static.log) |
| `test-rust-podman` | Static (`make -n`) **Verified** | Uses `RUST_IMAGE` matching `Containerfile:27` (`rust:1.100.1-alpine3.24@sha256:8dff9d...`), mounts workspace `:Z`, writes `target/podman` (ignored by `.gitignore`); not executed directly to avoid mutating workspace `target/` | [g-makefile-static.log](../logs/g-makefile-static.log) |
| `test-web` | Ran (`EXIT=0`) **Verified** | `12` test files, `101` tests passed, `98.42%` statements/lines coverage (`88.46%` branches, `85.46%` functions) | [g-make-test-web.log](../logs/g-make-test-web.log) |
| `lint` | Partial **Verified** | `web` `npm run typecheck` and `node --check docs/site/{data,app}.js` passed (`EXIT=0`); host `cargo fmt`/`clippy` skipped due to Santa Lockdown | [g-web-lint.log](../logs/g-web-lint.log) |
| `fmt` | **Not verified** on host | Runs host `cargo fmt --all`; skipped (audit-only + Santa Lockdown) | [g-makefile-static.log](../logs/g-makefile-static.log) |
| `run` | **Not verified** on host | Runs host `cargo run --release --bin octopai-node -- --config config/local_mesh.toml`; skipped (Santa + host port `8080` occupied) | [g-makefile-static.log](../logs/g-makefile-static.log) |
| `image` | Ran (`EXIT=124` hung; `--dns 8.8.8.8` `EXIT=0`) **Verified** | Selects `/opt/homebrew/bin/podman`, passes `--format docker` to preserve `HEALTHCHECK`; stalls in `npm install` without `--dns 8.8.8.8` on macOS Podman | [g-make-image.log](../logs/g-make-image.log), [g-podman-build-dns.log](../logs/g-podman-build-dns.log) |
| `compose-up` | Ran (`EXIT=2`) **Verified** | Fails with `Error: looking up compose provider failed` (no `podman-compose` / `docker-compose` installed) | [g-compose.log](../logs/g-compose.log) |
| `compose-down` | Ran (`EXIT=2`) **Verified** | Fails with `Error: looking up compose provider failed` | [g-compose-down.log](../logs/g-compose-down.log) |
| `sync-brand` | Parity **Verified** | `diff -rq` across `assets/brand`, `web/public/brand`, `docs/site/assets/brand` and `cmp -s` on `favicon.ico` & `site.webmanifest` all match (`EXIT=0`) | [g-brand-sync.log](../logs/g-brand-sync.log) |
| `clean` | **Not verified** (intentional) | Runs `cargo clean` + `rm -rf web/dist web/coverage`; skipped per audit ground rules to preserve host build artifacts | [g-makefile-static.log](../logs/g-makefile-static.log) |

---

## 2. `Containerfile` & `octopai:1.1.1` Image Inspection

- **Base Image Digest Pinning:** **Verified** all 3 stages in `Containerfile` pin multi-arch `tag@sha256:...` digests matching Docker Hub's live tag API ([g-image-pins.log](../logs/g-image-pins.log)):
  - Stage 1 (`web-builder`): `docker.io/library/node:22.24.0-alpine3.24@sha256:c61d3350ca158f233d0089b94230c2225bbad04cf25d7c7b9f7dd1a113ff8a75`
  - Stage 2 (`rust-builder`): `docker.io/library/rust:1.100.1-alpine3.24@sha256:8dff9d92dbf2ec89a5f1dca2cc9f1e8fff245268023e8697a1c219c5c175f31d` (matches `Makefile:7` `RUST_IMAGE` and `.github/workflows/ci.yml` `1.100.1`)
  - Stage 3 (`runtime`): `docker.io/library/alpine:3.24.4@sha256:f59abe656b692d901e184be3445e084786602108599d2a51d229c0f5a48c71bf`

| Image Attribute | Observed Value (`octopai:1.1.1`) | Verification Source |
|---|---|---|
| Image ID / Digest | `85ca6a5e26ef` / `sha256:b7e7c03888a5e89b75c5a2153d9a482f81d7964638c5ec33fb43f61f73fb87de` | [g-image-inspect.log](../logs/g-image-inspect.log) |
| Image Size / Arch | `36.5 MB` (`36,530,461` bytes), `linux/arm64` (8 overlay layers) | [g-image-inspect.log](../logs/g-image-inspect.log) |
| Runtime User & UID/GID | `octopai:octopai` — `uid=10001(octopai) gid=10001(octopai)` | [g-image-fs.log](../logs/g-image-fs.log) |
| `WORKDIR` / `VOLUME` / `EXPOSE` | `/var/lib/octopai` (`drwxr-sr-x octopai:octopai`) / `["/var/lib/octopai"]` / `8080/tcp` | [g-image-inspect.log](../logs/g-image-inspect.log), [g-image-fs.log](../logs/g-image-fs.log) |
| Binaries & Linking | `/usr/local/bin/octopai-node` (`12,286,816` B, `1.1.1`), `/usr/local/bin/octopai-cli` (`4,141,496` B, `1.1.1`), both `root:root` `0755`, statically linked musl (`ldd: Not a valid dynamic program`) | [g-image-fs.log](../logs/g-image-fs.log) |
| Static Assets & Config | `/opt/octopai/web/` (Vite dist), `/opt/octopai/docs/` (`app.js`, `data.js`, `index.html`, `styles.css`, `assets/`), `/opt/octopai/brand/`, `/etc/octopai/production.toml` (`4,629` B) — all `root:root` read-only to `octopai` | [g-image-fs.log](../logs/g-image-fs.log) |
| `HEALTHCHECK` | Preserved (`--format docker`); probes `http://127.0.0.1:${PORT}/healthz` (or `https://` when `OCTOPAI_TLS_CERT` is set); verified `healthy` (`rc=0`) on running containers | [g-image-inspect.log](../logs/g-image-inspect.log), [g-two-node.log](../logs/g-two-node.log) |
| Fail-Closed Production | `podman run --rm octopai:1.1.1` without `OCTOPAI_MASTER_KEY` exits `1` (`Error: OCTOPAI_MASTER_KEY (64 hex chars / 32 random bytes) is required in production mode`) | [g-prod-failclosed.log](../logs/g-prod-failclosed.log) |

---

## 3. `.containerignore` & `.dockerignore` Audit

- **Parity:** **Verified** `diff -u .containerignore .dockerignore` returned `EXIT=0` (42 lines, identical) ([g-ignore-diff.log](../logs/g-ignore-diff.log)).
- **Exclusions Checked:** **Verified** both exclude `.git`, `.gitignore`, `.jj`, `target` (`9.6 GB`), `web/node_modules` (`161 MB`), `web/dist` (`1.7 MB`), `web/coverage`, `web/package-lock.json` (`166 KB`), `node_modules`, `data`, `*.db*`, `*.sqlite*`, `*.pem`, `*.key`, `.env`, `.env.*` (with `!.env.example`), `archive`, `__pycache__`, `.DS_Store`, `.idea`, `.vscode`, `*.swp` ([g-context-check.log](../logs/g-context-check.log)).
- **Gap:** `ivv/` (`8.4 MB`) is not excluded from the build context (Finding G-05).

---

## 4. `compose.yaml` Two-Node & Adapter Audit

- **Direct `make compose-up` Execution:** **Verified** failed (`EXIT=2`) because `podman compose` has no `podman-compose` or `docker-compose` provider on this host ([g-compose.log](../logs/g-compose.log)). In addition, `compose.yaml:31` binds `127.0.0.1:8080:8080`, which was already bound by unrelated container `hive-ground` ([g-preflight.log](../logs/g-preflight.log)).
- **Isolated Two-Node Podman Verification:** **Verified** using temporary network `ivv-g-mesh`, volumes `ivv_g_alpha_data` / `ivv_g_beta_data`, non-conflicting host ports `127.0.0.1:18080:8080` and `127.0.0.1:18081:8080`, and exact `compose.yaml` environment/hardening (`--read-only`, `--tmpfs /tmp:size=32m,noexec,nosuid`, `--security-opt no-new-privileges:true`, `--cap-drop ALL`) ([g-two-node.log](../logs/g-two-node.log)):
  - Both nodes answered `200 OK` on `/healthz` (`node-alpha`, `node-beta`, `version: "1.1.1"`) and `/readyz` (`ready: true`, `db: "ok"`, `ledger_balanced: true`, `bft_quorum_ready: true`).
  - `podman healthcheck run` exited `0` and `podman inspect` reported `healthy` on both containers.
  - Admin setup on `alpha` (`POST /api/v1/auth/setup`), peer creation (`POST /api/v1/peers` with `url: "http://octopai-beta:8080"`), and live peer probing (`POST /api/v1/peers/{id}/probe`) succeeded (`status: "online"`, `latency_ms: 0.87`, `node_id: "node-beta"`, `bft_quorum_size: 6`, `arms_healthy: 8`).
  - Temporary containers, volumes, and network were torn down cleanly; `hive-*` containers remained untouched ([g-postflight.log](../logs/g-postflight.log)).
- **Adapter Services (`qdrant` & `ollama`):**
  - **Verified** pinned digests `docker.io/qdrant/qdrant:v1.20.4@sha256:82ffd84c4e2fff9634e7d2ef1e48c17f397585e0f96e6d90362b95c89d8e6439` and `docker.io/ollama/ollama:0.40.25@sha256:d77166071334b4e4f1047054cbf9492e444b2d34dcd4b4dea571ef3aeeed896d` exist on Docker Hub as `linux/amd64` + `linux/arm64` multi-arch indexes ([g-image-pins.log](../logs/g-image-pins.log)).
  - **Not verified** at runtime (profile `adapters` was not started to avoid pulling large third-party images and binding `6333`/`11434`).

---

## 5. Dependency & License Audit

### Rust (`Cargo.toml` / `Cargo.lock`)
- **Vulnerability & Advisory Audit:** **Verified** via `cargo audit` (RustSec DB, 1,691 advisories) and `cargo deny check advisories licenses sources` inside `rust:1.100.1-alpine3.24` ([g-cargo-audit.log](../logs/g-cargo-audit.log), [g-cargo-deny.log](../logs/g-cargo-deny.log)):
  - **FAIL (`EXIT=1`):** `curve25519-dalek 4.1.3` (`RUSTSEC-2026-0620`) and `chrono 0.4.46` (`RUSTSEC-2026-0543`).
  - `cargo deny` reported `licenses ok, sources ok` (all crates from `crates.io`).
- **License Compatibility:** **Verified** across all `343` default-feature Cargo packages ([g-cargo-licenses.log](../logs/g-cargo-licenses.log)) and all `392` `--all-features` packages including optional `ble` / `serial-port` ([g-cargo-licenses-all.log](../logs/g-cargo-licenses-all.log)). Zero GPL-only or AGPL crates; `r-efi` (`MIT OR Apache-2.0 OR LGPL-2.1-or-later`) is disjunctive (Apache-2.0/MIT selectable); all other crates are Apache-2.0, MIT, BSD-2/3-Clause, ISC, Zlib, Unlicense, CC0-1.0, Unicode-3.0, or CDLA-Permissive-2.0.
- **Crate Hygiene:** **Verified** all 9 workspace crates inherit `version.workspace = true` (`1.1.1`), `license.workspace = true` (`Apache-2.0`), `lints.workspace = true` (`unsafe_code = "forbid"`), and have `0` `build.rs` scripts ([g-crates-manifest-check.log](../logs/g-crates-manifest-check.log)).

### Web (`web/package.json` / `web/node_modules`)
- **Vulnerability Audit:**
  - Default `npm audit` against `http://<internal-npm-proxy>/...`: **Verified** failed with `404 Not Found: operation is not supported` (`EXIT=1`, [g-npm-audit.log](../logs/g-npm-audit.log)).
  - Public registry `npm audit --registry=https://registry.npmjs.org`: **Verified** 16 advisories (1 low, 6 moderate, 7 high, 2 critical), all in `devDependencies` (`EXIT=1`, [g-npm-audit-public.log](../logs/g-npm-audit-public.log)).
  - Production-only `npm audit --omit=dev --registry=https://registry.npmjs.org`: **Verified** **0 vulnerabilities** (`EXIT=0`, [g-npm-audit-prod.log](../logs/g-npm-audit-prod.log)).
- **License Compatibility:** **Verified** across 224 installed packages in `web/node_modules`: `MIT` (175), `ISC` (19), `BlueOak-1.0.0` (9), `Apache-2.0` (6), `BSD-3-Clause` (6), `OFL-1.1` (3 `@fontsource-variable/*` fonts), `BSD-2-Clause` (2), `MPL-2.0` (2 `lightningcss*` dev build tools), `CC-BY-4.0` (1 `caniuse-lite` dev build data), `MIT-0` (1). Zero GPL/AGPL packages ([g-web-licenses.log](../logs/g-web-licenses.log)).

---

## 6. Clean-Checkout `--locked` Reproducibility

- **Verified:** Exported only the `364` `jj`-tracked files (`jj file list`) into a fresh `rust:1.100.1-alpine3.24` container with `web/node_modules = no`, `web/dist = no`, and `target = no`, and executed `cargo build --release --locked --bins` ([g-clean-build.log](../logs/g-clean-build.log)).
- **Result:** Build succeeded (`EXIT=0`, 2m47s compile) and produced binaries matching the `Containerfile`-built runtime image bit-for-bit ([g-image-bin-sha256.log](../logs/g-image-bin-sha256.log)):
  - `octopai-node`: `b90f7c9f376558c33db692c1b24e6603dc60f95ea92fc89bd8a167c9e3b24739`
  - `octopai-cli`: `ca71fddaf170c118316be32bbf292cb9a1b93dc25b1647537b2277381abcfb4d`

---

## 7. Files Reviewed & Evidence Logs

### Scoped & Cross-Checked Repository Files
- [Makefile](../../../Makefile), [Containerfile](../../../Containerfile), [.containerignore](../../../.containerignore), [.dockerignore](../../../.dockerignore), [compose.yaml](../../../compose.yaml), [Cargo.toml](../../../Cargo.toml), [Cargo.lock](../../../Cargo.lock), [web/package.json](../../../web/package.json)
- [VERSION](../../../VERSION), [.gitignore](../../../.gitignore), [.github/workflows/ci.yml](../../../.github/workflows/ci.yml), [config/local_mesh.toml](../../../config/local_mesh.toml), [config/production.toml](../../../config/production.toml), [deploy/kubernetes.yaml](../../../deploy/kubernetes.yaml)
- [crates/octopai-node/src/main.rs](../../../crates/octopai-node/src/main.rs), [crates/octopai-node/src/config.rs](../../../crates/octopai-node/src/config.rs), [crates/octopai-node/src/routes_auth.rs](../../../crates/octopai-node/src/routes_auth.rs), [crates/octopai-node/src/routes_protocols.rs](../../../crates/octopai-node/src/routes_protocols.rs), [crates/octopai-node/tests/functional_all_routes.rs](../../../crates/octopai-node/tests/functional_all_routes.rs)

### Evidence Logs (`ivv/2026-12-25/logs/g-*.log`)
- Preflight & postflight: [g-preflight.log](../logs/g-preflight.log), [g-postflight.log](../logs/g-postflight.log)
- `Makefile` & brand checks: [g-make-help.log](../logs/g-make-help.log), [g-makefile-static.log](../logs/g-makefile-static.log), [g-make-test-web.log](../logs/g-make-test-web.log), [g-web-lint.log](../logs/g-web-lint.log), [g-brand-sync.log](../logs/g-brand-sync.log)
- Container build & image inspection: [g-make-image.log](../logs/g-make-image.log), [g-make-image-npm-debug.log](../logs/g-make-image-npm-debug.log), [g-podman-build-dns.log](../logs/g-podman-build-dns.log), [g-image-inspect.log](../logs/g-image-inspect.log), [g-image-fs.log](../logs/g-image-fs.log), [g-image-bin-sha256.log](../logs/g-image-bin-sha256.log), [g-image-pins.log](../logs/g-image-pins.log), [g-prod-failclosed.log](../logs/g-prod-failclosed.log)
- Ignore parity & build context: [g-ignore-diff.log](../logs/g-ignore-diff.log), [g-context-check.log](../logs/g-context-check.log)
- Compose & two-node verification: [g-compose-version.log](../logs/g-compose-version.log), [g-compose.log](../logs/g-compose.log), [g-compose-down.log](../logs/g-compose-down.log), [g-two-node.log](../logs/g-two-node.log), [g-adapters-grep.log](../logs/g-adapters-grep.log), [g-env-health-grep.log](../logs/g-env-health-grep.log), [g-routes-grep.log](../logs/g-routes-grep.log)
- Dependencies, licenses & clean build: [g-cargo-audit.log](../logs/g-cargo-audit.log), [g-cargo-deny.log](../logs/g-cargo-deny.log), [g-cargo-licenses.log](../logs/g-cargo-licenses.log), [g-cargo-licenses-all.log](../logs/g-cargo-licenses-all.log), [g-crates-manifest-check.log](../logs/g-crates-manifest-check.log), [g-npm-audit.log](../logs/g-npm-audit.log), [g-npm-audit-public.log](../logs/g-npm-audit-public.log), [g-npm-audit-prod.log](../logs/g-npm-audit-prod.log), [g-web-licenses.log](../logs/g-web-licenses.log), [g-clean-build.log](../logs/g-clean-build.log)
