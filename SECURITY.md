# 🔒 Security Policy & Threat Model

**Author:** Prof Ash (ash@keyexchange.com) · **Version:** `1.0.0` · **License:** [Apache-2.0](LICENSE)

> **TL;DR**
> - **Report vulnerabilities privately** to `ash@keyexchange.com` with subject `[SECURITY] OctopAI`. Do not file public GitHub issues for unpatched flaws.
> - **Supported version:** `1.0.x` receives security fixes.
> - **Core defenses:** `#![forbid(unsafe_code)]` across all 8 Rust crates, hybrid Ed25519 + FIPS 204 ML-DSA-65 signatures, Argon2id passwords, AES-256-GCM encrypted provider keys, `rustls` TLS 1.3, strict CSP, CSRF tokens, RBAC + workspace isolation, SSRF guards, and a zero-import fuel-metered `wasmi` sandbox.
> - **Known limits in `v1.0.0`:** OAuth2/OIDC SSO, WebAuthn MFA, live HIBP password lookups, and native Firecracker microVM orchestration are `PLANNED`, not yet built in.

---

## Supported Versions

| Version | Supported | Notes |
|---|---|---|
| `1.0.x` | Yes | Current release line |
| `< 1.0.0` | No | Pre-release concept docs only |

---

## Reporting a Vulnerability

1. Email **ash@keyexchange.com** with the subject line `[SECURITY] OctopAI: <short summary>`.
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
  TLS["TLS 1.3 (rustls) · Rate Limit · Method Allow-List · CSP"]
  AUTH["AuthN / CSRF / RBAC / Workspace Scope"]
  CORE["octopai-node & 8-Arm Fabric"]
  WASM["wasmi Sandbox (0 host imports, fuel + page cap)"]
  DB["SQLite WAL (Parameterized SQL + AES-256-GCM secrets)"]
  SSRF["SSRF Guard (blocks metadata & private IPs by default)"]
  EXT["Optional External LLMs / MCP / Qdrant / Zenoh / Peers"]

  CLIENT --> TLS --> AUTH --> CORE
  CORE --> WASM
  CORE --> DB
  CORE --> SSRF --> EXT
```

| Threat | Boundary | Mitigation in `v1.0.0` | Status |
|---|---|---|---|
| Memory corruption / UB | Rust runtime | `#![forbid(unsafe_code)]` in all 8 workspace crates; zero `build.rs` scripts | `IMPLEMENTED` |
| Credential stuffing / weak passwords | `/api/v1/auth/*` | Argon2id (unique 16-byte CSPRNG salt), 12–256 char policy, common-password rejection, per-IP and per-principal rate limiting | `IMPLEMENTED` |
| Session hijacking & fixation | Browser cookies | Opaque CSPRNG tokens stored BLAKE3-hashed in SQLite; rotated on login; `HttpOnly`, `SameSite=Lax`, `Path=/`, and `__Host-` + `Secure` over HTTPS; inactivity + absolute expiry; logout invalidates **all** active sessions for the user | `IMPLEMENTED` |
| Cross-site request forgery (CSRF) | Cookie-auth writes | `GET /api/v1/auth/csrf` sets `HttpOnly` cookie and returns token in JSON; `X-CSRF-Token` required on every cookie-authenticated `POST` (including setup, login, register, logout, password change, upload) | `IMPLEMENTED` |
| Cross-site scripting (XSS) | Studio UI & Docs SPA | Strict CSP (`default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'`); zero `unsafe-inline`/`unsafe-eval` for scripts, zero `innerHTML`, `outerHTML`, `document.write`, `insertAdjacentHTML`, `eval`, or inline scripts | `IMPLEMENTED` |
| Clickjacking & MIME sniffing | HTTP headers | `X-Frame-Options: DENY`, `frame-ancestors 'none'`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `Permissions-Policy`, `Cache-Control: no-store` on API responses | `IMPLEMENTED` |
| SQL injection & error leaks | SQLite WAL | 100% parameterized queries; generic `{ "error": { "code", "message" } }` responses with no SQL or stack traces | `IMPLEMENTED` |
| Cross-tenant access (IDOR) | Multi-tenant API | Server-side RBAC (`admin > operator > agent > viewer`) and `workspace_id` / owner checks on every query; self-registration isolates each user in `ws_<id>` | `IMPLEMENTED` |
| Path traversal | Static file serving | Canonical path-boundary verification for `/docs/*`, `/brand/*`, and `/*`; dotfiles and paths outside root are rejected | `IMPLEMENTED` |
| Runaway or malicious Wasm | `/api/v1/sandbox/*` | Magic-byte check (`\0asm\x01\0\0\0`), 256 KiB cap, `wasmi` validation, zero host imports, strict fuel limit and linear-memory page cap | `IMPLEMENTED` |
| Byzantine / equivocating arm | BFT consensus | Ed25519 signature check on every vote, `>2/3` quorum (`6/8`), equivocation proof, automatic stake slashing to `acct:slash-pool`, quarantine | `IMPLEMENTED` |
| Double-spend / replay / overspend | Ledger, `x402`, AP2 | Atomic `i128` double-entry writes, 2-phase escrow, single-use `x402` nonces with expiry, signed AP2 per-tx/total/category/TTL caps | `IMPLEMENTED` |
| SSRF to cloud metadata / LAN | Outbound adapters | Scheme allow-list (`http`/`https`), blocks `169.254.0.0/16`, `fe80::/10`, `::1`, and private ranges unless `OCTOPAI_ALLOW_PRIVATE_UPSTREAMS=true` | `IMPLEMENTED` |
| Secret exposure at rest / in logs | Providers & audit | Provider API keys sealed with AES-256-GCM under `OCTOPAI_MASTER_KEY`; `GET` returns only `has_api_key` and `key_hint`; secrets excluded from `/api/v1/audit` and logs | `IMPLEMENTED` |
| Harvest-now-decrypt/forge-later | Provenance & anchors | Hybrid Ed25519 + FIPS 204 ML-DSA-65 signatures on finalized BFT blocks, task provenance, products, and Merkle anchors | `IMPLEMENTED` |
| Hardware-level microVM isolation | Host OS | Optional Firecracker microVM / KVM orchestration (operators can deploy `octopai-node` inside a VM today) | `PLANNED` |
| Enterprise SSO & phishing-resistant MFA | Identity | OAuth2/OIDC federation, WebAuthn/FIDO2 MFA, and live HIBP k-anonymity password check | `PLANNED` |

---

## Cryptographic Primitives

| Purpose | Algorithm | Notes |
|---|---|---|
| Classical signatures & `did:key` | **Ed25519** | Per-node and per-arm keys; every BFT vote, ledger entry, and task record |
| Post-quantum signatures | **ML-DSA-65 (FIPS 204)** | Paired with Ed25519 for hybrid checkpoint, provenance, and anchor signatures |
| Hashing, chains & key digests | **BLAKE3** | Ledger chain, Merkle trees, Graphlink v2 integrity, session & API-key hashing |
| Password hashing | **Argon2id** | Memory-hard KDF with unique 16-byte OS-CSPRNG salt per user |
| Secrets at rest | **AES-256-GCM** | Authenticated encryption for external provider API keys; unique nonce per seal |
| Transport security | **TLS 1.3 (`rustls`)** | Enabled via `OCTOPAI_TLS_CERT` and `OCTOPAI_TLS_KEY` |
| Token comparison | **Constant-time equality** | Used when verifying BLAKE3-hashed `oct_...` Bearer API keys and session tokens |
| Randomness | **OS CSPRNG** | Used for keys, salts, session tokens, CSRF tokens, and `x402` nonces |

---

## Authentication & API Key Hygiene

- **Browser sessions:** Tokens are never placed in `localStorage`, `sessionStorage`, or URL query strings. (`docs/site/` stores only the non-sensitive `dark`/`light` theme preference in `localStorage`.)
- **Machine-to-machine (M2M) auth:** Pass `Authorization: Bearer oct_...`. API keys are shown once at creation, cannot exceed the creator's role, and skip the CSRF header only when no session cookie is attached.
- **Immediate revocation:** `POST /api/v1/admin/users/{id}/deactivate` invalidates all active sessions and API keys for that user immediately. `POST /api/v1/auth/password` invalidates other active sessions.
- **Strict HTTP methods:** Only `GET`, `HEAD`, `POST`, and `OPTIONS` are accepted. `TRACE`, `PUT`, and `DELETE` are rejected with `405 Method Not Allowed`.
- **Master key:** Production fails closed if `OCTOPAI_MASTER_KEY` is unset. In local development without it, the node generates an ephemeral CSPRNG key and prints a loud warning (sealed provider keys will not survive a restart).

---

## Production Hardening Checklist

- [ ] Generate a 32-byte random `OCTOPAI_MASTER_KEY` and store it in your secrets manager (never in a repo or container image layer).
- [ ] Enable TLS 1.3 with `OCTOPAI_TLS_CERT` and `OCTOPAI_TLS_KEY` so cookies receive `__Host-` and `Secure`.
- [ ] Complete `POST /api/v1/auth/setup` immediately on first boot over a private network (it returns `409 Conflict` once the first admin exists).
- [ ] Keep `OCTOPAI_ALLOW_PRIVATE_UPSTREAMS=false` unless you intentionally connect to local Ollama, `llama.cpp`, Qdrant, Zenoh, or private-LAN peer nodes.
- [ ] Restrict CORS to exact trusted origins (never `*`).
- [ ] Run the container or systemd service as an unprivileged user with a read-only root filesystem and a dedicated writable volume for SQLite WAL.
- [ ] Place `/metrics` and `/api/v1/admin/*` behind network ACLs or an internal ingress when exposing a node to untrusted networks.
- [ ] Back up the SQLite database (using an online backup or WAL checkpoint) alongside the `OCTOPAI_MASTER_KEY` and node signing keys.
- [ ] Schedule periodic `GET /api/v1/bft/verify` and `GET /api/v1/ledger/verify` checks and alert on `valid: false` or `ledger_balanced: false`.

<details>
<summary><strong>Deep Dive: Sandbox &amp; Side-Channel Boundaries</strong></summary>

`octopai-sandbox` runs WebAssembly in `wasmi`, a pure-Rust interpreter with no JIT compiler and zero host imports. An uploaded module cannot read files, open sockets, inspect environment variables, read wall-clock time, or call host functions. Fuel metering stops infinite loops (try the built-in `octo-spin-guard` module) and linear-memory limits cap each call's 64 KiB Wasm pages.

For hostile multi-tenant workloads requiring hardware-enforced kernel and CPU-cache isolation—or when you later run native code outside Wasm—deploy each `octopai-node` inside a dedicated **Firecracker microVM**, **gVisor** sandbox, or **KVM/Incus** guest, matching the nested isolation model in the [Blueprint for a Cognitive Fabric (v1)](docs/Blueprint%20for%20a%20Cognitive%20Fabric%20(v1).pdf).

</details>
