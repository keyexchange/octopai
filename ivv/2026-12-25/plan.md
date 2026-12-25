# OctopAI v1.1.1 Independent Verification & Validation (IV&V) Plan

- **Date:** 2026-12-25
- **Repository:** `<repo-root>`
- **Target Version:** `1.1.1` (from `VERSION`)
- **Initial VCS State (`jj`):** Working copy `@` (`oxtqokts 9064a62a`) on top of `yqsltrxv 6aa7596a` (parent of `@`) with pre-existing working copy modifications (`CHANGELOG.md`, `CONTRIBUTING.md`, `README.md`, `SECURITY.md`, `docs/API_REFERENCE.md`, `docs/ARCHITECTURE.md`, `docs/DEVELOPER_GUIDE.md`, `docs/PROTOCOLS.md`, `docs/RADIO_LINKS.md`, `docs/site/app.js`, `docs/site/data.js`, `ivv/prompt_2026-12-25.md`).
- **Mode:** Audit only. Zero modifications to any tracked file; all audit outputs written strictly under `ivv/2026-12-25/`.

## Ground Rules & Evidence Standard

1. **Audit only:** Do not fix, refactor, reformat, bump versions, commit, or push. Leave all files outside `ivv/2026-12-25/` untouched.
2. **VCS:** Use `jj` (`jj status`, `jj log`, `jj diff`, `jj file list`) exclusively; never raw `git`.
3. **Podman for Rust (Santa Lockdown):** Run all Rust builds, clippy, tests, coverage (`cargo-llvm-cov`), and audits (`cargo-audit`, `cargo-deny`) inside Podman containers with an isolated `CARGO_TARGET_DIR` (never mutating host `target/`). Verify `make test-rust-podman` behavior before relying on it.
4. **Evidence tags:** Every statement in area reports and the final report must be tagged **Verified** (executed/read and logged), **Inferred** (reasoned from code, not executed), or **Not verified** (with explicit reason).
5. **Logs:** Save full stdout/stderr and exit codes of every gate command to `ivv/2026-12-25/logs/<name>.log`. Read counts/results from saved logs, never truncated output.
6. **No Fake Data / No Weakening:** Never weaken, skip, or special-case tests. Never substitute estimates or prior runs for missing checks.

## Audit Areas

- **Area A (`areas/a-traceability.md`, `traceability.csv`):** Requirements and design traceability across `README.md`, `docs/*.md`, and `docs/Blueprint for a Cognitive Fabric (v1).pdf`. Map concrete claims to code and tests; flag planned/stubbed/missing claims presented as live and undocumented code behavior.
- **Area B (`areas/b-rust-workspace.md`):** Deep audit of all 9 Rust crates (`octopai-crypto`, `-codec`, `-bft`, `-ledger`, `-memory`, `-sandbox`, `-fabric`, `-link`, `-node`): correctness, error handling, concurrency, test quality, line/branch coverage (`cargo-llvm-cov`), policy (`unsafe_code = "forbid"`, no `build.rs`, workspace lint inheritance), and API surface.
- **Area C (`areas/c-node-http-cli.md`):** `octopai-node` HTTP API, A2A Agent Card, CLI (`octopai-cli`), auth/cookies/CSRF/CORS/rate-limiting/SSRF/validation/secret logging, health/readiness endpoints, and live containerized execution of documented quick-start and `curl` examples.
- **Area D (`areas/d-web-frontend.md`):** `web/` install, `typecheck`, `build`, `vitest --coverage`, API route/shape parity with server, mock/hardcoded data check, error/loading states, XSS/HTML injection, bundle secrets/internal URLs, accessibility basics, `package.json` pins & `package-lock.json` status.
- **Area E (`areas/e-docs-site.md`):** `docs/site/` syntax checks (`node --check data.js`, `app.js`), parity of `data.js` against Markdown docs and code, dead links, version strings, and claims cross-checked with Area A.
- **Area F (`areas/f-ci-pipeline.md`):** `.github/workflows/ci.yml` job/step inventory vs `AGENTS.md` pre-push gates, failure sensitivity analysis, supply chain (SHA pins, permissions, triggers, cache keys), toolchain parity (`1.89` vs `1.100.1`, Node version), and local Podman reproduction.
- **Area G (`areas/g-build-containers-release.md`):** `Makefile` targets (Podman primary, Docker fallback), `Containerfile` build/run/security/size, `.containerignore` vs `.dockerignore`, `compose.yaml` two-node bring-up/health/communication/teardown, `cargo audit` & `cargo deny`, `npm audit`, and `--locked` reproducibility.
- **Area H (`areas/h-deploy-ops.md`):** `deploy/kubernetes.yaml` validation and hardening/quorum/storage/probes audit, `deploy/octopai.service`, `config/local_mesh.toml`, `config/production.toml`, `.env.example`, operability (logging, metrics, shutdown, backup/restore, upgrade/rollback, degraded peer/link), and `SECURITY.md`.
- **Area I (`areas/i-versioning-hygiene.md`):** `1.1.1` SemVer consistency across all manifests/docs/deploy/site files, `CHANGELOG.md` vs `jj log`, secret/PII/internal-hostname/local-path scan across tracked files & `jj` history, license headers, `LICENSE`, `CONTRIBUTING.md`, third-party tool install links, and plain English copy quality.

## Verification & Synthesis Phases

1. **Area Audits (A–I):** Independent workers write `ivv/2026-12-25/areas/<letter>-<name>.md` and save command logs under `ivv/2026-12-25/logs/`.
2. **Challenger Pass:** Separate worker attempts to disprove every Critical and High finding by re-reading code and re-running checks, and samples 10 "pass" verdicts to test for false passes. Records `confirmed`, `downgraded`, or `withdrawn` status.
3. **Cross-Check:** Reconcile Area A traceability vs Area B/C/D/E test/code findings (a claim passing in A whose test is empty/weak in B is a failure).
4. **Final Deliverables (`ivv/2026-12-25/`):** `report.md`, `findings.csv`, `traceability.csv`, `gates.md`, `coverage.md`, `areas/`, `logs/`.

## Acceptance Criteria

- Every area A to I has a report, and every `jj`-tracked file (`256` files in initial `jj file list`) falls within at least one area's scope (or is explicitly listed as unreviewed).
- Every gate command was run and logged (with exit code and SHA-256 in `gates.md`), or is explicitly listed as not run with the reason.
- Every claim extracted in Area A has a row and status in `traceability.csv`.
- Every Critical and High finding survived or was resolved by the challenger pass.
- Hashes in `gates.md` match log files on disk.
- `jj status` shows no change outside `ivv/2026-12-25/` (relative to initial working copy state).
- `report.md` opening paragraph counts match `findings.csv`.
