//! OctopAI Cognitive Fabric core:
//! - Canonical 8-arm actor definitions (Coral, Nori, Vega, Kuro, Saffron, Pearl, Tide, Ember)
//! - `O(N+M)` multi-objective cognitive router with capability inference & circuit awareness
//! - Honest, deterministic local cognitive kernels + optional SSRF-guarded LLM provider adapters
//! - Zenoh-compatible hierarchical key-expression matcher (`*` and `**`, DP, zero backtracking)
//! - MCP `2026-07-28` catalog and A2A `1.0` Agent Card builders
//! - 16 kHz 16-bit mono PCM frame analyzer and 300 ms conversational latency budgeter

#![forbid(unsafe_code)]

use octopai_bft::FaultMode;
use octopai_codec::estimate_tokens;
use octopai_crypto::blake3_hex;
use octopai_memory::MemorySearchHit;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;
use thiserror::Error;
use url::Url;

pub const MCP_PROTOCOL_VERSION: &str = "2026-07-28";
pub const A2A_PROTOCOL_VERSION: &str = "1.0";
pub const OCTOPAI_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const OCTOPAI_AUTHOR: &str = "Ash Mozano, Lars Mæhlum";

#[derive(Debug, Error)]
pub enum FabricError {
    #[error("blocked upstream URL: {0}")]
    BlockedUrl(String),
    #[error("upstream provider error: {0}")]
    Upstream(String),
    #[error("invalid key expression: {0}")]
    InvalidKeyExpr(String),
    /// The provider answered, and may bill for it, but sent no text. Usage is kept so the call can
    /// still be accounted for.
    #[error("upstream provider error: {message}")]
    NoText {
        message: String,
        usage: TokenUsage,
        reported_model: Option<String>,
    },
}

impl FabricError {
    /// Usage and model reported with a reply that could not be used, if there was such a reply.
    pub fn billed(&self) -> (TokenUsage, Option<String>) {
        match self {
            Self::NoText {
                usage,
                reported_model,
                ..
            } => (usage.clone(), reported_model.clone()),
            _ => (TokenUsage::default(), None),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CanonicalArmSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub emoji: &'static str,
    pub role: &'static str,
    pub specialty: &'static str,
    pub accent: &'static str,
    pub tier: &'static str,
    pub capabilities: &'static [&'static str],
    pub base_cost_ukex: i64,
}

pub const CANONICAL_ARMS: &[CanonicalArmSpec] = &[
    CanonicalArmSpec {
        id: "arm-coral",
        name: "Coral",
        emoji: "🧠",
        role: "reason",
        specialty: "Reasoning & Planning",
        accent: "#F06449",
        tier: "core",
        capabilities: &["reason", "plan", "summarize", "analyze"],
        base_cost_ukex: 1200,
    },
    CanonicalArmSpec {
        id: "arm-nori",
        name: "Nori",
        emoji: "🌿",
        role: "memory",
        specialty: "Memory & Recall",
        accent: "#10B981",
        tier: "edge",
        capabilities: &["memory", "recall", "rag", "index"],
        base_cost_ukex: 600,
    },
    CanonicalArmSpec {
        id: "arm-vega",
        name: "Vega",
        emoji: "🧭",
        role: "route",
        specialty: "Signal & Topology",
        accent: "#06B6D4",
        tier: "edge",
        capabilities: &["route", "probe", "classify", "telemetry"],
        base_cost_ukex: 400,
    },
    CanonicalArmSpec {
        id: "arm-kuro",
        name: "Kuro",
        emoji: "🛡️",
        role: "guard",
        specialty: "Consensus & Trust",
        accent: "#6366F1",
        tier: "enclave",
        capabilities: &["verify", "bft", "audit", "policy"],
        base_cost_ukex: 900,
    },
    CanonicalArmSpec {
        id: "arm-saffron",
        name: "Saffron",
        emoji: "⚖️",
        role: "ledger",
        specialty: "Clearing & Pricing",
        accent: "#F59E0B",
        tier: "core",
        capabilities: &["settle", "price", "ledger", "mandate"],
        base_cost_ukex: 500,
    },
    CanonicalArmSpec {
        id: "arm-pearl",
        name: "Pearl",
        emoji: "🫧",
        role: "codec",
        specialty: "Graphlink & TOON",
        accent: "#A855F7",
        tier: "edge",
        capabilities: &["compress", "toon", "graphlink", "delta"],
        base_cost_ukex: 350,
    },
    CanonicalArmSpec {
        id: "arm-tide",
        name: "Tide",
        emoji: "🌊",
        role: "tools",
        specialty: "MCP & A2A Bridge",
        accent: "#0EA5E9",
        tier: "cloud",
        capabilities: &["mcp", "a2a", "tools", "federate"],
        base_cost_ukex: 700,
    },
    CanonicalArmSpec {
        id: "arm-ember",
        name: "Ember",
        emoji: "🔥",
        role: "sandbox",
        specialty: "Wasm Edge Compute",
        accent: "#F43F5E",
        tier: "enclave",
        capabilities: &["wasm", "compute", "sandbox", "transform"],
        base_cost_ukex: 800,
    },
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArmSummary {
    pub id: String,
    pub name: String,
    pub emoji: String,
    pub role: String,
    pub specialty: String,
    pub accent: String,
    pub tier: String,
    pub did: String,
    pub public_key_hex: String,
    pub capabilities: Vec<String>,
    pub status: String, // "healthy" | "busy" | "degraded" | "quarantined"
    pub trust_score: f64,
    pub base_cost_ukex: i64,
    pub stake_ukex: i64,
    pub wallet_id: String,
    pub balance_ukex: i64,
    pub tasks_completed: i64,
    pub tasks_failed: i64,
    pub avg_latency_ms: Option<f64>,
    pub last_active_at: Option<String>,
    pub circuit_state: String, // "closed" | "open" | "half_open"
    pub fault_mode: FaultMode,
    pub endpoint_url: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum RoutingStrategy {
    #[default]
    Balanced,
    LowestLatency,
    LowestCost,
    HighestTrust,
    PrivacyFirst,
}

impl RoutingStrategy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Balanced => "balanced",
            Self::LowestLatency => "lowest_latency",
            Self::LowestCost => "lowest_cost",
            Self::HighestTrust => "highest_trust",
            Self::PrivacyFirst => "privacy_first",
        }
    }

    /// `(capability, trust, latency, cost, locality)` weights summing to `1.0`.
    pub fn weights(self) -> (f64, f64, f64, f64, f64) {
        match self {
            Self::Balanced => (0.38, 0.24, 0.14, 0.14, 0.10),
            Self::LowestLatency => (0.28, 0.12, 0.42, 0.08, 0.10),
            Self::LowestCost => (0.26, 0.14, 0.08, 0.44, 0.08),
            Self::HighestTrust => (0.26, 0.48, 0.08, 0.06, 0.12),
            Self::PrivacyFirst => (0.26, 0.22, 0.08, 0.06, 0.38),
        }
    }
}

/// Infer the best matching capability keyword from a task prompt using whole-word token boundaries.
pub fn infer_capability(prompt: &str) -> String {
    let p = prompt.to_lowercase();
    let tokens: Vec<&str> = p
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let has_agent_card = tokens.windows(2).any(|w| w[0] == "agent" && w[1] == "card");

    let rules: &[(&str, &[&str], &[&str])] = &[
        (
            "wasm",
            &[
                "wasm",
                "webassembly",
                "sandbox",
                "sandboxed",
                "bytecode",
                "fuel",
                "compute",
                "fibonacci",
            ],
            &[],
        ),
        (
            "compress",
            &[
                "toon",
                "graphlink",
                "delta",
                "deltas",
                "prune",
                "pruning",
                "bandwidth",
            ],
            &["compress", "quantiz"],
        ),
        (
            "bft",
            &[
                "bft",
                "byzantine",
                "consensus",
                "quorum",
                "slash",
                "slashing",
                "verify",
                "audit",
                "security",
            ],
            &["equivocat"],
        ),
        (
            "ledger",
            &[
                "ledger",
                "kex",
                "payment",
                "payments",
                "x402",
                "ap2",
                "mandate",
                "mandates",
                "price",
                "pricing",
                "escrow",
                "settle",
                "settlement",
                "wallet",
                "wallets",
            ],
            &["royalt"],
        ),
        (
            "memory",
            &[
                "memory", "memories", "recall", "remember", "rag", "vector", "vectors", "archival",
                "paging", "qdrant",
            ],
            &[],
        ),
        (
            "mcp",
            &[
                "mcp",
                "a2a",
                "tool",
                "tools",
                "connector",
                "connectors",
                "peer",
                "peers",
                "api",
                "apis",
            ],
            &["federat"],
        ),
        (
            "route",
            &[
                "route", "routing", "topology", "latency", "probe", "mesh", "zenoh", "signal",
            ],
            &[],
        ),
    ];
    for (cap, exact, prefixes) in rules {
        let matched = (*cap == "mcp" && has_agent_card)
            || tokens
                .iter()
                .any(|t| exact.contains(t) || prefixes.iter().any(|pfx| t.starts_with(pfx)));
        if matched {
            return (*cap).to_string();
        }
    }
    "reason".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateScore {
    pub arm_id: String,
    pub arm_name: String,
    pub total_score: f64,
    pub trust_component: f64,
    pub latency_component: f64,
    pub cost_component: f64,
    pub capability_component: f64,
    pub locality_component: f64,
    pub eligible: bool,
    pub exclusion_reason: Option<String>,
}

fn round4(x: f64) -> f64 {
    (x * 10_000.0).round() / 10_000.0
}

/// Score every arm in `O(N)` for a given capability, strategy, and optional budget ceiling.
pub fn score_arms(
    arms: &[ArmSummary],
    capability: &str,
    strategy: RoutingStrategy,
    max_budget_ukex: Option<i64>,
) -> Vec<CandidateScore> {
    let (w_cap, w_trust, w_lat, w_cost, w_loc) = strategy.weights();
    let max_cost = arms
        .iter()
        .map(|a| a.base_cost_ukex)
        .max()
        .unwrap_or(1)
        .max(1) as f64;
    let cap_lc = capability.trim().to_lowercase();

    let mut out: Vec<CandidateScore> = arms
        .iter()
        .map(|arm| {
            let mut exclusion = None;
            if arm.status == "quarantined" {
                exclusion = Some("Arm is quarantined after a consensus fault".to_string());
            } else if arm.circuit_state == "open" {
                exclusion = Some("Circuit breaker is open".to_string());
            } else if let Some(max_b) = max_budget_ukex {
                if arm.base_cost_ukex > max_b {
                    exclusion = Some(format!(
                        "Base cost ({} ukex) exceeds max budget ({max_b} ukex)",
                        arm.base_cost_ukex
                    ));
                }
            }

            let cap_raw = if arm.role.eq_ignore_ascii_case(&cap_lc)
                || arm
                    .capabilities
                    .iter()
                    .any(|c| c.eq_ignore_ascii_case(&cap_lc))
            {
                1.0
            } else if arm.role == "reason" {
                0.45
            } else {
                0.20
            };
            let trust_raw = if arm.trust_score.is_finite() {
                arm.trust_score.clamp(0.0, 1.0)
            } else {
                0.0
            };
            // If no finite measured latency yet, treat neutral-fast by tier (edge=0.85, core=0.75, enclave=0.70, cloud=0.55)
            let lat_raw = match arm.avg_latency_ms.filter(|ms| ms.is_finite()) {
                Some(ms) => (1.0 / (1.0 + (ms.max(0.0) / 50.0))).clamp(0.05, 1.0),
                None => match arm.tier.as_str() {
                    "edge" => 0.85,
                    "core" => 0.75,
                    "enclave" => 0.70,
                    _ => 0.55,
                },
            };
            let cost_raw = (1.0 - (arm.base_cost_ukex as f64 / (max_cost * 1.15))).clamp(0.05, 1.0);
            let loc_raw = match arm.tier.as_str() {
                "enclave" => 1.0,
                "edge" => 0.88,
                "core" => 0.72,
                _ => 0.35,
            };

            let capability_component = round4(w_cap * cap_raw);
            let trust_component = round4(w_trust * trust_raw);
            let latency_component = round4(w_lat * lat_raw);
            let cost_component = round4(w_cost * cost_raw);
            let locality_component = round4(w_loc * loc_raw);
            let total = if exclusion.is_some() {
                0.0
            } else {
                let mut raw_total = capability_component
                    + trust_component
                    + latency_component
                    + cost_component
                    + locality_component;
                if arm.status == "degraded" {
                    raw_total *= 0.65;
                } else if arm.status == "busy" {
                    raw_total *= 0.85;
                }
                if arm.circuit_state == "half_open" {
                    raw_total *= 0.75;
                }
                if arm.fault_mode != FaultMode::None {
                    raw_total *= 0.50;
                }
                round4(raw_total.clamp(0.0, 1.0))
            };

            CandidateScore {
                arm_id: arm.id.clone(),
                arm_name: arm.name.clone(),
                total_score: total,
                trust_component,
                latency_component,
                cost_component,
                capability_component,
                locality_component,
                eligible: exclusion.is_none(),
                exclusion_reason: exclusion,
            }
        })
        .collect();

    out.sort_by(|a, b| {
        b.eligible
            .cmp(&a.eligible)
            .then_with(|| b.total_score.total_cmp(&a.total_score))
            .then_with(|| a.arm_id.cmp(&b.arm_id))
    });
    out
}

/// Deterministic, honest local cognitive kernel used when no external LLM provider is selected.
/// Performs real lexical analysis, key-term extraction, memory grounding, and structured TOON output.
pub fn execute_local_kernel(
    arm: &ArmSummary,
    prompt: &str,
    capability: &str,
    strategy: RoutingStrategy,
    recalled: &[MemorySearchHit],
    context_json: Option<&Value>,
) -> (String, String, String) {
    let words: Vec<&str> = prompt.split_whitespace().collect();
    let est_tokens = estimate_tokens(prompt);
    let mut freq: BTreeMap<String, usize> = BTreeMap::new();
    const STOP: &[&str] = &[
        "the", "and", "for", "with", "that", "this", "from", "into", "about", "how", "what",
        "when", "where", "why", "are", "was", "were", "will", "can", "you", "your", "our", "have",
        "has", "had", "not", "but", "all", "any", "use", "using", "against", "between",
    ];
    for raw in prompt.split(|c: char| !c.is_alphanumeric() && c != '-') {
        let w = raw.trim_matches('-').to_lowercase();
        if w.len() >= 3 && !STOP.contains(&w.as_str()) {
            *freq.entry(w).or_insert(0) += 1;
        }
    }
    let mut terms: Vec<(String, usize)> = freq.into_iter().collect();
    terms.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let top_terms: Vec<String> = terms.into_iter().take(6).map(|(t, _)| t).collect();

    let sentences: Vec<&str> = prompt
        .split(['.', '!', '?', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    let mem_lines: Vec<String> = recalled
        .iter()
        .filter(|h| h.score >= 0.15)
        .take(3)
        .map(|h| {
            format!(
                "• [{}] {} (score {:.2})",
                h.item.tier.as_str(),
                h.item.title,
                h.score
            )
        })
        .collect();

    let ctx_summary = match context_json {
        Some(v) => {
            let raw = serde_json::to_string(v).unwrap_or_default();
            let toon = octopai_codec::try_encode_toon(v).unwrap_or_else(|_| raw.clone());
            format!(
                "Attached context: {} JSON bytes -> {} TOON bytes.",
                raw.len(),
                toon.len()
            )
        }
        None => "Attached context: none.".to_string(),
    };

    let digest = &blake3_hex(prompt.as_bytes())[..16];
    let action_note = match arm.role.as_str() {
        "reason" => "Decomposed request into structured objectives and ranked key concepts for downstream execution.",
        "memory" => "Indexed query vector (256-d + 1-bit binary code) and cross-checked stored workspace memory tiers.",
        "route" => "Evaluated arm topology, trust, latency, cost, and locality weights under the chosen strategy.",
        "guard" => "Checked request digest and prepared signed integrity envelope for BFT quorum verification.",
        "ledger" => "Verified micro-KEX budget envelope and prepared double-entry escrow settlement record.",
        "codec" => "Normalized structured output into lossless TOON format and computed compact digest framing.",
        "tools" => "Mapped request against local MCP 2026-07-28 tools and A2A 1.0 task envelope conventions.",
        "sandbox" => "Validated deterministic execution profile suitable for fuel-metered WebAssembly isolation.",
        _ => "Processed request with the assigned arm's local deterministic kernel.",
    };

    let mut text = format!(
        "{} {} ({}) handled capability `{}` via `{}` strategy [local deterministic kernel — no external LLM configured/selected].\n\n\
         Action: {}\n\
         Input profile: {} words, ~{} tokens, {} clause(s), digest blake3:{}.\n\
         Key terms: {}.\n\
         {}",
        arm.emoji,
        arm.name,
        arm.specialty,
        capability,
        strategy.as_str(),
        action_note,
        words.len(),
        est_tokens,
        sentences.len().max(1),
        digest,
        if top_terms.is_empty() {
            "none extracted".to_string()
        } else {
            top_terms.join(", ")
        },
        ctx_summary
    );

    if !mem_lines.is_empty() {
        text.push_str("\n\nGrounded memories recalled:\n");
        text.push_str(&mem_lines.join("\n"));
    } else {
        text.push_str("\nGrounded memories: none matched above threshold.");
    }
    text.push_str("\n\nTip: Connect Ollama, llama.cpp, BitNet.cpp, mistral.rs, OpenAI, Anthropic, or Gemini in Settings to run full neural generation through this same routed, BFT-verified, and settled pipeline.");

    let structured = json!({
        "arm": arm.id,
        "engine": format!("local-kernel:{}", arm.id),
        "capability": capability,
        "strategy": strategy.as_str(),
        "words": words.len(),
        "est_tokens": est_tokens,
        "clauses": sentences.len().max(1),
        "digest": format!("blake3:{digest}"),
        "key_terms": top_terms,
        "memories_matched": mem_lines.len(),
    });
    let toon =
        octopai_codec::try_encode_toon(&structured).unwrap_or_else(|_| structured.to_string());
    (format!("local-kernel:{}", arm.id), text, toon)
}

/// Validate an outbound URL to prevent SSRF (blocks non-HTTP(S), credentials, cloud metadata,
/// link-local, multicast, and private/loopback addresses unless `allow_private` is true).
pub fn validate_upstream_url(raw: &str, allow_private: bool) -> Result<Url, FabricError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err(FabricError::BlockedUrl("URL length out of bounds".into()));
    }
    let url =
        Url::parse(trimmed).map_err(|e| FabricError::BlockedUrl(format!("invalid URL: {e}")))?;
    match url.scheme() {
        "https" => {}
        "http" if allow_private => {}
        "http" => {
            return Err(FabricError::BlockedUrl(
                "HTTPS is required for external upstreams".into(),
            ));
        }
        other => {
            return Err(FabricError::BlockedUrl(format!(
                "scheme '{other}' is not permitted"
            )));
        }
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(FabricError::BlockedUrl(
            "embedded credentials in URL are forbidden".into(),
        ));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(FabricError::BlockedUrl(
            "upstream base URLs must not contain query parameters or fragments".into(),
        ));
    }
    let host = url
        .host_str()
        .ok_or_else(|| FabricError::BlockedUrl("missing host".into()))?
        .to_lowercase();
    let host_norm = host.trim_end_matches('.');
    if host_norm.is_empty() {
        return Err(FabricError::BlockedUrl("missing host".into()));
    }
    const BLOCKED_HOSTS: &[&str] = &[
        "metadata.google.internal",
        "metadata.goog",
        "metadata.azure.com",
        "169.254.169.254",
        "100.100.100.200",
    ];
    if BLOCKED_HOSTS.contains(&host_norm) || host_norm.ends_with(".internal") {
        return Err(FabricError::BlockedUrl(
            "cloud metadata and internal hosts are blocked".into(),
        ));
    }
    if let Ok(ip) = host_norm.trim_matches(['[', ']']).parse::<IpAddr>() {
        check_ip_allowed(ip, allow_private)?;
        if url.scheme() == "http" && !is_ip_private_or_loopback(ip) {
            return Err(FabricError::BlockedUrl(
                "cleartext HTTP is only permitted for private or loopback IP addresses".into(),
            ));
        }
    } else if !allow_private
        && (host_norm == "localhost"
            || host_norm.ends_with(".localhost")
            || host_norm.ends_with(".local"))
    {
        return Err(FabricError::BlockedUrl(
            "loopback/local hostnames require allow_private_upstreams=true".into(),
        ));
    }
    Ok(url)
}

/// True when `ip` is a loopback, RFC 1918 / CGNAT private IPv4, or unique-local IPv6 address
/// (excluding cloud metadata addresses `100.100.100.200` and `fd00:ec2::254`).
pub fn is_ip_private_or_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let oct = v4.octets();
            if oct == [100, 100, 100, 200] {
                return false;
            }
            v4.is_loopback() || v4.is_private() || (oct[0] == 100 && (64..=127).contains(&oct[1]))
        }
        IpAddr::V6(v6) => {
            let segs = v6.segments();
            if segs == [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254] {
                return false;
            }
            if !v6.is_loopback() && !v6.is_unspecified() {
                if let Some(v4) = v6.to_ipv4_mapped() {
                    return is_ip_private_or_loopback(IpAddr::V4(v4));
                }
            }
            v6.is_loopback() || (segs[0] & 0xfe00) == 0xfc00
        }
    }
}

/// Stream a `reqwest::Response` body up to `max_bytes`, aborting if the body exceeds the cap.
pub async fn read_response_bounded(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    if let Some(cl) = resp.content_length() {
        if cl > max_bytes as u64 {
            return Err(format!(
                "response Content-Length ({cl} bytes) exceeds limit of {max_bytes} bytes"
            ));
        }
    }
    let init_cap = resp
        .content_length()
        .map(|n| (n as usize).min(max_bytes).min(64 * 1024))
        .unwrap_or(0);
    let mut buf = Vec::with_capacity(init_cap);
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("failed reading response body: {e}"))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("response body exceeds limit of {max_bytes} bytes"));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

/// Resolve DNS for an already-validated URL and return both the URL and all verified socket addresses.
pub async fn resolve_and_check_addrs(
    raw: &str,
    allow_private: bool,
) -> Result<(Url, Vec<SocketAddr>), FabricError> {
    let url = validate_upstream_url(raw, allow_private)?;
    let host = url
        .host_str()
        .unwrap_or_default()
        .trim_matches(['[', ']'])
        .to_string();
    let port = url.port_or_known_default().unwrap_or(443);
    if let Ok(ip) = host.parse::<IpAddr>() {
        check_ip_allowed(ip, allow_private)?;
        if url.scheme() == "http" && !is_ip_private_or_loopback(ip) {
            return Err(FabricError::BlockedUrl(
                "cleartext HTTP is only permitted for private or loopback IP addresses".into(),
            ));
        }
        return Ok((url, vec![SocketAddr::new(ip, port)]));
    }
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), port))
        .await
        .map_err(|e| FabricError::BlockedUrl(format!("DNS lookup failed: {e}")))?
        .collect();
    if addrs.is_empty() {
        return Err(FabricError::BlockedUrl(
            "host resolved to no addresses".into(),
        ));
    }
    for addr in &addrs {
        check_ip_allowed(addr.ip(), allow_private)?;
    }
    if url.scheme() == "http"
        && addrs
            .iter()
            .any(|addr| !is_ip_private_or_loopback(addr.ip()))
    {
        return Err(FabricError::BlockedUrl(
            "cleartext HTTP is only permitted for private or loopback IP addresses".into(),
        ));
    }
    Ok((url, addrs))
}

/// Resolve DNS for an already-validated URL and verify every resolved IP passes SSRF checks.
pub async fn resolve_and_check_url(raw: &str, allow_private: bool) -> Result<Url, FabricError> {
    let (url, _) = resolve_and_check_addrs(raw, allow_private).await?;
    Ok(url)
}

/// Resolve DNS, verify every resolved IP passes SSRF checks, and build a pinned `reqwest::Client`
/// bound to those exact IP addresses (eliminating DNS-rebinding TOCTOU) with redirects and proxies disabled.
pub async fn resolve_and_pin_client(
    raw: &str,
    allow_private: bool,
    timeout: Duration,
) -> Result<(Url, reqwest::Client), FabricError> {
    let (url, addrs) = resolve_and_check_addrs(raw, allow_private).await?;
    if url.scheme() == "http"
        && addrs
            .iter()
            .any(|addr| !is_ip_private_or_loopback(addr.ip()))
    {
        return Err(FabricError::BlockedUrl(
            "cleartext HTTP is only permitted for private or loopback IP addresses".into(),
        ));
    }
    let host = url
        .host_str()
        .unwrap_or_default()
        .trim_matches(['[', ']'])
        .to_string();
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(format!("OctopAI/{OCTOPAI_VERSION}"));
    if host.parse::<IpAddr>().is_err() {
        builder = builder.resolve_to_addrs(&host, &addrs);
    }
    let client = builder
        .build()
        .map_err(|e| FabricError::Upstream(format!("failed to build HTTP client: {e}")))?;
    Ok((url, client))
}

/// Validate a model identifier interpolated into an upstream URL path (prevents path/query injection).
pub fn validate_model_id(model: &str) -> Result<&str, FabricError> {
    let m = model.trim();
    if m.is_empty()
        || m.len() > 128
        || m.contains("..")
        || !m
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(FabricError::Upstream(
            "model identifier must be 1..=128 ASCII letters, digits, '.', '_', or '-' (no '..')"
                .into(),
        ));
    }
    Ok(m)
}

pub fn check_ip_allowed(ip: IpAddr, allow_private: bool) -> Result<(), FabricError> {
    match ip {
        IpAddr::V4(v4) => {
            let oct = v4.octets();
            // Always block cloud metadata (169.254/16 via is_link_local, 100.100.100.200),
            // 0.0.0.0/8, 192.0.0.0/24 (IETF protocol assignments), 192.88.99.0/24 (6to4 relay anycast),
            // multicast, broadcast, unspecified, documentation, benchmarking, reserved.
            if oct[0] == 0
                || oct == [100, 100, 100, 200]
                || (oct[0] == 192 && oct[1] == 0 && oct[2] == 0)
                || (oct[0] == 192 && oct[1] == 88 && oct[2] == 99)
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || v4.is_documentation()
                || (oct[0] == 198 && (oct[1] == 18 || oct[1] == 19))
                || oct[0] >= 240
            {
                return Err(FabricError::BlockedUrl(
                    "link-local, cloud metadata, multicast, documentation, reserved, or unspecified IPv4 is blocked"
                        .into(),
                ));
            }
            // Block CGNAT 100.64.0.0/10 unless private explicitly enabled; always block 169.254/16
            if !allow_private
                && (v4.is_private()
                    || v4.is_loopback()
                    || (oct[0] == 100 && (64..=127).contains(&oct[1])))
            {
                return Err(FabricError::BlockedUrl(
                    "private/loopback IPv4 is blocked (enable allow_private_upstreams for local engines)".into(),
                ));
            }
        }
        IpAddr::V6(v6) => {
            let segs = v6.segments();
            // Block SIIT IPv4-translated prefix ::ffff:0:0:0/96 unconditionally.
            if segs[0] == 0
                && segs[1] == 0
                && segs[2] == 0
                && segs[3] == 0
                && segs[4] == 0xffff
                && segs[5] == 0
            {
                return Err(FabricError::BlockedUrl(
                    "SIIT IPv4-translated IPv6 address is blocked".into(),
                ));
            }
            // Check IPv4-mapped (::ffff:a.b.c.d) and deprecated IPv4-compatible (::a.b.c.d) first.
            // Note: `::1` (loopback) and `::` (unspecified) are handled explicitly below.
            if !v6.is_loopback() && !v6.is_unspecified() {
                if let Some(v4) = v6.to_ipv4_mapped().or_else(|| v6.to_ipv4()) {
                    return check_ip_allowed(IpAddr::V4(v4), allow_private);
                }
            }
            // Always block AWS IPv6 IMDS (fd00:ec2::254) even when allow_private=true
            if segs == [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254] {
                return Err(FabricError::BlockedUrl(
                    "cloud metadata IPv6 address is blocked".into(),
                ));
            }
            // Local-use NAT64 prefix 64:ff9b:1::/48 (RFC 8215)
            if segs[0] == 0x0064 && segs[1] == 0xff9b && segs[2] == 0x0001 {
                return Err(FabricError::BlockedUrl(
                    "local-use NAT64 IPv6 address is blocked".into(),
                ));
            }
            // NAT64 well-known prefix 64:ff9b::/96 embeds IPv4 in the final 32 bits
            if segs[0] == 0x0064
                && segs[1] == 0xff9b
                && segs[2] == 0
                && segs[3] == 0
                && segs[4] == 0
                && segs[5] == 0
            {
                let embedded = Ipv4Addr::new(
                    (segs[6] >> 8) as u8,
                    (segs[6] & 0xff) as u8,
                    (segs[7] >> 8) as u8,
                    (segs[7] & 0xff) as u8,
                );
                return check_ip_allowed(IpAddr::V4(embedded), allow_private);
            }
            // 6to4 prefix 2002::/16 embeds IPv4 in segs[1..=2]
            if segs[0] == 0x2002 {
                let embedded = Ipv4Addr::new(
                    (segs[1] >> 8) as u8,
                    (segs[1] & 0xff) as u8,
                    (segs[2] >> 8) as u8,
                    (segs[2] & 0xff) as u8,
                );
                return check_ip_allowed(IpAddr::V4(embedded), allow_private);
            }
            // Teredo prefix 2001:0000::/32 embeds server IPv4 in segs[2..=3] and XOR-obfuscated client IPv4 in segs[6..=7]
            if segs[0] == 0x2001 && segs[1] == 0x0000 {
                let server_v4 = Ipv4Addr::new(
                    (segs[2] >> 8) as u8,
                    (segs[2] & 0xff) as u8,
                    (segs[3] >> 8) as u8,
                    (segs[3] & 0xff) as u8,
                );
                let c6 = !segs[6];
                let c7 = !segs[7];
                let client_v4 = Ipv4Addr::new(
                    (c6 >> 8) as u8,
                    (c6 & 0xff) as u8,
                    (c7 >> 8) as u8,
                    (c7 & 0xff) as u8,
                );
                check_ip_allowed(IpAddr::V4(server_v4), allow_private)?;
                return check_ip_allowed(IpAddr::V4(client_v4), allow_private);
            }
            // Block multicast, unspecified, documentation (2001:db8::/32), discard (100::/64),
            // benchmarking (2001:2::/48), ORCHID (2001:10::/28 & 2001:20::/28), and deprecated site-local (fec0::/10).
            if v6.is_multicast()
                || v6.is_unspecified()
                || (segs[0] == 0x2001 && segs[1] == 0x0db8)
                || (segs[0] == 0x0100 && segs[1] == 0 && segs[2] == 0 && segs[3] == 0)
                || (segs[0] == 0x2001 && segs[1] == 0x0002 && segs[2] == 0)
                || (segs[0] == 0x2001 && (segs[1] & 0xfff0) == 0x0010)
                || (segs[0] == 0x2001 && (segs[1] & 0xfff0) == 0x0020)
                || (segs[0] & 0xffc0) == 0xfec0
            {
                return Err(FabricError::BlockedUrl(
                    "multicast, documentation, discard, benchmarking, ORCHID, site-local, or unspecified IPv6 is blocked"
                        .into(),
                ));
            }
            if (segs[0] & 0xffc0) == 0xfe80 {
                return Err(FabricError::BlockedUrl("link-local IPv6 is blocked".into()));
            }
            if !allow_private && (v6.is_loopback() || (segs[0] & 0xfe00) == 0xfc00) {
                return Err(FabricError::BlockedUrl(
                    "private/loopback IPv6 is blocked".into(),
                ));
            }
        }
    }
    Ok(())
}

/// Token usage reported by an upstream provider. Fields are `None` when the provider did not
/// report them; OctopAI never estimates or invents usage numbers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
}

/// Parameters for a single upstream model call.
#[derive(Debug, Clone)]
pub struct LlmRequest<'a> {
    pub kind: &'a str,
    pub base_url: &'a str,
    pub model: &'a str,
    pub api_key: Option<&'a str>,
    pub system_prompt: &'a str,
    pub user_prompt: &'a str,
    pub max_output_tokens: u32,
    pub timeout: Duration,
    pub allow_private: bool,
}

/// Text plus whatever usage metadata the provider returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmResponse {
    pub text: String,
    pub usage: TokenUsage,
    /// Model name echoed back by the provider, if any (may differ from the requested alias).
    pub reported_model: Option<String>,
    /// Why the model stopped, in the provider's own words (`stop`, `length`, `end_turn`, ...).
    pub stop_reason: Option<String>,
}

impl LlmResponse {
    /// True when the provider says the answer stopped at a length limit instead of ending.
    pub fn is_cut_off(&self) -> bool {
        self.stop_reason
            .as_deref()
            .is_some_and(|r| CUT_OFF_REASONS.iter().any(|c| c.eq_ignore_ascii_case(r)))
    }
}

/// OpenAI-compatible, Anthropic, and Gemini names for "stopped at a length limit". `MAX_TOKENS`
/// (Gemini) differs from Anthropic's name only in case.
const CUT_OFF_REASONS: &[&str] = &["length", "max_tokens", "model_context_window_exceeded"];

fn extract_stop_reason(kind: &str, body: &Value) -> Option<String> {
    let v = match kind {
        "openai_compat" => &body["choices"][0]["finish_reason"],
        "anthropic" => &body["stop_reason"],
        _ => &body["candidates"][0]["finishReason"],
    };
    // Stored on the task record, so an odd upstream cannot make it arbitrarily long.
    v.as_str().map(|s| s.chars().take(64).collect())
}

/// Join text parts in order. `None` when there are none.
fn join_text<'a>(parts: impl Iterator<Item = &'a str>) -> Option<String> {
    let parts: Vec<&str> = parts.collect();
    (!parts.is_empty()).then(|| parts.concat())
}

const MAX_REPORTED_TOKENS: i64 = 1_000_000_000;
const MAX_LLM_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

fn usage_field(v: &Value) -> Option<i64> {
    v.as_i64()
        .filter(|n| *n >= 0)
        .map(|n| n.min(MAX_REPORTED_TOKENS))
}

fn provider_endpoint(kind: &str, base_str: &str, safe_model: Option<&str>) -> String {
    match kind {
        "openai_compat" => format!("{base_str}/chat/completions"),
        "anthropic" => {
            let trimmed = base_str.strip_suffix("/v1").unwrap_or(base_str);
            format!("{trimmed}/v1/messages")
        }
        "gemini" => {
            let trimmed = base_str.strip_suffix("/v1beta").unwrap_or(base_str);
            let model = safe_model.unwrap_or_default();
            format!("{trimmed}/v1beta/models/{model}:generateContent")
        }
        _ => base_str.to_string(),
    }
}

fn extract_provider_text(kind: &str, body: &Value) -> Result<String, FabricError> {
    match kind {
        "openai_compat" => body["choices"][0]["message"]["content"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| FabricError::Upstream("missing message content".into())),
        "anthropic" => body["content"]
            .as_array()
            .and_then(|blocks| {
                join_text(blocks.iter().filter_map(|b| {
                    // Thinking and tool blocks are not part of the answer.
                    let ty = b.get("type").and_then(Value::as_str);
                    if ty.is_some() && ty != Some("text") {
                        return None;
                    }
                    b.get("text").and_then(Value::as_str)
                }))
            })
            .ok_or_else(|| FabricError::Upstream("missing content text".into())),
        _ => body["candidates"][0]["content"]["parts"]
            .as_array()
            .and_then(|parts| {
                join_text(parts.iter().filter_map(|p| {
                    if p.get("thought").and_then(Value::as_bool) == Some(true) {
                        return None;
                    }
                    p.get("text").and_then(Value::as_str)
                }))
            })
            .ok_or_else(|| FabricError::Upstream("missing candidate text".into())),
    }
}

/// Extract token usage from a provider response body. Missing fields stay `None`.
pub fn parse_provider_usage(kind: &str, body: &Value) -> TokenUsage {
    match kind {
        "openai_compat" => TokenUsage {
            input_tokens: usage_field(&body["usage"]["prompt_tokens"]),
            output_tokens: usage_field(&body["usage"]["completion_tokens"]),
        },
        "anthropic" => TokenUsage {
            input_tokens: usage_field(&body["usage"]["input_tokens"]),
            output_tokens: usage_field(&body["usage"]["output_tokens"]),
        },
        "gemini" => TokenUsage {
            input_tokens: usage_field(&body["usageMetadata"]["promptTokenCount"]),
            output_tokens: usage_field(&body["usageMetadata"]["candidatesTokenCount"]),
        },
        _ => TokenUsage::default(),
    }
}

/// Call a configured external LLM provider (`openai_compat`, `anthropic`, `gemini`) and return the
/// text together with provider-reported token usage.
pub async fn call_llm(req: &LlmRequest<'_>) -> Result<LlmResponse, FabricError> {
    let max_tokens = req.max_output_tokens.clamp(1, 32_768);
    let (base, client) =
        resolve_and_pin_client(req.base_url, req.allow_private, req.timeout).await?;
    let base_str = base.as_str().trim_end_matches('/');
    let (builder, kind) = match req.kind {
        "openai_compat" => {
            let endpoint = provider_endpoint("openai_compat", base_str, None);
            let mut b = client.post(&endpoint).json(&json!({
                "model": req.model,
                "messages": [
                    {"role": "system", "content": req.system_prompt},
                    {"role": "user", "content": req.user_prompt}
                ],
                "max_tokens": max_tokens
            }));
            if let Some(k) = req.api_key.filter(|s| !s.is_empty()) {
                b = b.bearer_auth(k);
            }
            (b, "openai_compat")
        }
        "anthropic" => {
            let endpoint = provider_endpoint("anthropic", base_str, None);
            let key = req.api_key.filter(|s| !s.is_empty()).ok_or_else(|| {
                FabricError::Upstream("Anthropic provider requires an API key".into())
            })?;
            let b = client
                .post(&endpoint)
                .header("x-api-key", key)
                .header("anthropic-version", "2023-06-01")
                .json(&json!({
                    "model": req.model,
                    "max_tokens": max_tokens,
                    "system": req.system_prompt,
                    "messages": [{"role": "user", "content": req.user_prompt}]
                }));
            (b, "anthropic")
        }
        "gemini" => {
            let key = req.api_key.filter(|s| !s.is_empty()).ok_or_else(|| {
                FabricError::Upstream("Gemini provider requires an API key".into())
            })?;
            let safe_model = validate_model_id(req.model)?;
            // Send API key in header (never in URL query parameters).
            let endpoint = provider_endpoint("gemini", base_str, Some(safe_model));
            let b = client
                .post(&endpoint)
                .header("x-goog-api-key", key)
                .json(&json!({
                    "systemInstruction": {"parts": [{"text": req.system_prompt}]},
                    "contents": [{"parts": [{"text": req.user_prompt}]}],
                    "generationConfig": {"maxOutputTokens": max_tokens}
                }));
            (b, "gemini")
        }
        other => {
            return Err(FabricError::Upstream(format!(
                "provider kind '{other}' is not an inference provider"
            )))
        }
    };
    let resp = builder
        .timeout(req.timeout)
        .send()
        .await
        .map_err(|e| FabricError::Upstream(format!("request failed: {e}")))?;
    if !resp.status().is_success() {
        return Err(FabricError::Upstream(format!(
            "HTTP {}",
            resp.status().as_u16()
        )));
    }
    let raw = read_response_bounded(resp, MAX_LLM_RESPONSE_BYTES)
        .await
        .map_err(FabricError::Upstream)?;
    let body: Value = serde_json::from_slice(&raw)
        .map_err(|e| FabricError::Upstream(format!("invalid JSON: {e}")))?;
    // Usage is read before the text: a reply without text is billed like any other.
    let usage = parse_provider_usage(kind, &body);
    let reported_model = body["model"]
        .as_str()
        .or_else(|| body["modelVersion"].as_str())
        .map(str::to_string);
    let text = match extract_provider_text(kind, &body) {
        Ok(t) => t,
        Err(FabricError::Upstream(message)) => {
            return Err(FabricError::NoText {
                message,
                usage,
                reported_model,
            })
        }
        Err(e) => return Err(e),
    };
    Ok(LlmResponse {
        text,
        usage,
        reported_model,
        stop_reason: extract_stop_reason(kind, &body),
    })
}

/// Call a configured external LLM provider and return only the text (compatibility wrapper
/// around [`call_llm`] with a 1,024-token output cap and a 30 s timeout).
#[allow(clippy::too_many_arguments)]
pub async fn call_llm_provider(
    _client: &reqwest::Client,
    kind: &str,
    base_url: &str,
    model: &str,
    api_key: Option<&str>,
    system_prompt: &str,
    user_prompt: &str,
    allow_private: bool,
) -> Result<String, FabricError> {
    call_llm(&LlmRequest {
        kind,
        base_url,
        model,
        api_key,
        system_prompt,
        user_prompt,
        max_output_tokens: 1024,
        timeout: Duration::from_secs(30),
        allow_private,
    })
    .await
    .map(|r| r.text)
}

/// True when `kind` is an LLM inference adapter (`openai_compat`, `anthropic`, or `gemini`),
/// as opposed to registry-only entries (`qdrant`, `zenoh_rest`).
pub fn is_inference_provider_kind(kind: &str) -> bool {
    matches!(kind, "openai_compat" | "anthropic" | "gemini")
}

/// True when a prompt sent to `model` at `base_url` stays on this machine or a private network.
/// The address alone is not enough: Ollama serves its cloud models, named `<model>:cloud` or
/// `<model>:<size>-cloud`, through the same local address as local ones and forwards the prompt.
/// Any other local proxy that forwards requests cannot be detected here.
pub fn is_local_model(base_url: &str, model: &str) -> bool {
    let model = model.trim().to_ascii_lowercase();
    !(model.ends_with(":cloud") || model.ends_with("-cloud")) && is_local_upstream(base_url)
}

/// True when the upstream host is this machine or a private network (loopback, RFC 1918,
/// unique-local IPv6 excluding cloud metadata `fd00:ec2::254`, `localhost`, `*.local`).
/// Hostnames are NOT resolved: any other DNS name is treated as a cloud endpoint, which is the
/// conservative choice for privacy decisions.
pub fn is_local_upstream(base_url: &str) -> bool {
    let Ok(url) = Url::parse(base_url.trim()) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_lowercase();
    if host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => v4.is_loopback() || v4.is_private(),
        Ok(IpAddr::V6(v6)) => {
            if v6.segments() == [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254] {
                return false;
            }
            v6.is_loopback()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || v6
                    .to_ipv4_mapped()
                    .is_some_and(|m| m.is_loopback() || m.is_private())
        }
        Err(_) => false,
    }
}

/// Validate a Zenoh-style concrete key expression (no leading/trailing `/`, no empty or dot segments).
pub fn validate_key_expr(expr: &str, allow_wildcards: bool) -> Result<(), FabricError> {
    if expr.is_empty() || expr.len() > 256 || expr.starts_with('/') || expr.ends_with('/') {
        return Err(FabricError::InvalidKeyExpr(
            "key expression must be 1..=256 chars without leading or trailing '/'".into(),
        ));
    }
    for seg in expr.split('/') {
        if seg.is_empty() {
            return Err(FabricError::InvalidKeyExpr("empty segment '//'".into()));
        }
        if seg == "." || seg == ".." {
            return Err(FabricError::InvalidKeyExpr(
                "path traversal segments '.' and '..' are not allowed".into(),
            ));
        }
        if !allow_wildcards && (seg.contains('*') || seg.contains('?')) {
            return Err(FabricError::InvalidKeyExpr(
                "wildcards are not allowed when publishing".into(),
            ));
        }
        let ok = seg == "*"
            || seg == "**"
            || seg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'));
        if !ok {
            return Err(FabricError::InvalidKeyExpr(format!(
                "invalid segment '{seg}'"
            )));
        }
    }
    Ok(())
}

/// Match a Zenoh-style pattern (`*` = one segment, `**` = zero or more segments) against a topic.
/// Uses 2-row `O(T)` space dynamic programming (no catastrophic backtracking).
/// Returns `false` if either `pattern` or `topic` is empty.
pub fn key_expr_matches(pattern: &str, topic: &str) -> bool {
    if pattern.is_empty() || topic.is_empty() {
        return false;
    }
    let p: Vec<&str> = pattern.split('/').collect();
    let t: Vec<&str> = topic.split('/').collect();
    let n = t.len();
    let mut prev = vec![false; n + 1];
    let mut curr = vec![false; n + 1];
    prev[0] = true;
    for &pat in &p {
        curr.fill(false);
        if pat == "**" {
            curr[0] = prev[0];
            for j in 1..=n {
                curr[j] = prev[j] || curr[j - 1];
            }
        } else {
            for j in 1..=n {
                curr[j] = (pat == "*" || pat == t[j - 1]) && prev[j - 1];
            }
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[n]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LatencyStats {
    pub p50: Option<f64>,
    pub p95: Option<f64>,
    pub p99: Option<f64>,
    pub last: Option<f64>,
    pub budget_ms: u64,
    pub samples: usize,
}

/// Latency percentiles over the finite, non-negative samples in `samples_ms`.
///
/// Percentiles use the nearest-rank definition: the `p`-th percentile is the smallest sample
/// such that at least `p` percent of the samples are less than or equal to it, i.e. the sample
/// at 1-based rank `ceil(p / 100 * n)` in ascending order. The result is always one of the
/// samples (no interpolation). For two samples the median is the smaller one; with fewer than
/// 100 samples `p99` is the largest one. `last` is the final valid sample in input order.
pub fn compute_latency_stats(samples_ms: &[f64], budget_ms: u64) -> LatencyStats {
    let valid: Vec<f64> = samples_ms
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .collect();
    if valid.is_empty() {
        return LatencyStats {
            p50: None,
            p95: None,
            p99: None,
            last: None,
            budget_ms,
            samples: 0,
        };
    }
    let last = valid.last().copied().map(round2);
    let mut sorted = valid;
    sorted.sort_by(|a, b| a.total_cmp(b));
    let pct = |percent: u128| -> f64 {
        let rank = (sorted.len() as u128 * percent).div_ceil(100) as usize;
        round2(sorted[rank.clamp(1, sorted.len()) - 1])
    };
    LatencyStats {
        p50: Some(pct(50)),
        p95: Some(pct(95)),
        p99: Some(pct(99)),
        last,
        budget_ms,
        samples: sorted.len(),
    }
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PcmFrameAnalysis {
    pub sample_rate_hz: u32,
    pub samples: usize,
    pub duration_ms: f64,
    pub rms: f64,
    pub peak: f64,
    pub zero_crossing_rate: f64,
    pub speech_active: bool,
}

/// Analyze a 16 kHz, 16-bit signed little-endian mono PCM audio chunk.
pub fn analyze_pcm16_frame(bytes: &[u8]) -> PcmFrameAnalysis {
    let chunks = bytes.as_chunks::<2>().0;
    let count = chunks.len();
    if count == 0 {
        return PcmFrameAnalysis {
            sample_rate_hz: 16_000,
            samples: 0,
            duration_ms: 0.0,
            rms: 0.0,
            peak: 0.0,
            zero_crossing_rate: 0.0,
            speech_active: false,
        };
    }
    let mut sum_sq = 0.0f64;
    let mut peak = 0.0f64;
    let mut zc = 0usize;
    let mut prev_sign = 0i8;
    for c in chunks {
        let s = i16::from_le_bytes(*c) as f64 / 32768.0;
        let abs = s.abs();
        sum_sq += s * s;
        if abs > peak {
            peak = abs;
        }
        let sign = if s >= 0.0 { 1 } else { -1 };
        if prev_sign != 0 && sign != prev_sign {
            zc += 1;
        }
        prev_sign = sign;
    }
    let rms = (sum_sq / count as f64).sqrt();
    let zcr = if count > 1 {
        zc as f64 / (count - 1) as f64
    } else {
        0.0
    };
    let duration_ms = (count as f64 / 16.0 * 100.0).round() / 100.0;
    PcmFrameAnalysis {
        sample_rate_hz: 16_000,
        samples: count,
        duration_ms,
        rms: round4(rms),
        peak: round4(peak),
        zero_crossing_rate: round4(zcr),
        speech_active: rms > 0.02 && zcr < 0.45,
    }
}

/// Build the A2A `1.0` Agent Card served at `/.well-known/agent-card.json`.
pub fn build_agent_card(
    node_id: &str,
    node_did: &str,
    fabric_name: &str,
    public_url: &str,
    pq_fingerprint: &str,
) -> Value {
    let skills: Vec<Value> = CANONICAL_ARMS
        .iter()
        .map(|a| {
            json!({
                "id": a.id,
                "name": format!("{} — {}", a.name, a.specialty),
                "description": format!("Autonomous {} arm ({}) executing within the {} tier.", a.name, a.role, a.tier),
                "tags": a.capabilities,
            })
        })
        .collect();
    json!({
        "protocolVersion": A2A_PROTOCOL_VERSION,
        "name": format!("OctopAI ({node_id})"),
        "description": "Byzantine fault tolerant distributed cognitive routing fabric with tiered memory, TOON/Graphlink v2 codecs, Wasm sandbox, and KeyExchange accounting.",
        "version": OCTOPAI_VERSION,
        "url": format!("{}/a2a", public_url.trim_end_matches('/')),
        "documentationUrl": format!("{}/docs/", public_url.trim_end_matches('/')),
        "provider": {
            "organization": "KeyExchange.org",
            "author": OCTOPAI_AUTHOR,
            "url": "https://keyexchange.org"
        },
        "identity": {
            "did": node_did,
            "fabric": fabric_name,
            "postQuantum": "ML-DSA-65 (FIPS 204) + Ed25519",
            "pqFingerprint": pq_fingerprint
        },
        "capabilities": {
            "streaming": false,
            "pushNotifications": false,
            "stateTransitionHistory": true
        },
        "securitySchemes": {
            "bearerAuth": { "type": "http", "scheme": "bearer", "description": "OctopAI API key (oct_...)" }
        },
        "defaultInputModes": ["text/plain", "application/json"],
        "defaultOutputModes": ["text/plain", "application/json", "text/toon"],
        "skills": skills
    })
}

/// Built-in MCP `2026-07-28` catalog (tools, resources, prompts).
pub fn mcp_builtin_catalog() -> Value {
    json!({
        "protocolVersion": MCP_PROTOCOL_VERSION,
        "tools": [
            {
                "name": "octopai_route_task",
                "description": "Route and execute a cognitive task across the 8-arm fabric with optional answer review, BFT record-integrity finality, and escrow settlement.",
                "inputSchema": {
                    "type": "object",
                    "required": ["prompt"],
                    "properties": {
                        "prompt": {"type": "string"},
                        "capability": {"type": "string"},
                        "strategy": {"type": "string", "enum": ["balanced","lowest_latency","lowest_cost","highest_trust","privacy_first"]},
                        "require_bft": {"type": "boolean"},
                        "compress_payload": {"type": "boolean"},
                        "max_budget_ukex": {"type": "integer", "minimum": 1},
                        "mandate_id": {"type": "string"},
                        "preferred_provider_id": {"type": "string"},
                        "context_json": {},
                        "review": {"type": "boolean"},
                        "reviewers": {"type": "integer", "minimum": 1, "maximum": 3}
                    }
                }
            },
            {
                "name": "octopai_memory_search",
                "description": "Run hybrid semantic + 1-bit binary prefilter + lexical search across workspace memory tiers.",
                "inputSchema": {
                    "type": "object",
                    "required": ["query"],
                    "properties": {
                        "query": {"type": "string"},
                        "top_k": {"type": "integer", "minimum": 1, "maximum": 20}
                    }
                }
            },
            {
                "name": "octopai_memory_store",
                "description": "Store a new item in working, semantic, or archival TOON-paged memory.",
                "inputSchema": {
                    "type": "object",
                    "required": ["title", "content"],
                    "properties": {
                        "title": {"type": "string"},
                        "content": {"type": "string"},
                        "tier": {"type": "string", "enum": ["working","semantic","archival"]},
                        "tags": {"type": "array", "items": {"type": "string"}}
                    }
                }
            },
            {
                "name": "octopai_toon_encode",
                "description": "Encode a JSON object or array into lossless TOON format with exact byte and token savings.",
                "inputSchema": {
                    "type": "object",
                    "required": ["data"],
                    "properties": { "data": {} }
                }
            },
            {
                "name": "octopai_graphlink_delta",
                "description": "Compute a Graphlink v2 semantic context and vector delta between two texts.",
                "inputSchema": {
                    "type": "object",
                    "required": ["previous_text", "current_text"],
                    "properties": {
                        "previous_text": {"type": "string"},
                        "current_text": {"type": "string"},
                        "mode": {"type": "string", "enum": ["f32","i8","bit1"]}
                    }
                }
            },
            {
                "name": "octopai_bft_verify",
                "description": "Cryptographically verify the entire finalized BFT block chain (Ed25519 + ML-DSA-65).",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "octopai_ledger_balance",
                "description": "Read KeyExchange account balances and double-entry invariant status.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "octopai_wasm_exec",
                "description": "Run an exported function of a sandboxed WebAssembly actor with strict fuel metering.",
                "inputSchema": {
                    "type": "object",
                    "required": ["module_id", "function"],
                    "properties": {
                        "module_id": {"type": "string"},
                        "function": {"type": "string"},
                        "args": {"type": "array", "items": {"type": "integer"}},
                        "fuel_limit": {"type": "integer", "minimum": 100, "maximum": 5000000, "default": 50000},
                        "max_memory_pages": {"type": "integer", "minimum": 1, "maximum": 64, "default": 4}
                    }
                }
            }
        ],
        "resources": [
            {"uri": "octopai://fabric/status", "name": "Fabric Status", "mimeType": "application/json", "description": "Live node health, quorum, and protocol versions."},
            {"uri": "octopai://fabric/arms", "name": "Eight-Arm Registry", "mimeType": "application/json", "description": "Active arm actors, DIDs, trust scores, and balances."},
            {"uri": "octopai://ledger/invariant", "name": "Ledger Invariant", "mimeType": "application/json", "description": "Double-entry conservation and BLAKE3 chain check."}
        ],
        "prompts": [
            {
                "name": "bft_decision_brief",
                "description": "Prepare a concise proposal suitable for BFT quorum verification.",
                "arguments": [{"name": "topic", "description": "Decision topic", "required": true}]
            },
            {
                "name": "cost_aware_route",
                "description": "Frame a task with explicit latency, privacy, and KEX budget constraints.",
                "arguments": [{"name": "goal", "description": "Task goal", "required": true}]
            }
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_arms() -> Vec<ArmSummary> {
        CANONICAL_ARMS
            .iter()
            .map(|s| ArmSummary {
                id: s.id.into(),
                name: s.name.into(),
                emoji: s.emoji.into(),
                role: s.role.into(),
                specialty: s.specialty.into(),
                accent: s.accent.into(),
                tier: s.tier.into(),
                did: format!("did:key:z{}", s.id),
                public_key_hex: "00".repeat(32),
                capabilities: s.capabilities.iter().map(|c| (*c).into()).collect(),
                status: "healthy".into(),
                trust_score: 0.95,
                base_cost_ukex: s.base_cost_ukex,
                stake_ukex: 10_000_000,
                wallet_id: format!("acct:{}", s.id),
                balance_ukex: 25_000_000,
                tasks_completed: 0,
                tasks_failed: 0,
                avg_latency_ms: None,
                last_active_at: None,
                circuit_state: "closed".into(),
                fault_mode: FaultMode::None,
                endpoint_url: None,
            })
            .collect()
    }

    #[test]
    fn routing_and_capability_inference() {
        assert_eq!(infer_capability("Run fibonacci in wasm sandbox"), "wasm");
        assert_eq!(infer_capability("Compress JSON with TOON"), "compress");
        assert_eq!(infer_capability("Check x402 payment mandate"), "ledger");
        assert_eq!(infer_capability("Explain distributed systems"), "reason");

        let mut arms = sample_arms();
        let scored = score_arms(&arms, "compress", RoutingStrategy::Balanced, None);
        assert_eq!(scored[0].arm_id, "arm-pearl");

        arms[5].status = "quarantined".into();
        let scored2 = score_arms(&arms, "compress", RoutingStrategy::Balanced, None);
        assert_ne!(scored2[0].arm_id, "arm-pearl");
        assert!(
            !scored2
                .iter()
                .find(|c| c.arm_id == "arm-pearl")
                .unwrap()
                .eligible
        );

        let cheap = score_arms(&arms, "reason", RoutingStrategy::LowestCost, Some(500));
        assert!(cheap[0].eligible);
        assert!(
            arms.iter()
                .find(|a| a.id == cheap[0].arm_id)
                .unwrap()
                .base_cost_ukex
                <= 500
        );
    }

    #[test]
    fn zenoh_key_expr_matching_and_validation() {
        assert!(key_expr_matches("octopai/**", "octopai"));
        assert!(key_expr_matches("octopai/**", "octopai/fabric/arm/coral"));
        assert!(key_expr_matches(
            "octopai/*/arm/*",
            "octopai/local/arm/nori"
        ));
        assert!(!key_expr_matches("octopai/*/arm", "octopai/a/b/arm"));
        assert!(validate_key_expr("octopai/fabric/events", false).is_ok());
        assert!(validate_key_expr("octopai/**", false).is_err());
        assert!(validate_key_expr("octopai/**", true).is_ok());
        assert!(validate_key_expr("/bad", true).is_err());
        assert!(validate_key_expr("a//b", true).is_err());
    }

    #[test]
    fn ssrf_guard_blocks_dangerous_targets() {
        assert!(validate_upstream_url("https://api.openai.com/v1", false).is_ok());
        assert!(validate_upstream_url("http://api.openai.com/v1", false).is_err());
        assert!(validate_upstream_url("http://169.254.169.254/latest/meta-data", true).is_err());
        let gcp_meta = ["https://metadata.", "google", ".internal/"].concat();
        let with_creds = ["https://user:pass", "@", "example.com"].concat();
        assert!(validate_upstream_url(&gcp_meta, true).is_err());
        assert!(validate_upstream_url("http://127.0.0.1:11434/v1", false).is_err());
        assert!(validate_upstream_url("http://127.0.0.1:11434/v1", true).is_ok());
        assert!(validate_upstream_url(&with_creds, false).is_err());
        assert!(validate_upstream_url("file:///etc/passwd", true).is_err());
        assert!(validate_upstream_url("https://10.0.0.1/api", false).is_err());
        assert!(validate_upstream_url("https://[::1]/api", false).is_err());
        assert!(validate_upstream_url("https://[fe80::1]/api", true).is_err());
        // Regression: 0.0.0.0/8, CGNAT, documentation, decimal/hex/octal IPv4, IPv4-mapped/compat IPv6,
        // NAT64, ULA, and trailing-dot metadata/localhost FQDNs
        assert!(validate_upstream_url("https://0.1.2.3/api", true).is_err());
        assert!(validate_upstream_url("https://100.64.0.1/api", false).is_err());
        assert!(validate_upstream_url("https://192.0.2.1/api", true).is_err());
        assert!(validate_upstream_url("https://240.0.0.1/api", true).is_err());
        assert!(validate_upstream_url("https://2130706433/api", false).is_err());
        assert!(validate_upstream_url("https://0x7f000001/api", false).is_err());
        assert!(validate_upstream_url("https://0177.0.0.1/api", false).is_err());
        assert!(validate_upstream_url("https://[::ffff:127.0.0.1]/api", false).is_err());
        assert!(validate_upstream_url("https://[::ffff:169.254.169.254]/api", true).is_err());
        assert!(validate_upstream_url("https://[::127.0.0.1]/api", false).is_err());
        assert!(validate_upstream_url("https://[64:ff9b::169.254.169.254]/api", true).is_err());
        assert!(validate_upstream_url("https://[fc00::1]/api", false).is_err());
        assert!(validate_upstream_url("https://[2001:db8::1]/api", true).is_err());
        let trailing_meta = ["https://metadata.", "google", ".internal./"].concat();
        assert!(validate_upstream_url(&trailing_meta, true).is_err());
        assert!(validate_upstream_url("https://localhost./api", false).is_err());

        // Regression N1: 6to4 (2002::/16), Teredo (2001::/32), and DNS-resolved cloud metadata IPs
        // (100.100.100.200, fd00:ec2::254) blocked even when allow_private=true.
        assert!(validate_upstream_url("https://[2002:7f00:0001::1]/api", false).is_err());
        assert!(validate_upstream_url("https://[2002:a9fe:a9fe::1]/api", true).is_err());
        // Teredo with obfuscated 127.0.0.1 (~0x7f00 = 0x80ff, ~0x0001 = 0xfffe)
        assert!(validate_upstream_url(
            "https://[2001:0000:4136:e378:8000:63bf:80ff:fffe]/api",
            false
        )
        .is_err());
        // Teredo with obfuscated 169.254.169.254 (~0xa9fe = 0x5601)
        assert!(validate_upstream_url(
            "https://[2001:0000:4136:e378:8000:63bf:5601:5601]/api",
            true
        )
        .is_err());
        assert!(check_ip_allowed(IpAddr::V4(Ipv4Addr::new(100, 100, 100, 200)), true).is_err());
        assert!(check_ip_allowed("fd00:ec2::254".parse().unwrap(), true).is_err());

        // Regression: Gemini model path-injection validation
        assert!(validate_model_id("gemini-2.5-flash").is_ok());
        assert!(validate_model_id("../other").is_err());
        assert!(validate_model_id("gemini-2.5-flash?alt=media").is_err());
        assert!(validate_model_id("models/evil#frag").is_err());
        assert!(validate_model_id("").is_err());
    }

    #[test]
    fn pcm_and_latency_stats() {
        let empty = compute_latency_stats(&[], 300);
        assert_eq!(empty.samples, 0);
        assert!(empty.p50.is_none());
        let s = compute_latency_stats(&[10.0, 20.0, 30.0, 40.0, 100.0], 300);
        assert_eq!(s.p50, Some(30.0));
        assert_eq!(s.last, Some(100.0));

        // 160 samples = 10 ms at 16 kHz, moderate square-ish low-freq tone
        let mut pcm = Vec::new();
        for i in 0..160 {
            let v: i16 = if (i / 10) % 2 == 0 { 8000 } else { -8000 };
            pcm.extend_from_slice(&v.to_le_bytes());
        }
        let a = analyze_pcm16_frame(&pcm);
        assert_eq!(a.duration_ms, 10.0);
        assert!(a.speech_active);
        assert!(!analyze_pcm16_frame(&[0u8; 320]).speech_active);
    }

    /// Nearest-rank percentile straight from its definition: the smallest sample such that at
    /// least `pct` percent of all samples are less than or equal to it.
    fn percentile_by_definition(samples: &[f64], pct: usize) -> f64 {
        let mut candidates = samples.to_vec();
        candidates.sort_by(|a, b| a.total_cmp(b));
        for &v in &candidates {
            let at_or_below = samples.iter().filter(|s| **s <= v).count();
            if at_or_below * 100 >= pct * samples.len() {
                return v;
            }
        }
        unreachable!("the largest sample always qualifies");
    }

    #[test]
    fn latency_percentiles_use_the_nearest_rank_definition() {
        // Two samples: half of them are <= 12.5, so the median is 12.5.
        let two = compute_latency_stats(&[25.0, 12.5], 300);
        assert_eq!(
            (two.p50, two.p95, two.p99),
            (Some(12.5), Some(25.0), Some(25.0))
        );
        assert_eq!(two.last, Some(12.5));

        let four = compute_latency_stats(&[40.0, 10.0, 30.0, 20.0], 300);
        assert_eq!((four.p50, four.p95), (Some(20.0), Some(40.0)));

        let one = compute_latency_stats(&[7.0], 300);
        assert_eq!(
            (one.p50, one.p95, one.p99),
            (Some(7.0), Some(7.0), Some(7.0))
        );

        // With 60 samples the slowest one is the 99th percentile: 59 of 60 is only 98.3%.
        let sixty: Vec<f64> = (1..=60).map(f64::from).collect();
        let s = compute_latency_stats(&sixty, 300);
        assert_eq!((s.p50, s.p95, s.p99), (Some(30.0), Some(57.0), Some(60.0)));

        let hundred: Vec<f64> = (1..=100).map(f64::from).collect();
        let s = compute_latency_stats(&hundred, 300);
        assert_eq!((s.p50, s.p95, s.p99), (Some(50.0), Some(95.0), Some(99.0)));

        // Every sample count up to 200 and a few up to 500 (the window the node reports on), in
        // descending order and with repeated values, checked against the definition.
        for n in (1..=200u32).chain([250, 333, 499, 500]) {
            let samples: Vec<f64> = (0..n).rev().map(|i| f64::from(i / 3) * 1.5).collect();
            let s = compute_latency_stats(&samples, 300);
            assert_eq!(s.samples, n as usize);
            assert_eq!(s.p50, Some(percentile_by_definition(&samples, 50)), "n={n}");
            assert_eq!(s.p95, Some(percentile_by_definition(&samples, 95)), "n={n}");
            assert_eq!(s.p99, Some(percentile_by_definition(&samples, 99)), "n={n}");
        }
    }
}

#[cfg(test)]
mod usage_and_locality_tests {
    use super::*;

    #[test]
    fn parses_usage_per_provider_and_keeps_missing_as_none() {
        let oa = json!({"usage": {"prompt_tokens": 12, "completion_tokens": 34}});
        assert_eq!(
            parse_provider_usage("openai_compat", &oa),
            TokenUsage {
                input_tokens: Some(12),
                output_tokens: Some(34)
            }
        );
        let an = json!({"usage": {"input_tokens": 5, "output_tokens": 6}});
        assert_eq!(
            parse_provider_usage("anthropic", &an).output_tokens,
            Some(6)
        );
        let ge = json!({"usageMetadata": {"promptTokenCount": 7, "candidatesTokenCount": 8}});
        assert_eq!(parse_provider_usage("gemini", &ge).input_tokens, Some(7));
        // Missing or malformed usage is unknown, never zero.
        assert_eq!(
            parse_provider_usage("openai_compat", &json!({})),
            TokenUsage::default()
        );
        let neg = json!({"usage": {"prompt_tokens": -1, "completion_tokens": "9"}});
        assert_eq!(
            parse_provider_usage("openai_compat", &neg),
            TokenUsage::default()
        );
    }

    #[test]
    fn local_upstream_detection_is_conservative() {
        for u in [
            "http://localhost:1234/v1",
            "http://127.0.0.1:1234/v1",
            "http://192.168.1.20:8000",
            "http://10.0.0.5",
            "http://[::1]:9000",
            "http://studio.local:1234",
        ] {
            assert!(is_local_upstream(u), "{u} should be local");
        }
        for u in [
            "https://api.openai.com/v1",
            "https://api.anthropic.com",
            "https://generativelanguage.googleapis.com",
            "https://8.8.8.8",
            "http://[fd00:ec2::254]/latest",
            "not a url",
        ] {
            assert!(!is_local_upstream(u), "{u} should be treated as cloud");
        }
    }

    #[test]
    fn hardening_regressions_v1_1_0() {
        assert_eq!(OCTOPAI_VERSION, "2.0.0");

        // [H-1] Query & fragment rejection, cleartext HTTP public IP rejection, and base path stripping.
        assert!(validate_upstream_url("https://api.openai.com/v1?key=abc", false).is_err());
        assert!(validate_upstream_url("https://api.openai.com/v1#frag", false).is_err());
        assert!(validate_upstream_url("http://8.8.8.8/v1", true).is_err());
        assert!(validate_upstream_url("http://127.0.0.1:11434/v1", true).is_ok());
        assert!(is_ip_private_or_loopback("127.0.0.1".parse().unwrap()));
        assert!(is_ip_private_or_loopback("10.0.0.5".parse().unwrap()));
        assert!(is_ip_private_or_loopback("::1".parse().unwrap()));
        assert!(is_ip_private_or_loopback("fd12::1".parse().unwrap()));
        assert!(!is_ip_private_or_loopback("8.8.8.8".parse().unwrap()));
        assert!(!is_ip_private_or_loopback(
            "100.100.100.200".parse().unwrap()
        ));
        assert!(!is_ip_private_or_loopback("fd00:ec2::254".parse().unwrap()));
        assert_eq!(
            provider_endpoint("anthropic", "https://api.anthropic.com/v1", None),
            "https://api.anthropic.com/v1/messages"
        );
        assert_eq!(
            provider_endpoint("anthropic", "https://api.anthropic.com", None),
            "https://api.anthropic.com/v1/messages"
        );
        assert_eq!(
            provider_endpoint(
                "gemini",
                "https://generativelanguage.googleapis.com/v1beta",
                Some("gemini-2.5-flash")
            ),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent"
        );

        // [M-2] Additional blocked IPv4 and IPv6 special-purpose ranges.
        for addr in [
            "192.0.0.1",
            "192.88.99.1",
            "::ffff:0:127.0.0.1",
            "64:ff9b:1::1",
            "fec0::1",
            "100::1",
            "2001:2::1",
            "2001:10::1",
            "2001:20::1",
        ] {
            let ip: IpAddr = addr.parse().unwrap();
            assert!(
                check_ip_allowed(ip, true).is_err(),
                "expected {addr} to be blocked"
            );
        }

        // [H-6] Non-finite trust/latency sanitization & negative/NaN latency filtering.
        let mut arms: Vec<ArmSummary> = CANONICAL_ARMS
            .iter()
            .take(2)
            .map(|s| ArmSummary {
                id: s.id.into(),
                name: s.name.into(),
                emoji: s.emoji.into(),
                role: s.role.into(),
                specialty: s.specialty.into(),
                accent: s.accent.into(),
                tier: s.tier.into(),
                did: format!("did:key:z{}", s.id),
                public_key_hex: "00".repeat(32),
                capabilities: s.capabilities.iter().map(|c| (*c).into()).collect(),
                status: "healthy".into(),
                trust_score: 0.9,
                base_cost_ukex: s.base_cost_ukex,
                stake_ukex: 10_000_000,
                wallet_id: format!("acct:{}", s.id),
                balance_ukex: 25_000_000,
                tasks_completed: 0,
                tasks_failed: 0,
                avg_latency_ms: Some(25.0),
                last_active_at: None,
                circuit_state: "closed".into(),
                fault_mode: FaultMode::None,
                endpoint_url: None,
            })
            .collect();
        arms[0].trust_score = f64::NAN;
        arms[0].avg_latency_ms = Some(f64::INFINITY);
        let scored = score_arms(&arms, "reason", RoutingStrategy::Balanced, None);
        assert!(scored.iter().all(|c| c.total_score.is_finite()));
        assert_eq!(
            scored
                .iter()
                .find(|c| c.arm_id == arms[0].id)
                .unwrap()
                .trust_component,
            0.0
        );

        let stats = compute_latency_stats(&[f64::NAN, -5.0, 12.5, f64::INFINITY, 25.0], 300);
        assert_eq!(stats.samples, 2);
        assert_eq!(stats.p50, Some(12.5)); // nearest rank: ceil(0.50 * 2) = 1, the smaller sample
        assert_eq!(stats.last, Some(25.0));
        let stats3 = compute_latency_stats(&[f64::NAN, 10.0, -1.0, 12.5, 25.0], 300);
        assert_eq!(stats3.samples, 3);
        assert_eq!(stats3.p50, Some(12.5));

        // [L-2] Penalties for degraded, busy, half_open, and fault_mode != None.
        let base_arm = arms[1].clone();
        let healthy_score = score_arms(
            std::slice::from_ref(&base_arm),
            "memory",
            RoutingStrategy::Balanced,
            None,
        )[0]
        .total_score;
        let mut busy_arm = base_arm.clone();
        busy_arm.status = "busy".into();
        let busy_score =
            score_arms(&[busy_arm], "memory", RoutingStrategy::Balanced, None)[0].total_score;
        let mut degraded_arm = base_arm.clone();
        degraded_arm.status = "degraded".into();
        let degraded_score =
            score_arms(&[degraded_arm], "memory", RoutingStrategy::Balanced, None)[0].total_score;
        let mut half_open_arm = base_arm.clone();
        half_open_arm.circuit_state = "half_open".into();
        let half_open_score =
            score_arms(&[half_open_arm], "memory", RoutingStrategy::Balanced, None)[0].total_score;
        let mut faulty_arm = base_arm;
        faulty_arm.fault_mode = FaultMode::Silent;
        let faulty_score =
            score_arms(&[faulty_arm], "memory", RoutingStrategy::Balanced, None)[0].total_score;
        assert!(busy_score < healthy_score);
        assert!(degraded_score < busy_score);
        assert!(half_open_score < healthy_score);
        assert!(faulty_score < healthy_score);

        // [M-7] Empty pattern/topic returns false and dot segments are rejected.
        assert!(!key_expr_matches("", ""));
        assert!(!key_expr_matches("**", ""));
        assert!(!key_expr_matches("", "octopai/a"));
        assert!(validate_key_expr("octopai/./events", true).is_err());
        assert!(validate_key_expr("octopai/../events", true).is_err());

        // [M-8] Whole-word capability matching avoids substring false positives.
        assert_eq!(
            infer_capability(
                "Draft a paragraph about capital allocation for a computer on a stool"
            ),
            "reason"
        );
        assert_eq!(
            infer_capability("Call the external API via MCP tool"),
            "mcp"
        );
        assert_eq!(infer_capability("Inspect the agent card"), "mcp");

        // [M-9] Agent card reports streaming=false.
        let card = build_agent_card(
            "node-1",
            "did:key:z1",
            "local",
            "http://127.0.0.1:8080",
            "pq",
        );
        assert_eq!(card["capabilities"]["streaming"], json!(false));

        // [M-1 Backend] Token usage capped at 1_000_000_000.
        let huge = json!({"usage": {"prompt_tokens": 9_999_999_999_i64, "completion_tokens": 42}});
        assert_eq!(
            parse_provider_usage("openai_compat", &huge),
            TokenUsage {
                input_tokens: Some(1_000_000_000),
                output_tokens: Some(42),
            }
        );

        // [L-4] Anthropic and Gemini thinking/thought blocks are skipped for text extraction.
        let anth_body = json!({
            "content": [
                {"type": "thinking", "thinking": "internal chain"},
                {"type": "redacted_thinking", "data": "opaque"},
                {"type": "text", "text": "Final Anthropic answer"}
            ]
        });
        assert_eq!(
            extract_provider_text("anthropic", &anth_body).unwrap(),
            "Final Anthropic answer"
        );
        let gem_body = json!({
            "candidates": [{
                "content": {
                    "parts": [
                        {"thought": true, "text": "internal thought"},
                        {"text": "Final Gemini answer"}
                    ]
                }
            }]
        });
        assert_eq!(
            extract_provider_text("gemini", &gem_body).unwrap(),
            "Final Gemini answer"
        );
    }

    #[test]
    fn cloud_models_behind_a_local_address_are_not_local() {
        let ollama = "http://127.0.0.1:11434/v1";
        for m in ["llama3", "qwen3:8b", "cloud-notes:7b"] {
            assert!(is_local_model(ollama, m), "{m}");
        }
        for m in ["glm-5:cloud", "gpt-oss:120b-cloud", " GLM-5:Cloud "] {
            assert!(!is_local_model(ollama, m), "{m}");
        }
        assert!(!is_local_model("https://api.openai.com/v1", "llama3"));
    }

    #[test]
    fn cut_off_answers_are_recognised_for_every_provider() {
        for (kind, body, cut) in [
            (
                "openai_compat",
                json!({"choices": [{"finish_reason": "length"}]}),
                true,
            ),
            (
                "openai_compat",
                json!({"choices": [{"finish_reason": "stop"}]}),
                false,
            ),
            ("anthropic", json!({"stop_reason": "max_tokens"}), true),
            ("anthropic", json!({"stop_reason": "end_turn"}), false),
            (
                "gemini",
                json!({"candidates": [{"finishReason": "MAX_TOKENS"}]}),
                true,
            ),
            (
                "gemini",
                json!({"candidates": [{"finishReason": "STOP"}]}),
                false,
            ),
            // An unreported reason is unknown, not a cut-off.
            ("openai_compat", json!({"choices": [{}]}), false),
        ] {
            let r = LlmResponse {
                text: String::new(),
                usage: TokenUsage::default(),
                reported_model: None,
                stop_reason: extract_stop_reason(kind, &body),
            };
            assert_eq!(r.is_cut_off(), cut, "{kind}: {body}");
        }
    }

    #[test]
    fn every_text_part_of_an_answer_is_kept() {
        let anthropic = json!({"content": [
            {"type": "text", "text": "First. "},
            {"type": "tool_use", "id": "t1", "name": "x", "input": {}},
            {"type": "text", "text": "Second."}
        ]});
        assert_eq!(
            extract_provider_text("anthropic", &anthropic).unwrap(),
            "First. Second."
        );
        let gemini = json!({"candidates": [{"content": {"parts": [
            {"text": "First. "}, {"thought": true, "text": "hidden"}, {"text": "Second."}
        ]}}]});
        assert_eq!(
            extract_provider_text("gemini", &gemini).unwrap(),
            "First. Second."
        );
        // No text part at all is still an error, not an empty answer.
        assert!(extract_provider_text("anthropic", &json!({"content": []})).is_err());
    }

    #[tokio::test]
    async fn resolve_and_pin_client_resolves_localhost_and_enforces_private_flag() {
        let (url, _client) = resolve_and_pin_client(
            "http://localhost:8080/healthz",
            true,
            Duration::from_secs(2),
        )
        .await
        .expect("localhost should resolve and pin when allow_private=true");
        assert_eq!(url.host_str(), Some("localhost"));
        assert_eq!(url.port(), Some(8080));

        let blocked = resolve_and_pin_client(
            "http://localhost:8080/healthz",
            false,
            Duration::from_secs(2),
        )
        .await;
        assert!(
            matches!(blocked, Err(FabricError::BlockedUrl(_))),
            "localhost must be rejected when allow_private=false"
        );

        let unresolvable =
            resolve_and_check_addrs("https://does-not-exist.invalid:443/", false).await;
        assert!(
            matches!(unresolvable, Err(FabricError::BlockedUrl(_))),
            "DNS lookup failures must fail closed as BlockedUrl"
        );
    }

    #[test]
    fn analyze_pcm16_frame_handles_empty_odd_silent_and_loud_frames() {
        let empty = analyze_pcm16_frame(&[]);
        assert_eq!(empty.samples, 0);
        assert!(!empty.speech_active);
        assert_eq!(empty.rms, 0.0);

        // Odd trailing byte should be ignored cleanly without panicking.
        let mut odd = vec![0u8; 641];
        for chunk in odd[..640].as_chunks_mut::<2>().0 {
            *chunk = 12_000i16.to_le_bytes();
        }
        odd[640] = 0xFF;
        let analysis = analyze_pcm16_frame(&odd);
        assert_eq!(analysis.samples, 320);
        assert!(
            analysis.speech_active,
            "loud PCM16 frame should trigger VAD"
        );
        assert!(analysis.rms > 0.3);
        assert!((analysis.duration_ms - 20.0).abs() < 0.01);

        let silent = analyze_pcm16_frame(&vec![0u8; 640]);
        assert_eq!(silent.samples, 320);
        assert!(!silent.speech_active);
        assert_eq!(silent.rms, 0.0);
    }
}
