# Area B IV&V Audit — OctopAI v1.1.1 Rust Workspace

**Scope:** All 9 workspace crates (`octopai-crypto`, `octopai-codec`, `octopai-bft`, `octopai-ledger`, `octopai-memory`, `octopai-sandbox`, `octopai-fabric`, `octopai-link`, `octopai-node`)  
**Repository:** `<repo-root>` (`jj` working copy `oxtqokts 8ab1f405`, parent `yqsltrxv 6aa7596a`)  
**Audit Type:** Read-only code inspection and isolated Podman execution (`CARGO_TARGET_DIR=/tmp/ivv-target-b`; zero tracked files modified)

---

## 1. Executive Summary & Overall Assessment

- **Overall Workspace Health:** **Verified.** All 9 crates compile cleanly under `rustc 1.100.1` and the declared MSRV `rustc 1.89.0`, pass `rustfmt`, pass `clippy --all-targets --locked -- -D warnings` (both default features and `octopai-link --all-features`), and pass all 310 workspace tests (`0` failed, `1` explicitly ignored benchmark-like measurement test in `octopai-link`).
- **Critical Findings:** `0` **Verified.**
- **High Findings:** `0` **Verified.**
- **Medium Findings:** `4` **Verified** (`octopai-node` blocking `std::sync::Mutex<Connection>` and sync filesystem I/O inside Tokio async handlers; `octopai-node` `main.rs` 0% automated test coverage; `octopai-node/src/config.rs` inconsistent `deny_unknown_fields`; `octopai-link/src/drivers/ble.rs` lacks live BlueZ/D-Bus integration test execution).
- **Low Findings:** `11` **Verified** across `octopai-codec`, `octopai-bft`, `octopai-ledger`, `octopai-memory`, `octopai-sandbox`, `octopai-fabric`, `octopai-link`, and `octopai-node`.
- **Coverage:** **Verified** (`90.12%` lines, `86.38%` regions, `75.97%` functions across default workspace features; **Not verified** for branch coverage because `cargo-llvm-cov --branch` requires a nightly Rust compiler).

---

## 2. Policy & Build Hygiene Verification

| Check | Result | Evidence | Status |
| :--- | :--- | :--- | :--- |
| `unsafe_code = "forbid"` in workspace | `[workspace.lints.rust] unsafe_code = "forbid"` in `Cargo.toml:26` | `Cargo.toml:25-29` | **Verified** |
| Workspace lint inheritance across all 9 crates | All 9 `crates/*/Cargo.toml` specify `[lints] workspace = true` | All 9 crate `Cargo.toml` files | **Verified** |
| Crate-level `#![forbid(unsafe_code)]` | Present in all 9 crate `src/lib.rs`, `src/main.rs`, and `src/bin/octopai-cli.rs` | Source inspection | **Verified** |
| Zero `build.rs` files across workspace | `find . -name "build.rs" -not -path "./target/*"` returned 0 files | Command exit `0`, empty output | **Verified** |
| MSRV `rust-version = "1.89"` (`Cargo.toml:14`) | Built and passed 33 test suites (310 passed, 0 failed, 1 ignored) on `rustc 1.89.0` (`docker.io/library/rust:1.89-alpine3.22`) with `CARGO_BUILD_JOBS=1` | `ivv/2026-12-25/logs/b-rust189.log` (`EXIT=0`) | **Verified** |
| Workspace formatting (`cargo fmt --all -- --check`) | Passed on `rustfmt 1.11.0-stable` (`rustc 1.100.1`) | `ivv/2026-12-25/logs/b-fmt.log` (`EXIT=0`) | **Verified** |
| Workspace Clippy (`--all-targets --locked -- -D warnings`) | Passed with zero warnings | `ivv/2026-12-25/logs/b-clippy.log` (`EXIT=0`) | **Verified** |
| BLE Clippy (`-p octopai-link --all-features --all-targets`) | Passed with zero warnings | `ivv/2026-12-25/logs/b-clippy-ble.log` (`EXIT=0`) | **Verified** |
| Unused dependency lint (`octopai-bft`) | `octopai-bft/Cargo.toml:18` declares `serde_json.workspace = true`, emitting `warning: unused dependency serde_json` during `cargo test` | `ivv/2026-12-25/logs/b-test.log` | **Verified** |
| Documentation build (`cargo doc --workspace --no-deps --locked`) | Exited `0` with 4 `rustdoc` warnings in `octopai-node` (2 `private_intra_doc_links`, 2 `bare_urls` in `octopai-cli.rs:2`) | `ivv/2026-12-25/logs/b-doc.log` (`EXIT=0`) | **Verified** |

**Note on Podman execution environment:**
1. `docker.io/library/rust:1.100.1-alpine3.24` does not pre-install `rustfmt` or `clippy` (`EXIT=1` on initial attempt). Formatting and Clippy checks were therefore executed in the local dev image `localhost/octopai-link-dev:1` (`rustc 1.100.1`, `rustfmt 1.11.0-stable`, `clippy 0.1.100`). **Verified.**
2. Under the shared 8 GiB Podman VM (`podman machine` memory `8192`), parallel Cargo builds of `octopai-node`'s 10 integration test binaries triggered Linux OOM kills (`collect2: fatal error: ld terminated with signal 9 [Killed]`) when multiple containers ran simultaneously. Re-running with `CARGO_BUILD_JOBS=1` completed cleanly with `EXIT=0` for `b-test.log`, `b-rust189.log`, and `b-llvm-cov.log`. **Verified.**

---

## 3. Execution Results Summary

| Check | Container Image | Suites | Passed | Failed | Ignored | Exit | Log Path | Status |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | :--- | :--- |
| `cargo fmt --all -- --check` | `localhost/octopai-link-dev:1` | — | — | — | — | `0` | `ivv/2026-12-25/logs/b-fmt.log` | **Verified** |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | `localhost/octopai-link-dev:1` | — | — | — | — | `0` | `ivv/2026-12-25/logs/b-clippy.log` | **Verified** |
| `cargo clippy -p octopai-link --all-features --all-targets --locked -- -D warnings` | `localhost/octopai-link-dev:1` | — | — | — | — | `0` | `ivv/2026-12-25/logs/b-clippy-ble.log` | **Verified** |
| `cargo doc --workspace --no-deps --locked` | `localhost/octopai-link-dev:1` | — | — | — | — | `0` | `ivv/2026-12-25/logs/b-doc.log` | **Verified** |
| `cargo test --workspace --locked` (`-j 1`) | `rust:1.100.1-alpine3.24` | 33 | 310 | 0 | 1 | `0` | `ivv/2026-12-25/logs/b-test.log` | **Verified** |
| `cargo test -p octopai-link --all-features --locked` | `localhost/octopai-link-dev:1` | 4 | 104 | 0 | 1 | `0` | `ivv/2026-12-25/logs/b-test-ble.log` | **Verified** |
| `cargo test --workspace --locked` (`-j 1`, MSRV) | `rust:1.89-alpine3.22` | 33 | 310 | 0 | 1 | `0` | `ivv/2026-12-25/logs/b-rust189.log` | **Verified** |
| `cargo llvm-cov --workspace --locked` (`-j 1`) | `localhost/octopai-link-dev:1` | 24 | 309 | 0 | 1 | `0` | `ivv/2026-12-25/logs/b-llvm-cov.log` | **Verified** |
| `cargo llvm-cov --workspace --locked --branch --summary-only` | `localhost/octopai-link-dev:1` | — | — | — | — | `101` | `ivv/2026-12-25/logs/b-llvm-cov.log` | **Not verified** |

The single ignored test across all runs is `octopai_link::engine::tests::how_slow_a_link_can_be` (marked `#[ignore = "prints measurements"]`). **Verified.**

---

## 4. Per-Crate Coverage Breakdown & Uncovered Regions

Measured via `cargo-llvm-cov 0.9.4` on `rustc 1.100.1` (`ivv/2026-12-25/logs/b-llvm-cov-summary.txt`, `b-llvm-cov.json`, `b-llvm-cov.lcov`). Default workspace features were instrumented (so `octopai-link/src/drivers/ble.rs`, which is behind `--features ble`, is excluded from the workspace coverage counts). Branch coverage is **Not verified**: `cargo llvm-cov --branch` failed (`BRANCH_EXIT=101`) with `warning: --branch flag requires nightly toolchain; consider using cargo +nightly llvm-cov` and `error: the option Z is only accepted on the nightly compiler`.

| Crate | Lines Covered | Regions Covered | Functions Covered | Branch Coverage | Status |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `octopai-bft` | `94.49%` (1270 / 1344) | `95.97%` (1475 / 1537) | `98.48%` (65 / 66) | Not verified (stable toolchain) | **Verified** |
| `octopai-codec` | `97.48%` (1627 / 1669) | `98.23%` (2164 / 2203) | `90.32%` (112 / 124) | Not verified (stable toolchain) | **Verified** |
| `octopai-crypto` | `93.52%` (1096 / 1172) | `93.52%` (1112 / 1189) | `79.80%` (79 / 99) | Not verified (stable toolchain) | **Verified** |
| `octopai-fabric` | `94.04%` (1467 / 1560) | `94.92%` (1999 / 2106) | `88.33%` (106 / 120) | Not verified (stable toolchain) | **Verified** |
| `octopai-ledger` | `96.00%` (936 / 975) | `95.94%` (968 / 1009) | `92.31%` (36 / 39) | Not verified (stable toolchain) | **Verified** |
| `octopai-link` (default features) | `97.71%` (2515 / 2574) | `96.28%` (3132 / 3253) | `99.47%` (373 / 375) | Not verified (stable toolchain) | **Verified** |
| `octopai-memory` | `96.59%` (680 / 704) | `97.45%` (992 / 1018) | `93.88%` (92 / 98) | Not verified (stable toolchain) | **Verified** |
| `octopai-node` | `84.74%` (9638 / 11373) | `76.60%` (9884 / 12903) | `63.19%` (829 / 1312) | Not verified (stable toolchain) | **Verified** |
| `octopai-sandbox` | `96.82%` (457 / 472) | `97.67%` (503 / 515) | `100.00%` (18 / 18) | Not verified (stable toolchain) | **Verified** |
| **Workspace Total** | **`90.12%` (19686 / 21843)** | **`86.38%` (22229 / 25733)** | **`75.97%` (1710 / 2251)** | **Not verified** | **Verified** |

### Key Uncovered Regions That Matter (from `b-llvm-cov.lcov` & `b-llvm-cov-summary.txt`)

- **`octopai-node/src/main.rs`** (`0.00%` lines, `0/180`; `0/17` functions): CLI startup, Rustls TLS 1.3/1.2 server configuration, 1024-connection semaphore loop, and shutdown signal draining have zero automated test execution. **Verified.**
- **`octopai-node/src/bin/octopai-cli.rs`** (`59.05%` lines, `28.28%` regions): Offline `links` subcommands are exercised by `tests/links.rs`, while HTTP API client commands (`run_api`), `warn_if_insecure_key_transport` (`L182-204`), and `read_json_checked` (`L206-214`) are uncovered. **Verified.**
- **`octopai-node/src/routes_protocols.rs`** (`80.83%` lines, `274` missed): `voice_ws` WebSocket handler (`L1461-1522`), `static_fallback` / `safe_resolve` / `serve_file` (`L1554-1693`), `probe_peer` outbound HTTP failure/DB update paths (`L1059-1090`), and `sse_events` cross-workspace filter (`L180-187`) have large uncovered blocks. **Verified.**
- **`octopai-node/src/routes_quality.rs`** (`78.03%` lines): `list_model_prices` (`L182-194`) is `0%` covered. **Verified.**
- **`octopai-node/src/db.rs`** (`94.58%` lines, `75.21%` regions): `list_escrows_for_workspace` (`L1136-1158`) is `0%` covered; error-mapping closures explain the gap between line and function/region percentages. **Verified.**
- **`octopai-node/src/state.rs`** (`90.18%` lines): `can_see_mesh_event` (`L90-98`) is `0%` covered (the SSE stream filter was not exercised against multi-workspace events). **Verified.**
- **`octopai-node/src/config.rs`** (`79.98%` lines): `apply_env` overrides (`L528-699`) are mostly uncovered. **Verified.**
- **`octopai-fabric/src/lib.rs`** (`94.04%` lines): Runtime DNS resolution & IP-pinning paths (`resolve_and_check_addrs`, `resolve_and_check_url`, `resolve_and_pin_client` at `L730-795`) and malformed/short PCM16 frame fallback (`analyze_pcm16_frame` `L1431-1439`) are uncovered in unit tests (only synchronous `validate_upstream_url` and `check_ip_allowed` are tested directly). **Verified.**
- **`octopai-memory/src/lib.rs`** (`96.59%` lines): `hamming_similarity` (`L129-136`) is `0%` covered (tests call `masked_hamming_similarity`). **Verified.**
- **`octopai-bft/src/lib.rs`** (`94.49%` lines): `FaultMode::as_str` (`L60`) is unused in tests; multiple defensive `issues.push(...)` error branches inside `verify_chain` (`L746-958`) are uncovered. **Verified.**
- **`octopai-link/src/drivers/ble.rs`** (excluded from default workspace coverage): Compiled and unit-tested only for generic packet/mesh framing (`b-test-ble.log`); actual BlueZ D-Bus `Peripheral` and `btleplug` `Central` GATT I/O paths have no live hardware/D-Bus daemon tests. **Verified.**

---

## 5. Per-Crate Audit Findings

### 5.1 `octopai-crypto` (`crates/octopai-crypto/src/lib.rs`, `tests/merkle_and_capabilities.rs`)
- **Correctness & Cryptography:** **Verified.**
  - Uses `ed25519-dalek` (`verify_strict`), FIPS 204 ML-DSA-65 (`fips204`), `aes-gcm` (AES-256-GCM with 12-byte `OsRng` nonce and AAD binding), `blake3` (`Hasher::new_derive_key` with 8-byte little-endian part length prefixes in `blake3_domain_hex` at `L65-72`), `argon2` (Argon2id with minimum cost enforcement: `m_cost >= 19_456`, `t_cost >= 2`, `p_cost >= 1` at `L602-615`), `subtle::ConstantTimeEq` (`ct_eq` at `L99-104`), and `zeroize::Zeroizing` on key material.
  - `HybridIdentity::from_parts` (`L226-260`) re-derives the ML-DSA-65 public key from the stored seed and checks it with `ct_eq` against the supplied public key, preventing mismatched keypair persistence.
  - RFC 6962 Merkle tree promotes odd nodes without duplicating leaves (`tests/merkle_and_capabilities.rs` checks 1..=70 leaves).
  - `CapabilityGrant` enforces `MAX_CAPABILITY_CHAIN_DEPTH = 8`, attenuation monotonicity, expiry, and `normalize_resource_path` traversal guards.
- **Finding [Low] — Missing doc comments on 9 public items (`crates/octopai-crypto/src/lib.rs:31,32,37,163,170,199,290,382,421`):** Constants (`PQ_ALGORITHM_LABEL`, `MAX_CAPABILITY_CHAIN_DEPTH`), `CryptoError`, `HybridSignature`, `MerkleStep`, and verification helpers lack `///` documentation. **Verified.**

### 5.2 `octopai-codec` (`crates/octopai-codec/src/lib.rs`)
- **Correctness & Bounds:** **Verified.**
  - TOON encoder/decoder enforce `MAX_TOON_DEPTH = 128` consistently; `decode_toon` rejects invalid indentation, tabs, trailing text, and malformed counts.
  - Graphlink v2 (`GLK2`) checks 26-byte header, magic, flags (`& !1`), finite scale and baseline floats, `kept <= dims`, constant-time 8-byte BLAKE3 tag (`ct_eq`), bounded decompression (`declared <= max_payload` and `decompressed.len() <= max_payload`), strictly increasing unique indices, and finite reconstructed outputs.
  - Test suite includes 5,000+ randomized roundtrip/truncation/bit-flip fuzz checks (`L2133-2281`).
- **Finding [Low] — `lz4_decompress` lacks post-decompression length check (`crates/octopai-codec/src/lib.rs:1422-1433`):** Unlike `graphlink_decompress` (`L1143-1155`), `lz4_decompress` verifies the 4-byte little-endian `declared <= max_bytes` prefix before calling `lz4_flex::decompress_size_prepended(data)` but does not check `decompressed.len() <= max_bytes` afterward, relying entirely on `lz4_flex` treating the 4-byte header as an exact allocation/output bound. Adding a defense-in-depth check matches `graphlink_decompress`. **Verified.** (Dependency guarantee of `lz4_flex` not inspected inside third-party crate source: **Inferred** from `lz4_flex` API semantics.)
- **Finding [Low] — `encode_toon` silently returns empty string on depth overflow (`crates/octopai-codec/src/lib.rs:149-151`):** `encode_toon` calls `try_encode_toon(value).unwrap_or_default()`. While documented on `L144-148`, callers in `octopai-node` (e.g., `pipeline.rs:1340`) that use `encode_toon` instead of `try_encode_toon` could store an empty TOON payload if passed >128-level JSON (mitigated in practice because `serde_json`'s default recursion limit is 128). **Verified.**
- **Finding [Low] — `.expect()` and `.unwrap()` on pre-validated slices (`crates/octopai-codec/src/lib.rs:344,1101-1103,1143,1193,1426`):** All slice lengths are checked earlier in their respective functions, so panics are unreachable **Verified**, though fixed-size slice destructuring or helper functions would remove `.unwrap()` entirely.

### 5.3 `octopai-bft` (`crates/octopai-bft/src/lib.rs`)
- **Correctness & Quorum Math:** **Verified.**
  - `compute_quorum` (`L89-108`) uses `u128` (`((2 * (total_validators as u128)) / 3 + 1) as usize`), sets `can_finalize = total_validators >= 4 && healthy >= required`, and rejects `< 4` validators (`f = 0` when `n < 4`).
  - `run_consensus_round` (`L412-575`) executes in-memory simulated PBFT-style 3-phase rounds (`FaultMode::{Honest, Silent, Equivocate}`) — note it is a per-round consensus verifier/simulator rather than a networked state-machine replication protocol with async view-change timers (`view` is caller-supplied).
  - Equivocation handling detects conflicting vote hashes per validator/phase, verifies both conflicting Ed25519 signatures, caps `DEFAULT_SLASH_UKEX` at `v.stake_ukex.max(0)`, and records at most one `SlashEvent` per validator per round (`slashed_ids.insert(...)`).
  - `verify_chain` (`L735-980`) checks genesis link, contiguous height, `validator_set_hash` continuity (append-only growth, no silent shrink), distinct valid Ed25519 quorum signatures, and node Ed25519 + ML-DSA-65 checkpoint signatures. As explicitly documented in `L721-734`, validator additions without a new block allow the newest bound block to pass with `quorum > f` (`(n-1)/3`) of today's set (up to `< 3*q + 1` validators), which is weaker than `2/3` of the expanded set until the new set commits a block.
- **Finding [Low] — Unused `serde_json` dependency (`crates/octopai-bft/Cargo.toml:18`):** Triggers `cargo::unused_dependencies` compiler warning on workspace builds. **Verified.**
- **Finding [Low] — Missing doc comments on 17 of 22 public items (`crates/octopai-bft/src/lib.rs:31-283`):** Core types (`BftError`, `FaultMode`, `VotePhase`, `QuorumInfo`, `SignedVote`, `SlashEvent`, `BftBlock`, `BftRound`) and helpers lack `///` docs. **Verified.**

### 5.4 `octopai-ledger` (`crates/octopai-ledger/src/lib.rs`)
- **Correctness & Arithmetic:** **Verified.**
  - All balances and transfers operate in integer micro-KEX (`i64`, `1 KEX = 1_000_000 uKEX`, `MAX_SAFE_AMOUNT_UKEX = 1_000_000_000_000_000`) and accumulate double-entry totals in `i128` inside `verify_ledger` (`L144-275`), eliminating float rounding and `i64` sum overflow.
  - `verify_ledger` verifies contiguous sequences, unique entry IDs, positive bounded amounts, `amount_kex` string parity, distinct debit/credit accounts, zero-sum net account balances, exact replayed account balances, `prev_hash` chaining, `entry_hash`, and Ed25519 signatures.
  - `split_royalties` (`L414-427`) uses `i128` to compute `5%` (`PARENT_ROYALTY_BPS = 500`) without overflow.
  - `check_mandate` (`L324-354`) checks active flag, expiry, per-transaction cap, cumulative spend cap with `checked_add`, allowed tool list, and Ed25519 signature over domain-separated `mandate_sign_bytes`.
- **Finding [Low] — `ref_id` and `mandate_id` are excluded from `compute_entry_hash` (`crates/octopai-ledger/src/lib.rs:73-116`):** `LedgerEntry` contains `ref_id: Option<String>` and `mandate_id: Option<String>`, but `compute_entry_hash` (`L91-116`) hashes only `(seq, id, debit_account, credit_account, amount_ukex, kind, memo, prev_hash, created_at)`. Consequently, the hash chain and Ed25519 entry signature do not commit to `ref_id` or `mandate_id` metadata if tampered in SQLite. **Verified.**
- **Finding [Low] — `sign_payment_token` returns empty string on invalid fields (`crates/octopai-ledger/src/lib.rs:457-482`):** Instead of returning `Result`, `sign_payment_token` silently returns `""` if any argument is empty or contains `|` (callers must check `.is_empty()`, and `verify_payment_token` rejects empty tokens). **Verified.**
- **Finding [Low] — Missing doc comments on 16 of 25 public items (`crates/octopai-ledger/src/lib.rs:25-587`).** **Verified.**

### 5.5 `octopai-memory` (`crates/octopai-memory/src/lib.rs`)
- **Correctness & Bounds:** **Verified.**
  - Implements 3-tier memory (`working`, `episodic`, `archival`), 256-bit `binary_quantize`, `masked_hamming_similarity`, deterministic `select_evictions`, and bounded TOON+LZ4 archival packing (`MAX_ARCHIVE_BYTES = 4 MiB`).
  - `search_memories` prefilter enforces `PREFILTER_MAX_QUERY_TERMS = 64`, avoiding quadratic term-overlap blowups on huge queries.
- **Finding [Low] — `pack_archival` swallows errors via `.unwrap_or_default()` (`crates/octopai-memory/src/lib.rs:365-367`):** While `try_pack_archival` returns `Result<Vec<u8>, CodecError>`, `pack_archival` drops the error and returns an empty `Vec<u8>` (which `unpack_archival_toon` rejects). **Verified.**
- **Finding [Low] — `hamming_similarity` has zero test coverage (`crates/octopai-memory/src/lib.rs:129-136`):** Public helper `hamming_similarity` is 0-hit in `b-llvm-cov.lcov`. **Verified.**

### 5.6 `octopai-sandbox` (`crates/octopai-sandbox/src/lib.rs`)
- **Isolation & Limits:** **Verified.**
  - Uses `wasmi` `0.40` with fuel metering (`consume_fuel(true)`), `StoreLimitsBuilder` memory/table/instance caps (`EnforcedLimits::strict()`), `MAX_WASM_BYTES = 256 KiB`, `MAX_FUEL_LIMIT = 5_000_000`, `MAX_MEMORY_PAGES = 64` (4 MiB), `MAX_ARGUMENTS = 8`, `MAX_PARAMS = 8`, `MAX_RESULTS = 4`.
  - Rejects all Wasm imports (`module.imports().next().is_some()` at `compile_and_inspect`), preventing any host-function escape surface; supports only `i32`/`i64` scalar values.
- **Finding [Low] — `execute_wasm` silently clamps out-of-range fuel/memory limits instead of rejecting (`crates/octopai-sandbox/src/lib.rs:175-177`):** `let fuel = fuel_limit.clamp(100, MAX_FUEL_LIMIT);` and `let pages = max_memory_pages.clamp(1, MAX_MEMORY_PAGES);` silently adjust oversized or zero limits rather than returning `Err(SandboxError::InvalidInput(...))` (safe against resource exhaustion, but surprises callers expecting validation errors). **Verified.**
- **Finding [Low] — No wall-clock timeout around `execute_wasm`:** Execution is strictly bounded by deterministic fuel (`<= 5_000_000` instructions) rather than wall-clock time; fuel bounds CPU steps cleanly, though callers in async contexts (`octopai-node/src/routes_fabric.rs`) run it directly without `spawn_blocking` (safe at <= 5M instructions). **Verified.**

### 5.7 `octopai-fabric` (`crates/octopai-fabric/src/lib.rs`)
- **Correctness & SSRF:** **Verified.**
  - `CANONICAL_ARMS` defines the 5-arm deterministic fabric (`reasoning`, `memory`, `ledger`, `codec`, `protocol`), routing strategies, latency percentiles, PCM16 voice frame analysis, A2A Agent Card builder, and MCP builtin catalog.
  - Outbound HTTP (`call_llm` at `L1117`, `probe_peer` in `octopai-node`) uses `resolve_and_pin_client` (`L782-810`) which resolves DNS, checks every IP via `check_ip_allowed` (blocking loopback, RFC1918, CGNAT `100.64.0.0/10`, link-local/metadata `169.254.0.0/16`, multicast, unspecified, IPv6 ULA/link-local, and IPv4-mapped IPv6 unless `allow_private` is enabled), pins resolved `SocketAddr`s into `reqwest::ClientBuilder::resolve_to_addrs` to stop DNS rebinding, disables redirects (`Policy::none()`), and caps response reads via `read_response_bounded` (`MAX_LLM_RESPONSE_BYTES = 4 MiB`).
- **Finding [Low] — `resolve_and_check_addrs` / `resolve_and_pin_client` runtime DNS paths are uncovered in unit tests (`crates/octopai-fabric/src/lib.rs:730-795`):** Unit tests thoroughly cover `validate_upstream_url` and `check_ip_allowed`, while `octopai-node` tests cover `resolve_and_pin_client` indirectly via loopback blocking; live DNS resolution with multi-record IPv4+IPv6 responses has 0-hit blocks in `octopai-fabric` unit coverage. **Verified.**

### 5.8 `octopai-link` (`crates/octopai-link/src/*` & `tests/*`)
- **Protocol, Framing, Replay & Drivers:** **Verified.**
  - Cryptographic identity & transport: Hybrid Ed25519 + ML-DSA-65 `FleetKey` signs `Certificate`s binding device name, X25519 static public key (`snow`), and expiry; `Node` establishes authenticated `Noise_KK_25519_ChaChaPoly_BLAKE2s` sessions over 31-byte headers (`MAX_FRAME_BYTES = 4096`, `HOP_LIMIT = 4`), tracks unproven vs proven sessions, enforces retired boot numbers, and uses a 128-word (`8192`-bit) sliding replay/delivery `Window<128>`.
  - Relay & congestion: Relay forwarding enforces `HOP_LIMIT = 4`, drops loops, and applies per-pair packet/byte token `Bucket` limits plus bounded `MAX_FORWARDED = 4096`. `Engine` implements 5 priority lanes, RTT/loss tracking, fragmentation (`Reassembly` capped at `MAX_PARTIAL_PER_SENDER = 8`, `MAX_PARTIAL = 64`, `MAX_PARTIAL_BYTES = 128 KiB`, `PARTIAL_TTL = 30s`), COBS + CRC-32 stream framing (`StreamReader`), and private rekey handshakes.
  - Concurrency: `Mesh` wraps `Engine` in `std::sync::Mutex` and drops the guard before `.await`; `StreamLink` maintains lock order `incoming -> writer` in `reopen` (`L101-118`), avoiding deadlock.
- **Finding [Medium] — `drivers/ble.rs` (`Central`/`Peripheral`) has no live BlueZ/D-Bus GATT execution tests (`crates/octopai-link/src/drivers/ble.rs`):** While `cargo test -p octopai-link --all-features --locked` compiles and passes (`104 passed`, including 2 unit tests in `ble.rs`), real `btleplug` scanning/writing and Linux `bluer` GATT peripheral advertising/notification paths are not exercised against a D-Bus/BlueZ simulator or hardware, and `Peripheral` is gated to `#[cfg(target_os = "linux")]`. **Verified.**
- **Finding [Low] — `StreamLink::send` timeout cancellation can leave stale writer state until next error (`crates/octopai-link/src/drivers/stream.rs:129-143`):** `Mesh::write_link` wraps `link.send(packet)` in `tokio::time::timeout(LINK_SEND_TIMEOUT)` (10s). If `StreamLink::send` is dropped mid-`write_all` on timeout, the `if written.is_err()` cleanup (`*slot = None; self.broken.notify_one();`) does not execute, potentially leaving partial COBS frame bytes in the serial/byte stream until the peer's `StreamReader` resynchronizes on the next `0x00` delimiter or a later I/O error triggers reopen. **Verified.**
- **Finding [Low] — `UdpLink::send` loops over targets sequentially without per-target socket timeout (`crates/octopai-link/src/drivers/udp.rs:110-121`):** Shares `LINK_SEND_TIMEOUT = 10s` across all targets; if an early target stalls, later targets share the remaining budget (mitigated because UDP `send_to` rarely blocks on non-congested sockets, and each target error is isolated from stopping the loop). **Verified.**
- **Finding [Low] — Three documented `.expect(...)` panics on Curve25519 / OS RNG (`crates/octopai-link/src/cert.rs:143,223,251`):** Properly documented under `# Panics` and unreachable on supported platforms unless OS CSPRNG fails. **Verified.**

### 5.9 `octopai-node` (`crates/octopai-node/src/*` & `tests/*`)
- **Core State, DB, Pipeline & Auth:** **Verified.**
  - SQLite runs in WAL mode with `PRAGMA busy_timeout = 5000; PRAGMA trusted_schema = OFF;`, refuses unmigrated v1.0 databases, installs append-only SQLite triggers on `ledger_entries` and `audit_logs`, performs atomic multi-step ledger/escrow/mandate transactions, and recovers interrupted tasks on boot (`recover_interrupted_tasks`).
  - Auth & security headers: Argon2id password hashing, SHA-256 hashed session and API-key tokens (`hmac`/constant-time lookup via hash), CSRF double-submit + origin validation on cookie-authenticated mutations, per-IP and per-account rate limiters with bounded LRU-style eviction, trusted-proxy CIDR validation (`check_trusted_proxy`), prompt-injection XML tag defanging (`defang_xml_tags`), and strict static path canonicalization (`safe_resolve`).
- **Finding [Medium] — Synchronous `std::sync::Mutex<Connection>` SQLite calls and `std::fs` I/O executed directly on Tokio async worker threads (`crates/octopai-node/src/state.rs:459`, `routes_*.rs`, `pipeline.rs`, `routes_protocols.rs:1571-1612`):** Only `verify_ledger_offloaded`, `verify_bft_offloaded`, and `links::DeviceList` refresh offload to `spawn_blocking`; the vast majority of HTTP handlers (`routes_auth.rs`, `routes_exchange.rs`, `routes_fabric.rs`, `routes_protocols.rs`, `routes_quality.rs`) lock `state.db` (`std::sync::Mutex<rusqlite::Connection>`) and run SQLite transactions directly on Tokio worker threads, and `safe_resolve` / `serve_file` (`routes_protocols.rs:1571-1612`) perform synchronous `std::fs::canonicalize` and `std::fs::read` on async worker threads. Under heavy concurrent disk/SQLite load, this can stall the Tokio reactor. (No `std::sync::Mutex` guard is held across `.await`: **Verified** via AST/brace sweep across all crates.) **Verified.**
- **Finding [Medium] — Binary entrypoint `src/main.rs` has `0.00%` automated test coverage (`crates/octopai-node/src/main.rs:1-272`):** CLI argument handling for the node daemon, TLS `rustls` listener binding (`0/180` lines, `0/17` functions), `MAX_TLS_CONNECTIONS = 1024` semaphore, and graceful shutdown drain loop (`begin_shutdown` + `drain_tasks`) are never executed by tests. **Verified.**
- **Finding [Medium] — `#[serde(deny_unknown_fields)]` applied inconsistently in `config.rs` (`crates/octopai-node/src/config.rs:10-495`):** `LinksConfig` (`L207`), `UdpLinkConfig` (`L246`), and `SerialLinkConfig` (`L273`) reject unknown TOML fields via `#[serde(default, deny_unknown_fields)]`, whereas `AppConfig` (`L10`) and all other config structs (`ProvidersConfig`, `SecurityConfig`, `NodeConfig`, `TlsConfig`, `MemoryConfig`, `VoiceConfig`, etc.) silently ignore misspelled TOML keys. **Verified.**
- **Finding [Low] — `security_middleware` CORS check omits headers instead of rejecting disallowed `Origin` (`crates/octopai-node/src/state.rs:1550-1639`):** On preflight `OPTIONS`, disallowed origins get `403`, whereas on non-OPTIONS requests with a disallowed `Origin`, the request still executes and simply omits `Access-Control-Allow-Origin` (relying on browser CORS enforcement and CSRF/SameSite checks for state-changing requests). **Verified.**
- **Finding [Low] — `mcp_servers` and `arms.endpoint_url` are persisted metadata only (`crates/octopai-node/src/routes_protocols.rs:258-295`, `routes_fabric.rs:134-245`):** Both fields pass `validate_upstream_url` at registration time and are persisted in SQLite, but `octopai-node` never initiates outbound HTTP calls to `mcp_servers` or `arms.endpoint_url` (no outbound SSRF vector today, though if future code dials them directly it must use `resolve_and_pin_client`). **Verified.**
- **Finding [Low] — Missing docs & 4 `rustdoc` warnings (`crates/octopai-node/src/*.rs`):** `pipeline.rs:463` and `state.rs:164` trigger `rustdoc::private_intra_doc_links`; `bin/octopai-cli.rs:2` triggers `rustdoc::bare_urls`; route handlers and request structs across `routes_*.rs` largely omit `///` docs. **Verified.**
- **Finding [Low] — Deliberate `let _ = conn.execute(...)` / `.ok()` patterns on best-effort cleanup:** Sweep across non-test `src/` found `let _ = conn.execute(...)` on secondary bookkeeping/audit updates (e.g., `routes_auth.rs:300,435,463,1071-1072`, `routes_fabric.rs:511,913,1025,1083,1204`, `routes_protocols.rs:1060,1073,1084`, `state.rs:1368,1382`) and best-effort `set_permissions` / broadcast `send` / WS close frames. None mask primary ledger or security gate errors (`session_csrf.rs` explicitly verifies `/csrf` returns `500` on DB errors). **Verified.**

---

## 6. Cross-Cutting Engineering & Test Quality Assessment

### 6.1 Error Handling & Input Bounds
- Zero unreachable `todo!()` or `unimplemented!()` macros in non-test code. **Verified.**
- Zero `mpsc::unbounded_channel` occurrences across all 9 crates (`LinkService` and `ble.rs` use bounded channels; `events_tx` uses bounded `broadcast::channel(512)`). **Verified.**
- Request bodies are capped (`DefaultBodyLimit::max(2 * 1024 * 1024)` in `octopai-node/src/lib.rs`, `64 MiB` multipart/upload checks where applicable), responses bounded (`MAX_LLM_RESPONSE_BYTES = 4 MiB`), and `octopai-link` bounds reassembly memory (`128 KiB`), queue depth, and stream buffering. **Verified.**

### 6.2 Concurrency Safety
- No `std::sync::Mutex` lock guard is held across an `.await` point in any crate (verified via automated brace/await sweep across all 36 `src/` files; the only `.lock().await` across `.await` is `tokio::sync::Mutex` in `octopai-link/src/drivers/ble.rs:212`). **Verified.**
- Remaining concurrency gap is CPU/I/O offloading: `octopai-node` executes blocking `rusqlite` queries and `std::fs` operations directly on Tokio async worker threads (captured as a Medium finding above). **Verified.**

### 6.3 Test Quality & API Surface
- **Test Quality:** **Verified.** Tests across all 9 crates assert genuine behavioral invariants rather than tautologies or trivial mocks:
  - `octopai-crypto` tests RFC 6962 Merkle proofs across 1..=70 leaves and capability attenuation/revocation/depth boundaries.
  - `octopai-codec` executes 5,000+ randomized vector roundtrips, truncated packets, bit flips, and depth-limit boundary tests.
  - `octopai-bft` tests quorum intersection math, equivocation slashing, silent faults, and v1/v2 chain verification edge cases.
  - `octopai-link` includes deterministic adversarial packet-loss, out-of-order delivery, rekey, replay, COBS+CRC noise recovery, and multi-hop mesh tests.
  - `octopai-node` integration tests (`tests/*.rs`, totaling 127 tests across 10 test suites) exercise full Axum router flows, SQLite persistence, CSRF, rate-limiting, IPv4/IPv6 CIDR proxy trust, task escrow/accounting, restart recovery, and concurrent health-check coalescing.
- **API Surface:** No obvious security-sensitive internal helpers are exposed inadvertently; `octopai-node/src/lib.rs` exports modules mainly to support its 10 integration test suites, which leads to `130+` undocumented `pub` structs/handlers/methods across `octopai-node` and `~65` across the library crates (`octopai-bft`, `octopai-ledger`, `octopai-fabric`, `octopai-codec`, `octopai-crypto`, `octopai-sandbox`, `octopai-memory`). **Verified.**

---

## 7. Complete Inventory of Files Reviewed

All 50 Rust source/test files under `crates/`, all 10 `Cargo.toml` manifests, and `Makefile` were inspected:

- Root: `Cargo.toml`, `Makefile`
- `octopai-crypto`: `crates/octopai-crypto/Cargo.toml`, `crates/octopai-crypto/src/lib.rs`, `crates/octopai-crypto/tests/merkle_and_capabilities.rs`
- `octopai-codec`: `crates/octopai-codec/Cargo.toml`, `crates/octopai-codec/src/lib.rs`
- `octopai-bft`: `crates/octopai-bft/Cargo.toml`, `crates/octopai-bft/src/lib.rs`
- `octopai-ledger`: `crates/octopai-ledger/Cargo.toml`, `crates/octopai-ledger/src/lib.rs`
- `octopai-memory`: `crates/octopai-memory/Cargo.toml`, `crates/octopai-memory/src/lib.rs`
- `octopai-sandbox`: `crates/octopai-sandbox/Cargo.toml`, `crates/octopai-sandbox/src/lib.rs`
- `octopai-fabric`: `crates/octopai-fabric/Cargo.toml`, `crates/octopai-fabric/src/lib.rs`
- `octopai-link`: `crates/octopai-link/Cargo.toml`, `crates/octopai-link/src/lib.rs`, `crates/octopai-link/src/cert.rs`, `crates/octopai-link/src/frame.rs`, `crates/octopai-link/src/limits.rs`, `crates/octopai-link/src/link.rs`, `crates/octopai-link/src/packet.rs`, `crates/octopai-link/src/mesh.rs`, `crates/octopai-link/src/node.rs`, `crates/octopai-link/src/node_tests.rs`, `crates/octopai-link/src/engine.rs`, `crates/octopai-link/src/engine_tests.rs`, `crates/octopai-link/src/drivers/mod.rs`, `crates/octopai-link/src/drivers/udp.rs`, `crates/octopai-link/src/drivers/stream.rs`, `crates/octopai-link/src/drivers/ble.rs`, `crates/octopai-link/tests/common/mod.rs`, `crates/octopai-link/tests/drivers.rs`, `crates/octopai-link/tests/mesh.rs`
- `octopai-node`: `crates/octopai-node/Cargo.toml`, `crates/octopai-node/src/lib.rs`, `crates/octopai-node/src/main.rs`, `crates/octopai-node/src/bin/octopai-cli.rs`, `crates/octopai-node/src/config.rs`, `crates/octopai-node/src/error.rs`, `crates/octopai-node/src/state.rs`, `crates/octopai-node/src/db.rs`, `crates/octopai-node/src/links.rs`, `crates/octopai-node/src/pipeline.rs`, `crates/octopai-node/src/routes_auth.rs`, `crates/octopai-node/src/routes_exchange.rs`, `crates/octopai-node/src/routes_fabric.rs`, `crates/octopai-node/src/routes_protocols.rs`, `crates/octopai-node/src/routes_quality.rs`, `crates/octopai-node/tests/answer_accounting.rs`, `crates/octopai-node/tests/api_integration.rs`, `crates/octopai-node/tests/background_tasks.rs`, `crates/octopai-node/tests/functional_all_routes.rs`, `crates/octopai-node/tests/limits_and_lifecycle.rs`, `crates/octopai-node/tests/links.rs`, `crates/octopai-node/tests/node_hardening.rs`, `crates/octopai-node/tests/regression_security.rs`, `crates/octopai-node/tests/session_csrf.rs`, `crates/octopai-node/tests/task_pipeline.rs`
