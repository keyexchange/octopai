# API Reference

**Authors:** [Ash Mozano](https://github.com/amozano) and [Lars Mæhlum](https://github.com/maehluml) · **Version:** `1.1.1` · **License:** [Apache-2.0](../LICENSE)

> **TL;DR**
> - **Base URL:** `http://127.0.0.1:8080` (local HTTP) or `https://127.0.0.1:8443` (TLS 1.3 / 1.2).
> - **Allowed HTTP methods:** `GET`, `HEAD`, `POST`, and `OPTIONS` only (`PUT`, `PATCH`, `DELETE`, and `TRACE` return `405`).
> - **Auth:** Browser callers use `HttpOnly` session cookies + `X-CSRF-Token` on every `POST`. Machine-to-machine callers send `Authorization: Bearer oct_...` (if both Bearer and a session cookie are sent, Bearer takes precedence and skips CSRF validation).
> - **No fake numbers:** When a node has zero finished task samples, latency percentiles are `null`. Example responses below illustrate schema shapes only.
> - **Release note:** This reference tracks `1.1.1` plus `[Unreleased]` endpoints on `main` (`POST /api/v1/tasks`, `POST /api/v1/tasks/{id}/cancel`, `GET /api/v1/links`, and server-enforced `x402_nonce` on `/purchase`); see [CHANGELOG.md](../CHANGELOG.md).

---

## 1. Authentication, CSRF & RBAC

```mermaid
sequenceDiagram
  participant C as Browser / curl (Cookie)
  participant S as octopai-node
  C->>S: GET /api/v1/auth/csrf
  S-->>C: Set-Cookie: octopai_csrf (HttpOnly) + {"csrf_token":"..."}
  C->>S: POST /api/v1/auth/login (X-CSRF-Token + credentials)
  S-->>C: Set-Cookie: octopai_session (rotated) + {"user":...,"csrf_token":"..."}
  C->>S: POST /api/v1/tasks/route (Cookie + X-CSRF-Token)
  S-->>C: 201 Created (TaskRecord)
```

- **Cookie names:** Over HTTPS, when `force_secure_cookies = true`, or whenever `OCTOPAI_ENV=production`, cookies use `__Host-octopai_session` and `__Host-octopai_csrf` with `HttpOnly`, `SameSite=Lax`, `Secure`, and `Path=/`. Over plain loopback HTTP in development, they use `octopai_session` and `octopai_csrf`.
- **Bearer API keys:** Create via `POST /api/v1/auth/api-keys`. Keys start with `oct_`, are shown once, and are stored BLAKE3-hashed (checked in constant time). When both `Authorization: Bearer oct_...` and a session cookie are present, Bearer authentication takes precedence (`authenticate` in `crates/octopai-node/src/state.rs`) and skips the CSRF check.
- **Role hierarchy:** `admin` > `operator` > `agent` > `viewer`.

| Capability Group | `public` | `viewer` | `agent` | `operator` | `admin` |
|---|---|---|---|---|---|
| `/healthz`, `/readyz`, `/metrics`, Agent Card, `/api/v1/status` | Yes | Yes | Yes | Yes | Yes |
| `/api/v1/auth/{csrf,me,setup,login,register}` | Yes | Yes | Yes | Yes | Yes |
| Read endpoints (arms, `GET /api/v1/arms/{id}/brief`, tasks, `GET /api/v1/model-calls`, `GET /api/v1/model-prices`, `GET /api/v1/reviews/stats`, BFT, codecs, memory, sandbox, ledger, market, mesh, MCP catalog, peers, providers), voice WS | No | Yes | Yes | Yes | Yes |
| Route tasks, `/mcp`, `/a2a`, store/page memory, publish/buy marketplace products | No | No | Yes | Yes | Yes |
| BFT propose, fault drills, codecs, voice probe, delete memory, Wasm execute/upload, ledger transfer, AP2 mandates, mesh publish, peer probe | No | No | No | Yes | Yes |
| Register arms, rehabilitate quarantined arms, `POST /api/v1/arms/{id}/brief`, `POST /api/v1/arms/{id}/model`, `POST /api/v1/model-prices`, manage users, providers, peers, external MCP servers, read `/api/v1/audit` | No | No | No | No | Yes |

### Standard Error Envelope

Application-level errors return JSON with a plain human message (never raw SQL or stack traces). Middleware-level rejections from `security_middleware` / `tower-http` (`405`, `408`, `413`) may return plain-text or empty bodies instead of the JSON envelope:

```json
{
  "error": {
    "code": "invalid_input",
    "message": "Plain description of what went wrong."
  }
}
```

| `error.code` | Typical HTTP | Meaning |
|---|---|---|
| `invalid_input` | `400` | Malformed JSON, out-of-range field, weak password, or invalid Wasm |
| `unauthorized` | `401` | Missing, expired, or invalid session cookie or Bearer API key |
| `payment_required` | `402` | Unpaid `x402` marketplace resource (includes `PAYMENT-REQUIRED` header) |
| `forbidden` | `403` | Role or `workspace_id` does not permit this action |
| `csrf_failed` | `403` | Missing or mismatched `X-CSRF-Token` on a cookie-authenticated `POST` |
| `mandate_exceeded` | `403` | AP2 mandate cap, category, revocation, or TTL check failed |
| `spend_limit_reached` | `403` | The node's daily limit for model costs would be exceeded, or a limit is set and the model has no price |
| `task_cancelled` | `409` | The task was cancelled while this caller waited for it |
| `task_interrupted` | `409` | The task was interrupted by node shutdown before finishing (escrow refunded) |
| `not_found` | `404` | Requested resource ID does not exist in caller's scope |
| *(plain text)* | `405` | HTTP method outside `GET`, `HEAD`, `POST`, `OPTIONS` (e.g., `PUT`, `PATCH`, `DELETE`, `TRACE`) |
| *(empty / middleware)* | `408` | Request exceeded the 60 s HTTP `TimeoutLayer` (detached tasks continue to settlement) |
| `conflict` | `409` | Duplicate resource, `/api/v1/auth/setup` called after first user exists, replayed `x402_nonce`, or dynamic price increased since the `402` challenge |
| *(plain text / middleware)* | `413` | Request body exceeded the 2 MiB `RequestBodyLimitLayer` |
| `rate_limited` | `429` | Per-client request budget exceeded (`rate_limit_per_minute` or `auth_rate_limit_per_minute`), no free slot for a task or memory search, or global `x402` challenge table saturated |
| `too_many_streams` | `429` | Live SSE (`/api/v1/events`) or voice WebSocket (`/api/v1/voice/ws`) limit exceeded (`max_streams_per_user` or `max_streams_total`) |
| `upstream_error` | `502` | Optional external LLM provider (`openai_compat`, `anthropic`, `gemini`) failed or timed out |
| `internal_error` | `500` | Unexpected server error (details logged server-side only) |

*(Note: Wasm traps/fuel exhaustion return `200 OK` with `run.status` set to `"out_of_fuel"`, `"trapped"`, or `"rejected"`. BFT rounds that fail to reach quorum return `200 OK` with `committed: false` on `/api/v1/bft/propose`, or `201 Created` with `task.status: "quorum_failed"` and voided escrow on `/api/v1/tasks/route`.)*

---

## 2. Health, Discovery & Public Status

| Method | Path | Auth | Description |
|---|---|---|---|
| `GET` | `/healthz` | Public | Liveness check: `{ status, version, node_id, uptime_ms }` |
| `GET` | `/readyz` | Public | Readiness check: `{ ready, db, ledger_balanced, bft_quorum_ready, node_id }` The ledger part reuses a cached full verification for at most 60 seconds; a changed account balance is reported on the next call, and a change to an older journal row within 60 seconds. |
| `GET` | `/metrics` | Public | Prometheus text exposition (`octopai_uptime_seconds`, `octopai_arms_healthy`, `octopai_tasks_total`, `octopai_bft_height`, `octopai_bft_slashes_total`, `octopai_ledger_entries_total`, `octopai_memory_items_total`, `octopai_wasm_runs_total`, `octopai_marketplace_products_total`) |
| `GET` | `/.well-known/agent-card.json` | Public | A2A `1.0` Agent Card |
| `GET` | `/api/v1/status` | Public | Non-sensitive node summary for Studio header, Docs SPA, and probes |

```bash
curl -sf http://127.0.0.1:8080/api/v1/status
```

Illustrative idle-node response shape:

```json
{
  "name": "OctopAI",
  "version": "1.1.1",
  "author": "Ash Mozano, Lars Mæhlum",
  "node_id": "node-alpha",
  "node_did": "did:key:z<base58btc>",
  "fabric_name": "keyexchange-local",
  "pq_algorithm": "ML-DSA-65 (FIPS 204) + Ed25519",
  "pq_public_key_fingerprint": "blake3:<hex>",
  "tls_enabled": false,
  "setup_required": true,
  "allow_public_registration": false,
  "uptime_ms": 0,
  "started_at": "2026-12-15T00:00:00Z",
  "arms_total": 8,
  "arms_healthy": 8,
  "arms_quarantined": 0,
  "bft_height": 0,
  "bft_fault_tolerance_f": 2,
  "bft_quorum_size": 6,
  "tasks_total": 0,
  "ledger_entries": 9,
  "ledger_balanced": true,
  "ledger_head_hash": "<blake3-hex>",
  "memory_total": 0,
  "wasm_runs_total": 0,
  "products_total": 0,
  "protocols": { "mcp": "2026-07-28", "a2a": "1.0", "x402": "1.0", "ap2": "1.0", "toon": "1.0", "graphlink": "2.0" },
  "latency_ms": { "p50": null, "p95": null, "p99": null, "last": null, "budget_ms": 300, "samples": 0 }
}
```

---

## 3. Auth & API Keys

| Method | Path | Auth | Body / Notes |
|---|---|---|---|
| `GET` | `/api/v1/auth/csrf` | Public | Returns `{ csrf_token }` and sets `HttpOnly` CSRF cookie |
| `GET` | `/api/v1/auth/me` | Public | Returns `{ authenticated, setup_required, user }` |
| `POST` | `/api/v1/auth/setup` | Public + CSRF | `{ username, display_name, password }` (12–256 chars). First user only (`409` afterward). Returns `201 Created`, creates `admin`, and rotates both session and CSRF token. |
| `POST` | `/api/v1/auth/login` | Public + CSRF | `{ username, password }`. Rotates session and CSRF token. |
| `POST` | `/api/v1/auth/register` | Public + CSRF | `{ username, display_name, password }`. Returns `201 Created`, creates `operator` in isolated `ws_<id>` (when `allow_public_registration = true`), and rotates both session and CSRF token. Returns `403` when registration is off (the default) or when `security.max_registered_workspaces` (default `100`) self-registered workspaces already exist. |
| `POST` | `/api/v1/auth/logout` | Session + CSRF (or Bearer) | Invalidates **all** active sessions for the user and clears cookie (accepts `viewer+` session cookie with CSRF or Bearer API key). |
| `POST` | `/api/v1/auth/password` | `viewer+` + CSRF | `{ current_password, new_password }`. Invalidates all prior sessions and issues a fresh session + CSRF token. Also revokes every API key of that user. |
| `GET` | `/api/v1/auth/api-keys` | `viewer+` | Lists caller's API keys (metadata and `prefix` only; never plaintext). |
| `POST` | `/api/v1/auth/api-keys` | `viewer+` | `{ label, role? }` (`viewer` \| `agent` \| `operator` \| `admin`, `<=` caller role; defaults to `min(agent, caller_role)`). Returns `key: "oct_..."` once. Needs a signed-in session: a request authenticated with an API key gets `403`. |
| `POST` | `/api/v1/auth/api-keys/{id}/revoke` | `viewer+` | Revokes an owned API key immediately. Needs a signed-in session: a request authenticated with an API key gets `403`. |

```bash
# Bootstrap first admin (capture the rotated CSRF token returned by /setup) and mint an operator API key
CSRF=$(curl -sf -c /tmp/octo.cookies http://127.0.0.1:8080/api/v1/auth/csrf | python3 -c "import sys,json; print(json.load(sys.stdin)['csrf_token'])")

CSRF=$(curl -sf -b /tmp/octo.cookies -c /tmp/octo.cookies -X POST http://127.0.0.1:8080/api/v1/auth/setup \
  -H "X-CSRF-Token: $CSRF" -H "Content-Type: application/json" \
  -d '{"username":"ash","display_name":"Ash Mozano","password":"replace-with-strong-passphrase"}' | python3 -c "import sys,json; print(json.load(sys.stdin)['csrf_token'])")

export OCTOPAI_API_KEY=$(curl -sf -b /tmp/octo.cookies -X POST http://127.0.0.1:8080/api/v1/auth/api-keys \
  -H "X-CSRF-Token: $CSRF" -H "Content-Type: application/json" \
  -d '{"label":"cli-dev","role":"operator"}' | python3 -c "import sys,json; print(json.load(sys.stdin)['key'])")
```

---

## 4. Arms & Topology

| Method | Path | Role | Purpose |
|---|---|---|---|
| `GET` | `/api/v1/arms` | `viewer+` | Returns `{ arms: [ArmSummary], quorum: { n, f, required, healthy, quarantined, can_finalize } }` |
| `POST` | `/api/v1/arms/{id}/fault` | `operator+` (`admin` for `rehabilitate`) | `{ fault_mode: "none"\|"equivocate"\|"silent"\|"corrupt", rehabilitate?: bool }` |
| `POST` | `/api/v1/arms` | `admin` | Register custom arm `{ name, emoji, role, specialty, accent, tier, capabilities, base_cost_ukex, endpoint_url? }` (gets a generated v1 brief) |
| `GET` | `/api/v1/arms/{id}/brief` | `viewer+` | `{ arm_id, current, history: [ArmBrief], model: { default_provider_id, default_model } }` Outside the default workspace both `model` fields are `null`. |
| `POST` | `/api/v1/arms/{id}/brief` | `admin` | Append a new brief version `{ purpose, refuse, good_result }` (each 1-2,000 chars) → `201 { brief }` |
| `POST` | `/api/v1/arms/{id}/model` | `admin` | Set or clear the arm's default model `{ provider_id: string\|null, model?: string\|null }` (`model` overrides the provider's model name) |

```bash
curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/arms

# Inject silent fault on arm-vega for a drill, then clear it
curl -sf -X POST http://127.0.0.1:8080/api/v1/arms/arm-vega/fault \
  -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" \
  -d '{"fault_mode":"silent"}'
```

---

## 5. Cognitive Router & Tasks

| Method | Path | Role | Purpose |
|---|---|---|---|
| `POST` | `/api/v1/tasks/preview-route` | `viewer+` | Dry-run scoring without charging ledger: `{ prompt, capability?, strategy?, max_budget_ukex? }` → `{ inferred_capability, strategy, candidates }` `capability` must be 1 to 64 letters, digits, `_`, `-`, or `.` (else `400`). |
| `POST` | `/api/v1/tasks/route` | `agent+` | Route, optionally compress & run BFT, settle 2-phase escrow (`201 Created`) `capability` must be 1 to 64 letters, digits, `_`, `-`, or `.` (else `400`). In workspaces other than the default one the task record carries `model.provider_scope: "default_workspace_only"` and a `model.note` saying it ran on the local kernel. |
| `POST` | `/api/v1/tasks` | `agent+` | Start a background task (same body as `/api/v1/tasks/route`) and return `202` with its `running` record |
| `POST` | `/api/v1/tasks/{id}/cancel` | `agent+` | Stop a running task and refund its fee. Allowed for the user who started it and for operators of the workspace |
| `GET` | `/api/v1/tasks?limit=50` | `viewer+` | List recent tasks in caller's workspace: `{ tasks, total }` |
| `GET` | `/api/v1/tasks/{id}` | `viewer+` | Fetch `{ task, candidates, bft_round }` |
| `GET` | `/api/v1/model-calls?task_id=&limit=100` | `viewer+` | External model calls in the caller's workspace with tokens, cost, status, and errors |
| `GET` | `/api/v1/model-prices` | `viewer+` | Dated price list (integer micro-USD per million tokens) |
| `POST` | `/api/v1/model-prices` | `admin` | Add a dated price `{ model, provider_kind?, input_usd_per_mtok, output_usd_per_mtok, effective_from?, note? }` (append-only) |
| `GET` | `/api/v1/reviews/stats` | `viewer+` | Per-reviewer approve/reject/abstain counts, `reject_rate`, and `never_rejects` and `always_rejects` flags |

Valid `strategy` values: `balanced`, `lowest_latency`, `lowest_cost`, `highest_trust`, `privacy_first`.

```bash
curl -sf -X POST http://127.0.0.1:8080/api/v1/tasks/route \
  -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" \
  -d '{
    "prompt": "Compare tiered memory paging against monolithic context windows",
    "capability": "reason",
    "strategy": "balanced",
    "require_bft": true,
    "compress_payload": true,
    "max_budget_ukex": 50000,
    "mandate_id": null,
    "preferred_provider_id": null,
    "context_json": null,
    "review": false,
    "reviewers": 2
  }'
```

**Execution target.** `preferred_provider_id` wins; otherwise the selected arm's default model is used; otherwise the honest local kernel runs. An unknown `preferred_provider_id` returns `404` (it no longer falls back silently to the local kernel).

**Review.** `"review": true` asks 1-3 other arms (`reviewers`, default `review.default_reviewers`) to approve or reject the answer before the vote. Reviews cost extra model calls and run in parallel within `review.timeout_secs`.

**Background tasks.** `POST /api/v1/tasks` answers as soon as the fee is held. Read the result with `GET /api/v1/tasks/{id}` until `status` is no longer `running`. A request that cannot start (bad input, no balance, mandate or spend limit) is refused at once; later errors are in the task record.

- **Time limit:** `background.execute_timeout_secs` (default 600) instead of the shorter limit for callers that wait.
- **Slots:** `background.slots` (default 16) are separate from ordinary tasks. When all are in use the answer is `429`; nothing is queued or held.
- **Retries:** send an `Idempotency-Key` header (up to 256 bytes, checked per user). Repeating it returns the same task with `200`. Using it for a different request gives `409`.
- **Cancel:** works for any running task, also one whose caller is waiting (that caller gets `409` with `task_cancelled`). The model call is dropped, the fee is refunded, and the arm's record is not affected. The provider may still charge for a call that had started. A task that was already settling can still end as `completed`, so check the returned `status`. Cancelling a finished task gives `409`.
- **Shutdown:** background tasks are stopped, refunded, and marked `interrupted`. They are not resumed.

**Task record fields added in this release.**

| Field | Meaning |
|---|---|
| `status` | `running`, `completed`, `failed`, `rejected`, `truncated`, `quorum_failed`, `cancelled`, or `interrupted`. `truncated` means the model hit its output limit: the partial answer is kept, the fee is refunded, and it is not reviewed |
| `stop_reason` | Why the model stopped, in the provider's own words, or `null` if it did not say |
| `model` | `{ source: "request"\|"arm_default"\|"local_kernel", provider_id, provider_name, provider_kind, model }` |
| `arm_brief` | `{ version, hash }` of the brief used |
| `grounding` | `{ memory_sharing, memories_sent, memories_withheld, withheld_reason, context_sent, reference_chars, truncated }` |
| `usage` | `{ model_calls, input_tokens, output_tokens, real_cost_usd_micros, known_cost_usd_micros, cost_status }`. Totals are `null` unless every call reported them; `cost_status` is `known`, `partial`, `unknown`, or `no_external_calls` |
| `review` | `{ requested, status: "not_requested"\|"not_reviewed"\|"approved"\|"rejected"\|"inconclusive", reviews: [{ reviewer_arm_id, job, verdict, reason, model, same_model_as_executor, review_hash, signature_hex, reviewer_public_key_hex }], digest, answer_truncated?, warning? }`. `answer_truncated` is `true` when reviewers saw only the beginning of a long answer |
| `integrity` | `{ signed, reviewed, bft_committed, bft_payload_includes_reviews, meaning }`: record integrity plus a plain-language `meaning` note explaining that signatures/BFT protect the record while only `review` evaluates answer quality |
| `cost_ukex` / `held_ukex` | KEX fee actually charged / amount held in escrow while running |
| `trust_allowance_used` | `true` if this was a refunded rejection by an `agent` caller that lowered the arm's trust and used part of the caller's daily allowance (`trust.free_rejections_per_day`), otherwise `false` |

---

## 6. BFT Consensus

| Method | Path | Role | Purpose |
|---|---|---|---|
| `GET` | `/api/v1/bft/status` | `viewer+` | `{ height, head_hash, protocol, validators, quorum, recent_blocks, slashing_evidence }` |
| `POST` | `/api/v1/bft/propose` | `operator+` | `{ topic, payload, inject_faults?: { "<arm_id>": "equivocate"\|"silent"\|"corrupt" } }` |
| `GET` | `/api/v1/bft/verify` | `viewer+` | Re-verifies every block hash, parent link, Ed25519 QC, and ML-DSA-65 signature from genesis A stored block that cannot be read makes the report invalid (`valid: false`). |

```bash
curl -sf -X POST http://127.0.0.1:8080/api/v1/bft/propose \
  -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" \
  -d '{"topic":"policy/v1","payload":"enable-graphlink-i8","inject_faults":{"arm-kuro":"equivocate"}}'

curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/bft/verify
```

---

## 7. Codecs (TOON & Graphlink v2)

| Method | Path | Role | Purpose |
|---|---|---|---|
| `POST` | `/api/v1/codec/toon/encode` | `operator+` | `{ data: <any JSON> }` → TOON text, byte/token stats, `roundtrip_lossless`, `elapsed_us` |
| `POST` | `/api/v1/codec/toon/decode` | `operator+` | `{ toon: string }` → `{ data, elapsed_us }` |
| `POST` | `/api/v1/codec/graphlink/compress` | `operator+` | `{ baseline, current, epsilon?, mode?: "f32"\|"i8"\|"bit1", max_keep_ratio? }` → `packet_b64` + stats |
| `POST` | `/api/v1/codec/graphlink/context-delta` | `operator+` | `{ previous_text, current_text, epsilon?, mode? }` → `vector_stats` + segment diff + `semantic_drift` |
| `GET` | `/api/v1/codec/history` | `viewer+` | Recent real compression runs recorded on this node |

```bash
curl -sf -X POST http://127.0.0.1:8080/api/v1/codec/toon/encode \
  -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" \
  -d '{"data":{"arms":[{"id":"arm-coral","tier":"core","cost":1200},{"id":"arm-pearl","tier":"edge","cost":350}]}}'

curl -sf -X POST http://127.0.0.1:8080/api/v1/codec/graphlink/compress \
  -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" \
  -d '{"baseline":[0.1,0.2,0.3,0.4],"current":[0.1,0.2,0.85,0.4],"epsilon":0.01,"mode":"i8"}'
```

---

## 8. 3-Tier Memory

| Method | Path | Role | Purpose |
|---|---|---|---|
| `GET` | `/api/v1/memory` | `viewer+` | `{ items, stats }` including `working_tokens`, `working_budget_tokens`, `archival_saved_bytes`, `qdrant_bridge` |
| `POST` | `/api/v1/memory` | `agent+` | `{ title, content, tier?, tags?, salience? }` → `{ item, evicted_to_semantic }` Each workspace may store up to 2,000 items and 16 MiB of memory content (`400` beyond that). |
| `POST` | `/api/v1/memory/search` | `viewer+` | `{ query, top_k?, tiers?, use_binary_prefilter? }` → scored results + `elapsed_us` + `candidates_scanned`. `query` may be at most 8,192 bytes (`400` beyond that). The node runs 2 to 8 searches at once, depending on its CPU count; one that finds no free slot within 5 seconds gets `429` |
| `POST` | `/api/v1/memory/{id}/page` | `agent+` | `{ target_tier: "working"\|"semantic"\|"archival" }` |
| `POST` | `/api/v1/memory/{id}/delete` | `operator+` | Deletes an owned memory item |

```bash
curl -sf -X POST http://127.0.0.1:8080/api/v1/memory \
  -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" \
  -d '{"title":"BFT Quorum","content":"For n=8, f=2 and quorum=6.","tier":"working","tags":["bft"],"salience":0.9}'

curl -sf -X POST http://127.0.0.1:8080/api/v1/memory/search \
  -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" \
  -d '{"query":"quorum for 8 validators","top_k":5,"use_binary_prefilter":true}'
```

---

## 9. WebAssembly Sandbox

| Method | Path | Role | Purpose |
|---|---|---|---|
| `GET` | `/api/v1/sandbox/modules` | `viewer+` | `{ modules, recent_runs }` (includes `octo-math`, `octo-score`, `octo-hash`, `octo-spin-guard`) |
| `POST` | `/api/v1/sandbox/execute` | `operator+` | `{ module_id, function, args, fuel_limit, max_memory_pages }` → `{ run }`. `fuel_limit` must be 100 to 5,000,000 and `max_memory_pages` 1 to 64; other values get `400` |
| `POST` | `/api/v1/sandbox/upload` | `operator+` | `{ name, description, wasm_b64 }` (max 256 KiB, zero host imports) Up to 50 uploaded modules per workspace. |

```bash
curl -sf -X POST http://127.0.0.1:8080/api/v1/sandbox/execute \
  -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" \
  -d '{"module_id":"octo-math","function":"fibonacci","args":[20],"fuel_limit":50000,"max_memory_pages":4}'
```

---

## 10. Ledger, AP2 Mandates, Marketplace & `x402`

| Method | Path | Role | Purpose |
|---|---|---|---|
| `GET` | `/api/v1/ledger/overview` | `viewer+` | `{ accounts, entries, mandates, invariant, escrows }` |
| `POST` | `/api/v1/ledger/transfer` | `operator+` | `{ from_account, to_account, amount_ukex, memo, mandate_id? }` |
| `GET` | `/api/v1/ledger/verify` | `viewer+` | Full BLAKE3 hash-chain, double-entry invariant, and Ed25519 signature check. `legacy_hash_entries` counts entries written by a release before `2.0.0`, whose hash does not cover `ref_id` and `mandate_id` |
| `GET` | `/api/v1/ledger/anchor` | `viewer+` | Hybrid-signed (Ed25519 + ML-DSA-65) Merkle checkpoint for Substrate/Polkadot-SDK |
| `POST` | `/api/v1/ledger/mandates` | `operator+` | `{ label, account_id, max_total_ukex, max_per_tx_ukex, allowed_categories, ttl_seconds }` Up to 100 active mandates per workspace; `allowed_categories` holds at most 16 entries of at most 40 characters. |
| `POST` | `/api/v1/ledger/mandates/{id}/revoke` | `operator+` | Revokes an active AP2 mandate |
| `GET` | `/api/v1/marketplace/products` | `viewer+` | `{ products }` Newest first. `?limit=` sets how many to return (default `100`, maximum `200`). |
| `POST` | `/api/v1/marketplace/products` | `agent+` | `{ title, summary, category, producer_arm_id, content, base_price_ukex, compute_tokens, parent_product_ids? }` `summary` is at most 500 characters and `category` at most 40 characters of letters, digits, `_`, or `-`. Up to 200 products per workspace. |
| `GET` | `/api/v1/marketplace/products/{id}/access` | `viewer+` | Returns `200` if owned or valid `X-Payment` / `PAYMENT-SIGNATURE` whose `entry_hash` exists in `purchases`; else **`402`** + `PAYMENT-REQUIRED` header with a persisted single-use `nonce` (10-minute expiry; capped at 32 open challenges/user, 10,000 total — returns `429` if saturated) |
| `POST` | `/api/v1/marketplace/products/{id}/purchase` | `agent+` | `{ buyer_account_id?, mandate_id?, x402_nonce }` → `{ receipt, payment_token, content, entry }`. Requires a valid unexpired `x402_nonce` issued to this caller and product via `/access` (`400` missing/unknown/expired/wrong product, `403` wrong caller or mandate exceeded, `409` already used, product already owned by this workspace, or dynamic price increased since challenge). Consumed atomically with ledger writes; failed purchases do not burn the nonce. |

```bash
# 1. Request protected product (expect HTTP 402 + PAYMENT-REQUIRED header)
curl -i -H "Authorization: Bearer $OCTOPAI_API_KEY" \
  http://127.0.0.1:8080/api/v1/marketplace/products/<product-id>/access

# 2. Purchase atomically (enforces optional AP2 mandate & pays 5% parent royalties)
curl -sf -X POST http://127.0.0.1:8080/api/v1/marketplace/products/<product-id>/purchase \
  -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" \
  -d '{"buyer_account_id":"acct:operator","x402_nonce":"<nonce-from-402>"}'
```

---

## 11. Mesh, SSE, Voice Loop, MCP, A2A, Peers, Providers & Admin

| Method | Path | Role | Purpose |
|---|---|---|---|
| `GET` | `/api/v1/mesh/events?limit=50&key_expr=octopai/**` | `viewer+` | Query WAL-backed mesh events and topic counts |
| `POST` | `/api/v1/mesh/publish` | `operator+` | `{ key_expr, payload }` — persists and broadcasts to SSE |
| `GET` | `/api/v1/links` | `viewer+` in the default workspace | Direct links to other devices: `{ "enabled": false }`, or each enrolled device with its links. See below |
| `GET` | `/api/v1/events` | `viewer+` | SSE stream (`mesh`, `link`, `task`, `bft`, `ledger`, `heartbeat`) A user may hold `security.max_streams_per_user` (default `8`) live streams and voice sockets, and the node `security.max_streams_total` (default `256`); beyond that the reply is `429` with code `too_many_streams`. A stream ends within `security.stream_recheck_seconds` (default `30`) of logout, deactivation, session expiry, or API key revocation, and when the node shuts down. |
| `GET` | `/api/v1/voice/ws` | `viewer+` (cookie or Bearer) | WebSocket for 16 kHz 16-bit mono PCM binary frames or JSON `turn` messages (`transcript`, optional `stt_ms`, `tts_ms`); cookie-authenticated upgrades fail closed (`403`) on missing or cross-origin `Origin` headers Counts toward the same stream limits as `/api/v1/events`. Frames and messages are limited to 256 KiB. The socket closes after 60 seconds without a frame, or when more than 50 frames arrive within one second. |
| `POST` | `/api/v1/voice/probe` | `operator+` | HTTP turn-latency probe (`{ transcript, stt_ms?, tts_ms? }`) compared against the 300 ms design budget |
| `POST` | `/mcp` | `agent+` | MCP `2026-07-28` stateless JSON-RPC 2.0 (echoes `MCP-Protocol-Version` & `MCP-Thread-Id`) The `octopai_graphlink_delta` tool accepts at most 100 KB per text. An unsupported version returns `400` with error `-32022`. |
| `GET` | `/api/v1/mcp/catalog` | `viewer+` | Built-in MCP tools/resources/prompts + registered `external_servers` `external_servers` is empty outside the default workspace. |
| `POST` | `/api/v1/mcp/servers` | `admin` | Register external MCP HTTP server `{ name, url, description? }` (SSRF-validated; registration only in `v1.1.1`) |
| `POST` | `/a2a` | `agent+` | A2A `1.0` JSON-RPC 2.0 (`message/send`, `tasks/get`, `tasks/cancel`, `agent/authenticatedExtendedCard`) A failed `message/send` returns HTTP `200` with a JSON-RPC `error` object (`-32602` for bad input, `-32000` otherwise; the HTTP status and error code the REST API would have used are in `error.data`). Repeating a `message.messageId` returns the first task instead of running and charging again. |
| `GET` | `/api/v1/peers` | `viewer+` | List registered federated peer nodes |
| `POST` | `/api/v1/peers` | `admin` | Register remote `octopai-node` peer `{ name, url }` (SSRF-validated) |
| `POST` | `/api/v1/peers/{id}/probe` | `operator+` | Fetch peer's `/api/v1/status` (5 s timeout) → `200 { id, status: "online"\|"unreachable", latency_ms, remote? }` |
| `GET` | `/api/v1/providers` | `viewer+` | List adapters (`has_api_key` + `key_hint` only; never plaintext key) Outside the default workspace the list is empty and the reply adds `scope: "default_workspace_only"` and a `note`. |
| `POST` | `/api/v1/providers` | `admin` | Add `openai_compat`, `anthropic`, or `gemini` LLM adapter (Gemini `model` IDs must be 1–128 chars `[A-Za-z0-9._-]`, no `..`, else `400`), or register `qdrant`/`zenoh_rest` endpoint (registration only; key AES-256-GCM sealed) |
| `POST` | `/api/v1/providers/{id}/delete` | `admin` | Remove a configured provider |
| `GET` | `/api/v1/admin/users` | `admin` | List users across workspaces |
| `POST` | `/api/v1/admin/users` | `admin` | Create user with explicit role in admin's workspace |
| `POST` | `/api/v1/admin/users/{id}/deactivate` | `admin` | Deactivate user and immediately revoke all sessions and API keys |
| `GET` | `/api/v1/audit` | `admin` | Security and action audit log (no secrets logged) |

`GET /api/v1/links` when `[links]` is on (values are examples):

```json
{
  "enabled": true,
  "device": { "id": "b1946ac92492d234", "name": "node-1" },
  "key_exprs": ["fleet/**"],
  "peers": [{
    "name": "node-2", "id": "591785b794601e21", "role": "node",
    "certificate_expires": 1806192000,
    "connected": true, "via_relay": false, "last_heard_ms": 412.0,
    "links": [{ "link": "wifi", "up": true, "round_trip_ms": 3.1, "loss": 0.0 }]
  }],
  "events": { "delivered": 12, "undelivered": 0, "missed": 0, "too_large": 0, "received": 9, "refused": 0 }
}
```

- `connected`: there is a session. The device may have gone out of reach since; `links` and `last_heard_ms` show that.
- `via_relay`: no link reaches the device directly, but it answers through another device.
- `round_trip_ms`, `loss` (0 to 1, over the last 10 checks) and `last_heard_ms` are `null` until there is something to report.
- `events` counts since the node started. `delivered` counts each node that an event reached; that node may still have refused it (`refused` there). `missed` counts events of any kind that came too fast to look at.
- Other workspaces get `403`.

```bash
# Stream live SSE events
curl -N -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/events

# Call MCP 2026-07-28 tools/list with correlation header
curl -sf -X POST http://127.0.0.1:8080/mcp \
  -H "Authorization: Bearer $OCTOPAI_API_KEY" \
  -H "Content-Type: application/json" \
  -H "MCP-Protocol-Version: 2026-07-28" \
  -H "MCP-Thread-Id: thread-01" \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}'
```

<details>
<summary><strong>Deep Dive: Static Routes &amp; Security Response Headers</strong></summary>

- `GET /docs` returns a permanent redirect (`308`) to `/docs/` (this convenience redirect is the 78th registered route and is not counted in the 77 API routes above).
- `/docs/*` serves `docs/site/` (standalone interactive HTML SPA).
- `/brand/*` serves `assets/brand/`.
- `/*` serves `web/dist/` with SPA fallback to `index.html`. Canonical path-boundary checks block `..` traversal and dotfiles.
- Security headers emitted on responses:
  - `Content-Security-Policy: default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'`
  - `Strict-Transport-Security: max-age=31536000; includeSubDomains` (when TLS is enabled, `force_secure_cookies = true`, or `OCTOPAI_ENV=production`)
  - `X-Content-Type-Options: nosniff`
  - `X-Frame-Options: DENY`
  - `Referrer-Policy: no-referrer`
  - `Permissions-Policy: camera=(), geolocation=(), payment=(), usb=(), microphone=(self)`
  - `Cross-Origin-Opener-Policy: same-origin`
  - `Cache-Control: no-store` (on `/api/*`, `/mcp`, and `/a2a` endpoints, excluding the `/api/v1/events` SSE stream)

</details>
