# Attempt to disprove the OctopAI 1.1.1 audit report

Date: 2026-12-25. Reviewer: Claude Opus 5.6, separate session. Target: `ivv/2026-12-25/report.md`.

The No-Go recommendation survives. The statement "0 Critical" does not survive a literal reading of the severity rules the audit was given, and the report misses a security control that `SECURITY.md` lists as implemented but the code does not enforce. No finding I checked was invented. The errors mostly make the project look better than the evidence supports.

## Statements that fail

### 1. "0 Critical" departs from the severity rules, and the report does not say so
Verified. The audit prompt lists "a documented feature that does not exist" as Critical. IVV-A-01 is that case: `docs/USER_GUIDE.md:162` says admin API keys can be minted with `octopai-cli`, and the command list in `octopai-cli.rs` has no such command. The challenger kept it at High because an API route does the same job (`areas/challenger-pass.md`, row A-H1). That may be sensible, but `report.md` never tells the reader the rule was set aside.

Correction: 1 Critical and 3 High as the rules are written, or state the exception in the opening paragraph.

### 2. A security control marked implemented is not enforced, and the audit missed the claim
Verified by reading the code; I did not run a purchase.
- `SECURITY.md:67` marks double-spend protection `IMPLEMENTED` "with `402` challenge nonce & 10-minute expiry". `docs/ECONOMICS.md:176` also lists "nonce & expiry" as implemented.
- `routes_exchange.rs:669-670` generates both values. `purchase_product` reads neither: `x402_nonce` is marked as dead code at line 697, and there is no check of the challenge expiry.
- `docs/ECONOMICS.md:117` says only that single-use tracking is not enforced.
- No audit file cites `SECURITY.md:67`. IVV-C-01 records the unused field as Medium, against `API_REFERENCE.md` only.

Correction: add `SECURITY.md:67` to the traceability matrix as Contradicted and raise IVV-C-01 to at least High. Balance checks and signed receipts still work, so this does not show that funds can be double-spent.

### 3. "42 Implemented and tested" is too high
Verified against `traceability.csv` and `b-llvm-cov.lcov`.
- PROT-07 (voice WebSocket) is still marked tested. Its turn-handling code, `routes_protocols.rs:1461-1525`, was never executed by the tests. API-10 and LIM-07 were downgraded for that same code.
- API-09, ARCH-07 and SEC-03 are still marked tested, although the challenger listed all three as discrepancies and their own notes describe the gap. The report mentions only the six rows that were changed.

Correction: 38 tested and 18 partly implemented if the audit applies its own standard evenly.

### 4. Two CI findings with the same cause have different severities
Verified. IVV-F-01 and IVV-F-02 are High because "a gate that CI does not enforce" is High. IVV-F-03 (version lockstep, minimum Rust version, coverage thresholds) is also about gates CI does not enforce, but is Medium and was never challenged. `AGENTS.md` requires version lockstep.

Correction: raise IVV-F-03 to High, or explain the difference.

### 5. The report omits a Windows fix made while the audit was running
Verified that the fix exists; the failure itself is inferred.
- Commit `6ead3d04` on `feat/radio-links` (12:22, during the audit) is titled "give links commands enough stack for ML-DSA on Windows". It moves those commands to a thread with an 8 MiB stack because Windows gives a program's first thread 1 MiB.
- The audited tree does not contain it. No audit file mentions it.
- CI runs the workspace tests on Windows, so the audited tree probably fails there in debug builds. I did not run Windows or query GitHub.

The report does list Windows as not verified, but it does not mention this evidence.

### 6. Seven exit codes in `gates.md` have no recorded source
Verified. `gates.md` says it lists the "exact observed exit code". These logs contain no exit code, yet the primary table shows `0`: `f-actions-sha`, `h-config-parity`, `h-k8s-validate`, `h-ops-checks`, `i-hygiene-scan`, `i-jj-diff-scan`, `i-plain-copy`. The prompt required the exit code to be saved with each log. The contents look like successful runs, but the codes are unproven.

### 7. Smaller errors
- **chrono:** the opening paragraph says `cargo audit` fails on both advisories. It fails only on `curve25519-dalek`; `chrono` is an allowed warning. `cargo deny` fails on both.
- **File coverage:** "255/255 (100%)" has no file-to-area list behind it. Two tracked files, `archive/README_v0.0.0_20261216T024943Z.md` and `archive/gitignore_v0.0.0_20261216T024943Z`, are not named in any audit document, or in any log apart from the VCS listings and coverage data, which I excluded. At best they were covered by repo-wide scans.
- **Changelog:** the challenger says commit `c879bb6e` is missing from `[Unreleased]`. Its proxy, rate-limit, memory-search and review-verdict changes are there. Area I had this right: only some of its items are missing.
- **Gate failures:** the No-Go reasons mix project faults with limits of this Mac or toolchain: no compose provider, a local lockfile, and branch coverage needing nightly Rust. The recommendation does not depend on those.

## Statements I tried to break and could not

| Statement | Check | Result |
|---|---|---|
| 66 findings: 4 High, 32 Medium, 30 Low | Recounted `findings.csv` | Matches |
| 65 claims split 42 / 14 / 4 / 4 / 1 | Recounted `traceability.csv` | Counts match; see item 3 for the statuses |
| Log hashes in `gates.md` | Rehashed all 128 logs | 128 match, none missing or unlisted |
| 310 Rust tests pass, 1 ignored | Reran the suite in Podman with the repo mounted read-only | Same result, exit 0 |
| 101 web tests, 98.42% lines, 88.46% branches | Read the logs | Matches one of three runs; the others differ by up to 0.1 points |
| 90.12% Rust line coverage | Read the summary | Matches |
| Clean build matches the image binaries | Compared hashes in the two logs | Identical |
| Key revocation example returns 403 | Read the code and the live log | Confirmed |
| CI has no dependency audit or container build | Read `ci.yml` | Confirmed |
| 255 tracked files outside `ivv/` | `jj file list` | Matches |
| No private keys, internal hosts or local paths in tracked files | Pattern search of current files | No hits |
| Sampled lesser findings: B-02, C-02, D-02, E-02 to E-05, F-04, H-02, H-03 | Read the cited code and files | All confirmed |

## What I did not check
- Web tests, the image build, the dependency audits and the live node were not rerun. I relied on the saved logs.
- Most Medium and Low findings outside the sample above.
- History scans for secrets, and anything on GitHub.

## Rules followed
No tracked project file was edited, and nothing was committed or pushed. Jujutsu was run with `--ignore-working-copy`, so it took no snapshots. Output is limited to this folder. The test log is `logs/rust-test-rerun.log`.
