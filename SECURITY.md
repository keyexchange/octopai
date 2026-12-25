# Security Policy & Threat Model

**Authors:** [Ash Mozano](https://github.com/amozano) and [Lars Mæhlum](https://github.com/maehluml) · **Version:** `1.1.1` · **License:** [Apache-2.0](LICENSE)

> **TL;DR**
> - **Report vulnerabilities privately** to `ash@keyexchange.org` with subject `[SECURITY] OctopAI`. Do not file public GitHub issues for unpatched flaws.
> - **Supported version:** `1.1.x` receives security fixes (`1.0.x` users should upgrade to `1.1.1`).
> - **Core defenses:** `#![forbid(unsafe_code)]` across all 9 Rust crates, hybrid Ed25519 + FIPS 204 ML-DSA-65 signatures, Argon2id passwords, AES-256-GCM encrypted provider keys, `rustls` TLS 1.3 / 1.2, strict CSP, CSRF tokens, RBAC + workspace isolation, SSRF guards, and a zero-import fuel-metered [`wasmi`](https://github.com/wasmi-labs/wasmi) sandbox.
> - **Known limits in `v1.1.1`:** OAuth2/OIDC SSO, WebAuthn MFA, live HIBP password lookups, and native [Firecracker](https://firecracker-microvm.github.io/) microVM orchestration are `PLANNED`, not yet built in.

---

## Supported Versions

| Version | Supported | Notes |
|---|---|---|
| `1.1.x` | Yes | Current release line (`1.1.1`, `2026-12-23`); includes `vite` `7.3.8` (CVE-2026-140097) and `lz4_flex` `0.11.7` (CVE-2026-32829) |
| `1.0.x` | No | Superseded by `1.1.x` — upgrade |
| `< 1.0.0` | No | Pre-release concept docs only |

---

## Reporting a Vulnerability

1. Open a [GitHub Private Vulnerability Report](https://github.com/keyexchange/octopai/security/advisories/new) (preferred for encrypted transport on GitHub), or email **ash@keyexchange.org** with the subject line `[SECURITY] OctopAI: <short summary>`. *(No PGP key is currently published; use GitHub Private Vulnerability Reporting when you want end-to-end platform confidentiality.)*
2. Include the affected version, component or endpoint, impact assessment, and minimal reproduction steps. Omit any real user data or live credentials.
3. **Target response timeline:**
   - Initial acknowledgment: within **48 hours** (business days).
   - Triage and severity assessment: within **5 business days**.
   - Coordinated patch and advisory: scheduled by severity; we ask for up to **90 days** before public disclosure, or earlier once a fix is released.
4. We credit reporters in [CHANGELOG.md](CHANGELOG.md) unless you prefer to stay anonymous.

---

## Trust Boundaries & Threat Model

```mermaid
flowchart TB
  CLIENT["Browser / CLI / External Agent (Untrusted)"]
  TLS["TLS 1.3 / 1.2 (rustls) · Rate Limit · Method Allow-List · CSP"]
  AUTH["AuthN / CSRF / RBAC / Workspace Scope"]
  CORE["octopai-node & 8-Arm Fabric"]
  WASM["wasmi Sandbox (0 host imports, fuel + page cap)"]
  DB["SQLite WAL (Parameterized SQL + AES-256-GCM secrets)"]
  SSRF["SSRF Guard (blocks metadata & private IPs by default)"]
  EXT["Optional External LLMs & Probed Peers (MCP/Qdrant/Zenoh reg. only)"]

  CLIENT --> TLS --> AUTH --> CORE
  CORE --> WASM
  CORE --> DB
  CORE --> SSRF --> EXT
```

| Threat | Boundary | Mitigation in `v1.1.1` | Status |
|---|---|---|---|
| Memory corruption / UB | Rust runtime | `#![forbid(unsafe_code)]` in all 9 workspace crates; zero `build.rs` scripts | `IMPLEMENTED` |
| Credential stuffing / weak passwords | `/api/v1/auth/*` | Argon2id (19 MiB, t=2, p=1, unique 16-byte CSPRNG salt), 12–256 char policy, common-password rejection, per-client rate limiting (separate auth and API buckets; `X-Forwarded-For` honored only from `OCTOPAI_TRUSTED_PROXIES`). IPv6 clients are limited per `/64`. The limiter tracks at most 10,000 clients and makes room by dropping expired records first, then clients that still have allowance left (quietest first), and currently limited clients last, so a flood of addresses cannot lock new clients out. The limit is not exact under that pressure: records of clients below their limit can be dropped when the table is full, so a client that spreads its requests while thousands of other addresses arrive can exceed its limit. Changing a password ends that user's sessions and revokes their API keys. | `IMPLEMENTED` |
| Session hijacking & fixation | Browser cookies | Opaque CSPRNG tokens stored BLAKE3-hashed in SQLite; rotated on login; `HttpOnly`, `SameSite=Lax`, `Path=/`, and `__Host-` + `Secure` over HTTPS; inactivity + absolute expiry; logout invalidates **all** active sessions for the user | `IMPLEMENTED` |
| Cross-site request forgery (CSRF) & CSWSH | Cookie-auth writes & WS | `GET /api/v1/auth/csrf` sets `HttpOnly` cookie and returns token in JSON; `X-CSRF-Token` required on every cookie-authenticated `POST`; cookie-authenticated `GET /api/v1/voice/ws` upgrades validate `Origin` against the allow-list and fail closed (`403`) on missing or cross-origin `Origin` headers | `IMPLEMENTED` |
| Cross-site scripting (XSS) | Studio UI & Docs SPA | Strict CSP (`default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'`); zero `unsafe-inline`/`unsafe-eval` for scripts, zero `innerHTML`, `outerHTML`, `document.write`, `insertAdjacentHTML`, `eval`, or inline scripts | `IMPLEMENTED` |
| Clickjacking & MIME sniffing | HTTP headers | `X-Frame-Options: DENY`, `frame-ancestors 'none'`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `Permissions-Policy`, `Cross-Origin-Opener-Policy: same-origin`, `Cache-Control: no-store` on API responses (except `/api/v1/events` SSE) | `IMPLEMENTED` |
| SQL injection & error leaks | SQLite WAL | 100% parameterized queries; generic `{ "error": { "code", "message" } }` responses with no SQL or stack traces | `IMPLEMENTED` |
| Cross-tenant access (IDOR) | Multi-tenant API | Server-side RBAC (`admin > operator > agent > viewer`) and `workspace_id` / owner checks on every query; self-registration isolates each user in `ws_<id>` | `IMPLEMENTED` |
| Path traversal | Static file serving | Canonical path-boundary verification for `/docs/*`, `/brand/*`, and `/*`; dotfiles and paths outside root are rejected | `IMPLEMENTED` |
| Runaway or malicious Wasm | `/api/v1/sandbox/*` | Magic-byte check (`\0asm\x01\0\0\0`), 256 KiB cap, `wasmi` validation, zero host imports, strict fuel limit and linear-memory page cap | `IMPLEMENTED` |
| Byzantine / equivocating arm | BFT consensus | Ed25519 signature check on every vote, `>2/3` quorum (`6/8`), equivocation proof, automatic stake slashing to `acct:slash-pool`, quarantine | `IMPLEMENTED` |
| Double-spend / overspend | Ledger, `x402`, AP2 | Atomic `i128` double-entry writes, journal-replay balance verification, 2-phase escrow, server-enforced single-use `402` challenge nonces (BLAKE3-hashed in SQLite, 10-minute expiry, bound to `(product_id, workspace_id, user_id, quoted_price)` and consumed atomically in the ledger transaction; bounded to 32 open challenges/user and 10,000 total; price increases after challenge fail closed with `409`), Ed25519-signed `x402` receipts bound to `(product_id, buyer_account, entry_hash)` and verified against recorded `purchases`, signed AP2 per-tx/total/category/TTL caps | `IMPLEMENTED` |
| SSRF & DNS rebinding | Outbound adapters | Scheme allow-list (`http`/`https`), pins validated DNS answers for the outbound request (`resolve_to_addrs`), blocks redirects, trailing-dot FQDNs, `0.0.0.0/8`, `169.254.0.0/16`, `fe80::/10`, `::1`, IPv4-compatible IPv6, NAT64 `64:ff9b::/96`, documentation/benchmarking/reserved, and private ranges unless `OCTOPAI_ALLOW_PRIVATE_UPSTREAMS=true`; Gemini `model` IDs restricted to `[A-Za-z0-9._-]` (1–128 chars, no `..`) | `IMPLEMENTED` |
| Secret exposure at rest / in logs | Providers & audit | Provider API keys sealed with AES-256-GCM under `OCTOPAI_MASTER_KEY`; `GET` returns only `has_api_key` and `key_hint`; secrets excluded from `/api/v1/audit` and logs | `IMPLEMENTED` |
| Harvest-now-decrypt/forge-later | Provenance & anchors | Hybrid Ed25519 + FIPS 204 ML-DSA-65 signatures on finalized BFT blocks, task provenance, products, and Merkle anchors | `IMPLEMENTED` |
| Eavesdropping, forgery and replay on direct links | `[links]` (off by default) | Noise `KK` (X25519, ChaCha20-Poly1305, BLAKE2s) between devices with a valid hybrid-signed certificate; each message accepted once; removal takes effect at once on the device where it is made; relays forward only between enrolled devices, once per frame, and cannot read content | `IMPLEMENTED` |
| Events from other nodes | `[links]` | Accepted only from enrolled devices with the role `node`, for configured key expressions, at most 600 per minute and device, into the default workspace, marked with their sender | `IMPLEMENTED` |
| Hardware-level microVM isolation | Host OS | Optional Firecracker microVM / KVM orchestration (operators can deploy `octopai-node` inside a VM today) | `PLANNED` |
| Enterprise SSO & phishing-resistant MFA | Identity | OAuth2/OIDC federation, WebAuthn/FIDO2 MFA, and live HIBP k-anonymity password check | `PLANNED` |

---

## Direct Links: What Is Not Protected

These limits apply when `[links]` is on. [docs/RADIO_LINKS.md](docs/RADIO_LINKS.md) has the details.

- **No post-quantum key exchange.** Certificates have hybrid signatures, but session keys rest on X25519 alone. Someone who records traffic now could read it with a future quantum computer.
- **No protection against jamming or traffic analysis.** Relays and listeners see device IDs, sizes and timing.
- **New sessions can be delayed** by someone who keeps forging handshakes. Existing sessions go on, because their renewal travels inside them.
- **Relayed traffic can be stopped** by forged frames that use up a relay's allowance for two devices. Direct links are not affected.
- **Messages can be held back** and let through once, up to about 70 minutes later. Commands that must not act late need a time or sequence of their own.
- **The hop count is not authenticated,** so someone in reach can shorten how far a frame is relayed.
- **Each device has its own list.** A removed device can still talk to devices whose list has not been updated, until its certificate expires.
- **Keep the fleet key offline.** Whoever has it can enrol devices.

---

## Cryptographic Primitives

| Purpose | Algorithm | Notes |
|---|---|---|
| Classical signatures & `did:key` | **Ed25519 (strict)** | Per-node and per-arm keys using strict verification (`verify_strict`); every BFT vote, ledger entry, and task record |
| Post-quantum signatures | **ML-DSA-65 (FIPS 204)** | Paired with Ed25519 for hybrid checkpoint, provenance, and anchor signatures |
| Hashing, chains & key digests | **BLAKE3** | Ledger chain, Merkle trees, Graphlink v2 integrity, session & API-key hashing |
| Password hashing | **Argon2id** | Memory-hard KDF with unique 16-byte OS-CSPRNG salt per user |
| Secrets at rest | **AES-256-GCM** | Authenticated encryption for external provider API keys; unique nonce per seal |
| Transport security | **TLS 1.3 / 1.2 (`rustls`)** | Enabled via `OCTOPAI_TLS_CERT` and `OCTOPAI_TLS_KEY` (startup fails closed if only one is set) |
| Direct link sessions | **Noise `KK`: X25519, ChaCha20-Poly1305, BLAKE2s** | Through [`snow`](https://github.com/mcginty/snow); new keys for each session, replaced after an hour or 2^20 messages. Not post-quantum |
| Token comparison | **Constant-time equality** | Used when verifying BLAKE3-hashed `oct_...` Bearer API keys and session tokens |
| Randomness | **OS CSPRNG** | Used for keys, salts, session tokens, CSRF tokens, and `x402` nonces |

---

## Authentication & API Key Hygiene

- **Browser sessions:** Tokens are never placed in `localStorage`, `sessionStorage`, or URL query strings. (`docs/site/` stores only the non-sensitive `dark`/`light` theme preference in `localStorage`.)
- **Machine-to-machine (M2M) auth:** Pass `Authorization: Bearer oct_...`. API keys are shown once at creation and cannot exceed the creator's role. When both a Bearer token and a session cookie are sent on the same request, Bearer authentication takes precedence (`authenticate` in `crates/octopai-node/src/state.rs`) and skips the CSRF header check.
- **Immediate revocation:** `POST /api/v1/admin/users/{id}/deactivate` invalidates all active sessions and API keys for that user immediately. `POST /api/v1/auth/password` invalidates other active sessions and revokes all of that user's API keys.
- **Strict HTTP methods:** Only `GET`, `HEAD`, `POST`, and `OPTIONS` are accepted. `TRACE`, `PUT`, and `DELETE` are rejected with `405 Method Not Allowed`.
- **Master key:** Production fails closed if `OCTOPAI_MASTER_KEY` is unset. In local development without it, the node generates a random 32-byte CSPRNG key, saves it to `<data_dir>/.dev_master_key` (`0600`) so local restarts can reopen sealed keys, and logs a warning.

---

## Production Hardening Checklist

- [ ] Generate a 32-byte random `OCTOPAI_MASTER_KEY` and store it in your secrets manager (never in a repo or container image layer).
- [ ] Enable TLS 1.3 / 1.2 with `OCTOPAI_TLS_CERT` and `OCTOPAI_TLS_KEY` so cookies receive `__Host-` and `Secure` (setting `OCTOPAI_ENV=production` also enforces `Secure` `__Host-` cookies and HSTS unconditionally).
- [ ] Complete `POST /api/v1/auth/setup` immediately on first boot over a private network (it returns `409 Conflict` once the first admin exists).
- [ ] Keep `OCTOPAI_ALLOW_PRIVATE_UPSTREAMS=false` unless you intentionally connect to local Ollama, `llama.cpp`, or private-LAN peer nodes (or need to register private-LAN `qdrant`/`zenoh_rest`/MCP URLs, which are registration-only in `v1.1.1`).
- [ ] Configure `OCTOPAI_TRUSTED_PROXIES` only with exact reverse-proxy IP addresses when running behind a proxy that sets `X-Forwarded-For`.
- [ ] Leave `security.allow_public_registration` off (the default) unless you want self-service sign-up. If you turn it on, set `security.max_registered_workspaces` to the number of workspaces you expect; each sign-up is an `operator` in its own workspace with a 10 KEX starter balance.
- [ ] Restrict CORS to exact trusted origins (never `*`).
- [ ] Run the container or systemd service as an unprivileged user with a read-only root filesystem and a dedicated writable volume for SQLite WAL.
- [ ] Place `/metrics` and `/api/v1/admin/*` behind network ACLs or an internal ingress when exposing a node to untrusted networks.
- [ ] Back up the SQLite database (using an online backup or WAL checkpoint) alongside the `OCTOPAI_MASTER_KEY` and node signing keys.
- [ ] Schedule periodic `GET /api/v1/bft/verify` and `GET /api/v1/ledger/verify` checks and alert on `valid: false` or `ledger_balanced: false`.

<details>
<summary><strong>Deep Dive: Sandbox &amp; Side-Channel Boundaries</strong></summary>

`octopai-sandbox` runs WebAssembly in `wasmi`, a pure-Rust interpreter with no JIT compiler and zero host imports. An uploaded module cannot read files, open sockets, inspect environment variables, read wall-clock time, or call host functions. Fuel metering stops infinite loops (try the built-in `octo-spin-guard` module) and linear-memory limits cap each call's 64 KiB Wasm pages.

For hostile multi-tenant workloads requiring hardware-enforced kernel and CPU-cache isolation—or when you later run native code outside Wasm—deploy each `octopai-node` inside a dedicated **Firecracker microVM**, **gVisor** sandbox, or **KVM/Incus** guest, matching the nested isolation model in the [Blueprint for a Cognitive Fabric (v1)](docs/Blueprint%20for%20a%20Cognitive%20Fabric%20%28v1%29.pdf).

</details>
