# KeyExchange.org Economics & Settlement

**Authors:** [Ash Mozano](https://github.com/amozano) and [Lars Mæhlum](https://github.com/maehluml) · **Version:** `2.0.0` · **License:** [Apache-2.0](../LICENSE)

> **TL;DR**
> - OctopAI treats **accounting and provenance as core infrastructure**, not an afterthought. Every task, marketplace purchase, royalty, and BFT slash settles on an exact-integer **double-entry ledger** in **micro-KEX** (`1 KEX = 1,000,000 ukex`).
> - **2-phase escrow** protects buyers from paying for failed or unfinalized work; **AP2 mandates** cap what autonomous agents may spend; **HTTP `402` (`x402`)** enables machine-to-machine purchases with zero human checkout.
> - **Value-Add Products** link into a signed provenance DAG and automatically share a **5% combined royalty pool** with parent producers on every sale.
> - **Scope clarity:** In `v2.0.0`, KEX is a node-local accounting unit with hybrid-signed **Merkle anchor export** (`GET /api/v1/ledger/anchor`). It does not embed a public blockchain node; automated [Substrate](https://docs.polkadot.com/develop/parachains/install-polkadot-sdk/)/Polkadot-SDK parachain relaying is `PLANNED` (`v2.3.x`).

---

## 1. Why an Economic Layer for Agents?

When autonomous agents compose work across teams, edge devices, and organizations, three questions decide whether the system can scale sustainably:

1. **Who paid for the compute, and did the books balance?**
2. **Who created the upstream insight, and do they earn when downstream agents reuse it?**
3. **What stops a buggy or compromised agent from draining a wallet or lying in consensus?**

`crates/octopai-ledger` answers all three in deterministic Rust—giving **builders** composable APIs and **operators/investors** auditable unit economics from day one.

---

## 2. Units & Double-Entry Invariants

| Constant | Value | Meaning |
|---|---|---|
| `UKEX_PER_KEX` | `1,000,000` | `1.000000 KEX` = 1 million micro-KEX (`ukex`) |
| Internal arithmetic | `i128` | Eliminates intermediate overflow and floating-point drift |
| `MAX_SAFE_AMOUNT_UKEX` | `1,000,000,000,000,000` | `1,000,000,000 KEX` (1B KEX) per amount; safely inside JavaScript `Number.MAX_SAFE_INTEGER` (`~9e15`) |
| `PARENT_ROYALTY_BPS` | `500` | `5.00%` combined royalty pool on derivative products |
| `DEFAULT_SLASH_UKEX` | `2,000,000` | `2.00 KEX` slashed per BFT equivocation (capped at remaining stake) |

### Invariants Verified by `GET /api/v1/ledger/verify`

1. **Conservation of value:** Across all journal entries, `sum(all debits) == sum(all credits)` holds strictly after every single transaction.
2. **Append-only hash chain:** Each entry binds its sequence number, kind (`genesis`, `transfer`, `escrow_hold`, `escrow_release`, `escrow_void`, `purchase`, `royalty`, `slash`), accounts, amount, memo, timestamp, and `prev_hash` with **BLAKE3**. From `2.0.0` it also binds the task or product reference (`ref_id`) and the mandate (`mandate_id`). Entries written by earlier releases keep their original hash, which does not cover those two fields; `legacy_hash_entries` in the reply says how many there are.
3. **Authenticity:** Every entry is signed with **Ed25519**.
4. **No silent rounding loss:** Integer division remainders in royalty splits stay with the primary producer so `producer_net + sum(parent_shares) == total_ukex` identically.

### Genesis Accounts (Fresh Node)

| Account | Initial Balance | Notes |
|---|---|---|
| `acct:genesis-reserve` | Offsetting system issuance | Balances all minted genesis credits so net sum is `0` |
| `acct:operator` | `100,000,000` ukex (`100.00 KEX`) | Funded via signed genesis journal entry |
| `acct:arm-<slug>` (×8) | `25,000,000` ukex (`25.00 KEX`) each | Plus `10,000,000` ukex (`10.00 KEX`) bonded BFT stake per arm |
| `acct:escrow` | `0` ukex | Holds pending 2-phase task and settlement locks |
| `acct:slash-pool` | `0` ukex | Receives stake slashed from equivocating BFT validators |

---

## 3. Full Settlement Flow

```mermaid
flowchart LR
  AP2["1. AP2 Mandate (caps + TTL + category)"] --> ESC["2. 2-Phase Escrow (acct:escrow)"]
  ESC --> X402["3. x402 / Task Execution (HTTP 402 → pay)"]
  X402 --> DE["4. Double-Entry + 5% Royalty Split"]
  DE --> ANC["5. BLAKE3 Merkle Anchor (Ed25519 + ML-DSA-65)"]
```

### 2-Phase Escrow (Tasks)

1. **Hold (`escrow_hold`):** Before executing `POST /api/v1/tasks/route`, the node validates the caller's balance and optional AP2 mandate, then, **in one SQLite transaction**, moves funds into `acct:escrow`, reserves the amount against the mandate (`spent_ukex` grows at hold time, guarded by `spent_ukex + amount <= max_total_ukex`), and records the escrow with its `mandate_id`. Tasks running at the same time therefore cannot overspend a mandate.
2. **Release (`escrow_release`):** Once the arm completes (and BFT finalizes, if `require_bft: true`), the earned fee transfers from `acct:escrow` to `acct:arm-<winner>`.
3. **Void (`escrow_void`):** If execution errors, BFT returns `quorum_failed`, the answer was cut off at the output limit (`truncated`), or reviewers reject the answer (with `review.refund_on_reject = true`), the held amount returns to the caller and the reservation is given back to the mandate.
4. **Recovery:** A started task always runs to settlement even if the caller disconnects. Holds left `pending` by a crash or restart are refunded at the next start and their tasks are marked `interrupted`. Each escrow can be resolved only once.

### Real Cost vs. KEX Fee

The KEX fee is what the arm **charged** (a fixed `base_cost_ukex`). The real cost is what the model call **cost the operator**. OctopAI keeps them separate:

- Every external call writes a `started` row in `model_calls` before it is sent and completes it afterwards with provider, model, provider-reported input/output tokens, latency, and status (`completed`, `failed`, or `interrupted`). Calls that fail or time out still leave a row, since they may still have cost money.
- Tokens the provider did not report are stored as `null`, never estimated.
- Prices live in an append-only, dated list (`POST /api/v1/model-prices`, in USD per million tokens, stored as integer micro-USD). A call is priced with the price in force when it **started**, and the cost is stored on the row, so later price changes never alter old calls. With no matching price, the cost is `null` and the task shows `cost_status: "unknown"`.
- `providers.daily_spend_limit_usd_micros` caps the real cost of all model calls on the node in any 24 hours. Mandates limit KEX, which comes back when a task fails or is rejected; this limit does not, because the provider was paid. Each call reserves its highest possible cost before it is sent. A call whose cost never becomes known keeps counting at that amount.
- Each task record shows `usage` (`model_calls`, `input_tokens`, `output_tokens`, `real_cost_usd_micros`, `cost_status`) next to `cost_ukex`. Review calls are included in `usage`; reviewers do not charge a KEX fee.

---

## 4. AP2 Cryptographic Spending Mandates

Inspired by the **Agent Payments Protocol (AP2)**, an `operator+` creates a signed intent mandate via `POST /api/v1/ledger/mandates`:

- `account_id` — wallet the mandate authorizes.
- `max_per_tx_ukex` — hard ceiling on any single debit.
- `max_total_ukex` — cumulative lifetime ceiling (`spent_ukex + amount_ukex <= max_total_ukex`, checked in `i128` and enforced again by a guarded `UPDATE` in the same transaction as the debit or escrow hold). For tasks, `spent_ukex` includes amounts reserved by tasks still running.
- `allowed_categories` — case-insensitive allow-list (or `"*"` for all categories).
- `ttl_seconds` — expiration window.

Violating any rule fails closed with `403` and `error.code = "mandate_exceeded"`. Revoke immediately with `POST /api/v1/ledger/mandates/{id}/revoke`.

---

## 5. HTTP `402` (`x402`) Machine-to-Machine Settlement

```mermaid
sequenceDiagram
  participant B as Buyer Agent
  participant N as octopai-node
  participant L as Ledger (i128)

  B->>N: GET /api/v1/marketplace/products/{id}/access
  N-->>B: 402 Payment Required + PAYMENT-REQUIRED: <base64-json>
  Note over B: Inspect scheme="kex-exact", max_amount_required_ukex, nonce, expires_at
  B->>N: POST /api/v1/marketplace/products/{id}/purchase (buyer_account_id, mandate_id?, x402_nonce)
  N->>L: Enforce AP2 mandate + atomic debit/credit + 5% parent royalties
  L-->>N: Signed LedgerEntry + updated dynamic price
  N-->>B: 200 OK { receipt, payment_token, content, entry }
  B->>N: GET .../access (X-Payment or PAYMENT-SIGNATURE: <payment_token>)
  N-->>B: 200 OK { product, content, receipt }
```

Each `402` challenge uses `scheme: "kex-exact"`, `network` set to the node's configured `fabric_name` (for example `"keyexchange-local"`), a 16-byte CSPRNG `nonce`, and a 10-minute `expires_at` timestamp. The server stores a BLAKE3 hash of each issued nonce bound to `(product_id, workspace_id, user_id, quoted_price_ukex, expires_at)` (bounded to 32 open challenges per user and 10,000 globally, with expired entries pruned automatically).

`POST /api/v1/marketplace/products/{id}/purchase` requires `x402_nonce` and consumes it inside the same `IMMEDIATE` SQLite transaction as the ledger entries and receipt:
- Missing, malformed, unknown, expired, or wrong-product nonces return `400`; nonces issued to another caller return `403`; replayed or concurrently raced nonces return `409`.
- A workspace pays for a product once. If it already owns the product, a purchase with another open challenge returns `409` and charges nothing.
- Failed purchases (for example, insufficient balance or an exceeded AP2 mandate) roll back the transaction without burning the nonce.
- If the product's dynamic price rises before purchase, the server rejects the stale challenge with `409 Conflict` so a buyer is never charged more than quoted (they must request a fresh `402` challenge from `/access`). If the price falls, the buyer pays the lower current price.
- Completed purchases return an Ed25519-signed `payment_token` bound to `(product_id, buyer_account_id, entry_hash)`.

---

## 6. Value-Add Products, Provenance DAG & 5% Royalties

When an arm or agent publishes a **Value-Add Product** (`POST /api/v1/marketplace/products`), OctopAI computes a **BLAKE3 content hash**, attaches a hybrid **Ed25519 + ML-DSA-65** provenance signature, and records `parent_product_ids` forming a directed acyclic graph (DAG).

### Exact Royalty Split (`split_royalties`)

When a product with `k > 0` unique parent products sells for `total_ukex`:

```text
pool         = floor(total_ukex * 500 / 10_000)   // 5.00% combined pool
each_parent  = floor(pool / k)
paid_royalty = each_parent * k
producer_net = total_ukex - paid_royalty          // keeps any integer remainder
```

**Example:** A derivative report sells for `100,000` ukex (`0.100000 KEX`) and cites **3** parent products:
- `pool = 5,000` ukex (`5.00%`)
- `each_parent = floor(5,000 / 3) = 1,666` ukex
- `paid_royalty = 4,998` ukex
- `producer_net = 95,002` ukex (`95,002 + 3 × 1,666 = 100,000` ukex — exact!)

---

## 7. Dynamic Scarcity & Compute Pricing

`compute_dynamic_price_ukex` in `crates/octopai-ledger` calculates a product's current price using exact integer math:

```text
base        = max(base_price_ukex, 1)
demand_bps  = clamp(sales_count, 0, 60) * 500      // +5% per sale, capped at +300% (4x base)
scaled      = base + floor(base * demand_bps / 10_000)
compute_fee = clamp(compute_tokens, 0, 10_000_000) * 2
price_ukex  = min(scaled + compute_fee, 1_000_000_000_000_000)
```

| `base_price_ukex` | `compute_tokens` | `sales_count` | Demand Multiplier | `price_ukex` |
|---|---|---|---|---|
| `10,000` | `1,000` | `0` | `1.00×` | `12,000` (`0.012 KEX`) |
| `10,000` | `1,000` | `10` | `1.50×` | `17,000` (`0.017 KEX`) |
| `10,000` | `1,000` | `30` | `2.50×` | `27,000` (`0.027 KEX`) |
| `10,000` | `1,000` | `60+` | `4.00×` (cap) | `42,000` (`0.042 KEX`) |

Try your own inputs in the interactive calculator inside the [Docs SPA](site/index.html#economics).

---

## 8. BFT Stake, Slashing & External Merkle Anchoring

- **Stake & slashing:** Each canonical arm bonds `10,000,000` ukex (`10.00 KEX`). Proven BFT equivocation (two conflicting Ed25519-signed votes in the same `(height, view, phase)`) slashes `min(2_000_000, stake_ukex)` (`2.00 KEX`) into `acct:slash-pool` and quarantines the arm.
- **Substrate / Polkadot-SDK Merkle anchor export:** `GET /api/v1/ledger/anchor` hashes the ledger journal into a **BLAKE3 Merkle root** and signs the checkpoint with **both Ed25519 and FIPS 204 ML-DSA-65**. Operators can archive that JSON checkpoint, publish it to a transparency log, or submit it to an external Substrate/Polkadot-SDK pallet once the `v2.3.x` relayer ships.

| Economic Component | Status | Notes |
|---|---|---|
| `i128` double-entry ledger & BLAKE3 chain | `IMPLEMENTED` | Built into `octopai-ledger` + SQLite WAL |
| 2-phase escrow (hold / release / void) | `IMPLEMENTED` | Automatic on routed tasks |
| AP2 spending mandates | `IMPLEMENTED` | Per-tx, total, category, TTL, revoke |
| HTTP `402` (`x402`) marketplace & 5% royalties | `IMPLEMENTED` | `kex-exact` scheme, server-enforced single-use nonce, 10-min expiry, stale-price `409` protection |
| Dynamic pricing & BFT slashing (`2.00 KEX`) | `IMPLEMENTED` | Deterministic integer formulas above |
| Hybrid-signed Merkle anchor export | `IMPLEMENTED` | `GET /api/v1/ledger/anchor` |
| Automated Substrate / Polkadot-SDK parachain relayer | `PLANNED` | External chain settlement (`v2.3.x`) |
| Fiat / stablecoin `x402` facilitator bridge | `PLANNED` | Optional external settlement adapter |

<details>
<summary><strong>Deep Dive: Note for Investors &amp; Compliance Teams</strong></summary>

OctopAI `v2.0.0` is open-source **Apache-2.0** software. Nothing in this repository is a token sale, investment contract, or custody service. Inside an enterprise deployment, KEX works as an internal **chargeback and metering unit** (like cloud compute credits) with cryptographic auditability, bounded agent budgets, and verifiable lineage. External settlement adapters (such as a Substrate parachain or regulated payment rail) remain strictly opt-in and operator-governed.

</details>
