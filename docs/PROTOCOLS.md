# Protocols & Wire Formats

**Authors:** [Ash Mozano](https://github.com/amozano) and [Lars Mæhlum](https://github.com/maehluml) · **Version:** `1.1.1` · **License:** [Apache-2.0](../LICENSE)

> **TL;DR**
> - **Vertical tool/context wiring:** Stateless **MCP `2026-07-28`** over `POST /mcp` with `MCP-Protocol-Version` and `MCP-Thread-Id` correlation header echo and 8 built-in tools.
> - **Horizontal peer delegation:** **A2A `1.0`** via `GET /.well-known/agent-card.json` and `POST /a2a` (opaque-peer task lifecycle).
> - **Compact payloads:** Lossless **TOON `1.0`** for structured JSON and **Graphlink v2 (`GLK2`)** 26-byte-header binary frames for sparse quantized vector deltas (`f32`, `i8`, `bit1` + optional LZ4 + 8-byte BLAKE3 tag).
> - **Messaging & voice:** Zenoh-style `*` / `**` key expressions and **16 kHz 16-bit mono PCM** WebSocket framing aligned to the **300 ms** design budget.
> - **Direct links (optional):** 31-byte frame header, Noise `KK` handshake, and packets from 20 bytes for radios.

---

## 1. MCP `2026-07-28`

OctopAI implements a **stateless JSON-RPC 2.0** Model Context Protocol endpoint at `POST /mcp` (authenticated via session cookie + `X-CSRF-Token`, or `Authorization: Bearer oct_...`).

- **Protocol header:** `MCP-Protocol-Version: 2026-07-28`
- **Thread correlation header (`MCP-Thread-Id`):** MCP `2026-07-28` adopts a stateless request/response core with Multi Round-Trip Requests (MRTR) instead of sticky server sessions. In addition, `octopai-node` accepts and echoes an optional `MCP-Thread-Id: <id>` correlation header (or generates a `thr_<hex>` ID if omitted) so clients can trace related stateless calls across retries or load balancers.
- **Versions:** `2026-07-28`, and `2025-11-25` for clients that still open with `initialize`. A request naming any other version gets HTTP `400` with error `-32022` and the supported list. The node does not check that the `Mcp-Method` and `Mcp-Name` headers are present or match the body.
- **Supported methods:** `server/discover`, `initialize` (older clients), `ping`, `tools/list`, `tools/call`, `resources/list`, `resources/read`, `prompts/list`, `prompts/get`.

### Built-In MCP Tools (8)

| Tool Name | Backed By | Purpose |
|---|---|---|
| `octopai_route_task` | `octopai-fabric` | Route and execute a task across the 8 arms |
| `octopai_memory_search` | `octopai-memory` | Hybrid cosine + 1-bit + lexical memory search (`query` up to 8,192 bytes) |
| `octopai_memory_store` | `octopai-memory` | Store an item in Working, Semantic, or Archival tier |
| `octopai_toon_encode` | `octopai-codec` | Losslessly encode JSON into TOON with byte/token stats |
| `octopai_graphlink_delta` | `octopai-codec` | Compute a Graphlink v2 vector or context delta |
| `octopai_bft_verify` | `octopai-bft` | Verify the BFT chain and signatures from genesis |
| `octopai_ledger_balance` | `octopai-ledger` | Inspect account balances and double-entry invariant |
| `octopai_wasm_exec` | `octopai-sandbox` | Run an exported function in a fuel-metered Wasm module |

```bash
curl -sf -X POST http://127.0.0.1:8080/mcp \
  -H "Authorization: Bearer $OCTOPAI_API_KEY" \
  -H "Content-Type: application/json" \
  -H "MCP-Protocol-Version: 2026-07-28" \
  -H "MCP-Thread-Id: thread-42" \
  -d '{
    "jsonrpc": "2.0",
    "id": 2,
    "method": "tools/call",
    "params": {
      "name": "octopai_wasm_exec",
      "arguments": { "module_id": "octo-math", "function": "gcd", "args": [84, 30], "fuel_limit": 10000 }
    }
  }'
```

---

## 2. A2A `1.0`

While MCP connects an agent to **tools and data**, **Agent-to-Agent (A2A `1.0`)** connects **opaque peer agents** without exposing their internal prompts, memory, or tool wiring.

- **Discovery:** `GET /.well-known/agent-card.json` (public) advertises node identity, capabilities, protocol version `1.0`, and endpoint URL.
- **Endpoint:** `POST /a2a` (JSON-RPC 2.0, authenticated).
- **Methods:** `message/send`, `tasks/get`, `tasks/cancel`, `agent/authenticatedExtendedCard`.

```mermaid
stateDiagram-v2
  [*] --> submitted: message/send
  submitted --> working: Routed to arm
  working --> completed: Artifact + signature
  working --> failed: Execution / quorum error
  working --> canceled: tasks/cancel
  completed --> [*]
  canceled --> [*]
  failed --> [*]
```

- **Retries:** send a unique `message.messageId`. If the reply is lost, sending the same message again returns the first task, still `working` or finished, without running or charging twice. The ID is checked per user. After an error reply nothing was charged, and the same ID may be sent again.
- **Cancel:** `tasks/cancel` stops running work and refunds the fee. A task that has already ended answers with error `-32002`.

```bash
curl -sf -X POST http://127.0.0.1:8080/a2a \
  -H "Authorization: Bearer $OCTOPAI_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": "req-1",
    "method": "message/send",
    "params": {
      "message": {
        "role": "user",
        "messageId": "7c1f0c1e-bft-summary",
        "parts": [{ "kind": "text", "text": "Summarize BFT quorum rules for 8 arms." }]
      }
    }
  }'
```

---

## 3. TOON `1.0` (Token-Oriented Object Notation)

Implemented in `crates/octopai-codec`, TOON is a lossless, 2-space indentation-based encoding of any JSON value. It folds arrays of uniform, primitive-valued objects into a single header plus comma-separated rows, eliminating repeated key names and braces.

### Grammar Summary

| JSON Construct | TOON `1.0` Syntax |
|---|---|
| Empty object | `{}` (or `key: {}`) |
| Key-value primitive | `key: value` |
| Nested object | `key:` followed by 2-space indented entries |
| Empty array | `key[0]:` (or `[0]:` at root) |
| Primitive array | `key[N]: v1,v2,v3` |
| Uniform object array (primitive values, safe keys) | `key[N]{col1,col2}:` followed by 2-space indented CSV rows |
| Mixed / nested array | `key[N]:` followed by 2-space indented `- ` items |

- **Safe unquoted keys:** Non-empty ASCII alphanumeric plus `_`, `-`, `.`, not starting with `-`. Other keys use standard JSON string quoting.
- **String quoting:** Strings are JSON-quoted when empty, padded with whitespace, equal to `true`/`false`/`null`/`-`, parseable as a number, starting with `- `, `[`, or `{`, or containing `"`, `\`, `:`, control characters, or `,` (inside CSV rows).

### Example

JSON:
```json
{
  "fabric": "keyexchange-local",
  "arms": [
    { "id": "arm-coral", "tier": "core", "cost": 1200 },
    { "id": "arm-nori", "tier": "edge", "cost": 600 },
    { "id": "arm-pearl", "tier": "edge", "cost": 350 }
  ]
}
```

TOON (the `toon` field that `octopai-codec`, `POST /api/v1/codec/toon/encode`, and `octopai-cli toon-encode` return; object keys come out in sorted order):
```text
arms[3]{cost,id,tier}:
  1200,arm-coral,core
  600,arm-nori,edge
  350,arm-pearl,edge
fabric: keyexchange-local
```

Try live byte-size comparisons on your own JSON in the [Interactive Docs SPA](site/index.html#charts) or via `POST /api/v1/codec/toon/encode`.

---

## 4. Graphlink v2 (`GLK2`) Binary Frame Layout

Implemented in `crates/octopai-codec` (`graphlink_compress` / `graphlink_decompress`), Graphlink v2 transmits only the **semantic delta** `d[i] = current[i] - baseline[i]` where `|d[i]| > epsilon` (up to `MAX_VECTOR_DIMS = 65,536`, all values finite). If `max_keep_ratio` in `[0.0, 1.0]` is provided and more than `floor(dims * ratio)` entries survive, it keeps the largest `|d[i]|` values and re-sorts by index.

### Exact 26-Byte Header + Payload (Before Base64)

```text
 0       4    5    6       10      14      18              26
 +-------+----+----+-------+-------+-------+---------------+------------------+
 | GLK2  |mode|flag| dims  | kept  | scale | blake3[0..8]  | payload (var)    |
 | 4 B   |1 B |1 B |u32 LE |u32 LE |f32 LE | 8 B tag       | LEB128 + deltas  |
 +-------+----+----+-------+-------+-------+---------------+------------------+
```

| Offset | Size | Field | Encoding |
|---|---|---|---|
| `0..4` | 4 B | `magic` | ASCII `GLK2` (`0x47 0x4C 0x4B 0x32`) |
| `4` | 1 B | `mode` | `0` = `f32`, `1` = `i8`, `2` = `bit1` |
| `5` | 1 B | `flags` | Bit `0` = `1` if `payload` is LZ4-compressed (`lz4_flex::compress_prepend_size`); set **only** when LZ4 shrinks `raw_payload` |
| `6..10` | 4 B | `dims` | `u32` little-endian (`1..=65536`) |
| `10..14` | 4 B | `kept_count` | `u32` little-endian (`0..=dims`) |
| `14..18` | 4 B | `scale` | `f32` little-endian (see quantization table) |
| `18..26` | 8 B | `tag` | First 8 bytes of `BLAKE3(header[0..18] \|\| payload)` |
| `26..` | var | `payload` | Gap-encoded unsigned LEB128 indices (`idx - prev_idx`), followed by quantized delta values |

### Quantization Modes

| Mode | Tag | `scale` Formula | Delta Payload Size (`k = kept_count`) | Trade-Off |
|---|---|---|---|---|
| `f32` | `0` | `1.0` | `4 × k` bytes | Exact IEEE-754 on kept dims; largest wire size |
| `i8` | `1` | `max(\|d\|) / 127.0` | `1 × k` bytes (clamped `-127..=127`) | 4× smaller values than `f32`; low quantization error |
| `bit1` | `2` | `mean(\|d\|)` (optimal L2 1-bit sign scale) | `ceil(k / 8)` bytes (LSB-first; `1` if `d >= 0.0`) | Smallest values (32× vs `f32`); highest distortion |

**Uncompressed frame-size formula (upper bound before optional LZ4):**

`bytes = 26 + sum(leb128_len(gap_j)) + value_bytes(mode, k)`

Because LZ4 is only enabled when `lz4.len() < raw_payload.len()`, the encoded packet is never larger than `26 + raw_payload.len()`. On decode, `graphlink_decompress` checks the `GLK2` magic, verifies the 8-byte BLAKE3 tag, caps declared LZ4 output at `MAX_VECTOR_DIMS * 12` bytes (decompression-bomb guard), and reconstructs `baseline + delta`.

---

## 5. Zenoh-Style Key Expressions

The built-in WAL-backed mesh (`/api/v1/mesh/publish`, `/api/v1/mesh/events`) uses [Zenoh](https://zenoh.io/docs/getting-started/installation/)-style slash-separated key expressions:

| Pattern | Matches | Does Not Match |
|---|---|---|
| `octopai/fabric/status` | Exact topic only | `octopai/fabric/status/v2` |
| `octopai/arms/*/health` | `octopai/arms/arm-coral/health` | `octopai/arms/a/b/health` |
| `octopai/**` | `octopai/bft`, `octopai/arms/arm-nori/tick` | `other/topic` |

Events are persisted to SQLite WAL and pushed immediately to connected `GET /api/v1/events` SSE subscribers.

---

## 6. 16 kHz PCM WebSocket Voice-Loop Framing

`GET /api/v1/voice/ws` upgrades an authenticated `viewer+` request (session cookie or `Authorization: Bearer oct_...`) to a full-duplex WebSocket supporting two client frame types:

1. **Binary audio frame:** Raw **16 kHz, 16-bit signed little-endian, mono PCM** (`32,000 bytes/sec`, so a `20 ms` chunk is `320` samples = `640` bytes). The server computes and streams back real **RMS energy**, **frame duration (ms)**, and **zero-crossing rate (ZCR) VAD** activity.
2. **JSON turn frame:** `{ "type": "turn", "transcript": "...", "stt_ms": 120, "tts_ms": 95 }` (where `stt_ms` and `tts_ms` are optional, supplied by your external STT/TTS engines). The server routes the turn, measures actual routing/reasoning time, and compares against the Blueprint **300 ms design budget**:

```mermaid
flowchart LR
  STT["1. Ingestion & STT: 150 ms (50.0%)"] --> RSN["2. Intent & Reasoning: 50 ms (16.7%)"]
  RSN --> TTS["3. Generation & TTS: 100 ms (33.3%)"]
  TTS --> TOT["Total Design Budget: 300 ms"]
```

> **Note:** `octopai-node` `v1.1.1` does not bundle a neural STT or TTS model. Pair `/api/v1/voice/ws` with an external STT/TTS service (or browser Web Speech) for spoken audio; native Kyutai/Kokoro/Pulse/Lightning adapters and WebRTC are `PLANNED` for `v1.2.x`.

<details>
<summary><strong>Deep Dive: Local 256-d Context-Delta Encoder</strong></summary>

`POST /api/v1/codec/graphlink/context-delta` embeds `previous_text` and `current_text` using `octopai-codec`'s deterministic `EMBED_DIMS = 256` local encoder (`embed_text_local`), runs `graphlink_compress` on the pair, and computes a segment-level diff (`added_segments`, `removed_count`, `unchanged_count`, `text_raw_bytes`, `text_delta_bytes`, `text_saved_pct`, and `semantic_drift`). Because it is deterministic and local, it runs offline with zero external API charges; live external embedding and Qdrant collection sync are planned for a later release.

</details>

---

## 7. Radio Link Frames

Used by `octopai-link` between enrolled devices. Numbers are big-endian. See [RADIO_LINKS.md](RADIO_LINKS.md) for use and limits.

### Frame (at most 4,096 bytes)

| Offset | Size | Field | Notes |
|---|---|---|---|
| 0 | 1 | version | `1` |
| 1 | 1 | kind | `1` hello, `2` reply, `3` message, `4` urgent message |
| 2 | 1 | hops | How often it may still be forwarded, at most 4. Not authenticated |
| 3 | 8 | source | Device ID: first 8 bytes of the BLAKE3 hash of its X25519 public key |
| 11 | 8 | destination | Device ID |
| 19 | 4 | session | Picked at random by the device that starts the handshake |
| 23 | 8 | counter | Messages sent on this session. `0` in handshakes |
| 31 | | body | Encrypted, with a 16-byte tag at the end |

All header bytes except `hops` are authenticated: as associated data (with `hops` set to 0) for messages, and as part of the Noise prologue for the hello. A reply has to match the hello.

### Handshake: `Noise_KK_25519_ChaChaPoly_BLAKE2s`

The prologue is `octopai-link/1`, a zero byte, and the hello's header with `hops` set to 0.

| Step | Bytes | Payload |
|---|---|---|
| Hello | 91 | Run ID (8, random at each start), hello number (4) |
| Reply | 87 | Run ID of the responder (8) |
| Proof | 47 | An empty message on the new session. The responder does not use the session before something has arrived on it |

While a session works, the hello and reply that renew it travel inside it, as messages of type `6`. They go in the open only for a first contact, after a silence, or when renewal inside the session has had no answer for half the time a handshake may take (15 seconds on fast links).

### Messages (after decryption)

| First byte | Content |
|---|---|
| none | Proof of the sender |
| `1` / `2` | Probe / its answer: number (4) |
| `3` | Best effort: message number (8), payload |
| `4` | Reliable: message number (8), payload |
| `5` | Acknowledgement: message number (8) |
| `6` | A hello or reply frame for the session that will replace this one |

`0x80` is added to the first byte when the message may have come through relays, so that the answer may go back the same way.

### Packets

| Size | Field |
|---|---|
| 2 | Sender tag, random for each link and start |
| 2 | Frame number |
| 1 | Index of this part |
| 1 | Number of parts, 1 to 255 |
| | Part of the frame |

On a byte stream, each packet is sent as `0x00`, then the COBS coding of length (2), packet and CRC-32 (4), then `0x00`.

### Certificate

JSON with `name`, `role`, `device` (public key in hex), `expires` (Unix seconds) and a hybrid `signature`. The signature covers `octopai-link certificate v1`, a zero byte, the name and the role (each after its length in 8 bytes), the public key (32) and the expiry (8).
