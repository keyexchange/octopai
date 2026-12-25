# OctopAI Repository Guidelines

**Authors:** [Ash Mozano](https://github.com/amozano) and [Lars Mæhlum](https://github.com/maehluml)
**License:** Apache-2.0

These conventions apply to contributors and automated coding agents working in this repository.

## Branching, Commits, and Pushing

- Keep all local changes on the `main` branch (do not leave unpushed commits on side branches or detached heads).
- Push to `origin` after committing verified changes:
  - With [Jujutsu (`jj`)](https://jj-vcs.github.io/jj/latest/install-and-setup/): `jj commit -m "<message>"`, `jj bookmark set main -r @-`, `jj git push --bookmark main`.
  - Never force-push or rewrite published history on `main` without explicit maintainer approval.
- Use commit author identity `Prof Ash <ash@keyexchange.org>` for maintainer commits.

## Containers and Third-Party Tools

- Treat [Podman](https://podman.io/docs/installation) (and `podman compose`) as the **primary** container engine in all docs, scripts, `Makefile` targets, and examples.
- Keep [Docker](https://docs.docker.com/get-started/get-docker/) as a documented backup/fallback option where containers are referenced.
- Whenever introducing or referencing a third-party tool or runtime in documentation or artifacts, embed a link to its official download or installation page.
- Keep `.containerignore` and `.dockerignore` synchronized so host `node_modules/`, `target/`, and local secrets (`.env`, `*.pem`, `*.key`) never enter container build contexts.

## Versioning, Security, and Public Hygiene

- Follow [Semantic Versioning 2.0.0](https://semver.org/spec/v2.0.0.html) in lockstep across `VERSION`, `Cargo.toml`, `web/package.json`, container tags, `deploy/kubernetes.yaml`, `compose.yaml`, `Makefile`, `README.md`, `CHANGELOG.md`, `docs/`, and `docs/site/`.
- Keep `unsafe_code = "forbid"` across all Rust crates and avoid adding `build.rs` scripts so `cargo check` works cleanly in restricted environments.
- Never commit secrets, `.env` files, private keys, or non-public registry URLs (keep `web/package-lock.json` excluded unless generated strictly against the public npm registry with verified `https://registry.npmjs.org` entries).
- Keep all documentation and UI copy in plain, accurate English grounded in implemented code; never present planned or stubbed features as live.

## Verification Before Pushing

- Rust: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace --locked` (run inside Podman when host execution is restricted).
- Web: `cd web && npm run typecheck && npm run build && npx vitest run --coverage`.
- Docs SPA: `node --check docs/site/data.js && node --check docs/site/app.js`.
