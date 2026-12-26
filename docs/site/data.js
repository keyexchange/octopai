/* OctopAI v1.1.1 — Interactive Documentation Reference Data
 * Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) | License: Apache-2.0
 * All entries mirror the v1.1.1 API contract, Rust workspace, and Blueprint v1.
 * No synthetic runtime telemetry or hardcoded benchmark measurements live here.
 */
(() => {
  "use strict";

  const ARMS = [
    {
      id: "arm-coral",
      name: "Coral",
      emoji: "🧠",
      svg: "./assets/brand/svg/arm-coral.svg",
      role: "reason",
      specialty: "Reasoning & Planning",
      accent: "#F06449",
      tier: "core",
      caps: ["reason", "plan", "summarize", "analyze"],
      baseCostUkex: 1200,
      wallet: "acct:arm-coral",
      x: 250,
      y: 66,
      summary: "Handles structured planning, synthesis, and multi-step task analysis. Uses a configured LLM provider when selected, or its deterministic local kernel tagged local-kernel:arm-coral."
    },
    {
      id: "arm-nori",
      name: "Nori",
      emoji: "🌿",
      svg: "./assets/brand/svg/arm-nori.svg",
      role: "memory",
      specialty: "Memory & Recall",
      accent: "#10B981",
      tier: "edge",
      caps: ["memory", "recall", "rag", "index"],
      baseCostUkex: 600,
      wallet: "acct:arm-nori",
      x: 356,
      y: 110,
      summary: "Coordinates 3-tier OS-paged memory across Working, Semantic, and Archival tiers using the 256-d local encoder, 1-bit Hamming prefilter, and lexical scoring."
    },
    {
      id: "arm-vega",
      name: "Vega",
      emoji: "🧭",
      svg: "./assets/brand/svg/arm-vega.svg",
      role: "route",
      specialty: "Signal & Topology",
      accent: "#06B6D4",
      tier: "edge",
      caps: ["route", "probe", "classify", "telemetry"],
      baseCostUkex: 400,
      wallet: "acct:arm-vega",
      x: 400,
      y: 216,
      summary: "Classifies incoming prompts, evaluates candidate arm scores across five routing strategies, probes federated peers, and tracks live signal health."
    },
    {
      id: "arm-kuro",
      name: "Kuro",
      emoji: "🛡️",
      svg: "./assets/brand/svg/arm-kuro.svg",
      role: "guard",
      specialty: "Consensus & Trust",
      accent: "#6366F1",
      tier: "enclave",
      caps: ["verify", "bft", "audit", "policy"],
      baseCostUkex: 900,
      wallet: "acct:arm-kuro",
      x: 356,
      y: 322,
      summary: "Guards policy checks, BFT quorum certificates, equivocation proofs, and audit verification using Ed25519 votes and FIPS 204 ML-DSA-65 checkpoints."
    },
    {
      id: "arm-saffron",
      name: "Saffron",
      emoji: "⚖️",
      svg: "./assets/brand/svg/arm-saffron.svg",
      role: "ledger",
      specialty: "Clearing & Pricing",
      accent: "#F59E0B",
      tier: "core",
      caps: ["settle", "price", "ledger", "mandate"],
      baseCostUkex: 500,
      wallet: "acct:arm-saffron",
      x: 250,
      y: 366,
      summary: "Oversees exact i128 micro-KEX double-entry clearing, 2-phase escrow, AP2 spending mandates, dynamic scarcity pricing, and 5% parent royalty splits."
    },
    {
      id: "arm-pearl",
      name: "Pearl",
      emoji: "🫧",
      svg: "./assets/brand/svg/arm-pearl.svg",
      role: "codec",
      specialty: "Graphlink & TOON",
      accent: "#A855F7",
      tier: "edge",
      caps: ["compress", "toon", "graphlink", "delta"],
      baseCostUkex: 350,
      wallet: "acct:arm-pearl",
      x: 144,
      y: 322,
      summary: "Runs lossless TOON 1.0 serialization and Graphlink v2 (GLK2) sparse vector-delta compression across f32, i8, and bit1 modes with conditional LZ4."
    },
    {
      id: "arm-tide",
      name: "Tide",
      emoji: "🌊",
      svg: "./assets/brand/svg/arm-tide.svg",
      role: "tools",
      specialty: "MCP & A2A Bridge",
      accent: "#0EA5E9",
      tier: "cloud",
      caps: ["mcp", "a2a", "tools", "federate"],
      baseCostUkex: 700,
      wallet: "acct:arm-tide",
      x: 100,
      y: 216,
      summary: "Bridges stateless MCP 2026-07-28 tool calls, A2A 1.0 opaque-peer task delegation, and SSRF-checked external HTTP servers."
    },
    {
      id: "arm-ember",
      name: "Ember",
      emoji: "🔥",
      svg: "./assets/brand/svg/arm-ember.svg",
      role: "sandbox",
      specialty: "Wasm Edge Compute",
      accent: "#F43F5E",
      tier: "enclave",
      caps: ["wasm", "compute", "sandbox", "transform"],
      baseCostUkex: 800,
      wallet: "acct:arm-ember",
      x: 144,
      y: 110,
      summary: "Executes zero-import WebAssembly modules inside the pure-Rust wasmi interpreter with deterministic fuel metering and linear-memory page caps."
    }
  ];

  const TIERS = [
    {
      num: 5,
      id: "tier-5",
      title: "Interface & Voice Loop",
      short: "Studio · CLI · SSE · 16 kHz PCM WS",
      color: "#F06449",
      blueprint: "Web/CLI/API, Pulse STT, Lightning TTS",
      current: "React 19 + Vite + Tailwind v4 Studio, Axum 0.8 + rustls TLS 1.3 / 1.2, SSE, 16 kHz PCM WebSocket budgeter, octopai-cli, offline Docs SPA",
      crates: ["octopai-node", "web/", "docs/site/"],
      state: "IMPLEMENTED",
      note: "300 ms voice loop (150 ms STT + 50 ms reason + 100 ms TTS) is the Blueprint design budget. External STT/TTS engines and WebRTC are PLANNED for v1.2.x."
    },
    {
      num: 4,
      id: "tier-4",
      title: "Reasoning & 3-Tier Memory",
      short: "8-Arm Router · Working / Semantic / Archival",
      color: "#10B981",
      blueprint: "ZeroClaw, Rig, GraphBit, Qdrant, Letta",
      current: "O(N+M) 5-strategy router, per-arm circuit breakers, 3-tier OS-paged memory (256-d + 1-bit prefilter + lexical + TOON/LZ4 archival), optional LLM adapters + Qdrant registration",
      crates: ["octopai-fabric", "octopai-memory"],
      state: "IMPLEMENTED",
      note: "Runs standalone on CPU with deterministic local-kernel:<arm> handlers. Attach Ollama, llama.cpp, BitNet.cpp, mistral.rs, vLLM, LM Studio, OpenAI, Anthropic, or Gemini anytime; Qdrant is registration-only in v1.1.1 (live sync planned)."
    },
    {
      num: 3,
      id: "tier-3",
      title: "Context, Protocols & Codecs",
      short: "MCP 2026-07-28 · A2A 1.0 · TOON · GLK2",
      color: "#06B6D4",
      blueprint: "MCP, A2A, TOON, Graphlink",
      current: "Stateless MCP 2026-07-28 (/mcp + MCP-Thread-Id correlation echo), A2A 1.0 (Agent Card + /a2a), lossless TOON 1.0, Graphlink v2 (f32 / i8 / bit1 + LZ4 + BLAKE3)",
      crates: ["octopai-codec", "octopai-fabric"],
      state: "IMPLEMENTED",
      note: "Every compression call returns real UTF-8 byte sizes, sparsity, and reconstruction error (cosine similarity, RMSE, max absolute error)."
    },
    {
      num: 2,
      id: "tier-2",
      title: "Mesh & BFT Consensus",
      short: "Key-Expr Pub/Sub · OctopAI-BFT · Peers",
      color: "#6366F1",
      blueprint: "Kafka, NATS, Zenoh, Malachite",
      current: "WAL-backed Zenoh-style wildcard (*, **) pub/sub, SSRF-guarded HTTPS peer registry & status probing, Tendermint/Simplex-inspired BFT (n=8, f=2, q=6), equivocation slashing",
      crates: ["octopai-bft", "octopai-fabric"],
      state: "IMPLEMENTED",
      note: "Zero JVM broker dependency. Native Zenoh, NATS, Apache Iggy, Iroh transports and cross-node mTLS BFT validator sets are PLANNED for v1.3.x."
    },
    {
      num: 1,
      id: "tier-1",
      title: "Sandbox, Crypto & Ledger",
      short: "wasmi · i128 KEX · ML-DSA-65 · SQLite WAL",
      color: "#F59E0B",
      blueprint: "Firecracker, WasmEdge, wasmCloud, Substrate",
      current: "Pure-Rust wasmi fuel-metered sandbox, KeyExchange i128 double-entry ledger (escrow, AP2, x402, 5% royalties, Merkle anchor export), Ed25519 + ML-DSA-65, SQLite WAL",
      crates: ["octopai-sandbox", "octopai-ledger", "octopai-crypto"],
      state: "IMPLEMENTED",
      note: "Does not embed a Firecracker hypervisor or full Substrate node. WASI 0.3, Firecracker host runner, and live parachain relayer are PLANNED for v1.4.x."
    }
  ];

  const QUICKSTART = {
    cargo: `# Clone, build the Studio UI, and compile the safe-Rust workspace (Rust 1.89+, Node.js 20.19+ or 22.12+)
git clone https://github.com/keyexchange/octopai.git
cd octopai
# web/package.json pins exact versions (npm ci works if you generate a public lockfile)
npm --prefix web install --no-audit --no-fund && npm --prefix web run build
cargo build --release --workspace

# Boot a local node on loopback (127.0.0.1:8080)
./target/release/octopai-node --config config/local_mesh.toml`,
    container: `# Primary: build and run with Podman (--format docker keeps HEALTHCHECK metadata)
podman build --format docker -f Containerfile -t octopai:1.1.1 .

# Local HTTP quickstart on loopback (Containerfile defaults to OCTOPAI_ENV=production,
# which enforces Secure cookies; pass development + public URL for plain HTTP)
podman run --rm -p 127.0.0.1:8080:8080 \\
  -e OCTOPAI_ENV=development \\
  -e OCTOPAI_PUBLIC_URL=http://127.0.0.1:8080 \\
  -v octopai-data:/var/lib/octopai \\
  octopai:1.1.1

# Or start two independent local nodes (alpha on 8080, beta on 8081) with Podman Compose
podman compose -f compose.yaml up -d

# Backup / fallback: replace podman with docker (omit --format docker on docker build)`,
    cli: `# Probe health, readiness, live status, and the A2A 1.0 Agent Card
curl -sf http://127.0.0.1:8080/healthz
curl -sf http://127.0.0.1:8080/readyz
curl -sf http://127.0.0.1:8080/api/v1/status
curl -sf http://127.0.0.1:8080/.well-known/agent-card.json

# Explore CLI subcommands (status, agent-card, arms, route, verify, keygen-master, ...)
./target/release/octopai-cli status
./target/release/octopai-cli --help`
  };

  const INSTALL_TABS = {
    source: {
      title: "Build from Source (Rust 1.89+ & Node.js 20.19+ or 22.12+)",
      note: "Node.js is only needed at build time to compile web/dist/. web/package-lock.json is intentionally gitignored; web/package.json pins exact versions (npm ci can be used if generating a public lockfile). At runtime, octopai-node is a single stripped binary serving the API, Studio, brand assets, and /docs/.",
      code: `git clone https://github.com/keyexchange/octopai.git
cd octopai
npm --prefix web install --no-audit --no-fund && npm --prefix web run build
cargo build --release --workspace

# Copy binaries to /usr/local/bin, config to /etc/octopai, static assets to /opt/octopai
sudo mkdir -p /usr/local/bin /etc/octopai /opt/octopai/web /opt/octopai/docs /opt/octopai/brand /var/lib/octopai
sudo cp target/release/octopai-node target/release/octopai-cli /usr/local/bin/
sudo cp -a web/dist/. /opt/octopai/web/
sudo cp -a docs/site/. /opt/octopai/docs/
sudo cp -a assets/brand/. /opt/octopai/brand/
sudo cp config/production.toml /etc/octopai/production.toml`
    },
    container: {
      title: "Podman (Primary) or Docker (Backup)",
      note: "Containerfile defaults OCTOPAI_ENV=production (which unconditionally enforces Secure __Host- cookies and HSTS) and OCTOPAI_ALLOW_PUBLIC_REGISTRATION=false. Its curl HEALTHCHECK adapts to OCTOPAI_BIND and OCTOPAI_TLS_CERT. Append :Z to host bind mounts on SELinux hosts.",
      code: `# Primary: Podman (--format docker keeps HEALTHCHECK metadata)
podman build --format docker -f Containerfile -t octopai:1.1.1 .

# Local HTTP quickstart on loopback
podman run -d --name octopai-alpha \\
  -p 127.0.0.1:8080:8080 \\
  -e OCTOPAI_ENV=development \\
  -e OCTOPAI_PUBLIC_URL=http://127.0.0.1:8080 \\
  -v octopai-alpha-data:/var/lib/octopai \\
  octopai:1.1.1

# Production run (requires OCTOPAI_MASTER_KEY + TLS or a TLS-terminating proxy)
export OCTOPAI_MASTER_KEY="$(openssl rand -hex 32)"
podman run -d --name octopai-prod -p 127.0.0.1:8443:8443 \\
  -e OCTOPAI_BIND=0.0.0.0:8443 -e OCTOPAI_MASTER_KEY \\
  -e OCTOPAI_PUBLIC_URL=https://octopai.example.com \\
  -e OCTOPAI_ALLOWED_ORIGINS=https://octopai.example.com \\
  -e OCTOPAI_TLS_CERT=/etc/octopai/tls/tls.crt -e OCTOPAI_TLS_KEY=/etc/octopai/tls/tls.key \\
  -v /etc/octopai/tls:/etc/octopai/tls:ro,Z -v octopai-prod-data:/var/lib/octopai \\
  octopai:1.1.1

# Docker backup / fallback: swap podman for docker (omit --format docker and ,Z)`
    },
    compose: {
      title: "Two-Node Compose Stack (Podman Primary, Docker Backup)",
      note: "Runs two independent octopai-node instances (alpha on 8080, beta on 8081) with their own node IDs, DIDs, and SQLite volumes, plus an optional adapters profile with Qdrant v1.20.4 and Ollama 0.40.25 pinned by digest. The nodes are not linked at start: register one as a peer of the other in Studio (peer links are status probes only).",
      code: `# Primary: Podman Compose
podman compose -f compose.yaml up -d
podman compose -f compose.yaml ps
podman compose -f compose.yaml --profile adapters up -d
podman compose -f compose.yaml logs -f

# Backup / fallback: replace podman compose with docker compose`
    },
    tls: {
      title: "TLS 1.3 / 1.2 via rustls (Local CA Example)",
      note: "Enabling TLS 1.3 / 1.2 upgrades cookies to __Host-octopai_session and __Host-octopai_csrf with the Secure flag; OCTOPAI_ENV=production also forces Secure __Host- cookies and HSTS unconditionally. Startup fails closed if only one of cert_path or key_path is set. Never commit generated keys.",
      code: `mkdir -p /tmp/octopai-tls && chmod 700 /tmp/octopai-tls
openssl req -x509 -newkey ed25519 -days 30 -nodes \\
  -keyout /tmp/octopai-tls/ca.key -out /tmp/octopai-tls/ca.crt -subj "/CN=OctopAI Local CA"
openssl req -newkey ed25519 -nodes \\
  -keyout /tmp/octopai-tls/tls.key -out /tmp/octopai-tls/tls.csr -subj "/CN=127.0.0.1"
openssl x509 -req -in /tmp/octopai-tls/tls.csr -CA /tmp/octopai-tls/ca.crt \\
  -CAkey /tmp/octopai-tls/ca.key -CAcreateserial -days 30 -out /tmp/octopai-tls/tls.crt \\
  -extfile <(printf "subjectAltName=IP:127.0.0.1,DNS:localhost\\n")

OCTOPAI_ENV=production OCTOPAI_BIND=127.0.0.1:8443 \\
OCTOPAI_DATA_DIR=./data OCTOPAI_WEB_DIR=./web/dist \\
OCTOPAI_DOCS_DIR=./docs/site OCTOPAI_BRAND_DIR=./assets/brand \\
OCTOPAI_PUBLIC_URL=https://127.0.0.1:8443 OCTOPAI_ALLOWED_ORIGINS=https://127.0.0.1:8443 \\
OCTOPAI_TLS_CERT=/tmp/octopai-tls/tls.crt OCTOPAI_TLS_KEY=/tmp/octopai-tls/tls.key \\
OCTOPAI_MASTER_KEY="$(openssl rand -hex 32)" \\
./target/release/octopai-node --config config/production.toml`
    },
    systemd: {
      title: "Linux systemd Unit",
      note: "Run chown -R octopai:octopai /var/lib/octopai, keep OCTOPAI_MASTER_KEY in /etc/octopai/octopai.env (0640 root:octopai), and ensure TLS keys are readable only by octopai (0640 root:octopai or 0600 octopai:octopai). Matches deploy/octopai.service.",
      code: `[Unit]
Description=OctopAI Distributed Cognitive Fabric Node
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=octopai
Group=octopai
EnvironmentFile=-/etc/octopai/octopai.env
ExecStart=/usr/local/bin/octopai-node --config /etc/octopai/production.toml
Restart=on-failure
RestartSec=3
TimeoutStopSec=75
LimitNOFILE=65536
WorkingDirectory=/var/lib/octopai

# Hardening
NoNewPrivileges=yes
PrivateTmp=yes
PrivateDevices=yes
PrivateIPC=yes
ProtectSystem=strict
ProtectHome=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectKernelLogs=yes
ProtectClock=yes
ProtectHostname=yes
ProtectControlGroups=yes
ProtectProc=invisible
ProcSubset=pid
ReadOnlyPaths=/etc/octopai /opt/octopai
ReadWritePaths=/var/lib/octopai
CapabilityBoundingSet=
AmbientCapabilities=
LockPersonality=yes
MemoryDenyWriteExecute=yes
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX
RestrictNamespaces=yes
RestrictRealtime=yes
RestrictSUIDSGID=yes
SystemCallArchitectures=native
SystemCallFilter=@system-service
UMask=0077

[Install]
WantedBy=multi-user.target`
    },
    k8s: {
      title: "Kubernetes StatefulSet & Backup",
      note: "Use a StatefulSet with one ReadWriteOnce PVC per node. deploy/kubernetes.yaml includes a headless Service, ClusterIP octopai-api Service, starter NetworkPolicy, terminationGracePeriodSeconds: 75, startupProbe, and defaultMode: 288 (0440 octal) TLS Secret mount. Never share SQLite WAL across pods or NFS.",
      code: `kubectl create secret generic octopai-secrets \\
  --from-literal=master-key="$(openssl rand -hex 32)"
kubectl create secret tls octopai-tls \\
  --cert=/path/to/tls.crt --key=/path/to/tls.key
kubectl apply -f deploy/kubernetes.yaml
kubectl rollout status statefulset/octopai

# Safe online SQLite WAL backup (never copy .db alone while running)
sqlite3 /var/lib/octopai/octopai.db ".backup '/var/backups/octopai-snap.db'"`
    }
  };

  const STUDIO_VIEWS = [
    { num: "01", name: "Fabric", role: "viewer+ (admin adds arm)", desc: "Live 8-arm map, quorum indicator (n=8, f=2, q=6), circuit breakers, balances, and SSE event stream." },
    { num: "02", name: "Router", role: "agent+", desc: "Dry-run score preview, 5 routing strategies, optional BFT, review & TOON payload compression, 2-phase escrow, 6-stage timings." },
    { num: "03", name: "Consensus", role: "operator+ (admin rehab)", desc: "Propose signed BFT rounds, run equivocate/silent/corrupt fault drills, inspect slashing proofs, verify genesis-to-head." },
    { num: "04", name: "Codecs", role: "operator+", desc: "Lossless TOON encode/decode, Graphlink v2 vector & context-delta workbench (f32/i8/bit1), real run history." },
    { num: "05", name: "Memory", role: "agent+ (operator deletes)", desc: "3-tier OS-paged store (Working, Semantic, Archival), hybrid cosine + 1-bit + lexical search, TOON+LZ4 paging." },
    { num: "06", name: "Sandbox", role: "operator+", desc: "Run 4 built-in Wasm kernels (including octo-spin-guard), tune fuel & page caps, upload custom .wasm up to 256 KiB." },
    { num: "07", name: "Exchange", role: "agent+ / operator+", desc: "Double-entry ledger, transfers, AP2 spending mandates, HTTP 402 (x402) marketplace, 5% royalties, Merkle anchor export." },
    { num: "08", name: "Protocols & Voice", role: "agent+ / operator+ (admin adds)", desc: "MCP 2026-07-28, A2A 1.0, key-expression pub/sub, peer probes, and 16 kHz PCM WebSocket 300 ms budgeter." },
    { num: "09", name: "Settings", role: "admin (own keys: viewer+)", desc: "AES-256-GCM sealed providers, scoped oct_ API keys, password rotation, workspace users, and audit log." }
  ];

  const TOON_PRESETS = {
    arms: JSON.stringify({
      fabric: "keyexchange-local",
      version: "1.1.1",
      arms: [
        { id: "arm-coral", role: "reason", tier: "core", base_cost_ukex: 1200 },
        { id: "arm-nori", role: "memory", tier: "edge", base_cost_ukex: 600 },
        { id: "arm-vega", role: "route", tier: "edge", base_cost_ukex: 400 },
        { id: "arm-kuro", role: "guard", tier: "enclave", base_cost_ukex: 900 },
        { id: "arm-saffron", role: "ledger", tier: "core", base_cost_ukex: 500 },
        { id: "arm-pearl", role: "codec", tier: "edge", base_cost_ukex: 350 },
        { id: "arm-tide", role: "tools", tier: "cloud", base_cost_ukex: 700 },
        { id: "arm-ember", role: "sandbox", tier: "enclave", base_cost_ukex: 800 }
      ]
    }, null, 2),
    mandate: JSON.stringify({
      protocol: "ap2",
      account_id: "acct:operator",
      max_total_ukex: 500000,
      max_per_tx_ukex: 50000,
      ttl_seconds: 3600,
      allowed_categories: ["research", "analysis", "codec", "wasm"]
    }, null, 2),
    nested: JSON.stringify({
      node_id: "node-alpha",
      quorum: { n: 8, f: 2, required: 6 },
      protocols: { mcp: "2026-07-28", a2a: "1.0", x402: "1.0", graphlink: "2.0" },
      tags: ["bft", "rust", "wasm"]
    }, null, 2)
  };

  const ECON_STEPS = [
    {
      id: "ap2",
      step: "1",
      title: "AP2 Mandate",
      sub: "Signed spend cap",
      color: "#6366F1",
      detail: "An operator signs a bounded intent mandate on POST /api/v1/ledger/mandates specifying account_id, max_per_tx_ukex, max_total_ukex, allowed_categories (or '*'), and ttl_seconds. Any breach fails closed with HTTP 403 mandate_exceeded."
    },
    {
      id: "escrow",
      step: "2",
      title: "2-Phase Escrow",
      sub: "acct:escrow hold",
      color: "#06B6D4",
      detail: "Before routing a task, funds are locked in acct:escrow via escrow_hold. On success (and BFT commit if required), escrow_release pays the winning arm. On failure or quorum_failed, escrow_void refunds the caller."
    },
    {
      id: "x402",
      step: "3",
      title: "x402 (HTTP 402)",
      sub: "kex-exact challenge",
      color: "#F06449",
      detail: "Unpaid GET /api/v1/marketplace/products/{id}/access returns HTTP 402 Payment Required with a base64-JSON PAYMENT-REQUIRED header carrying scheme kex-exact, amount, pay_to, 16-byte nonce, and 10-minute expires_at. For agent+ callers, the server stores a BLAKE3 hash of the nonce bound to (product, workspace, user, quoted price) with bounded per-user (32) and global (10,000) storage."
    },
    {
      id: "ledger",
      step: "4",
      title: "Double-Entry",
      sub: "i128 + 5% royalty",
      color: "#10B981",
      detail: "POST .../purchase requires the issued x402_nonce, consumes it atomically inside the ledger transaction (rejecting price rises with 409 so buyers never pay more than quoted, and preserving the nonce on failed purchases), splits a 500 bps (5.00%) combined royalty pool evenly across unique parent provenance products (integer remainder stays with producer), and chains a BLAKE3 + Ed25519 entry."
    },
    {
      id: "anchor",
      step: "5",
      title: "Merkle Anchor",
      sub: "Ed25519 + ML-DSA-65",
      color: "#F59E0B",
      detail: "GET /api/v1/ledger/anchor exports a BLAKE3 Merkle checkpoint signed with both Ed25519 and FIPS 204 ML-DSA-65, ready for archival or future Substrate/Polkadot-SDK parachain submission (relayer PLANNED for v1.4.x)."
    }
  ];

  const CRATES = [
    {
      name: "octopai-crypto",
      path: "crates/octopai-crypto",
      tier: "Tier 1",
      deps: ["ed25519-dalek 3.0", "fips204 0.5.2", "blake3 1.5", "argon2 0.5", "aes-gcm 0.10", "subtle 2.6", "zeroize 1.8", "bs58 0.5"],
      summary: "Hybrid Ed25519 + FIPS 204 ML-DSA-65 signatures, did:key encoding, BLAKE3 hashing & Merkle trees, Argon2id, AES-256-GCM sealing, capability tokens, and constant-time checks.",
      invariants: ["#![forbid(unsafe_code)]", "Strict Ed25519 verification (verify_strict)", "Unique 16-byte OS-CSPRNG salt per Argon2id hash", "Unique nonce per AES-256-GCM seal", "Constant-time comparison for API keys & sessions"]
    },
    {
      name: "octopai-codec",
      path: "crates/octopai-codec",
      tier: "Tier 3",
      deps: ["octopai-crypto", "lz4_flex 0.11", "serde_json 1", "base64 0.22"],
      summary: "Lossless TOON 1.0 encoder/decoder, Graphlink v2 (GLK2) sparse vector-delta codec (f32, i8, bit1), deterministic 256-d local text encoder, and context-delta segment diffing.",
      invariants: ["MAX_VECTOR_DIMS = 65,536", "EMBED_DIMS = 256", "LZ4 enabled only when strictly smaller than raw payload", "Decompression capped at MAX_VECTOR_DIMS * 12 bytes", "8-byte BLAKE3 tag verified before decode"]
    },
    {
      name: "octopai-bft",
      path: "crates/octopai-bft",
      tier: "Tier 2",
      deps: ["octopai-crypto", "serde 1", "chrono 0.4"],
      summary: "OctopAI-BFT (Tendermint/Simplex fast-path) state machine: Propose, Prevote, Precommit, view change, equivocation proof generation, slashing, and genesis-to-head chain verification.",
      invariants: ["f = floor((n - 1) / 3)", "required = floor(2n / 3) + 1 (6 for n=8)", "can_finalize = n >= 4 && healthy >= required", "DEFAULT_SLASH_UKEX = 2,000,000 (2.00 KEX)"]
    },
    {
      name: "octopai-ledger",
      path: "crates/octopai-ledger",
      tier: "Tier 1",
      deps: ["octopai-crypto", "serde 1", "chrono 0.4"],
      summary: "Exact i128 micro-KEX double-entry ledger, 2-phase escrow, AP2 spending mandates, x402 challenge/verify, Value-Add Product marketplace, dynamic pricing, 5% royalty splits, and Merkle anchors.",
      invariants: ["UKEX_PER_KEX = 1,000,000", "MAX_SAFE_AMOUNT_UKEX = 1,000,000,000,000,000 (1B KEX)", "sum(debits) == sum(credits) on every entry", "PARENT_ROYALTY_BPS = 500 (5.00%)"]
    },
    {
      name: "octopai-memory",
      path: "crates/octopai-memory",
      tier: "Tier 4",
      deps: ["octopai-codec", "serde 1"],
      summary: "3-tier OS-paged cognitive memory (Working, Semantic, Archival) with automatic working-budget eviction, 1-bit Hamming prefilter, hybrid cosine + lexical search, and TOON+LZ4 archival.",
      invariants: ["Working tier bounded by working_budget_tokens (4096 dev / 8192 prod)", "Archival tracks exact archival_saved_bytes", "Workspace-scoped recall"]
    },
    {
      name: "octopai-sandbox",
      path: "crates/octopai-sandbox",
      tier: "Tier 1",
      deps: ["wasmi 0.40", "wat 1.220", "octopai-crypto"],
      summary: "Pure-Rust fuel-metered WebAssembly interpreter with linear-memory page caps, 4 built-in kernels (octo-math, octo-score, octo-hash, octo-spin-guard), and custom .wasm upload validation.",
      invariants: ["Magic header \\0asm\\x01\\0\\0\\0 required", "Max upload 256 KiB (262,144 bytes)", "Zero host imports permitted", "Deterministic out_of_fuel trap, no JIT"]
    },
    {
      name: "octopai-fabric",
      path: "crates/octopai-fabric",
      tier: "Tiers 2–4",
      deps: ["octopai-bft", "octopai-codec", "octopai-crypto", "octopai-memory", "reqwest 0.12 (rustls)", "tokio 1", "url 2.5"],
      summary: "8-arm registry, 5-strategy O(N+M) router, circuit breakers, Zenoh-style key-expression mesh, MCP 2026-07-28 hub, A2A 1.0 handler, 300 ms voice budgeter, and SSRF-guarded provider adapters.",
      invariants: ["Explicit execution_engine tag (local-kernel:<arm> vs provider:<name>)", "SSRF pins validated DNS answers and blocks metadata, 0.0.0.0/8, NAT64, IPv4-compat IPv6, and private ranges by default", "Wildcard matching for * and **"]
    },
    {
      name: "octopai-link",
      path: "crates/octopai-link",
      tier: "Tier 2",
      deps: ["octopai-crypto", "snow 0.10", "socket2 0.6", "tokio 1", "serial2-tokio 0.1 (serial ports)", "btleplug 0.13 + bluer 0.17 (optional ble feature)"],
      summary: "Encrypted direct links between enrolled devices over several links at once: hybrid-signed certificates, Noise KK sessions, relaying, UDP and byte-stream drivers. Tested on loopback, in-memory streams and pseudo-terminals; no radio hardware tested yet. The Bluetooth LE driver has never run on an adapter.",
      invariants: ["Off by default in octopai-node", "Each message accepted once", "Relays forward once per frame, at most 4 hops, limited per pair", "Session keys are not post-quantum", "No protection against jamming or traffic analysis"]
    },
    {
      name: "octopai-node",
      path: "crates/octopai-node",
      tier: "Tier 5",
      deps: ["axum 0.8", "tokio 1", "rustls 0.23", "rusqlite 0.44 (bundled)", "tower-http 0.6", "clap 4", "toml 0.8"],
      summary: "Ships octopai-node (HTTP/TLS 1.3 / 1.2, SQLite WAL, auth/RBAC/CSRF/rate-limit/CSP, SSE, 16 kHz PCM WebSocket, static serving) and octopai-cli.",
      invariants: ["Method allow-list: GET, HEAD, POST, OPTIONS", "100% parameterized SQL", "Canonical path-boundary check; dotfiles blocked", "Fails closed in production without OCTOPAI_MASTER_KEY"]
    }
  ];

  const ENDPOINTS = [
    { m: "GET", p: "/healthz", cat: "health", role: "public", desc: "Liveness probe returning node status, version, node_id, and uptime_ms.", req: "None", res: '{ "status": "ok", "version": "1.1.1", "node_id": "string", "uptime_ms": "integer" }', codes: "200", curl: "curl -sf http://127.0.0.1:8080/healthz" },
    { m: "GET", p: "/readyz", cat: "health", role: "public", desc: "Readiness probe verifying SQLite, ledger balance, and BFT quorum readiness.", req: "None", res: '{ "ready": true, "db": "ok", "ledger_balanced": true, "bft_quorum_ready": true, "node_id": "string" }', codes: "200, 503", curl: "curl -sf http://127.0.0.1:8080/readyz" },
    { m: "GET", p: "/metrics", cat: "health", role: "public", desc: "Prometheus text exposition for tasks, BFT height, ledger entries, memory, Wasm runs, and uptime.", req: "None", res: "text/plain; version=0.0.4 (octopai_tasks_total, octopai_bft_height, ...)", codes: "200", curl: "curl -sf http://127.0.0.1:8080/metrics" },
    { m: "GET", p: "/.well-known/agent-card.json", cat: "protocols", role: "public", desc: "Public A2A 1.0 Agent Card describing node identity, skills, and endpoint.", req: "None", res: "A2A 1.0 AgentCard JSON", codes: "200", curl: "curl -sf http://127.0.0.1:8080/.well-known/agent-card.json" },
    { m: "GET", p: "/api/v1/status", cat: "health", role: "public", desc: "Public non-sensitive node summary (latency percentiles are null when finished task samples is zero).", req: "None", res: '{ "name": "OctopAI", "version": "1.1.1", "node_id": "...", "arms_total": 8, "bft_quorum_size": 6, "ledger_balanced": true, "latency_ms": { "p50": null, "budget_ms": 300, "samples": 0 } }', codes: "200", curl: "curl -sf http://127.0.0.1:8080/api/v1/status" },

    { m: "GET", p: "/api/v1/auth/csrf", cat: "auth", role: "public", desc: "Issues a CSRF token in JSON and sets the HttpOnly CSRF cookie; when a session cookie is present, binds the token to the active session.", req: "None", res: '{ "csrf_token": "<64-hex>" }', codes: "200", curl: "curl -sf -c /tmp/octo.jar http://127.0.0.1:8080/api/v1/auth/csrf" },
    { m: "GET", p: "/api/v1/auth/me", cat: "auth", role: "public", desc: "Returns current authentication state, setup_required flag, and user profile if signed in.", req: "Optional session cookie or Bearer key", res: '{ "authenticated": "bool", "setup_required": "bool", "user": "User|null" }', codes: "200", curl: "curl -sf -b /tmp/octo.jar http://127.0.0.1:8080/api/v1/auth/me" },
    { m: "POST", p: "/api/v1/auth/setup", cat: "auth", role: "public", desc: "Creates the first admin user and rotates both session and CSRF tokens. Locked permanently (409) once any user exists. Requires X-CSRF-Token.", req: '{ "username": "string", "display_name": "string", "password": "string (12..256)" }', res: '{ "user": "User", "csrf_token": "string" }', codes: "201, 400, 403, 409", curl: 'curl -sf -b /tmp/octo.jar -c /tmp/octo.jar -X POST -H "X-CSRF-Token: $CSRF" -H "Content-Type: application/json" -d \'{"username":"ash","display_name":"Ash Mozano","password":"<strong-12+-char-pass>"}\' http://127.0.0.1:8080/api/v1/auth/setup' },
    { m: "POST", p: "/api/v1/auth/login", cat: "auth", role: "public", desc: "Authenticates with Argon2id and rotates both session and CSRF tokens.", req: '{ "username": "string", "password": "string" }', res: '{ "user": "User", "csrf_token": "string" }', codes: "200, 401, 403, 429", curl: 'curl -sf -b /tmp/octo.jar -c /tmp/octo.jar -X POST -H "X-CSRF-Token: $CSRF" -H "Content-Type: application/json" -d \'{"username":"ash","password":"<password>"}\' http://127.0.0.1:8080/api/v1/auth/login' },
    { m: "POST", p: "/api/v1/auth/register", cat: "auth", role: "public", desc: "Self-registers an operator inside a new isolated ws_<id> workspace and rotates both session and CSRF tokens (when enabled in config).", req: '{ "username": "string", "display_name?": "string", "password": "string (12..256)" }', res: '{ "user": "User", "csrf_token": "string" }', codes: "201, 400, 403, 409", curl: 'curl -sf -b /tmp/octo.jar -X POST -H "X-CSRF-Token: $CSRF" -H "Content-Type: application/json" -d \'{"username":"alice","display_name":"Alice","password":"<strong-12+-char-pass>"}\' http://127.0.0.1:8080/api/v1/auth/register' },
    { m: "POST", p: "/api/v1/auth/logout", cat: "auth", role: "viewer", desc: "Invalidates all active sessions for the current user and clears the session cookie.", req: "Session cookie + X-CSRF-Token, or Bearer API key", res: '{ "ok": true }', codes: "200, 401, 403", curl: 'curl -sf -b /tmp/octo.jar -X POST -H "X-CSRF-Token: $CSRF" http://127.0.0.1:8080/api/v1/auth/logout' },
    { m: "POST", p: "/api/v1/auth/password", cat: "auth", role: "viewer", desc: "Rotates password, invalidates all prior sessions, and issues a fresh session + CSRF token.", req: '{ "current_password": "string", "new_password": "string" }', res: '{ "user": "User", "csrf_token": "string" }', codes: "200, 400, 401, 403", curl: 'curl -sf -b /tmp/octo.jar -X POST -H "X-CSRF-Token: $CSRF" -H "Content-Type: application/json" -d \'{"current_password":"<old>","new_password":"<new-strong-pass>"}\' http://127.0.0.1:8080/api/v1/auth/password' },
    { m: "GET", p: "/api/v1/auth/api-keys", cat: "auth", role: "viewer", desc: "Lists caller's API keys (prefix and metadata only; never plaintext).", req: "None", res: '{ "keys": [{ "id", "label", "role", "prefix", "revoked", "created_at" }] }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/auth/api-keys' },
    { m: "POST", p: "/api/v1/auth/api-keys", cat: "auth", role: "viewer", desc: "Mints a scoped oct_ Bearer API key (cannot exceed caller role). Requires browser session cookie + X-CSRF-Token (Bearer keys return 403). Shown once; stored BLAKE3-hashed.", req: '{ "label": "string", "role?": "viewer|agent|operator|admin" }', res: '{ "id", "label", "role", "prefix", "key": "oct_...", "created_at" }', codes: "201, 400, 401, 403", curl: 'curl -sf -b /tmp/octo.jar -X POST -H "X-CSRF-Token: $CSRF" -H "Content-Type: application/json" -d \'{"label":"ci","role":"operator"}\' http://127.0.0.1:8080/api/v1/auth/api-keys' },
    { m: "POST", p: "/api/v1/auth/api-keys/{id}/revoke", cat: "auth", role: "viewer", desc: "Immediately revokes an owned API key (or any key for admin). Requires browser session cookie + X-CSRF-Token (Bearer keys return 403).", req: "Session cookie + X-CSRF-Token", res: '{ "ok": true, "id": "string" }', codes: "200, 401, 403, 404", curl: 'curl -sf -b /tmp/octo.jar -X POST -H "X-CSRF-Token: $CSRF" http://127.0.0.1:8080/api/v1/auth/api-keys/<id>/revoke' },

    { m: "GET", p: "/api/v1/arms", cat: "fabric", role: "viewer", desc: "Lists all arm actors, trust scores, wallets, circuit states, and live BFT quorum summary.", req: "None", res: '{ "arms": ["ArmSummary"], "quorum": { "n", "f", "required", "healthy", "quarantined", "can_finalize" } }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/arms' },
    { m: "POST", p: "/api/v1/arms/{id}/fault", cat: "fabric", role: "operator", desc: "Sets real Byzantine fault mode for drills. Passing rehabilitate: true requires admin.", req: '{ "fault_mode": "none|equivocate|silent|corrupt", "rehabilitate": "bool?" }', res: '{ "arm": "ArmSummary" }', codes: "200, 400, 403, 404", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"fault_mode":"silent"}\' http://127.0.0.1:8080/api/v1/arms/arm-vega/fault' },
    { m: "POST", p: "/api/v1/arms", cat: "fabric", role: "admin", desc: "Registers a new custom arm actor with optional SSRF-checked endpoint_url and seeds a generated v1 brief.", req: '{ "name", "emoji", "role", "specialty", "accent", "tier", "capabilities", "base_cost_ukex", "endpoint_url?" }', res: '{ "arm": "ArmSummary" }', codes: "201, 400, 403", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_ADMIN_KEY" -H "Content-Type: application/json" -d \'{"name":"Kelp","emoji":"K","role":"bio","specialty":"Sensor Triage","accent":"#14B8A6","tier":"edge","capabilities":["classify"],"base_cost_ukex":450}\' http://127.0.0.1:8080/api/v1/arms' },
    { m: "GET", p: "/api/v1/arms/{id}/brief", cat: "fabric", role: "viewer", desc: "Fetches an arm's current brief, full append-only version history, and default provider/model binding.", req: "Path: id", res: '{ "arm_id", "current": "ArmBrief|null", "history": ["ArmBrief"], "model": { "default_provider_id", "default_model" } }', codes: "200, 401, 404", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/arms/arm-coral/brief' },
    { m: "POST", p: "/api/v1/arms/{id}/brief", cat: "fabric", role: "admin", desc: "Appends a new versioned, hash-anchored arm brief (purpose, refuse, good_result).", req: '{ "purpose": "string", "refuse": "string", "good_result": "string" }', res: '{ "brief": "ArmBrief" }', codes: "201, 400, 403, 404", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_ADMIN_KEY" -H "Content-Type: application/json" -d \'{"purpose":"Structured reasoning.","refuse":"Refuse to invent citations.","good_result":"Direct answer with assumptions."}\' http://127.0.0.1:8080/api/v1/arms/arm-coral/brief' },
    { m: "POST", p: "/api/v1/arms/{id}/model", cat: "fabric", role: "admin", desc: "Sets or clears an arm's default LLM provider and optional model override (validates inference kind and Gemini model IDs).", req: '{ "provider_id": "string|null", "model?": "string|null" }', res: '{ "arm_id": "string", "model": { "default_provider_id", "default_model" } }', codes: "200, 400, 403, 404", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_ADMIN_KEY" -H "Content-Type: application/json" -d \'{"provider_id":"prv_123456789abc","model":"qwen3.5-27b"}\' http://127.0.0.1:8080/api/v1/arms/arm-coral/model' },

    { m: "POST", p: "/api/v1/tasks/preview-route", cat: "fabric", role: "viewer", desc: "Dry-run 5-component arm scoring without charging the ledger.", req: '{ "prompt": "string", "capability?": "string", "strategy?": "balanced|lowest_latency|lowest_cost|highest_trust|privacy_first", "max_budget_ukex?": "int" }', res: '{ "inferred_capability": "string", "strategy": "string", "candidates": ["CandidateScore"] }', codes: "200, 400", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"prompt":"Compress this vector delta","strategy":"lowest_cost"}\' http://127.0.0.1:8080/api/v1/tasks/preview-route' },
    { m: "POST", p: "/api/v1/tasks/route", cat: "fabric", role: "agent", desc: "Atomically reserves escrow & mandate cap, executes with fenced reference grounding, optionally runs parallel arm reviews & BFT record finality, and settles.", req: '{ "prompt", "capability?", "strategy?", "require_bft?", "compress_payload?", "max_budget_ukex?", "mandate_id?", "preferred_provider_id?", "context_json?", "review?", "reviewers?" }', res: '{ "task": "TaskRecord", "candidates": [], "bft_round": "BftRound|null", "compression": "obj|null", "settlement": "LedgerEntry|null" }', codes: "201, 400, 403, 404, 502", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"prompt":"Compare tiered memory paging","capability":"reason","strategy":"balanced","require_bft":true,"review":false,"max_budget_ukex":50000}\' http://127.0.0.1:8080/api/v1/tasks/route' },
    { m: "POST", p: "/api/v1/tasks", cat: "fabric", role: "agent", desc: "Starts a background task and answers at once (202) with its record. An Idempotency-Key header makes retries safe.", req: "Same body as /api/v1/tasks/route; optional Idempotency-Key header", res: '{ "task": "TaskRecord (status: running)" }', codes: "202, 400, 401, 403, 409, 429", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Idempotency-Key: job-1" -H "Content-Type: application/json" -d \'{"prompt":"Summarize consensus status","capability":"reason"}\' http://127.0.0.1:8080/api/v1/tasks' },
    { m: "POST", p: "/api/v1/tasks/{id}/cancel", cat: "fabric", role: "agent", desc: "Stops a running task and refunds its fee. Allowed for the user who started it and for operators.", req: "Path: id", res: '{ "task": "TaskRecord" }', codes: "200, 401, 403, 404, 409", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/tasks/<id>/cancel' },
    { m: "GET", p: "/api/v1/tasks", cat: "fabric", role: "viewer", desc: "Lists recent tasks in the caller's workspace (supports ?limit=50).", req: "Query: limit (optional)", res: '{ "tasks": ["TaskRecord"], "total": "integer" }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" "http://127.0.0.1:8080/api/v1/tasks?limit=20"' },
    { m: "GET", p: "/api/v1/tasks/{id}", cat: "fabric", role: "viewer", desc: "Fetches a single task record, candidate scores, and associated BFT round.", req: "Path: id", res: '{ "task": "TaskRecord", "candidates": [], "bft_round": "BftRound|null" }', codes: "200, 404", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/tasks/<id>' },
    { m: "GET", p: "/api/v1/model-calls", cat: "fabric", role: "viewer", desc: "Lists external LLM calls in the caller's workspace with tokens, real USD cost, status, and errors.", req: "Query: task_id?, limit?", res: '{ "model_calls": ["ModelCallRecord"] }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" "http://127.0.0.1:8080/api/v1/model-calls?limit=50"' },
    { m: "GET", p: "/api/v1/model-prices", cat: "ledger", role: "viewer", desc: "Lists the operator's dated, append-only model price schedule (integer micro-USD per million tokens).", req: "None", res: '{ "prices": ["ModelPrice"], "unit": "string", "note": "string" }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/model-prices' },
    { m: "POST", p: "/api/v1/model-prices", cat: "ledger", role: "admin", desc: "Appends a dated per-model price entry; never alters historical model_calls costs.", req: '{ "model": "string", "provider_kind?": "openai_compat|anthropic|gemini", "input_usd_per_mtok": "number", "output_usd_per_mtok": "number", "effective_from?": "RFC3339", "note?": "string" }', res: '{ "price": "ModelPrice" }', codes: "201, 400, 403", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_ADMIN_KEY" -H "Content-Type: application/json" -d \'{"model":"qwen3.5-27b","input_usd_per_mtok":0.0,"output_usd_per_mtok":0.0,"note":"local LM Studio"}\' http://127.0.0.1:8080/api/v1/model-prices' },
    { m: "GET", p: "/api/v1/reviews/stats", cat: "fabric", role: "viewer", desc: "Per-reviewer approve/reject/abstain counts, reject_rate, same-model count, and never_rejects and always_rejects flags.", req: "None", res: '{ "reviewers": ["ReviewerStat"], "never_rejects_threshold": 20, "always_rejects_threshold": 20, "note": "string" }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/reviews/stats' },

    { m: "GET", p: "/api/v1/bft/status", cat: "bft", role: "viewer", desc: "Returns BFT height, head hash, validators, quorum, recent blocks, and slashing evidence.", req: "None", res: '{ "height", "head_hash", "protocol", "validators", "quorum", "recent_blocks", "slashing_evidence" }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/bft/status' },
    { m: "POST", p: "/api/v1/bft/propose", cat: "bft", role: "operator", desc: "Runs a full signed Propose -> Prevote -> Precommit round with optional per-round fault injection.", req: '{ "topic": "string", "payload": "string", "inject_faults?": { "arm-kuro": "equivocate" } }', res: '{ "committed": "bool", "block": "BftBlock|null", "round": "BftRound", "new_slashes": ["SlashEvent"] }', codes: "200, 400, 403", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"topic":"policy/v1","payload":"enable-i8"}\' http://127.0.0.1:8080/api/v1/bft/propose' },
    { m: "GET", p: "/api/v1/bft/verify", cat: "bft", role: "viewer", desc: "Re-verifies every block hash, parent link, Ed25519 QC, and ML-DSA-65 signature from genesis to head.", req: "None", res: '{ "valid": "bool", "blocks_checked": "int", "signatures_verified": "int", "head_hash": "string", "issues": [] }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/bft/verify' },

    { m: "POST", p: "/api/v1/codec/toon/encode", cat: "codec", role: "operator", desc: "Encodes any JSON payload to lossless TOON 1.0 with byte and token statistics.", req: '{ "data": "<any JSON>" }', res: '{ "toon", "json_bytes", "toon_bytes", "bytes_saved_pct", "json_est_tokens", "toon_est_tokens", "roundtrip_lossless", "elapsed_us" }', codes: "200, 400", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"data":{"items":[{"a":1,"b":2}]}}\' http://127.0.0.1:8080/api/v1/codec/toon/encode' },
    { m: "POST", p: "/api/v1/codec/toon/decode", cat: "codec", role: "operator", desc: "Decodes TOON 1.0 text back into JSON.", req: '{ "toon": "string" }', res: '{ "data": "<JSON>", "elapsed_us": "int" }', codes: "200, 400", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"toon":"name: Otti"}\' http://127.0.0.1:8080/api/v1/codec/toon/decode' },
    { m: "POST", p: "/api/v1/codec/graphlink/compress", cat: "codec", role: "operator", desc: "Encodes a sparse vector delta into a GLK2 packet and returns verified reconstruction stats.", req: '{ "baseline": [0.1], "current": [0.5], "epsilon?": 0.01, "mode?": "f32|i8|bit1", "max_keep_ratio?": 0.5 }', res: '{ "packet_b64", "raw_bytes", "compressed_bytes", "saved_pct", "compression_ratio", "kept_dims", "sparsity_pct", "cosine_similarity", "rmse", "max_abs_error", "blake3" }', codes: "200, 400", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"baseline":[0.1,0.2,0.3,0.4],"current":[0.1,0.2,0.85,0.4],"epsilon":0.01,"mode":"i8"}\' http://127.0.0.1:8080/api/v1/codec/graphlink/compress' },
    { m: "POST", p: "/api/v1/codec/graphlink/context-delta", cat: "codec", role: "operator", desc: "Embeds two texts (256-d local) and returns both GLK2 vector stats and segment diff.", req: '{ "previous_text": "string", "current_text": "string", "epsilon?": 0.02, "mode?": "i8" }', res: '{ "vector_stats", "text_raw_bytes", "text_delta_bytes", "text_saved_pct", "added_segments", "removed_count", "unchanged_count", "semantic_drift" }', codes: "200, 400", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"previous_text":"v1 quorum","current_text":"v1 quorum with 8 arms"}\' http://127.0.0.1:8080/api/v1/codec/graphlink/context-delta' },
    { m: "GET", p: "/api/v1/codec/history", cat: "codec", role: "viewer", desc: "Returns recent real compression runs recorded on this node.", req: "None", res: '{ "runs": ["CodecRun"] }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/codec/history' },

    { m: "GET", p: "/api/v1/memory", cat: "memory", role: "viewer", desc: "Lists memory items and per-tier counts, token budget usage, and Qdrant registration state.", req: "None", res: '{ "items": ["MemoryItem"], "stats": { "working_count", "working_tokens", "working_budget_tokens", "semantic_count", "archival_count", "archival_saved_bytes", "qdrant_bridge" } }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/memory' },
    { m: "POST", p: "/api/v1/memory", cat: "memory", role: "agent", desc: "Stores a memory item; overflowing Working items auto-evict to Semantic.", req: '{ "title", "content", "tier?": "working|semantic|archival", "tags?", "salience?" }', res: '{ "item": "MemoryItem", "evicted_to_semantic": ["id"] }', codes: "201, 400", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"title":"Quorum","content":"n=8 uses q=6","tier":"working","salience":0.9}\' http://127.0.0.1:8080/api/v1/memory' },
    { m: "POST", p: "/api/v1/memory/search", cat: "memory", role: "viewer", desc: "Hybrid dense cosine + optional 1-bit Hamming prefilter + lexical search. The query may be at most 8,192 bytes; 429 means no search slot was free within 5 seconds.", req: '{ "query": "string", "top_k?": 5, "tiers?": ["working","semantic"], "use_binary_prefilter?": true }', res: '{ "results": [{ "item", "score", "cosine", "lexical", "hamming_similarity" }], "elapsed_us", "candidates_scanned" }', codes: "200, 400, 429", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"query":"quorum","top_k":5,"use_binary_prefilter":true}\' http://127.0.0.1:8080/api/v1/memory/search' },
    { m: "POST", p: "/api/v1/memory/{id}/page", cat: "memory", role: "agent", desc: "Pages an item between working, semantic, and TOON+LZ4 archival tiers.", req: '{ "target_tier": "working|semantic|archival" }', res: '{ "ok": true, "id", "tier", "raw_bytes", "stored_bytes" }', codes: "200, 400, 404", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"target_tier":"archival"}\' http://127.0.0.1:8080/api/v1/memory/<id>/page' },
    { m: "POST", p: "/api/v1/memory/{id}/delete", cat: "memory", role: "operator", desc: "Deletes an owned memory item (POST used per strict method allow-list).", req: "Path: id", res: '{ "ok": true, "id": "string" }', codes: "200, 403, 404", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/memory/<id>/delete' },

    { m: "GET", p: "/api/v1/sandbox/modules", cat: "sandbox", role: "viewer", desc: "Lists built-in and uploaded Wasm modules plus recent execution records.", req: "None", res: '{ "modules": ["WasmModuleInfo"], "recent_runs": ["WasmRunRecord"] }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/sandbox/modules' },
    { m: "POST", p: "/api/v1/sandbox/execute", cat: "sandbox", role: "operator", desc: "Executes an exported Wasm function under strict limits: fuel_limit 100 to 5,000,000 and max_memory_pages 1 to 64 (64 KiB each). Other values get 400.", req: '{ "module_id": "octo-math", "function": "fibonacci", "args?": [20], "fuel_limit?": 50000, "max_memory_pages?": 4 }', res: '{ "run": { "id", "status": "ok|out_of_fuel|trapped|rejected", "result", "fuel_consumed", "elapsed_us" } }', codes: "200, 400, 403, 404", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"module_id":"octo-math","function":"fibonacci","args":[20],"fuel_limit":50000,"max_memory_pages":4}\' http://127.0.0.1:8080/api/v1/sandbox/execute' },
    { m: "POST", p: "/api/v1/sandbox/upload", cat: "sandbox", role: "operator", desc: "Validates and stores a custom .wasm binary (max 256 KiB, zero host imports).", req: '{ "name": "string", "description?": "string", "wasm_b64": "<base64>" }', res: '{ "module": "WasmModuleInfo" }', codes: "201, 400", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"name":"add","description":"i32 adder","wasm_b64":"<base64>"}\' http://127.0.0.1:8080/api/v1/sandbox/upload' },

    { m: "GET", p: "/api/v1/ledger/overview", cat: "ledger", role: "viewer", desc: "Returns accounts, journal entries, AP2 mandates, escrows, and double-entry invariant.", req: "None", res: '{ "accounts", "entries", "mandates", "invariant", "escrows" }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/ledger/overview' },
    { m: "POST", p: "/api/v1/ledger/transfer", cat: "ledger", role: "operator", desc: "Posts an atomic, signed double-entry micro-KEX transfer.", req: '{ "from_account", "to_account", "amount_ukex", "memo?", "mandate_id?" }', res: '{ "entry": "LedgerEntry" }', codes: "201, 400, 403", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"from_account":"acct:operator","to_account":"acct:arm-coral","amount_ukex":5000,"memo":"grant"}\' http://127.0.0.1:8080/api/v1/ledger/transfer' },
    { m: "GET", p: "/api/v1/ledger/verify", cat: "ledger", role: "viewer", desc: "Verifies BLAKE3 hash chain, sum(debits) == sum(credits), and Ed25519 signatures.", req: "None", res: '{ "balanced": "bool", "chain_valid": "bool", "entries_count": "int", "head_hash": "string", "signatures_verified": "int", "legacy_hash_entries": "int", "issues": [] }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/ledger/verify' },
    { m: "GET", p: "/api/v1/ledger/anchor", cat: "ledger", role: "viewer", desc: "Exports a hybrid-signed (Ed25519 + ML-DSA-65) Merkle checkpoint for Substrate/Polkadot-SDK.", req: "None", res: '{ "schema", "node_id", "node_did", "entries_count", "head_seq", "head_hash", "merkle_root", "balanced", "signature": "HybridSignature" }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/ledger/anchor' },
    { m: "POST", p: "/api/v1/ledger/mandates", cat: "ledger", role: "operator", desc: "Creates a signed AP2 intent spending mandate with per-tx, total, category, and TTL caps.", req: '{ "label", "account_id?", "max_total_ukex", "max_per_tx_ukex", "allowed_categories?", "ttl_seconds?" }', res: '{ "mandate": "Mandate" }', codes: "201, 400", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"label":"research-cap","account_id":"acct:operator","max_total_ukex":500000,"max_per_tx_ukex":50000,"allowed_categories":["*"],"ttl_seconds":3600}\' http://127.0.0.1:8080/api/v1/ledger/mandates' },
    { m: "POST", p: "/api/v1/ledger/mandates/{id}/revoke", cat: "ledger", role: "operator", desc: "Revokes an active AP2 mandate immediately.", req: "Path: id", res: '{ "ok": true, "id": "string" }', codes: "200, 404", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/ledger/mandates/<id>/revoke' },
    { m: "GET", p: "/api/v1/marketplace/products", cat: "ledger", role: "viewer", desc: "Lists published Value-Add Products with dynamic prices and provenance DAG links.", req: "Query: limit (optional, default 100, max 200)", res: '{ "products": ["Product"] }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" "http://127.0.0.1:8080/api/v1/marketplace/products?limit=100"' },
    { m: "POST", p: "/api/v1/marketplace/products", cat: "ledger", role: "agent", desc: "Publishes a signed Value-Add Product with BLAKE3 content hash and optional parent lineage.", req: '{ "title", "summary", "category", "producer_arm_id", "content", "base_price_ukex", "compute_tokens", "parent_product_ids?" }', res: '{ "product": "Product" }', codes: "201, 400", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"title":"Edge Brief","summary":"Summary","category":"research","producer_arm_id":"arm-coral","content":"...","base_price_ukex":10000,"compute_tokens":500}\' http://127.0.0.1:8080/api/v1/marketplace/products' },
    { m: "GET", p: "/api/v1/marketplace/products/{id}/access", cat: "ledger", role: "viewer", desc: "Real x402 gate: 200 if owned or valid X-Payment / PAYMENT-SIGNATURE whose entry_hash exists in purchases; else HTTP 402 + PAYMENT-REQUIRED with a persisted single-use nonce (10-minute expiry; capped at 32 open/user, 10,000 total).", req: "Optional header: X-Payment or PAYMENT-SIGNATURE", res: '200: { "product", "content", "receipt" } | 402: { "x402_version": 1, "accepts": [...] }', codes: "200, 402, 404, 429", curl: 'curl -i -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/marketplace/products/<id>/access' },
    { m: "POST", p: "/api/v1/marketplace/products/{id}/purchase", cat: "ledger", role: "agent", desc: "Requires an unexpired single-use x402_nonce issued by /access to this caller and product. Consumes the nonce atomically with the ledger entries and 5% parent royalties; rejects price increases after challenge with 409 so buyers are never charged more than quoted, and returns 409 if the workspace already owns the product.", req: '{ "buyer_account_id?", "mandate_id?", "x402_nonce" }', res: '{ "receipt", "payment_token", "content", "entry" }', codes: "200, 400, 403, 404, 409", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"buyer_account_id":"acct:operator","x402_nonce":"<nonce-from-402>"}\' http://127.0.0.1:8080/api/v1/marketplace/products/<id>/purchase' },

    { m: "GET", p: "/api/v1/mesh/events", cat: "protocols", role: "viewer", desc: "Queries WAL-backed mesh events matching Zenoh-style key_expr (* and **).", req: "Query: limit=50, key_expr=octopai/**", res: '{ "events": ["MeshEvent"], "topics": [{ "key_expr", "count" }] }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" "http://127.0.0.1:8080/api/v1/mesh/events?key_expr=octopai/**"' },
    { m: "POST", p: "/api/v1/mesh/publish", cat: "protocols", role: "operator", desc: "Publishes a JSON event to a key expression, persists to WAL, and broadcasts over SSE.", req: '{ "key_expr": "octopai/fabric/note", "payload": {} }', res: '{ "event": "MeshEvent" }', codes: "201, 400", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"key_expr":"octopai/fabric/ping","payload":{"ok":true}}\' http://127.0.0.1:8080/api/v1/mesh/publish' },
    { m: "GET", p: "/api/v1/links", cat: "protocols", role: "viewer", desc: "Direct links to other enrolled devices: up or down, round-trip time and loss for each link. Default workspace only. Links are off by default.", req: "None", res: '{ "enabled": false } | { "enabled": true, "device", "key_exprs", "peers": [{ "name", "connected", "via_relay", "links": [{ "link", "up", "round_trip_ms", "loss" }] }], "events" }', codes: "200, 401, 403", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/links' },
    { m: "GET", p: "/api/v1/events", cat: "protocols", role: "viewer", desc: "Live Server-Sent Events stream (mesh, task, bft, ledger, link, heartbeat).", req: "None", res: "text/event-stream", codes: "200, 401, 429", curl: 'curl -N -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/events' },
    { m: "GET", p: "/api/v1/voice/ws", cat: "protocols", role: "viewer", desc: "WebSocket (cookie or Bearer key) for 16 kHz 16-bit mono PCM frames or JSON turn messages. Fails closed (403) on missing or cross-origin Origin headers for cookie auth.", req: 'Binary PCM (32,000 B/s) or { "type": "turn", "transcript", "stt_ms?", "tts_ms?" }', res: "Streamed RMS energy, ZCR VAD, stage timings vs 300 ms budget", codes: "101, 401, 403, 429", curl: "# Connect via authenticated browser WebSocket to ws://127.0.0.1:8080/api/v1/voice/ws" },
    { m: "POST", p: "/api/v1/voice/probe", cat: "protocols", role: "operator", desc: "HTTP-based voice turn latency probe compared against the 300 ms design budget.", req: '{ "transcript": "string", "stt_ms?": "number", "tts_ms?": "number" }', res: "Measured stage timings and 300 ms budget comparison", codes: "200, 400", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"transcript":"Check quorum","stt_ms":110,"tts_ms":90}\' http://127.0.0.1:8080/api/v1/voice/probe' },
    { m: "POST", p: "/mcp", cat: "protocols", role: "agent", desc: "Stateless MCP 2026-07-28 JSON-RPC 2.0 (8 built-in tools, resources, prompts, MCP-Thread-Id echo; accepts 2025-11-25 initialize handshake; notifications return 202).", req: '{ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }', res: "JSON-RPC 2.0 response (or 202 Accepted for notifications) + MCP-Protocol-Version & MCP-Thread-Id", codes: "200, 202, 400, 401", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "MCP-Protocol-Version: 2026-07-28" -H "MCP-Thread-Id: t-1" -H "Content-Type: application/json" -d \'{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}\' http://127.0.0.1:8080/mcp' },
    { m: "GET", p: "/api/v1/mcp/catalog", cat: "protocols", role: "viewer", desc: "Convenience JSON view of built-in MCP tools/resources/prompts and registered external servers.", req: "None", res: '{ "protocolVersion", "tools", "resources", "prompts", "external_servers" }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/mcp/catalog' },
    { m: "POST", p: "/api/v1/mcp/servers", cat: "protocols", role: "admin", desc: "Registers an external HTTP MCP server (SSRF-validated; registration only in v1.1.1).", req: '{ "name": "string", "url": "https://...", "description?": "string" }', res: '{ "server": "McpServer" }', codes: "201, 400, 403", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_ADMIN_KEY" -H "Content-Type: application/json" -d \'{"name":"ext-tools","url":"https://mcp.example.com/mcp"}\' http://127.0.0.1:8080/api/v1/mcp/servers' },
    { m: "POST", p: "/a2a", cat: "protocols", role: "agent", desc: "A2A 1.0 JSON-RPC 2.0 (message/send, tasks/get, tasks/cancel, agent/authenticatedExtendedCard).", req: '{ "jsonrpc": "2.0", "id": "1", "method": "message/send", "params": { "message": {} } }', res: "Structured A2A Task + Artifact + signature", codes: "200, 400, 401", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" -H "Content-Type: application/json" -d \'{"jsonrpc":"2.0","id":"1","method":"message/send","params":{"message":{"role":"user","parts":[{"kind":"text","text":"Status?"}]}}}\' http://127.0.0.1:8080/a2a' },

    { m: "GET", p: "/api/v1/peers", cat: "admin", role: "viewer", desc: "Lists registered federated OctopAI peer nodes.", req: "None", res: '{ "peers": ["Peer"] }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/peers' },
    { m: "POST", p: "/api/v1/peers", cat: "admin", role: "admin", desc: "Registers a remote OctopAI peer node (SSRF-validated).", req: '{ "name": "node-beta", "url": "https://..." }', res: '{ "peer": "Peer" }', codes: "201, 400, 403", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_ADMIN_KEY" -H "Content-Type: application/json" -d \'{"name":"node-beta","url":"https://peer.example.com"}\' http://127.0.0.1:8080/api/v1/peers' },
    { m: "POST", p: "/api/v1/peers/{id}/probe", cat: "admin", role: "operator", desc: "Fetches the peer's live /api/v1/status (5 s timeout) and updates its recorded status and latency.", req: "Path: id", res: '{ "id": "string", "status": "online|unreachable", "latency_ms": "number", "remote?": "StatusObj" }', codes: "200, 400, 404", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/peers/<id>/probe' },
    { m: "GET", p: "/api/v1/providers", cat: "admin", role: "viewer", desc: "Lists configured external adapters (has_api_key + masked key_hint only).", req: "None", res: '{ "providers": ["ProviderSummary"] }', codes: "200, 401", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_API_KEY" http://127.0.0.1:8080/api/v1/providers' },
    { m: "POST", p: "/api/v1/providers", cat: "admin", role: "admin", desc: "Adds openai_compat, anthropic, or gemini LLM adapter (Gemini model IDs restricted to [A-Za-z0-9._-], 1-128 chars, no ..), or registers qdrant/zenoh_rest (registration only; key sealed via AES-256-GCM).", req: '{ "name", "kind", "base_url", "model?", "api_key?" }', res: '{ "provider": "ProviderSummary" }', codes: "201, 400, 403", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_ADMIN_KEY" -H "Content-Type: application/json" -d \'{"name":"local-ollama","kind":"openai_compat","base_url":"http://127.0.0.1:11434/v1","model":"llama3.2:3b"}\' http://127.0.0.1:8080/api/v1/providers' },
    { m: "POST", p: "/api/v1/providers/{id}/delete", cat: "admin", role: "admin", desc: "Deletes a configured provider and its sealed credential.", req: "Path: id", res: '{ "ok": true, "id": "string" }', codes: "200, 403, 404", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_ADMIN_KEY" http://127.0.0.1:8080/api/v1/providers/<id>/delete' },
    { m: "GET", p: "/api/v1/admin/users", cat: "admin", role: "admin", desc: "Lists users across workspaces.", req: "None", res: '{ "users": ["User"] }', codes: "200, 403", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_ADMIN_KEY" http://127.0.0.1:8080/api/v1/admin/users' },
    { m: "POST", p: "/api/v1/admin/users", cat: "admin", role: "admin", desc: "Creates a user with an explicit role in the admin's workspace.", req: '{ "username", "display_name?", "password", "role": "admin|operator|agent|viewer" }', res: '{ "user": "User" }', codes: "201, 400, 403, 409", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_ADMIN_KEY" -H "Content-Type: application/json" -d \'{"username":"bob","display_name":"Bob","password":"<strong-12+-char-pass>","role":"viewer"}\' http://127.0.0.1:8080/api/v1/admin/users' },
    { m: "POST", p: "/api/v1/admin/users/{id}/deactivate", cat: "admin", role: "admin", desc: "Deactivates a user and immediately invalidates all their sessions and API keys.", req: "Path: id", res: '{ "ok": true, "id": "string" }', codes: "200, 403, 404", curl: 'curl -sf -X POST -H "Authorization: Bearer $OCTOPAI_ADMIN_KEY" http://127.0.0.1:8080/api/v1/admin/users/<id>/deactivate' },
    { m: "GET", p: "/api/v1/audit", cat: "admin", role: "admin", desc: "Audit log of security and administrative actions (zero secrets logged).", req: "None", res: '{ "entries": ["AuditEntry"] }', codes: "200, 403", curl: 'curl -sf -H "Authorization: Bearer $OCTOPAI_ADMIN_KEY" http://127.0.0.1:8080/api/v1/audit' }
  ];

  const WIRE_FORMATS = [
    {
      title: "Graphlink v2 (GLK2) — 26-Byte Binary Header",
      tag: "octopai-codec",
      summary: "Exact layout before base64 encoding. Payload contains gap-encoded unsigned LEB128 indices followed by quantized deltas (f32, i8, or bit1).",
      fields: [
        ["0..4", "4 B", "magic", "ASCII GLK2 (0x47 0x4C 0x4B 0x32)"],
        ["4", "1 B", "mode", "0 = f32, 1 = i8, 2 = bit1"],
        ["5", "1 B", "flags", "Bit 0 = 1 if LZ4-compressed (only when smaller)"],
        ["6..10", "4 B", "dims", "u32 LE, 1..=65,536"],
        ["10..14", "4 B", "kept_count", "u32 LE, surviving |d| > epsilon"],
        ["14..18", "4 B", "scale", "f32 LE (1.0 f32 | max|d|/127 i8 | mean|d| bit1)"],
        ["18..26", "8 B", "tag", "First 8 bytes of BLAKE3(header[0..18] || payload)"],
        ["26..", "var", "payload", "LEB128 index gaps + quantized deltas"]
      ],
      sample: "Uncompressed upper bound: 26 + sum(leb128_len(gap_j)) + delta_bytes(mode, k)\n  f32:  4 * k bytes\n  i8:   1 * k bytes (clamped -127..=127)\n  bit1: ceil(k / 8) bytes (LSB-first; 1 iff d >= 0.0)"
    },
    {
      title: "TOON 1.0 — Grammar & Quoting Rules",
      tag: "octopai-codec",
      summary: "Lossless 2-space indented JSON encoding. Uniform arrays of primitive-valued objects fold into tabular CSV rows.",
      sample: `empty object     -> {}  or  key: {}
primitive field  -> key: val
nested object    -> key:\\n  child: val
empty array      -> key[0]:
primitive array  -> key[3]: a,b,c
tabular array    -> key[2]{cost,id,tier}:\\n  1200,arm-coral,core\\n  350,arm-pearl,edge
mixed array      -> key[2]:\\n  - item1\\n  - item2`
    },
    {
      title: "BFT SignedVote & Domain-Separated Sign Bytes",
      tag: "octopai-bft",
      summary: "Every validator signs a deterministic ASCII preimage with Ed25519. Two distinct valid votes for the same (height, view, phase) trigger a 2.00 KEX slash.",
      sample: `Sign preimage:
  octopai-bft:v1:{height}:{view}:{prevote|precommit}:{block_hash}

SignedVote fields:
  validator_id, validator_name, pubkey_hex, height (u64), view (u32),
  phase ("prevote"|"precommit"), block_hash, signature_hex, valid,
  outcome ("accepted"|"equivocated"|"corrupt_sig"|"silent"|"quarantined")`
    },
    {
      title: "x402 PAYMENT-REQUIRED Header (HTTP 402)",
      tag: "octopai-ledger",
      summary: "Returned base64-encoded in the PAYMENT-REQUIRED response header on unpaid marketplace access (the JSON 402 response body also adds an error object).",
      sample: `{
  "x402_version": 1,
  "accepts": [{
    "scheme": "kex-exact",
    "network": "<fabric_name>",
    "max_amount_required_ukex": "<i64>",
    "pay_to": "acct:arm-coral",
    "resource": "/api/v1/marketplace/products/<id>/access",
    "nonce": "<csprng-nonce>",
    "expires_at": "<rfc3339>"
  }]
}`
    },
    {
      title: "AP2 Spending Mandate & Merkle Anchor",
      tag: "octopai-ledger",
      summary: "Mandates cap autonomous spending; Merkle anchors seal the ledger journal with hybrid Ed25519 + FIPS 204 ML-DSA-65 signatures.",
      sample: `AP2 Mandate:
  { id, workspace_id, label, account_id, max_total_ukex, max_per_tx_ukex,
    spent_ukex, remaining_ukex, allowed_categories, status, expires_at, signature_hex, created_at }

Merkle Anchor (GET /api/v1/ledger/anchor):
  { schema, target_settlement, node_id, node_did, fabric_name, entries_count,
    head_seq, head_hash, merkle_root, total_volume_ukex, balanced, created_at,
    pq_public_key_fingerprint, signature: { algorithm, ed25519_pubkey_hex, ed25519_sig_hex, ml_dsa_65_sig_b64, pq_sig_fingerprint } }`
    }
  ];

  const CONFIG_VARS = [
    ["OCTOPAI_CONFIG", "config/local_mesh.toml", "/etc/octopai/production.toml", "Path to TOML configuration file (alternative to --config)"],
    ["OCTOPAI_ENV", "development", "production", "Enables strict fail-closed checks and unconditionally forces Secure __Host- cookies and HSTS when set to production"],
    ["OCTOPAI_NODE_ID", "node-alpha", "octopai-prod-01", "Unique node identifier in /api/v1/status and Agent Card"],
    ["OCTOPAI_FABRIC_NAME", "keyexchange-local", "keyexchange-mainnet", "Logical fabric/mesh name"],
    ["OCTOPAI_BIND", "127.0.0.1:8080", "127.0.0.1:8443", "Listen address and port"],
    ["OCTOPAI_PUBLIC_URL", "Derived from bind", "https://octopai.example.com", "Public base URL advertised in the A2A Agent Card"],
    ["OCTOPAI_DATA_DIR", "./data", "/var/lib/octopai", "Directory for SQLite WAL database and node state"],
    ["OCTOPAI_WEB_DIR", "./web/dist", "/opt/octopai/web", "Path to compiled Studio UI static files"],
    ["OCTOPAI_DOCS_DIR", "./docs/site", "/opt/octopai/docs", "Path to interactive Docs SPA"],
    ["OCTOPAI_BRAND_DIR", "./assets/brand", "/opt/octopai/brand", "Path to brand assets served under /brand/*"],
    ["OCTOPAI_MASTER_KEY", "Persisted .dev_master_key (warns)", "Required (64 hex)", "32-byte key for AES-256-GCM sealing of provider API keys"],
    ["OCTOPAI_TLS_CERT", "Unset", "/etc/octopai/tls/tls.crt", "PEM certificate chain for rustls TLS 1.3 / 1.2 (fails closed if set without key)"],
    ["OCTOPAI_TLS_KEY", "Unset", "/etc/octopai/tls/tls.key", "PEM private key matching OCTOPAI_TLS_CERT (fails closed if set without cert)"],
    ["OCTOPAI_ALLOWED_ORIGINS", "loopback 8080/5173", "https://octopai.example.com", "Comma-separated CORS allow-list (never *)"],
    ["OCTOPAI_ALLOW_PRIVATE_UPSTREAMS", "false", "false", "Opt in to loopback/RFC1918 upstreams for local Ollama/Qdrant/peers"],
    ["OCTOPAI_ALLOW_PUBLIC_REGISTRATION", "false", "false", "Overrides security.allow_public_registration in TOML (self-service sign-up is off unless turned on)"],
    ["OCTOPAI_MAX_REGISTERED_WORKSPACES", "100", "100", "Overrides security.max_registered_workspaces: registration returns 403 at this many self-registered workspaces"],
    ["OCTOPAI_FORCE_SECURE_COOKIES", "false", "true", "Forces __Host- + Secure cookies and HSTS behind a TLS-terminating proxy (always forced when OCTOPAI_ENV=production)"],
    ["OCTOPAI_TRUSTED_PROXIES", "Unset", "Unset", "Comma-separated trusted reverse-proxy IPs or network-address CIDRs for X-Forwarded-For. Non-mapped IPv6 ranges match IPv6 only; IPv4-mapped ranges require /96 or longer; invalid entries stop startup"],
    ["OCTOPAI_RATE_LIMIT_PER_MINUTE", "240", "180", "Overrides security.rate_limit_per_minute in TOML (0 or non-integer stops startup)"],
    ["OCTOPAI_AUTH_RATE_LIMIT_PER_MINUTE", "30", "15", "Overrides security.auth_rate_limit_per_minute in TOML (0 or non-integer stops startup)"],
    ["OCTOPAI_MAX_STREAMS_TOTAL", "256", "256", "Overrides security.max_streams_total: most live event streams and voice sockets on the node"],
    ["OCTOPAI_MAX_STREAMS_PER_USER", "8", "8", "Overrides security.max_streams_per_user: most live event streams and voice sockets for one user"],
    ["OCTOPAI_MEMORY_SHARING", "local_only", "local_only", "Who may receive workspace memories: none, local_only, or all"],
    ["OCTOPAI_MAX_REFERENCE_CHARS", "8000", "8000", "Character budget for fenced memories + attached context_json"],
    ["OCTOPAI_MAX_OUTPUT_TOKENS", "1024", "1024", "Max output tokens per task execution call (1..=32768)"],
    ["OCTOPAI_DAILY_SPEND_LIMIT_USD_MICROS", "0", "0", "Most that model calls may cost in any 24 hours, in millionths of a US dollar (0 = no limit)"],
    ["OCTOPAI_BACKGROUND_SLOTS", "16", "16", "Background tasks that may run at once (1..=256)"],
    ["OCTOPAI_BACKGROUND_EXECUTE_TIMEOUT_SECS", "600", "600", "Timeout for the execution call of a background task (1..=3600)"],
    ["OCTOPAI_EXECUTE_TIMEOUT_SECS", "30", "30", "Task execution LLM timeout (execute + review must be <= 58 s)"],
    ["OCTOPAI_REVIEW_REFUND_ON_REJECT", "true", "true", "Refund held KEX escrow when reviewers reject an answer"],
    ["OCTOPAI_REVIEW_DEFAULT_REVIEWERS", "2", "2", "Default reviewer arm count (1..=3) when review: true"],
    ["OCTOPAI_REVIEW_TIMEOUT_SECS", "20", "20", "Parallel reviewer LLM timeout in seconds"],
    ["OCTOPAI_TRUST_COMPLETED_DELTA", "0.002", "0.002", "Trust added when a task completes without an approving review (0..=1)"],
    ["OCTOPAI_TRUST_APPROVED_DELTA", "0.005", "0.005", "Trust added when reviewers approve the answer (0..=1)"],
    ["OCTOPAI_TRUST_REJECTED_DELTA", "-0.02", "-0.02", "Trust change when reviewers reject the answer of a default-workspace task (-1..=0)"],
    ["OCTOPAI_TRUST_FREE_REJECTIONS_PER_DAY", "3", "3", "Refunded rejections that lower an arm's trust per agent-role user in 24 hours, plus one for each task that user completed on the arm. Paid rejections and those made with the operator or admin role always count (0 or more)"],
    ["OCTOPAI_TRUST_SLASH_DELTA", "-0.35", "-0.35", "Trust change when an arm is slashed for equivocation (-1..=0)"],
    ["OCTOPAI_TRUST_MIN", "0.10", "0.10", "Lowest trust score (0..=1, below the maximum). At startup, stored scores below it are permanently raised to it, with a warning in the log"],
    ["OCTOPAI_TRUST_MAX", "0.999", "0.999", "Highest trust score (0..=1). At startup, stored scores above it are permanently lowered to it, with a warning in the log"],
    ["OCTOPAI_TRUST_REHABILITATE_FLOOR", "0.80", "0.80", "Rehabilitating an arm raises its trust to at least this (between the minimum and maximum)"],
    ["OCTOPAI_LINKS_ENABLED", "false", "false", "Overrides links.enabled in TOML (turns direct radio/UDP links on or off; off by default)"],
    ["OCTOPAI_URL", "http://127.0.0.1:8080", "https://octopai.example.com", "Base URL used by octopai-cli (alternative to --url)"],
    ["OCTOPAI_API_KEY", "Unset", "Unset", "Bearer API key (oct_...) used by octopai-cli (alternative to --api-key; never commit)"],
    ["RUST_LOG", "info,octopai=info", "info,octopai=info", "Tracing log filter"],
    ["security.session_ttl_seconds", "28800 (8 h)", "14400 (4 h)", "Absolute session lifetime in TOML"],
    ["security.session_idle_seconds", "3600 (1 h)", "1800 (30 m)", "Inactivity timeout in TOML"],
    ["security.rate_limit_per_minute", "240", "180", "General API requests per minute"],
    ["security.auth_rate_limit_per_minute", "30", "15", "Auth endpoint requests per minute"],
    ["security.allow_public_registration", "true", "false", "Allow self-signup into isolated ws_<id> workspaces (off by default; enabled in local_mesh.toml demo config)"],
    ["security.max_registered_workspaces", "100", "100", "Most self-registered workspaces; registration returns 403 beyond this"],
    ["security.max_streams_total", "256", "256", "Most live event streams and voice sockets on the node"],
    ["security.max_streams_per_user", "8", "8", "Most live event streams and voice sockets for one user"],
    ["security.stream_recheck_seconds", "30", "30", "How often an open stream re-checks its session or API key"],
    ["memory.working_budget_tokens", "4096", "8192", "Working-tier token budget before eviction to Semantic"],
    ["providers.memory_sharing", "local_only", "local_only", "TOML memory recall sharing policy: none, local_only, or all"],
    ["providers.max_reference_chars", "8000", "8000", "TOML character budget for fenced memories + context_json"],
    ["providers.max_output_tokens", "1024", "1024", "TOML max output tokens per task execution call (1..=32768)"],
    ["providers.execute_timeout_secs", "30", "30", "TOML synchronous task execution LLM timeout (execute + review <= 58 s)"],
    ["providers.daily_spend_limit_usd_micros", "0", "0", "TOML 24-hour external model spend cap in micro-USD (0 = unlimited)"],
    ["background.slots", "16", "16", "TOML concurrent background task slots (1..=256)"],
    ["background.execute_timeout_secs", "600", "600", "TOML background task execution timeout in seconds (1..=3600)"],
    ["review.refund_on_reject", "true", "true", "TOML toggle to refund escrow when reviewers reject an answer"],
    ["review.default_reviewers", "2", "2", "TOML default reviewer arm count (1..=3) when review: true"],
    ["review.timeout_secs", "20", "20", "TOML parallel reviewer LLM timeout in seconds"],
    ["trust.completed_delta", "0.002", "0.002", "TOML trust increment on task completion without approval (0..=1)"],
    ["trust.approved_delta", "0.005", "0.005", "TOML trust increment on reviewer approval (0..=1)"],
    ["trust.rejected_delta", "-0.02", "-0.02", "TOML trust change on reviewer rejection (-1..=0)"],
    ["trust.free_rejections_per_day", "3", "3", "TOML refunded rejections per agent user and arm that lower trust in 24 hours"],
    ["trust.slash_delta", "-0.35", "-0.35", "TOML trust change when slashed for equivocation (-1..=0)"],
    ["trust.min", "0.10", "0.10", "TOML lower bound for arm trust scores (0..=1, below trust.max)"],
    ["trust.max", "0.999", "0.999", "TOML upper bound for arm trust scores (0..=1)"],
    ["trust.rehabilitate_floor", "0.80", "0.80", "TOML minimum trust score restored on rehabilitation (within min..=max)"],
    ["links.enabled", "false", "false", "TOML toggle for direct UDP and serial links (off by default; see docs/RADIO_LINKS.md)"]
  ];

  const MATRIX = [
    ["React 19 Studio UI (9 views, dark/light, strict CSP)", "Tier 5", "Built-in", "IMPLEMENTED"],
    ["Interactive Docs SPA (/docs/, offline-ready)", "Tier 5", "Built-in", "IMPLEMENTED"],
    ["Axum 0.8 + rustls TLS 1.3 / 1.2 + SSE + octopai-cli", "Tier 5", "Built-in", "IMPLEMENTED"],
    ["16 kHz PCM WebSocket, RMS/ZCR VAD & 300 ms budgeter", "Tier 5", "Built-in", "IMPLEMENTED"],
    ["External STT/TTS (Kyutai, Pulse, Lightning, Kokoro)", "Tier 5", "Optional external", "PLANNED"],
    ["WebRTC duplex audio transport", "Tier 5", "Roadmap v1.2.x", "PLANNED"],
    ["OAuth2/OIDC SSO, WebAuthn MFA, live HIBP check", "Tier 5", "Roadmap v1.2.x", "PLANNED"],
    ["8-arm router, 5 strategies, circuit breakers, local kernels", "Tier 4", "Built-in", "IMPLEMENTED"],
    ["Detached task pipeline, atomic mandate reservation & crash recovery", "Tier 4", "Built-in", "IMPLEMENTED"],
    ["Fenced reference grounding (memory_sharing: none / local_only / all)", "Tier 4", "Built-in", "IMPLEMENTED"],
    ["Versioned append-only arm briefs & per-arm default model bindings", "Tier 4", "Built-in", "IMPLEMENTED"],
    ["Optional parallel multi-arm answer review (review: true) & stats", "Tier 4", "Built-in", "IMPLEMENTED"],
    ["3-tier OS-paged memory + hybrid search + TOON/LZ4", "Tier 4", "Built-in", "IMPLEMENTED"],
    ["LLM adapters (openai_compat, anthropic, gemini)", "Tier 4", "Optional external adapter", "IMPLEMENTED"],
    ["Qdrant provider registration (no outbound sync yet)", "Tier 4", "Registry only", "IMPLEMENTED"],
    ["Live Qdrant vector sync & query bridge", "Tier 4", "Roadmap v1.3.x", "PLANNED"],
    ["MCP 2026-07-28 stateless server + MRTR + 8 tools", "Tier 3", "Built-in", "IMPLEMENTED"],
    ["A2A 1.0 Agent Card + JSON-RPC 2.0 handler", "Tier 3", "Built-in", "IMPLEMENTED"],
    ["TOON 1.0 & Graphlink v2 (f32, i8, bit1 + LZ4)", "Tier 3", "Built-in", "IMPLEMENTED"],
    ["WAL-backed key-expression mesh & HTTPS peer status probing", "Tier 2", "Built-in", "IMPLEMENTED"],
    ["Direct links over UDP and byte streams, off by default (no radio hardware tested yet)", "Tier 2", "Built-in", "IMPLEMENTED"],
    ["Serial radios (LoRa, 900 MHz) and Bluetooth LE for direct links", "Tier 2", "Drivers written", "UNTESTED"],
    ["Zenoh REST provider registration (no outbound forwarding)", "Tier 2", "Registry only", "IMPLEMENTED"],
    ["Live Zenoh REST & cross-node task forwarding", "Tier 2", "Roadmap v1.3.x", "PLANNED"],
    ["Native Zenoh / NATS / Apache Iggy / Iroh transport", "Tier 2", "Roadmap v1.3.x", "PLANNED"],
    ["OctopAI-BFT (in-process 8-arm set, slashing, ML-DSA-65)", "Tier 2", "Built-in", "IMPLEMENTED"],
    ["Cross-node distributed BFT validator sets over mTLS", "Tier 2", "Roadmap v1.3.x", "PLANNED"],
    ["wasmi fuel-metered Wasm sandbox (4 built-ins + upload)", "Tier 1", "Built-in", "IMPLEMENTED"],
    ["WASI 0.3 component model & Firecracker microVM host", "Tier 1", "Roadmap v1.4.x", "PLANNED"],
    ["KeyExchange i128 ledger, escrow, AP2, x402, 5% royalties", "Tier 1", "Built-in", "IMPLEMENTED"],
    ["Real USD cost tracking & dated append-only model price list", "Tier 1", "Built-in", "IMPLEMENTED"],
    ["Append-only SQLite triggers (ledger, BFT, prices, briefs, reviews)", "Tier 1", "Built-in", "IMPLEMENTED"],
    ["Substrate / Polkadot-SDK Merkle anchor export", "Tier 1", "Built-in export", "IMPLEMENTED"],
    ["Live Substrate / Polkadot-SDK parachain relayer", "Tier 1", "Roadmap v1.4.x", "PLANNED"]
  ];

  const ERROR_CODES = [
    ["invalid_input", "HTTP 400", "Malformed JSON, invalid range, weak password, or invalid Wasm.", "Check field types, 12+ char password, or verify .wasm has zero imports and is <= 256 KiB."],
    ["unauthorized", "HTTP 401", "Missing, expired, or invalid session cookie or Bearer key.", "Sign in again via /api/v1/auth/login or verify your Authorization: Bearer oct_... header."],
    ["payment_required", "HTTP 402", "Unpaid x402 marketplace resource.", "Decode PAYMENT-REQUIRED header and call POST .../purchase with the nonce, or pass X-Payment."],
    ["forbidden", "HTTP 403", "Role or workspace_id cannot perform this action.", "Verify caller role (admin > operator > agent > viewer) and resource ownership."],
    ["csrf_failed", "HTTP 403", "Missing or stale X-CSRF-Token on cookie-authenticated POST.", "Call GET /api/v1/auth/csrf and send X-CSRF-Token, or authenticate with Bearer (takes precedence over cookies and skips CSRF)."],
    ["mandate_exceeded", "HTTP 403", "AP2 mandate cap, category, revocation, or TTL rejected the spend.", "Check remaining ceiling and allowed_categories, or create a fresh mandate."],
    ["spend_limit_reached", "HTTP 403", "The node's daily limit for model costs would be exceeded, or the model has no price.", "Add the model's price, wait, or raise providers.daily_spend_limit_usd_micros."],
    ["not_found", "HTTP 404", "Resource ID does not exist in the caller's workspace.", "Confirm the ID and workspace scope."],
    ["(plain text)", "HTTP 405", "HTTP method outside GET, HEAD, POST, OPTIONS (middleware rejection).", "Use GET or POST endpoints (for example POST /api/v1/memory/{id}/delete)."],
    ["(empty body)", "HTTP 408", "Request exceeded the 60 s HTTP timeout (middleware rejection).", "Check GET /api/v1/tasks; detached task pipelines still finish or refund safely."],
    ["conflict", "HTTP 409", "Duplicate entity, /api/v1/auth/setup called after first user exists, or x402 product price increased after challenge.", "Sign in with the existing admin account, pick a unique identifier, or request a fresh /access challenge."],
    ["task_cancelled", "HTTP 409", "A running background task was cancelled by the caller or an operator.", "Inspect GET /api/v1/tasks/{id} to confirm the escrow refund, or resubmit a new task."],
    ["task_interrupted", "HTTP 409", "A running background task was interrupted by node restart or shutdown and refunded.", "Resubmit the task once the node is healthy."],
    ["(plain text)", "HTTP 413", "Request body exceeded the 2 MiB limit (middleware rejection).", "Reduce payload size or compress vectors/JSON before sending."],
    ["rate_limited", "HTTP 429", "Per-client request limit reached (general API or auth bucket), or no free slot for a task or memory search.", "Back off and retry; tune rate_limit_per_minute in TOML for trusted batch workloads."],
    ["too_many_streams", "HTTP 429", "Open SSE or voice WebSocket count reached security.max_streams_per_user or security.max_streams_total.", "Close idle browser tabs or streams, or raise security.max_streams_per_user / max_streams_total."],
    ["upstream_error", "HTTP 502", "Optional external LLM provider (openai_compat, anthropic, gemini) failed.", "Check upstream reachability and OCTOPAI_ALLOW_PRIVATE_UPSTREAMS for local services."],
    ["internal_error", "HTTP 500", "Unexpected server error (details logged server-side only).", "Inspect octopai-node logs (RUST_LOG=info,octopai=debug); no SQL is returned to clients."]
  ];

  window.OCTOPAI_DOCS_DATA = Object.freeze({
    ARMS,
    TIERS,
    QUICKSTART,
    INSTALL_TABS,
    STUDIO_VIEWS,
    TOON_PRESETS,
    ECON_STEPS,
    CRATES,
    ENDPOINTS,
    WIRE_FORMATS,
    CONFIG_VARS,
    MATRIX,
    ERROR_CODES
  });
})();
