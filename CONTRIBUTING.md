# Contributing to OctopAI

**Authors:** [Ash Mozano](https://github.com/amozano) and [Lars Mæhlum](https://github.com/maehluml) · **Version:** `1.1.1` · **License:** [Apache-2.0](LICENSE)

> **TL;DR**
> - Fork https://github.com/keyexchange/octopai, keep changes focused, and add tests for every behavior change.
> - Every Rust workspace crate keeps `#![forbid(unsafe_code)]` and zero `build.rs` scripts.
> - Never add fake metrics, hardcoded secrets, `innerHTML`, or inline scripts.
> - Follow [SemVer 2.0.0](https://semver.org/) and keep `VERSION`, `Cargo.toml`, `web/package.json`, and docs in lockstep when cutting a release.

Thank you for helping build OctopAI and the KeyExchange.org ecosystem. This guide covers how to report issues, propose changes, write code that fits the repository, and pass checks before opening a pull request.

---

## Ways to Contribute

- **Bug reports:** Open a GitHub issue with your OS, `octopai-node` version, exact reproduction steps, and redacted logs (never paste API keys, cookies, or `OCTOPAI_MASTER_KEY`).
- **Security vulnerabilities:** Do **not** open a public issue. Follow the coordinated disclosure steps in [SECURITY.md](SECURITY.md).
- **Documentation & examples:** Clarify guides in `docs/`, add tested [`curl`](https://curl.se/download.html) snippets, or improve accessibility in `docs/site/`.
- **Code & adapters:** Fix bugs, write deterministic Wasm kernels, add optional provider adapters, or expand property and integration tests.

---

## Contribution Workflow

```mermaid
flowchart LR
  A["1. Open Issue or RFC"] --> B["2. Fork & Branch"]
  B --> C["3. Implement + Tests"]
  C --> D["4. Format, Lint & Verify"]
  D --> E["5. Open Pull Request"]
  E --> F["6. Review & Merge"]
```

For large changes (new wire formats, consensus modifications, ledger schema changes, or new workspace crates), open a short design issue first so maintainers can agree on the contract before you write a full implementation.

---

## Local Development Setup

### Prerequisites

- **Rust:** Recent stable toolchain via [rustup](https://rustup.rs/) (`1.89+`, with `rustfmt` and `clippy`).
- **Node.js:** Version `20.19+` or `22.12+` from [nodejs.org](https://nodejs.org/en/download) with [npm](https://docs.npmjs.com/downloading-and-installing-node-js-and-npm).
- **Version control:** [Git](https://git-scm.com/downloads) (or [Jujutsu (`jj`)](https://jj-vcs.github.io/jj/latest/install-and-setup/) for maintainers).
- **Optional:** `wasm32-unknown-unknown` target for compiling custom Wasm actors; [Podman](https://podman.io/docs/installation) (primary) and [Podman Compose](https://github.com/containers/podman-compose#installation) — or [Docker](https://docs.docker.com/get-started/get-docker/) / [Docker Compose](https://docs.docker.com/compose/install/) as a backup — for container, restricted-host Rust test, and multi-node runs; [GNU Make](https://www.gnu.org/software/make/).

### Clone and Check

```bash
git clone https://github.com/keyexchange/octopai.git
cd octopai

# Rust formatting, lints, and workspace tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked

# Frontend type-check, tests, and production build
# (web/package.json pins exact versions; npm ci works if you generate a public package-lock.json)
npm --prefix web install --no-audit --no-fund
npm --prefix web run typecheck
npm --prefix web run build
npm --prefix web test

# Docs SPA syntax check
node --check docs/site/data.js
node --check docs/site/app.js
```

When running on a host that restricts executing newly compiled Rust binaries, run workspace tests inside Podman with `make test-rust-podman` (see [docs/DEVELOPER_GUIDE.md](docs/DEVELOPER_GUIDE.md) for details and the full 9-crate map).

### Maintainer Workflow (Jujutsu / `jj`)

Maintainers use [Jujutsu (`jj`)](https://jj-vcs.github.io/jj/latest/install-and-setup/) and keep all local changes on `main`, pushing verified commits to `origin` immediately after committing (never leaving unpushed commits on side branches or detached heads):

```bash
jj status
jj commit -m "feat(scope): short imperative summary"
jj bookmark set main -r @-
jj git push --bookmark main
```

Never force-push or rewrite published history on `main` without explicit maintainer approval.

---

## Engineering Standards

| Area | Requirement |
|---|---|
| **Rust safety** | Keep `#![forbid(unsafe_code)]` in every crate under `crates/`. Do not add `build.rs` scripts without maintainer approval. |
| **Honest data** | Never ship hardcoded KPIs, placeholder benchmarks, or synthetic LLM outputs. Missing runtime values return `null` and display a plain message such as `No runs yet`. |
| **Accounting** | Keep all KEX math in exact integer `i128` micro-KEX inside `octopai-ledger`. Every journal entry must preserve `sum(debits) == sum(credits)`. |
| **Security** | Parameterize every SQL query. Enforce server-side RBAC, `workspace_id` isolation, and CSRF checks on cookie-authenticated writes. Validate outbound URLs against SSRF. |
| **Frontend & CSP** | Zero `dangerouslySetInnerHTML`, `innerHTML`, `outerHTML`, `document.write`, `insertAdjacentHTML`, `eval`, `new Function`, or inline `<script>` / `on*=` attributes. Zero `alert()`, `confirm()`, or `prompt()`. |
| **HTTP API** | Stick to `GET`, `HEAD`, `POST`, and `OPTIONS`. Return the standard `{ "error": { "code", "message" } }` envelope without leaking SQL or stack traces. |
| **Test servers** | Bind local test servers strictly to `127.0.0.1`, never to all interfaces. |
| **Plain copy** | Write clear, direct prose for real users. Avoid hype words, unexplained abbreviations, and ALL-CAPS labels. |
| **Dependencies** | Prefer minimal, well-maintained crates and packages. Justify every new dependency in your PR description and run `npm audit` / advisory checks. |

---

## Commit Messages & Versioning

Use clear, imperative commit subjects with an optional scope:

```text
feat(codec): add optional max_keep_ratio guard for graphlink
fix(bft): reject duplicate precommit from same validator in one round
docs(api): clarify x402 PAYMENT-REQUIRED header decoding
test(ledger): add property test for 5% multi-parent royalty rounding
```

OctopAI follows **Semantic Versioning 2.0.0**:

- **MAJOR (`X.0.0`):** Breaking changes to HTTP/MCP/A2A contracts, wire formats, or persistent ledger invariants.
- **MINOR (`x.Y.0`):** Backwards-compatible features, endpoints, or optional adapters.
- **PATCH (`x.y.Z`):** Bug fixes, security fixes, UI fixes, and behavior-preserving refactors.

---

## Pull Request Checklist

- [ ] Change matches the scope of a linked issue or stays small and focused.
- [ ] `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, and `cargo test --workspace --locked` pass.
- [ ] `web/` type-check, tests, and build pass (if frontend files changed).
- [ ] New or changed endpoints are reflected in [docs/API_REFERENCE.md](docs/API_REFERENCE.md) and [docs/site/data.js](docs/site/data.js).
- [ ] No secrets, private keys, local machine paths, or personal data appear in the diff.
- [ ] Component status tables accurately distinguish `IMPLEMENTED`, `PROTOTYPE`, and `PLANNED`.
- [ ] Docs note whether any latency or sizing number is a **design budget**, a **formula**, or a **measured** result with reproduction steps.

---

## Community Standards

Be respectful, direct, and constructive in issues, discussions, and reviews. Critique designs and code, not people. Assume good intent, welcome newcomers, and give credit when building on someone else's work. By submitting a contribution, you agree that it is licensed under the [Apache License 2.0](LICENSE) and that you have the right to contribute it.

<details>
<summary><strong>Deep Dive: Adding a New Optional Provider Adapter</strong></summary>

1. Add the adapter variant in `crates/octopai-fabric` behind the existing SSRF-validated HTTP client.
2. Store any credential exclusively through `octopai-crypto` AES-256-GCM sealing; return only `has_api_key` and a masked `key_hint` (last 4 characters) from `GET /api/v1/providers`.
3. Tag task outputs honestly as `execution_engine: "provider:<name>"` and handle upstream timeouts or HTTP errors with the `upstream_error` code without leaking response headers or tokens.
4. Add unit tests covering request serialization, error mapping, SSRF rejection (including `169.254.169.254` and `fe80::1`), and key redaction.
5. Document the adapter in [docs/INSTALLATION.md](docs/INSTALLATION.md) and [docs/API_REFERENCE.md](docs/API_REFERENCE.md).

</details>
