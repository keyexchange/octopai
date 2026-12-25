# OctopAI v1.1.1 IV&V Code Coverage Report

**Audit Date:** 2026-12-25  
**Sources (Verified):**
- Rust: `cargo-llvm-cov 0.9.4` on `rustc 1.100.1` inside Podman (`localhost/octopai-link-dev:1`, default workspace features, `309` passed / `1` ignored; [b-llvm-cov.log](logs/b-llvm-cov.log), [b-llvm-cov-summary.txt](logs/b-llvm-cov-summary.txt), [b-llvm-cov.lcov](logs/b-llvm-cov.lcov))
- Web: `npx vitest run --coverage` (`@vitest/coverage-v8`, `12` test files / `101` passed; [d-vitest.log](logs/d-vitest.log), [d-post-ci-verify.log](logs/d-post-ci-verify.log), [coverage-summary.json](../../web/coverage/coverage-summary.json), [d-uncovered.log](logs/d-uncovered.log))

---

## 1. Rust Workspace Coverage (`cargo-llvm-cov`, Default Features)

- **Workspace Totals (Verified):** **90.12%** Lines (`19,686 / 21,843`), **86.38%** Regions (`22,229 / 25,733`), **75.97%** Functions (`1,710 / 2,251`).
- **Branch Coverage (Not verified):** `cargo llvm-cov --workspace --locked --branch --summary-only` exited `101` (`error: the option Z is only accepted on the nightly compiler`; `--branch` requires Rust nightly).
- **Feature-Gated Exclusion (Verified):** `octopai-link/src/drivers/ble.rs` is gated behind `--features ble` and is excluded from the default-feature workspace coverage run (`--all-features` compiled and passed `104` tests in [b-test-ble.log](logs/b-test-ble.log)).

### Per-Crate Coverage

| Crate | Lines | Missed / Total Lines | Regions | Missed / Total Regions | Functions | Missed / Total Functions | Branch Coverage |
|---|---:|---:|---:|---:|---:|---:|---|
| `octopai-bft` | `94.49%` | 74 / 1,344 | `95.97%` | 62 / 1,537 | `98.48%` | 1 / 66 | Not verified (stable) |
| `octopai-codec` | `97.48%` | 42 / 1,669 | `98.23%` | 39 / 2,203 | `90.32%` | 12 / 124 | Not verified (stable) |
| `octopai-crypto` | `93.52%` | 76 / 1,172 | `93.52%` | 77 / 1,189 | `79.80%` | 20 / 99 | Not verified (stable) |
| `octopai-fabric` | `94.04%` | 93 / 1,560 | `94.92%` | 107 / 2,106 | `88.33%` | 14 / 120 | Not verified (stable) |
| `octopai-ledger` | `96.00%` | 39 / 975 | `95.94%` | 41 / 1,009 | `92.31%` | 3 / 39 | Not verified (stable) |
| `octopai-link` (default) | `97.71%` | 59 / 2,574 | `96.28%` | 121 / 3,253 | `99.47%` | 2 / 375 | Not verified (stable) |
| `octopai-memory` | `96.59%` | 24 / 704 | `97.45%` | 26 / 1,018 | `93.88%` | 6 / 98 | Not verified (stable) |
| `octopai-node` | `84.74%` | 1,735 / 11,373 | `76.60%` | 3,019 / 12,903 | `63.19%` | 483 / 1,312 | Not verified (stable) |
| `octopai-sandbox` | `96.82%` | 15 / 472 | `97.67%` | 12 / 515 | `100.00%` | 0 / 18 | Not verified (stable) |
| **Workspace Total** | **`90.12%`** | **2,157 / 21,843** | **`86.38%`** | **3,504 / 25,733** | **`75.97%`** | **541 / 2,251** | **Not verified** |

### Per-File Breakdown (`octopai-link` and `octopai-node`)

| File | Regions | Functions | Lines |
|---|---:|---:|---:|
| `octopai-link/src/cert.rs` | 97.18% | 97.83% | 98.03% |
| `octopai-link/src/drivers/stream.rs` | 94.66% | 100.00% | 95.90% |
| `octopai-link/src/drivers/udp.rs` | 85.00% | 100.00% | 93.10% |
| `octopai-link/src/engine.rs` | 97.95% | 100.00% | 98.05% |
| `octopai-link/src/frame.rs` | 99.01% | 100.00% | 100.00% |
| `octopai-link/src/limits.rs` | 99.52% | 100.00% | 99.31% |
| `octopai-link/src/link.rs` | 100.00% | 100.00% | 100.00% |
| `octopai-link/src/mesh.rs` | 91.40% | 97.44% | 95.49% |
| `octopai-link/src/node.rs` | 94.61% | 100.00% | 97.67% |
| `octopai-link/src/packet.rs` | 98.74% | 100.00% | 99.09% |
| `octopai-node/src/bin/octopai-cli.rs` | 28.28% | 31.25% | 59.05% |
| `octopai-node/src/config.rs` | 77.42% | 76.56% | 79.98% |
| `octopai-node/src/db.rs` | 75.21% | 88.68% | 94.58% |
| `octopai-node/src/error.rs` | 97.22% | 100.00% | 100.00% |
| `octopai-node/src/lib.rs` | 100.00% | 100.00% | 100.00% |
| `octopai-node/src/links.rs` | 81.25% | 91.23% | 88.20% |
| `octopai-node/src/main.rs` | 0.00% | 0.00% | 0.00% |
| `octopai-node/src/pipeline.rs` | 85.60% | 63.24% | 89.48% |
| `octopai-node/src/routes_auth.rs` | 74.82% | 53.12% | 82.83% |
| `octopai-node/src/routes_exchange.rs` | 71.28% | 50.00% | 79.66% |
| `octopai-node/src/routes_fabric.rs` | 75.99% | 55.93% | 85.27% |
| `octopai-node/src/routes_protocols.rs` | 78.51% | 62.98% | 80.83% |
| `octopai-node/src/routes_quality.rs` | 69.05% | 48.98% | 78.03% |
| `octopai-node/src/state.rs` | 83.81% | 68.00% | 90.18% |

### Uncovered Rust Regions That Matter (Verified in `b-llvm-cov.lcov`)

1. **`crates/octopai-node/src/main.rs` (`0/180` lines, `0/17` functions):** CLI flags (`--bind`, `--node-id`, `--data-dir`, `--tls-cert`, `--tls-key`), `rustls` TLS 1.3/1.2 acceptor, `10s` handshake timeout, `1,024` connection semaphore, and `SIGINT`/`SIGTERM` graceful `drain_tasks` loop have zero automated test execution (verified manually in Area C `c-live-node.log`).
2. **`crates/octopai-node/src/bin/octopai-cli.rs` (`95/232` missed lines):** Only `links` is executed by automated tests (`tests/links.rs:428`); HTTP API client subcommands (`run_api`), `warn_if_insecure_key_transport` (`L182-204`), and `read_json_checked` (`L206-214`) are uncovered in `cargo test` (verified manually in `c-cli.log`).
3. **`crates/octopai-node/src/routes_protocols.rs` (`274` missed lines):** `handle_voice_socket` Binary PCM & Text `"turn"` dispatch/RBAC branches (`L1461-1525`), `WS_MAX_MESSAGE_BYTES` (`256 KiB`), `WS_IDLE_TIMEOUT` (`60s`), `WS_SEND_TIMEOUT` (`10s`), `probe_peer` outbound HTTP failure/unreachable DB update (`L1059-1090`), and static file fallback helpers (`L1554-1693`) contain large uncovered blocks.
4. **`crates/octopai-node/src/routes_quality.rs` (`67` missed lines):** `list_model_prices` (`GET /api/v1/model-prices`, `L182-194`) has `0` hits in `b-llvm-cov.lcov`.
5. **`crates/octopai-node/src/db.rs` (`94` missed lines, `375` missed regions):** `list_escrows_for_workspace` (`L1136-1158`) has `0` hits in `b-llvm-cov.lcov`.
6. **`crates/octopai-node/src/state.rs` (`123` missed lines):** `can_see_mesh_event` (`L90-98`) cross-workspace SSE event filter has `0` hits in `b-llvm-cov.lcov`.
7. **`crates/octopai-node/src/config.rs` (`172` missed lines):** Several `OCTOPAI_*` env overrides in `apply_env` (`L528-699`) are uncovered by unit tests.
8. **`crates/octopai-fabric/src/lib.rs` (`93` missed lines):** `resolve_and_check_addrs` and `resolve_and_pin_client` (`L730-795`) `lookup_host` multi-IP DNS pinning paths are uncovered in unit tests (node tests pass `127.0.0.1` IP literals).
9. **`crates/octopai-memory/src/lib.rs` (`24` missed lines):** Public helper `hamming_similarity` (`L129-136`) has `0` hits.
10. **`crates/octopai-link/src/drivers/ble.rs` (excluded from default coverage):** Live BlueZ D-Bus `Peripheral` and `btleplug` `Central` GATT I/O paths are untested against D-Bus/hardware.

---

## 2. Web Frontend Coverage (`web/`, Vitest + V8)

- **Overall Totals (Verified in `web/coverage/coverage-summary.json`):**
  - **Statements:** `98.42%` (`8,956 / 9,099`)
  - **Branches:** `88.46%` (`2,509 / 2,836`)
  - **Functions:** `85.46%` (`388 / 454`)
  - **Lines:** `98.42%` (`8,956 / 9,099`)

| File | Stmts | Branch | Funcs | Lines |
|---|---:|---:|---:|---:|
| `src/App.tsx` | 95.16% (689/724) | 87.28% (199/228) | 83.33% (30/36) | 95.16% (689/724) |
| `src/components/ArmInspectorDrawer.tsx` | 99.57% (236/237) | 94.23% (49/52) | 100.00% (6/6) | 99.57% (236/237) |
| `src/components/AuthScreen.tsx` | 100.00% (287/287) | 95.55% (86/90) | 100.00% (6/6) | 100.00% (287/287) |
| `src/components/CommandPalette.tsx` | 98.95% (189/191) | 93.65% (59/63) | 100.00% (10/10) | 98.95% (189/191) |
| `src/components/ErrorBoundary.tsx` | 97.72% (43/44) | 85.71% (6/7) | 100.00% (5/5) | 97.72% (43/44) |
| `src/components/FabricMap.tsx` | 99.63% (274/275) | 96.29% (52/54) | 100.00% (4/4) | 99.63% (274/275) |
| `src/components/Modal.tsx` | 96.35% (185/192) | 86.00% (43/50) | 87.50% (7/8) | 96.35% (185/192) |
| `src/components/Primitives.tsx` | 99.19% (247/249) | 98.78% (81/82) | 100.00% (15/15) | 99.19% (247/249) |
| `src/components/ToastHost.tsx` | 100.00% (44/44) | 100.00% (9/9) | 100.00% (2/2) | 100.00% (44/44) |
| `src/lib/api.ts` | 100.00% (427/427) | 97.26% (178/183) | 100.00% (86/86) | 100.00% (427/427) |
| `src/lib/format.ts` | 100.00% (434/434) | 98.91% (274/277) | 100.00% (38/38) | 100.00% (434/434) |
| `src/lib/presets.ts` | 100.00% (266/266) | 100.00% (8/8) | 100.00% (1/1) | 100.00% (266/266) |
| `src/lib/sse.ts` | 100.00% (91/91) | 98.68% (75/76) | 100.00% (1/1) | 100.00% (91/91) |
| `src/lib/theme.ts` | 100.00% (23/23) | 100.00% (10/10) | 100.00% (2/2) | 100.00% (23/23) |
| `src/lib/types.ts` | 100.00% (0/0) | 100.00% (1/1) | 100.00% (1/1) | 100.00% (0/0) |
| `src/views/CodecsView.tsx` | 100.00% (598/598) | 90.43% (104/115) | 85.71% (18/21) | 100.00% (598/598) |
| `src/views/ConsensusView.tsx` | 98.19% (545/555) | 84.29% (204/242) | 85.00% (17/20) | 98.19% (545/555) |
| `src/views/ExchangeView.tsx` | 98.07% (865/882) | 81.66% (196/240) | 62.00% (31/50) | 98.07% (865/882) |
| `src/views/FabricView.tsx` | 97.72% (430/440) | 76.36% (84/110) | 100.00% (7/7) | 97.72% (430/440) |
| `src/views/MemoryView.tsx` | 97.08% (467/481) | 84.07% (95/113) | 90.00% (18/20) | 97.08% (467/481) |
| `src/views/ProtocolsView.tsx` | 98.24% (671/683) | 86.23% (238/276) | 71.79% (28/39) | 98.24% (671/683) |
| `src/views/RouterView.tsx` | 98.34% (773/786) | 82.37% (201/244) | 77.27% (17/22) | 98.34% (773/786) |
| `src/views/SandboxView.tsx` | 97.51% (471/483) | 88.19% (127/144) | 80.00% (12/15) | 97.51% (471/483) |
| `src/views/SettingsView.tsx` | 99.15% (701/707) | 80.24% (130/162) | 66.66% (26/39) | 99.15% (701/707) |
| **Web Total** | **98.42% (8,956/9,099)** | **88.46% (2,509/2,836)** | **85.46% (388/454)** | **98.42% (8,956/9,099)** |

### Uncovered Web Regions That Matter (Verified in `d-uncovered.log`)

- `ExchangeView.tsx` (`62.00%` functions) and `SettingsView.tsx` (`66.66%` functions): unexercised inline `onChange` and modal/form cancel callbacks (`L228-233`, `L482-488`, `L628`, `L866-868` in `ExchangeView.tsx`; `L171`, `L347`, `L475`, `L583` in `SettingsView.tsx`).
- `ProtocolsView.tsx` (`71.79%` functions): `ws.onmessage` `{ type: "error" }` branch (`L333-334`), speech recognition `onerror`/`onend` handlers (`L348-355`, `L394-396`), and blank-input early returns (`L193`, `L238`).
- `App.tsx` (`95.16%` lines, `83.33%` functions): `dismissToast` / toast auto-expiry (`L136-160`), pulse timer cleanup (`L173-179`), and `refreshStatus` failure catch (`L191-192`).
- `Modal.tsx` (`96.35%` lines, `87.50%` functions): nested-dialog stack checks (`L27-28`, `L71-73`) and empty-container focus fallback (`L54-55`).
- Note: `web/vite.config.ts:79-88` defines no `coverage.thresholds`, so CI does not fail on coverage drops.
