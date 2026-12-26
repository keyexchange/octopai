# Changelog

**Authors:** [Ash Mozano](https://github.com/amozano) and [Lars Mæhlum](https://github.com/maehluml) · **Version:** `2.0.0` · **License:** [Apache-2.0](LICENSE)

All notable changes to **OctopAI** are recorded in this file. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning 2.0.0](https://semver.org/spec/v2.0.0.html).

> **TL;DR**
> - **`2.0.0` (2026-12-26)** has breaking changes. **Back up before you upgrade: `1.x` cannot use a database that `2.0.0` has written to.** Buying a product now needs the single-use nonce from a `402` response. The node refuses to start if its config file has an unknown key. API keys can no longer change a password. Sandbox limits outside the allowed range are refused. New ledger entries also protect their task or product reference and their mandate, and old entries still verify. New are background tasks with cancel and safe retries, a daily limit on real spending, encrypted direct links between devices (**not yet tested on radio hardware**), trust scores that follow reviews, and Studio screens for them. Read the upgrade notes before updating a node or a client.
> - **`1.1.1` (2026-12-23)** is a security and bug-fix release. Self-service registration is now off by default, task capability names and several per-workspace resources are limited, a password change revokes API keys, chain verification stays valid when validators are added, and the container build uses a Rust compiler new enough for the locked dependencies with all images pinned by digest. The Studio UI shows exact prices and gains keyboard and screen-reader fixes, and the docs site calculator and documentation are corrected to match the code. Read the upgrade notes before updating a node.
> - **`1.1.0` (2026-12-22)** introduces detached task execution with crash recovery, atomic mandate reservations, fenced reference grounding, dated real-USD cost tracking, versioned append-only arm briefs, optional parallel multi-arm answer review, broad security and IV&V hardening, updated dependencies (`vite` `7.3.8`, `vitest`, `react` `19.1.10`, `lz4_flex` `0.11.7`), and Podman-first documentation and manifests.
> - **`1.0.1` (2026-12-17)** is a security, correctness, UI accessibility, documentation, and deployment hardening patch release across the 8-crate Rust workspace (source edits in 6 crates; `octopai-memory` and `octopai-sandbox` version-bumped in lockstep), the React 19 Studio UI, the Docs SPA, and container/systemd/Kubernetes manifests.
> - **`1.0.0` (2026-12-15)** is the first complete, standalone release of OctopAI, turning the March 2026 [Blueprint for a Cognitive Fabric (v1)](docs/Blueprint%20for%20a%20Cognitive%20Fabric%20%28v1%29.pdf) into an 8-crate safe-Rust workspace, `octopai-node`, `octopai-cli`, React 19 Studio UI, and offline-capable interactive documentation SPA.
> - Optional external runtimes (Firecracker host orchestration, native Zenoh/NATS/Iggy transports, live Substrate parachain submission, external STT/TTS, OAuth2/OIDC, WebAuthn MFA) remain clearly scoped as `PLANNED` on the post-`1.0.0` roadmap.

---

## [Unreleased]

---

## [2.0.0] - 2026-12-26

### Upgrade Notes

- **Breaking API change (`POST /api/v1/marketplace/products/{id}/purchase`):** `x402_nonce` is now required and enforced server-side. Callers must first request a `402 Payment Required` challenge from `GET /api/v1/marketplace/products/{id}/access` and pass the returned `nonce` within 10 minutes. Missing, unknown, expired, or wrong-product nonces return `400`; nonces issued to another user or workspace return `403`; replayed nonces or dynamic price increases after the challenge return `409` (buyers are never charged more than the challenge stated). Nonces are stored BLAKE3-hashed in a new `x402_challenges` table (added automatically via the existing `migrate_v1_1` migration on startup; bounded to 32 open challenges/user and 10,000 total) and consumed in the same SQLite transaction as the ledger entries so failed purchases do not burn them.
- **Breaking: strict configuration parsing (`deny_unknown_fields`):** Unknown or misspelled keys in TOML configuration files (`AppConfig` and every nested section) are now rejected fail-closed at startup instead of being silently ignored. Before upgrading, remove any stale or misspelled keys from your `production.toml` or custom config file.
- **Breaking: password rotation requires a browser session:** `POST /api/v1/auth/password` now rejects `Authorization: Bearer oct_...` API keys with `403 Forbidden`, matching `POST /api/v1/auth/api-keys` and `/revoke`.
- **Breaking: back up before upgrading, and restore that backup to go back.** New ledger entries use a hash that also covers their task or product reference and their mandate. Old entries keep their hash and signature and still verify; `legacy_hash_entries` in `GET /api/v1/ledger/verify` says how many there are. `1.x` cannot verify the new entries: on an upgraded database it reports an invalid ledger and `/readyz` answers `503`, but it still accepts writes, so do not run it there. The data format is now `3`, and the node refuses to open a database with a newer format.
- **Breaking: sandbox limits are checked.** `POST /api/v1/sandbox/execute` and the MCP tool answer `400` or an error when `fuel_limit` is not 100 to 5,000,000 or `max_memory_pages` is not 1 to 64. Such values used to be changed silently to the nearest allowed one.
- **Breaking for Rust code that uses the crates:** `octopai_ledger::compute_entry_hash` takes `ref_id` and `mandate_id`, and the old form is `compute_entry_hash_v1`; `sign_payment_token` returns a `Result`; `octopai_codec::encode_toon` and `octopai_memory::pack_archival` are gone, use `try_encode_toon` and `try_pack_archival`; `octopai_sandbox::execute_wasm` rejects limits outside the allowed range.
- **Trusted proxies:** `::/0` and other wide IPv6 ranges in `trusted_proxies` no longer cover proxies that connect over IPv4. If you rely on that, list the IPv4 ranges separately (`0.0.0.0/0` covers all of them). Otherwise all clients behind such a proxy share one rate limit.
- **Rate limits:** `OCTOPAI_RATE_LIMIT_PER_MINUTE=0` and `OCTOPAI_AUTH_RATE_LIMIT_PER_MINUTE=0` now stop the node at startup, as `0` in the config file already did. Values below 10 and 5, which used to be raised to those minimums, are now applied as written.
- **Memory search:** queries over 8,192 bytes are refused (`400`; an error result over MCP). A search that finds no free slot within 5 seconds gets `429` (over MCP, an error result).
- **Review verdicts:** an approval inside a code fence counts only if the fence is closed and labelled `json` or not labelled at all. Otherwise it counts as an abstention.
- **Roadmap labels:** planned features move from `v1.2.x`, `v1.3.x`, and `v1.4.x` to `v2.1.x`, `v2.2.x`, and `v2.3.x`. Their content is unchanged.

### Added

- **Rejected answers lower an arm's trust:** when reviewers reject an answer, the answering arm's trust score drops by `0.02`; when they approve it, it rises by `0.005`. Previously a rejection left trust unchanged, so an arm that was often rejected kept its routing score. Tasks completed without an approving review still add `0.002`. Provider failures and missed quorums do not change trust. Only tasks in the default workspace count.
- **Limit on free rejections:** a refunded rejection costs an `agent` caller nothing, so only some of them lower trust: 3 per user and arm in 24 hours (`trust.free_rejections_per_day`), plus one for each task that user completed on that arm. Rejections that are paid for, and those made with the `operator` or `admin` role, always count.
- **Trust settings:** the amounts, bounds, slash penalty, and rehabilitation floor were fixed in the code and are now in a `[trust]` config section with `OCTOPAI_TRUST_*` overrides. Apart from the review changes above, the defaults match the old values. Out-of-range values stop the node at startup.
- **Reviewers that always reject:** `GET /api/v1/reviews/stats` flags a reviewer with at least 20 approve or reject verdicts and no approvals (`always_rejects`), since such a reviewer now lowers other arms' trust.
- **Background tasks:** `POST /api/v1/tasks` starts a task and answers at once with its ID, so work can take longer than the 60-second request limit. Background tasks have their own slots and time limit in a new `[background]` config section, and an `Idempotency-Key` header makes retries safe.
- **Cancel:** `POST /api/v1/tasks/{id}/cancel` stops a running task and refunds its fee. A2A `tasks/cancel` now does the same. At shutdown, background tasks are stopped and refunded right away instead of at the next start.
- **Daily spend limit:** `providers.daily_spend_limit_usd_micros` (`OCTOPAI_DAILY_SPEND_LIMIT_USD_MICROS`) caps the real cost of model calls in any 24 hours. Mandates limit KEX, which is given back when a task fails or is rejected, so retries could spend real money without end. The default `0` keeps the old behaviour.
- **Web Studio screens for quality, costs, direct links, and background tasks:** added a **Quality & Costs** tab in Settings (model pricing, arm briefs, arm default models, reviewer calibration, and recent external model calls), a **Direct Links** tab in Protocols (`GET /api/v1/links`), and background task submission (`POST /api/v1/tasks`) plus cancellation (`POST /api/v1/tasks/{id}/cancel`) in Router Studio.
- **Direct links between devices:** the new crate `octopai-link` carries encrypted messages between enrolled devices over UDP and serial streams, using several links at once and other enrolled devices as relays. A Bluetooth LE driver is included behind the `ble` feature. Tested on loopback, in-memory streams and pseudo-terminals. **No radio hardware has been tested yet**, neither LoRa modems nor Bluetooth. Session keys are not post-quantum, and there is no protection against jamming. See `docs/RADIO_LINKS.md`.
- **Events between nodes:** a new `[links]` config section, off by default, carries events for chosen key expressions between nodes. They arrive with the type `link`. `GET /api/v1/links` shows each device and link, and `octopai-cli links` makes keys and certificates.
- **Session-bound CSRF tokens:** `GET /api/v1/auth/csrf` binds the CSRF token hash (`sessions.csrf_hash`) to the active server-side session so tokens cannot be reused across sessions (resolving the `1.1.1` deferral note).
- **CI and deployment baseline:** added `.github/workflows/ci.yml` for Linux and Windows checks, raised Kubernetes `terminationGracePeriodSeconds` and systemd `TimeoutStopSec` to `75` seconds, set `octopai-tls` secret `defaultMode: 288` (`0440`), and added RFC 6962 Merkle proof and `CapabilityGrant` delegation tests in `octopai-crypto`.

### Fixed

- **Web Studio role gating, loading states, and validation:** disabled Voice WebSocket turns for non-operator roles and surfaced `{ "type": "error" }` WebSocket frames visibly, enforced the 100 ukex (`0.0001 KEX`) minimum product price in ExchangeView, decoupled Settings Users and Audit loading, added initial loading indicators and blank-form validation errors across Settings, Protocols, Router, and Fabric views, added role-requirement hints on disabled actions, and fixed React `act(...)` warnings in Vitest.
- **Blank model prices:** the Studio saved an empty price field as `0`, which the daily spend limit treats as a free model. Both prices must now be entered; `0` still works when typed. Prices saved this way earlier stay in effect, so check for unexpected `$0.0000` rates and add the right price.
- **Repeated background submits:** the Studio sends an `Idempotency-Key`, so submitting again after a lost reply no longer starts and charges a second task.
- **Arm briefs in the Studio:** a slow or failed load could leave one arm's brief and default model in the form of another, where saving stored them on the wrong arm.
- **Buying a product twice:** a workspace with two open purchase challenges could pay for the same product twice. The second purchase now gets `409`.
- **`octopai-cli links issue --out`** no longer overwrites a file that is not a certificate, such as a device's private key.
- **Studio status and errors:** running tasks update by themselves, cancelling reports what really happened, the Quality & Costs tab shows failed loads instead of "no data", events from other nodes appear in live activity, and the Direct Links tab names only UDP and serial, which are what the node supports.
- **Trust bounds:** `trust.min` and `trust.max` now also apply at startup, to new arms, and when an arm is rehabilitated. Stored scores outside the bounds are permanently changed to fit at startup, with a warning in the log.
- **Slashed arms:** an arm slashed during its own task no longer also gets the trust increase for completing it.
- **Reviewers that never reject:** `never_rejects` in `GET /api/v1/reviews/stats` counts only approve and reject verdicts, so a reviewer that mostly abstains is no longer flagged.
- **Cut-off answers:** an answer that stopped at the output limit was marked `completed`, paid, and raised the arm's trust. It now has status `truncated`, the fee is refunded, trust is unchanged, and no reviewers are paid for it. Task records also show `stop_reason`.
- **Ollama cloud models:** models named `:cloud` or `-cloud` were treated as local because Ollama serves them on a local address, so `memory_sharing = "local_only"` sent them workspace memories. They now count as cloud models.
- **Replies without text:** the tokens and cost of a reply that contained no text were lost. They are now recorded on the failed call.
- **Answers in several parts:** only the first text part of an Anthropic or Gemini answer was kept. All parts are now joined.
- **MCP `2026-07-28`:** the endpoint claimed this version but lacked `server/discover` and the required `resultType`, `ttlMs`, and `cacheScope` fields. `initialize` now answers with `2025-11-25`, the last version that has it, notifications get `202`, a missing resource gives `-32602`, and an unsupported version gives `-32022`.
- **Repeated A2A messages:** sending a `message.messageId` again ran and charged a second task. It now returns the first one. A2A tasks are recorded before the work starts, so a caller that disconnects can still find the result.
- **Partial reviews:** reviews of answers longer than 12,000 characters are marked `answer_truncated`.
- **Vectors of different length** are no longer compared as if they matched.
- **Memory search under load:** scoring no longer blocks other requests, and the number of searches that run at once is limited (one per CPU, from 2 to 8), so a burst of searches cannot use up the node's memory. Tasks wait for a free slot instead of failing.
- **Leftover rollback journal:** a database with a rollback journal left by a crash is recovered at startup.
- **Database file mode:** on Unix, the database file is set to `0600` before the identity keys are written to it, not after.
- **Model ID validation & built-in Wasm refresh:** aligned non-Gemini model ID validation across `POST /api/v1/providers` and `POST /api/v1/arms/{id}/model`, and refreshed built-in Wasm module bytecode on startup so upgraded nodes pick up kernel fixes.
- **Rust crypto & SQLite dependency upgrades:** upgraded `fips204` to `0.5.2`, upgraded `rusqlite` to `0.44` (bundling SQLite `>= 3.54.0`), and replaced `rustls-pemfile` with `rustls::pki_types::pem::PemObject`.
- **Cryptography and web test dependencies:** upgraded `ed25519-dalek` to `3.0.0` (removing `curve25519-dalek 4.1.3` / `RUSTSEC-2026-0620` and standardizing on `curve25519-dalek 5.1.0`), moved `serde_json` to `[dev-dependencies]` in `octopai-bft`, upgraded web dev dependencies (`vitest` `5.1.2`, `@vitest/coverage-v8` `5.1.2`, `jsdom` `29.1.1`, `tailwindcss` `4.3.5`, `@tailwindcss/vite` `4.3.5`) to clear npm audit advisories, and added `cargo-deny`, `npm audit`, MSRV `1.89`, container build, manifest validation, version lockstep, and Rust/web coverage thresholds to CI.

---

## [1.1.1] - 2026-12-23

Security and bug-fix release. No new features.

### Upgrade Notes

- **Registration is off by default.** `security.allow_public_registration` now defaults to `false`. To keep self-service sign-up, set it to `true` (or `OCTOPAI_ALLOW_PUBLIC_REGISTRATION=true`). `config/local_mesh.toml` still turns it on for local development; the Compose file shows the line to uncomment. When it is on, `security.max_registered_workspaces` (default `100`) caps the number of self-registered workspaces.
- **API keys:** changing a password now revokes that user's API keys, and an API key can no longer create or revoke API keys (use a signed-in session). Scripts that rotate keys with a key need a session instead.
- **Stricter input:** task `capability` names are limited to 64 letters, digits, `_`, `-`, and `.`. Each workspace is limited to 2,000 memories (16 MiB), 50 uploaded Wasm modules, 100 active mandates, and 200 products; product summaries are limited to 500 characters and categories to 40. Requests beyond these return `400`.
- **Streams:** event streams and voice sockets are limited to 8 per user and 256 per node (`security.max_streams_per_user`, `security.max_streams_total`); more return `429`.
- **Startup checks:** the node now stops at startup on a rate limit of `0`, a non-numeric rate-limit or stream setting, or a `trusted_proxies` entry that is malformed or ambiguous. That includes entries with address bits beyond the prefix, such as `10.0.0.1/8` (write `10.0.0.0/8`), which `1.1.0` accepted, and IPv4-mapped addresses with a prefix shorter than `/96`.
- **Databases:** databases are stamped with a data format marker. A database written by `1.0.x` that still holds BFT blocks or mandates is refused at startup with instructions and left unchanged (those records were signed in a format `1.1.x` does not accept). Databases created or already opened by `1.1.0` open normally.
- **A2A:** `message/send` failures are returned as HTTP `200` with a JSON-RPC `error` object instead of an HTTP error status.
- **Product list:** `GET /api/v1/products` returns at most 200 products (default 100, `?limit=`).

### Security

- **Capability names:** long or free-form text in a task's `capability` could be written into the shared BFT chain and shown in other workspaces' event feeds. Capability names are now validated on every entry point, and BFT topics are length-limited where they are stored.
- **Registration:** self-service registration is off by default and capped (see the upgrade notes). Previously a default install let anyone create operator accounts, each with a 10 KEX starting grant, without limit.
- **Rate limiter:** a full limiter table no longer refuses every new client; it drops its quietest entries instead, and a client at its limit keeps its record while any other record can be dropped. IPv6 clients are limited per `/64`. IPv4-mapped entries in `trusted_proxies` match, and malformed or ambiguous entries stop the node at startup. Known limit: when the table is full (10,000 clients), records of clients still below their limit can be dropped, so a client that spreads its requests while thousands of other addresses arrive can exceed its limit.
- **API keys and sessions:** a password change revokes the user's API keys in the same transaction that ends their sessions. API keys cannot mint or revoke keys.
- **Streams:** event streams and voice sockets are capped per user and per node. Their slots are released within about 30 seconds of logout, deactivation, expiry, or key revocation, even when the client has stopped reading, and voice sockets close when idle for 60 seconds, sent more than 50 frames in a second, or unable to accept a send for 10 seconds.
- **Per-workspace limits** on memories, uploaded Wasm modules, spending mandates, and marketplace products; the memory list no longer loads every embedding while holding the database lock.
- **Audit log:** rows can no longer be updated or deleted at the database level, and a failed audit write is logged instead of dropped.
- **Workspace separation:** workspaces other than the operator's no longer see which provider and model each arm uses or which MCP servers are registered.
- **Node identity:** loading an identity rejects an ML-DSA public key that does not belong to the secret key.

### Fixed

- **Chain verification after adding validators:** `verify_chain` compared every block's quorum with today's validator count, so adding two arms to the default eight marked all earlier blocks invalid for good. History now stays valid as the validator set grows. Earlier blocks are covered by the rule that a later block's validator set contains the previous one, by the hash links, and by the node co-signatures. Only the newest block is compared with today's validators: its quorum must exceed today's fault bound, which shows it was not signed by faulty validators alone. Limits: this check is weaker than requiring two thirds of today's validators on the newest block (validators can be added without committing a block, so a stricter check would report a healthy chain invalid until the next commit); growing the set to at least `3 * q + 1` validators (where `q` is the newest block's quorum, e.g., 19 for 8) without a commit still reports invalid until the next block; and blocks from before validator sets were bound into the header are still compared with today's count (the node refuses unmigrated 1.0.x databases holding such blocks, though databases already opened by 1.1.0 are not refused).
- **Ledger health:** `/readyz` and `/api/v1/status` re-verify the whole ledger at least every 60 seconds and notice a changed balance on the next call. Before, a cached healthy result could outlive tampering with an older row. Concurrent checks share one verification.
- **Verification off the request path:** ledger and BFT verification no longer run on request threads or while holding the database lock.
- **Review verdicts:** a reviewer reply counts as an approval only when it is a single clean verdict object. Replies that quote a verdict from the answer under review, are cut off, or repeat the verdict field are no longer counted as approvals; a reply with conflicting verdicts counts as abstaining. Reviewers now receive the reference material the answering arm was given. Known cost: a reviewing model that writes a literal `<think>` block and mentions a verdict, the word "reject", or a brace inside it has its approval counted as abstaining (rejections are unaffected).
- **Memory search:** with the binary prefilter on, a long relevant item could be dropped in favour of short or empty ones. The prefilter now compares only the dimensions the query uses, scores at most twice its shortlist, and fills the second half with the items that contain the most query terms (the first 64 distinct terms of the query). The `hamming_similarity` value in results changes meaning accordingly (unrelated items sit near `0.5`), and a corpus of up to twice the shortlist is scored in full.
- **Latency percentiles** use the nearest-rank definition: `p99` no longer reads one sample low, and the median of two samples is the smaller one.
- **TOON encoder:** refuses values nested deeper than the decoder accepts (128 levels) instead of recursing without limit (`try_encode_toon`).
- **Slashing:** a slash reduces an arm's stake by exactly the amount moved on the ledger.
- **Unreadable records:** a stored BFT block or slash that cannot be read makes verification fail instead of being skipped.
- **Shutdown:** the node waits for running tasks, up to a limit, before exiting, and open event streams no longer hold up shutdown.
- **Built-in `gcd`:** traps instead of returning a negative number for `i32::MIN` inputs. This reaches new databases only; an existing database keeps its stored copy of the built-in module.
- **Smaller fixes:** A2A errors use the JSON-RPC error shape; the MCP delta tool limits each input to 100 KB; tasks in other workspaces say that they ran on the local kernel and why; the build is clean under the lints that the corrected minimum Rust version turns on.
- **Tests:** 145 Rust tests (was 81), including seeded property tests for the TOON and Graphlink codecs.

### Not in This Release

These were reviewed and left for a later release because they change stored hashes, signatures, or token formats, or need a design decision: covering `ref_id` and `mandate_id` in the ledger entry hash; expiry and amount binding for x402 payment tokens; separate signing domains for blocks, entries, and votes; binding the CSRF token to the session; charging reviewer calls; a hash chain for the audit log; removing `style-src 'unsafe-inline'` from the Content Security Policy; resolved-address checks for `.local` and `.localhost` upstream names; a continuous-integration workflow; and Studio screens for arm briefs, model prices, model calls, and review statistics.

### Build & Containers

- **Rust build stage fixed:** The `Containerfile` build stage used `rust:1.88.0`, but the locked `uuid` `1.29.3` declares Rust `1.89` as its minimum, and Cargo refuses to compile a crate with an older compiler than it declares. The build stage now uses `rust:1.100.1-alpine3.24`. The workspace `rust-version` and every "minimum Rust" statement in the docs said `1.82`; they now say `1.89`.
- **Base images pinned by digest:** `node:22.24.0-alpine3.24`, `rust:1.100.1-alpine3.24`, and `alpine:3.24.4` replace the February 2025 tags and are pinned as `tag@digest`. A comment at the top of the `Containerfile` shows how to look up the digest for a newer tag.
- **Adapter images:** The optional Compose `adapters` profile moves from `qdrant:v1.13.4` and `ollama:0.6.2` (both early 2025) to `qdrant:v1.20.4` and `ollama:0.40.25`, pinned by digest. Qdrant upgrades one minor version at a time, so do not reuse a `qdrant_data` volume written by `v1.13.4` directly; step through the minors or recreate it.
- **Makefile:** `make test-rust-podman` uses the same Rust image as the `Containerfile`, writes its build output to `target/podman` so container and host builds stay separate, and labels the bind mount for SELinux hosts. `make test-rust` and `make lint` pass `--locked`.
- **What was checked, and what was not:** on the final `1.1.1` sources, in the pinned Rust image: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` (145 tests), the release build of both binaries (`cargo build --release --locked --bins`), and `make test-rust-podman`. The web build stage (`npm install && npm run build`) was run in the pinned Node image on the `1.1.0` sources before the web changes, and on the host for the final sources. The complete image has not been built or started, and the Compose stack and Kubernetes manifest have not been run.

### Studio UI

- **Exact prices:** prices, fees, and task costs show their exact amount, with two to six decimals as needed. Amounts such as `0.019999 KEX` were previously cut to `0.01 KEX`.
- **Workspaces and providers:** users in their own workspace are told that their tasks run on the built-in local kernel and that providers added by the node admin apply to the default workspace only.
- **No double submits:** Settings forms and confirm dialogs ignore a second click while a request is in progress, so a double click no longer creates two API keys or sends a delete twice.
- **Transfers:** the transfer form always submits the accounts it shows and refuses a transfer from an account to itself.
- **Stale responses:** a task you just dispatched is no longer replaced on screen by an older task whose details arrive late, and clearing the memory search no longer brings back the previous results.
- **Errors shown as errors:** a failed peer list shows an error with Retry instead of "No federated peers configured yet"; an expired session returns you to sign-in with a notice that says so; the "Speak" button recovers when the browser blocks speech input.
- **Labels:** the Studio shows a version number only when the node has reported one; tasks with no recorded engine are labelled "Engine not recorded"; the user list in Settings is titled "Users on this node"; tiny negative percentages no longer display as `-0.0%`.
- **Keyboard and screen readers:** skip link, arrow-key tab lists with labelled panels, a command palette that announces the highlighted command, a mobile menu that keeps focus inside it, pressed state on toggle buttons, status labels on copy buttons and loading placeholders, and Escape closes only the top layer when two are open (for example the command palette over a drawer or over the mobile menu). The sign-in tab panel wraps the form instead of putting a panel role on it, and the command palette reports itself collapsed when nothing matches.
- **Password change:** the Settings form says, before and after the change, that changing your password signs out your other sessions and revokes your API keys.
- **Tests:** 101 web tests (was 60). Coverage is 98.42% of lines, 88.45% of branches, and 85.46% of functions; the remaining gaps are mostly inline form handlers in the Exchange, Settings, Protocols, and Router views. Not checked in a browser or with a screen reader.

### Docs Site

- **TOON calculator matches the encoder:** object keys are written in sorted order, numbers are printed the way the node prints them (`1.0` stays `1.0`), a list nested inside a mixed list goes on its own line under the dash, and text that looks like a number (`inf`, `NaN`, `1e5`) is quoted under the same rule as `octopai-codec`. A number too large for a 64-bit float now shows a message instead of `Infinity`, and so does a string with an unpaired surrogate escape, which the node rejects. The comparison was made against the encoder's source and a port of its rules, not against output from a running node.
- **Keyboard and screen readers:** tab lists respond to the arrow keys, Home, and End, and each is linked to its panel; clickable diagram layers keep keyboard focus and report which one is selected; the animated beads stop when the operating system's reduced-motion setting is switched on while the page is open.
- **Search:** a match inside a collapsed sub-section now opens that sub-section.
- **Smaller fixes:** the security cards use the right heading level, and the 24 GB and 32 GB reference lines in the model-memory chart are no longer hidden behind the bars.

### Documentation

- **Tests described as they are:** the Developer Guide listed two-node TLS integration tests and property tests that do not exist. It now describes the in-process router tests that do, and names what is not covered by automated tests.
- **Roadmap labels:** planned features were labelled `v1.1.x`, `v1.2.x`, and `v1.3.x`. New features cannot ship in a patch line, so they are now `v1.2.x`, `v1.3.x`, and `v1.4.x`.
- **Operations:** the systemd steps now create the master-key file and TLS directory with the right owner and mode and install the unit; `config/production.toml` explains how to run behind a TLS-terminating proxy; the Compose section says the two nodes start unlinked and how to register a peer; the upgrade steps point at the `1.0.x` to `1.1.x` database note.
- **Smaller corrections:** the README states that the Content Security Policy still allows inline styles; the release checklist lists more of the places that carry the version; the Podman Compose links point at its installation section.

---

## [1.1.0] - 2026-12-22

Improvements adopted from a review comparing OctopAI with the *virtual-company* experiment (real-cost tracking and independent checking of work), paired with security, IV&V, frontend, container, and documentation hardening.

### Security & IV&V Hardening

- **Codec & cryptography:** Added TOON decoder OOM and recursion-depth guards, enforced `CapabilityGrant` root trust and delegation checks, updated Merkle trees to RFC 6962 odd-node promotion, and upgraded `lz4_flex` to `0.11.7` (CVE-2026-32829).
- **Consensus & tenancy:** Made BFT nested-transaction slashing atomic, fixed BFT quorum downgrade handling, and tightened multi-tenant isolation checks.
- **Network & TLS:** Added bounded upstream reads alongside SSRF validation, added a TLS handshake timeout, guarded `X-Forwarded-For` behind `OCTOPAI_TRUSTED_PROXIES`, and made cookie-authenticated `voice_ws` upgrades fail closed when `Origin` is missing.
- **Frontend & dependencies:** Upgraded `vite` to `7.3.8` (CVE-2026-140097), upgraded `vitest` and `@vitest/coverage-v8` to `3.2.7`, upgraded `react` and `react-dom` to `19.1.10`, improved WCAG 2.2 AA contrast and keyboard accessibility, fixed the SSE envelope parser, and fixed Anthropic and Gemini URL presets (removing duplicate `/v1` and `/v1beta` segments).
- **Containers & docs:** Added synchronized `.containerignore` and `.dockerignore`, pinned explicit base image tags and added `curl`-based `HEALTHCHECK` in `Containerfile`, switched documentation and Compose workflows to Podman-first (Docker as backup) with official tool download links, replaced `npm ci` references with `npm install --no-audit --no-fund` (with `web/package-lock.json` gitignored), and tightened systemd and Kubernetes manifests.
- **Upgrade note (`1.0.x` -> `1.1.0`):** Cryptographic domain/digest hardening (`octopai.bft.valset.v2`, `octopai.cap.sign.v2` with `trusted_root_dids`, `workspace_id` in mandate signatures, and RFC 6962 odd-node Merkle promotion) means pre-`1.1.0` persisted BFT blocks, mandates, and odd-leaf Merkle proofs do not verify under `1.1.0`; start from a fresh SQLite database when upgrading from `1.0.x`.

### Bug Fixes

- **Spending mandates hold under concurrency:** Task fees are now reserved against the mandate when they go into escrow, in the same SQLite transaction as the check, using a guarded `UPDATE`. Previously the spend was recorded only after the model call returned, so parallel tasks all saw the old total; five parallel tasks against a one-task mandate all passed (6,000 of 1,200 ukex). Failed, rejected, and quorum-failed tasks give the reservation back. Transfers and purchases use the same guarded update, and the transfer path is now one transaction.
- **No more money stuck in escrow:** The task pipeline runs on its own Tokio task, so a caller disconnect or the 60 s HTTP timeout no longer abandons a held fee. At startup, `recover_interrupted_tasks` refunds every `pending` escrow, marks `running` tasks `interrupted`, and closes `started` model calls. Escrows resolve exactly once, so a stale task finishing after recovery cannot pay out or refund twice.
- **Atomic, loud settlement:** BFT block, escrow release/void, arm stats, and the final task record are written in one transaction. Ledger, escrow, and mandate errors on money paths are no longer silently ignored; if settlement fails, the hold is refunded immediately.
- **Failed tasks leave a record:** A `running` task row is written with the hold, and failed provider calls end as `failed` tasks with the error, instead of leaving no trace.
- **Unknown provider fails loudly:** An unknown `preferred_provider_id` returns `404` instead of silently running the local kernel.

### Answer Quality

- **Memories and context reach the model:** Recalled memories and `context_json` are sent to external models inside a fenced `<reference_material>` block, labeled as data rather than instructions and size-capped. New `[providers] memory_sharing` setting (`none`, `local_only` (default), `all`) controls whether private memories may go to cloud providers.
- **Distinct arms:** Each arm has a versioned, append-only brief (purpose, what to refuse, what a good result looks like) used as its system prompt, plus an optional default provider and model. Task records show the brief version and model used.
- **Optional review step (`"review": true`):** One to three other arms review the answer with specific jobs (answers the question, fact check, policy check), preferring reviewers on a different model. Any rejection marks the task `rejected` with visible reasons (refunded by default). Reviews are signed by the reviewer arm key, stored append-only, and included in the BFT payload. Without a model the result is `not_reviewed`, never `approved`. `GET /api/v1/reviews/stats` tracks reject rates and flags reviewers that never reject.

### Real Cost Tracking

- Every external call is recorded in `model_calls` (written as `started` before the call) with provider, model, provider-reported tokens (`null` when unreported), latency, status, and cost. Real cost uses an operator-entered, append-only, dated price list (`/api/v1/model-prices`) and is shown next to, and separate from, the KEX fee. Gemini calls now send `maxOutputTokens`.

### Ledger Safety

- SQLite triggers make `ledger_entries`, `bft_blocks`, `model_prices`, `arm_briefs`, and `task_reviews` append-only, and freeze `model_calls` rows once completed.

### Hardening from independent verification

- **Any failure after the hold refunds it:** errors during usage recording, review setup, review persistence, or settlement now close open model calls, refund the escrow and mandate reservation, and finalize the task as `failed` in one transaction. Previously only provider errors and settlement errors did. Provider failures now also count toward the arm's `tasks_failed` statistic (routing scores are unaffected).
- **Prompt fences:** memories, attached context, the prompt, and the answer under review have `<reference_material>`, `<task>`, and `<answer>` tags neutralized case-insensitively, including closing and attribute forms.
- **Provider checks:** only `openai_compat`, `anthropic`, and `gemini` providers can execute tasks or be set as an arm's default; a registry-only provider (`qdrant`, `zenoh_rest`) is rejected before any fee is held. Gemini model overrides are validated. Deleting a provider clears it from any arm that used it.
- **Mandate guard:** the reservation `UPDATE` also enforces `max_per_tx_ukex` and uses overflow-free arithmetic.
- **Privacy:** the AWS IPv6 metadata address `fd00:ec2::254` is never treated as a local provider for memory sharing.
- **Status latency:** `GET /api/v1/status` latency percentiles use the 500 most recent finished tasks and ignore running, failed, and interrupted rows.
- **Environment overrides:** `OCTOPAI_MEMORY_SHARING`, `OCTOPAI_MAX_REFERENCE_CHARS`, `OCTOPAI_MAX_OUTPUT_TOKENS`, `OCTOPAI_EXECUTE_TIMEOUT_SECS`, `OCTOPAI_REVIEW_REFUND_ON_REJECT`, `OCTOPAI_REVIEW_DEFAULT_REVIEWERS`, `OCTOPAI_REVIEW_TIMEOUT_SECS`. Invalid values stop startup with the variable named.
- **Protocols and Studio:** the MCP `octopai_route_task` schema lists all task fields (including `review`), A2A artifacts include `review_status`, and the Studio shows running and interrupted tasks with the right colors, the brief and model used, real usage, and integrity versus review.

### Documentation

- README, Architecture, Economics, and API Reference now say that consensus protects the integrity of the record, not the quality of the answer, and that all eight arms run in one process. They also document the review step, the real-cost model, mandate reservation, and recovery, rename "tamper-evident audit log" wording to plain "audit log" in current docs, and clarify `rustls` TLS 1.3 / 1.2 support.

---

## [1.0.1] — 2026-12-17

### Security Fixes

- **BFT Chain Verification:** `verify_chain` now binds each block's validator count and sorted validator-set hash into the block header (keeping historical blocks valid when new arms are added at runtime while rejecting forged quorums), checks every vote's height, view, phase, and block hash against the block header, and retains backward-compatible verification for legacy blocks.
- **DNS-Pinned SSRF Guard:** Outbound requests for external LLM providers and peer probes now pin validated DNS answers to the HTTP client, disable redirects, normalize trailing-dot hostnames, block `0.0.0.0/8`, cloud-metadata IPs (`169.254.0.0/16`, `100.100.100.200`, `fd00:ec2::254` even via DNS when private upstreams are enabled), documentation, benchmarking, and reserved ranges, and unwrap IPv4-mapped/compatible IPv6, NAT64 (`64:ff9b::/96`), 6to4 (`2002::/16`), and Teredo (`2001::/32`) addresses to reject disallowed embedded IPv4 targets.
- **WebSocket Cross-Origin Protection:** Cookie-authenticated upgrades to `GET /api/v1/voice/ws` now validate the `Origin` header against the configured allow-list and reject cross-origin upgrades with `403 Forbidden` (while continuing to allow same-origin cookie and Bearer-token upgrades).
- **Gemini Model ID Validation:** `POST /api/v1/providers` and outbound Gemini calls now restrict `model` identifiers to 1–128 ASCII characters in `[A-Za-z0-9._-]` without `..`, returning `400 Bad Request` on invalid values.
- **Strict Ed25519 & `octopai-crypto` Library API Hardening:** Classical signature verification now uses strict Ed25519 validation (`verify_strict`). In the `octopai-crypto` library API, added `verify_hybrid_strict` (binding the expected classical public key alongside ML-DSA-65) and hardened `CapabilityGrant::verify`/`attenuate` to reject `..` path traversal and already-expired attenuations.
- **RBAC & x402 Purchase Verification:** `POST /api/v1/codec/*` and `POST /api/v1/voice/probe` now enforce `operator+` access, `GET /api/v1/marketplace/products/{id}/access` verifies that a payment receipt's `entry_hash` exists in recorded `purchases`, and `tasks/cancel` scopes updates by `workspace_id`.

### Correctness Fixes

- **Ledger Journal Replay, Atomic Purchases & Mandates:** `verify_ledger` now replays every signed journal entry to verify each account balance matches the journal, `check_mandate` rejects non-positive spend amounts and bounds, and marketplace purchases wrap payment, royalty splits, mandate/sales updates, and receipt creation in a single atomic SQLite transaction so any failure rolls back completely.
- **Graphlink v2 Decompression:** `graphlink_decompress` now rejects duplicate indices, `u32` varint overflows, non-finite `f32` deltas, and oversized declared LZ4 lengths.
- **Configuration Validation:** Startup now fails closed when only one of `tls.cert_path` or `tls.key_path` is configured, and wires `OCTOPAI_FORCE_SECURE_COOKIES` and `OCTOPAI_AUTH_RATE_LIMIT_PER_MINUTE`.
- **Quorum Arithmetic:** `compute_quorum` now uses `u128` intermediate arithmetic so extreme `usize` validator counts cannot overflow.

### Studio UI Fixes

- **Role Gating:** Disabled MCP/A2A submit actions for `viewer` roles and gated Codecs and HTTP Voice Probe actions to `operator+` roles with clear role-requirement hints.
- **Auth & Session Hygiene:** Password rotation now updates the in-memory CSRF token, `accessProduct` triggers the unauthorized handler on `401`, SSE reconnects with exponential backoff on unexpected close, and ephemeral view state resets cleanly on sign-out or user switch.
- **Accessibility & Precision:** Added keyboard focus traps and return-focus restoration to modals, drawers, and the command palette; enabled keyboard activation on table rows and SVG arm nodes; rewrote compact micro-KEX formatting with `BigInt`; fixed status pill polarity for voided escrows, expired mandates, unreachable peers, and failed quorum audits; and fixed singular/plural count labels.

### Documentation Corrections

- Aligned all 67 API routes, request/response schemas, HTTP error codes, `POST /api/v1/peers/{id}/probe` behavior, escrow reserve semantics, TOON alphabetical key ordering, and MCP `2026-07-28` Multi Round-Trip Requests (MRTR) terminology with the Rust implementation.
- Documented `OCTOPAI_FORCE_SECURE_COOKIES`, `OCTOPAI_AUTH_RATE_LIMIT_PER_MINUTE`, partial-TLS fail-closed startup, DNS-pinned SSRF, cross-origin WebSocket rejection, Gemini model ID validation, strict Ed25519, and `x402` purchase-table verification across Markdown guides and the Docs SPA.
- Updated the author and security-contact email to `ash@keyexchange.org` across workspace metadata, runtime status, CLI metadata, Studio UI, configs, and documentation, and tracked `docs/Blueprint for a Cognitive Fabric (v1).pdf`.

### Deployment Hardening

- **`Containerfile`:** Defaults `OCTOPAI_ENV=production` and updates `HEALTHCHECK` to derive the port from `OCTOPAI_BIND` and probe HTTPS when `OCTOPAI_TLS_CERT` is set.
- **`compose.yaml`:** Pinned optional adapter images to `qdrant:v1.13.4` and `ollama:0.6.2` with `no-new-privileges` and loopback port bindings.
- **Kubernetes & systemd:** Added `automountServiceAccountToken: false` and CPU/memory resource requests/limits to `deploy/kubernetes.yaml`, and added `PrivateDevices`, kernel/cgroup protection, `RestrictRealtime`, `RestrictSUIDSGID`, and `UMask=0077` to `deploy/octopai.service`.

---

## [1.0.0] — 2026-12-15

### Added

- **Workspace & Safety:** Eight-crate Rust workspace (`octopai-crypto`, `octopai-codec`, `octopai-bft`, `octopai-ledger`, `octopai-memory`, `octopai-sandbox`, `octopai-fabric`, `octopai-node`) enforcing `#![forbid(unsafe_code)]` and zero `build.rs` scripts, backed by SQLite WAL.
- **Cryptography & Identity (`octopai-crypto`):** Hybrid Ed25519 + FIPS 204 ML-DSA-65 signatures, `did:key` identities, BLAKE3 hashing and Merkle trees, Argon2id password hashing with unique 16-byte CSPRNG salts, AES-256-GCM secret sealing for provider keys, attenuable capability tokens, and constant-time comparisons.
- **8-Arm Cognitive Fabric & Router (`octopai-fabric`):** Eight canonical autonomous arm actors (Coral, Nori, Vega, Kuro, Saffron, Pearl, Tide, Ember) with persistent wallets and bonded stake, custom arm registration, five routing strategies (`balanced`, `lowest_latency`, `lowest_cost`, `highest_trust`, `privacy_first`), dry-run route preview, per-arm circuit breakers, and explicit `execution_engine` tagging (`local-kernel:<arm>` vs. `provider:<name>`).
- **Byzantine Fault Tolerant Consensus (`octopai-bft`):** Tendermint/Simplex-inspired `Propose → Prevote → Precommit` state machine (`n = 8, f = 2, quorum = 6`), Ed25519 vote verification, view-change on faulty leaders, fault-injection drills (`equivocate`, `silent`, `corrupt`), automatic equivocation proof generation, stake slashing to `acct:slash-pool`, arm quarantine/rehabilitation, ML-DSA-65 block checkpoints, and full genesis-to-head chain verification (`GET /api/v1/bft/verify`).
- **Codecs (`octopai-codec`):** Lossless TOON 1.0 encoder/decoder with byte and estimated-token reporting, plus Graphlink v2 semantic-delta vector and context-delta compression supporting `f32`, `i8`, and `bit1` quantization, pruning, `lz4_flex` framing, BLAKE3 integrity tags, and distortion reporting (cosine similarity, RMSE, max absolute error).
- **3-Tier OS-Paged Memory (`octopai-memory`):** Working, Semantic, and Archival tiers with automatic working-budget eviction, deterministic local 256-d semantic encoder, hybrid search (dense cosine, optional 1-bit binary Hamming prefilter, and lexical scoring), explicit page-in/page-out, and TOON + LZ4 archival compression tracking.
- **WebAssembly Sandbox (`octopai-sandbox`):** Pure-Rust `wasmi` runtime with deterministic fuel metering, linear-memory page caps, zero host imports, four built-in `.wasm` modules (`octo-math`, `octo-score`, `octo-hash`, `octo-spin-guard`), and validated custom `.wasm` uploads up to 256 KiB.
- **KeyExchange.org Ledger & Marketplace (`octopai-ledger`):** Exact `i128` micro-KEX double-entry accounting (`1 KEX = 1,000,000 ukex`), signed genesis funding, 2-phase task escrow, BLAKE3 hash-chain verification, AP2 cryptographic spending mandates (create/enforce/revoke), HTTP `402 Payment Required` (`x402`) product access and atomic settlement, Value-Add Product provenance DAG with 5% parent royalty splits, dynamic scarcity pricing, and hybrid-signed Substrate/Polkadot-SDK Merkle anchor export.
- **Protocols, Mesh & Voice Loop (`octopai-node`, `octopai-fabric`):**
  - Stateless **MCP `2026-07-28`** JSON-RPC 2.0 endpoint (`/mcp`) with 8 built-in tools, resources, prompts, `MCP-Protocol-Version`, and `MCP-Thread-Id` correlation header echo, plus SSRF-checked external MCP server registration.
  - **A2A `1.0`** Agent Card (`/.well-known/agent-card.json`) and JSON-RPC 2.0 endpoint (`/a2a`) for opaque-peer task delegation.
  - Zenoh-style wildcard (`*`, `**`) WAL-backed pub/sub mesh, live Server-Sent Events (`/api/v1/events`), and SSRF-guarded HTTPS peer registry with `/api/v1/status` health probing (cross-node task/event forwarding is planned).
  - Authenticated **16 kHz 16-bit mono PCM WebSocket** (`/api/v1/voice/ws`) and HTTP probe (`POST /api/v1/voice/probe`) tracking RMS energy, zero-crossing VAD, and per-stage timing against the 300 ms Blueprint design budget (`150 ms STT + 50 ms reason + 100 ms TTS`).
  - Optional SSRF-guarded LLM provider adapters (`openai_compat` for OpenAI, Ollama, `llama.cpp`, `BitNet.cpp`, `mistral.rs`, vLLM; `anthropic`; `gemini`), plus registration-only `qdrant` and `zenoh_rest` provider entries (live vector sync and REST forwarding are planned).
- **Server, CLI & Security (`octopai-node`):** Axum 0.8 + `rustls` TLS 1.3, first-run admin setup, multi-tenant isolated self-registration, RBAC (`admin`, `operator`, `agent`, `viewer`), BLAKE3-hashed opaque sessions and `oct_...` Bearer API keys, CSRF protection, strict HTTP method allow-list (`GET`, `HEAD`, `POST`, `OPTIONS`), strict CSP and security headers, rate limiting, tamper-evident audit log, Prometheus `/metrics`, `/healthz`, `/readyz`, and `octopai-cli`.
- **Studio UI & Brand (`web/`, `assets/brand/`):** React 19 + Vite + Tailwind CSS v4 + TypeScript Studio covering 9 views (Fabric, Router, Consensus, Codecs, Memory, Sandbox, Exchange, Protocols & Voice Loop, Settings) with dark/light themes, Otti mascot artwork, and favicon suite.
- **Documentation (`docs/`, `docs/site/`):** Complete Markdown guide suite (`USER_GUIDE.md`, `INSTALLATION.md`, `DEVELOPER_GUIDE.md`, `ARCHITECTURE.md`, `API_REFERENCE.md`, `PROTOCOLS.md`, `ECONOMICS.md`, `RESEARCH_2026.md`), `SECURITY.md`, `CONTRIBUTING.md`, and an offline-capable, strict-CSP interactive HTML SPA served at `/docs/`.
- **Deployment:** `Containerfile`, multi-node `compose.yaml`, `config/local_mesh.toml`, `config/production.toml`, and `deploy/` manifests for systemd and Kubernetes.

### Changed

- Replaced the initial `v0.1-alpha` placeholder `README.md` (which referenced planned `octopai-router` and `keyexchange-node` binaries) with the unified `octopai-node` and `octopai-cli` `v1.0.0` release. The original March 2026 Blueprint PDF and `img/design_v0.1.svg` remain preserved unchanged.

### Security Notes

- Production deployments must set `OCTOPAI_MASTER_KEY` and configure TLS 1.3 (`OCTOPAI_TLS_CERT`, `OCTOPAI_TLS_KEY`) or terminate TLS at a trusted reverse proxy.
- OAuth2/OIDC SSO, WebAuthn MFA, and live HIBP k-anonymity password checks are not yet included in `1.0.0` and are tracked in [SECURITY.md](SECURITY.md) as `PLANNED`.

<details>
<summary><strong>Deep Dive: Release Evolution from Blueprint v1 to v1.0.0</strong></summary>

```mermaid
flowchart LR
  B["Mar 2026 · Blueprint v1 (PDF)"] --> R["Dec 2026 · v1.0.0 Standalone Fabric"]
  R --> N1["v2.1.x · STT/TTS, WebRTC, OIDC/MFA (PLANNED)"]
  N1 --> N2["v2.2.x · Native Zenoh/Iggy & Multi-Node BFT (PLANNED)"]
  N2 --> N3["v2.3.x · WASI 0.3, Firecracker & Parachain Relayer (PLANNED)"]
```

See [docs/RESEARCH_2026.md](docs/RESEARCH_2026.md) for the rationale behind each technology selection between March and December 2026.

</details>
