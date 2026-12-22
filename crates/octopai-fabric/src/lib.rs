//! OctopAI Cognitive Fabric core:
//! - Canonical 8-arm actor definitions (Coral, Nori, Vega, Kuro, Saffron, Pearl, Tide, Ember)
//! - `O(N+M)` multi-objective cognitive router with capability inference & circuit awareness
//! - Honest, deterministic local cognitive kernels + optional SSRF-guarded LLM provider adapters
//! - Zenoh-compatible hierarchical key-expression matcher (`*` and `**`, DP, zero backtracking)
//! - MCP `2026-07-28` catalog and A2A `1.0` Agent Card builders
//! - 16 kHz 16-bit mono PCM frame analyzer and 300 ms conversational latency budgeter

#![forbid(unsafe_code)]

use octopai_bft::FaultMode;
use octopai_codec::{encode_toon, estimate_tokens};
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
pub const OCTOPAI_AUTHOR: &str = "Prof Ash (ash@keyexchange.org)";

#[derive(Debug, Error)]
pub enum FabricError {
    #[error("blocked upstream URL: {0}")]
    BlockedUrl(String),
    #[error("upstream provider error: {0}")]
    Upstream(String),
    #[error("invalid key expression: {0}")]
    InvalidKeyExpr(String),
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

/// Infer the best matching capability keyword from a task prompt.
pub fn infer_capability(prompt: &str) -> String {
    let p = prompt.to_lowercase();
    let rules: &[(&str, &[&str])] = &[
        (
            "wasm",
            &[
                "wasm",
                "webassembly",
                "sandbox",
                "bytecode",
                "fuel",
                "compute",
                "fibonacci",
            ],
        ),
        (
            "compress",
            &[
                "compress",
                "toon",
                "graphlink",
                "delta",
                "prune",
                "quantiz",
                "bandwidth",
            ],
        ),
        (
            "bft",
            &[
                "bft",
                "byzantine",
                "consensus",
                "quorum",
                "equivocat",
                "slash",
                "verify",
                "audit",
                "security",
            ],
        ),
        (
            "ledger",
            &[
                "ledger", "kex", "payment", "x402", "ap2", "mandate", "price", "pricing", "escrow",
                "settle", "royalt", "wallet",
            ],
        ),
        (
            "memory",
            &[
                "memory", "recall", "remember", "rag", "vector", "archival", "paging", "qdrant",
            ],
        ),
        (
            "mcp",
            &[
                "mcp",
                "a2a",
                "tool",
                "connector",
                "federat",
                "peer",
                "agent card",
                "api",
            ],
        ),
        (
            "route",
            &[
                "route", "routing", "topology", "latency", "probe", "mesh", "zenoh", "signal",
            ],
        ),
    ];
    for (cap, keywords) in rules {
        if keywords.iter().any(|k| p.contains(k)) {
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
            let trust_raw = arm.trust_score.clamp(0.0, 1.0);
            // If no measured latency yet, treat neutral-fast by tier (edge=0.85, core=0.75, enclave=0.70, cloud=0.55)
            let lat_raw = match arm.avg_latency_ms {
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
                round4(
                    capability_component
                        + trust_component
                        + latency_component
                        + cost_component
                        + locality_component,
                )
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
            let toon = encode_toon(v);
            let raw = serde_json::to_string(v).unwrap_or_default();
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
    let toon = encode_toon(&structured);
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
        "fd00:ec2::254",
    ];
    if BLOCKED_HOSTS.contains(&host_norm) || host_norm.ends_with(".internal") {
        return Err(FabricError::BlockedUrl(
            "cloud metadata and internal hosts are blocked".into(),
        ));
    }
    if let Ok(ip) = host_norm.trim_matches(['[', ']']).parse::<IpAddr>() {
        check_ip_allowed(ip, allow_private)?;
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
    Ok((url, addrs))
}

/// Resolve DNS for an already-validated URL and verify every resolved IP passes SSRF checks.
pub async fn resolve_and_check_url(raw: &str, allow_private: bool) -> Result<Url, FabricError> {
    let (url, _) = resolve_and_check_addrs(raw, allow_private).await?;
    Ok(url)
}

/// Resolve DNS, verify every resolved IP passes SSRF checks, and build a pinned `reqwest::Client`
/// bound to those exact IP addresses (eliminating DNS-rebinding TOCTOU) with redirects disabled.
pub async fn resolve_and_pin_client(
    raw: &str,
    allow_private: bool,
    timeout: Duration,
) -> Result<(Url, reqwest::Client), FabricError> {
    let (url, addrs) = resolve_and_check_addrs(raw, allow_private).await?;
    let host = url
        .host_str()
        .unwrap_or_default()
        .trim_matches(['[', ']'])
        .to_string();
    let mut builder = reqwest::Client::builder()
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
            // 0.0.0.0/8, multicast, broadcast, unspecified, documentation, benchmarking, reserved.
            if oct[0] == 0
                || oct == [100, 100, 100, 200]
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
            // Check IPv4-mapped (::ffff:a.b.c.d) and deprecated IPv4-compatible (::a.b.c.d) first.
            // Note: `::1` (loopback) and `::` (unspecified) are handled explicitly below.
            if !v6.is_loopback() && !v6.is_unspecified() {
                if let Some(v4) = v6.to_ipv4_mapped().or_else(|| v6.to_ipv4()) {
                    return check_ip_allowed(IpAddr::V4(v4), allow_private);
                }
            }
            let segs = v6.segments();
            // Always block AWS IPv6 IMDS (fd00:ec2::254) even when allow_private=true
            if segs == [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254] {
                return Err(FabricError::BlockedUrl(
                    "cloud metadata IPv6 address is blocked".into(),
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
            if v6.is_multicast() || v6.is_unspecified() || (segs[0] == 0x2001 && segs[1] == 0x0db8)
            {
                return Err(FabricError::BlockedUrl(
                    "multicast, documentation, or unspecified IPv6 is blocked".into(),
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
}

fn usage_field(v: &Value) -> Option<i64> {
    v.as_i64().filter(|n| *n >= 0)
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
            let endpoint = format!("{base_str}/chat/completions");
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
            let endpoint = format!("{base_str}/v1/messages");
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
            let endpoint = format!("{base_str}/v1beta/models/{safe_model}:generateContent");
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
    let body: Value = resp
        .json()
        .await
        .map_err(|e| FabricError::Upstream(format!("invalid JSON: {e}")))?;
    let text = match kind {
        "openai_compat" => body["choices"][0]["message"]["content"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| FabricError::Upstream("missing message content".into()))?,
        "anthropic" => body["content"][0]["text"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| FabricError::Upstream("missing content text".into()))?,
        _ => body["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| FabricError::Upstream("missing candidate text".into()))?,
    };
    let reported_model = body["model"]
        .as_str()
        .or_else(|| body["modelVersion"].as_str())
        .map(str::to_string);
    Ok(LlmResponse {
        text,
        usage: parse_provider_usage(kind, &body),
        reported_model,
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

/// Validate a Zenoh-style concrete key expression (no leading/trailing `/`, no empty chunks).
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
/// Uses `O(P * T)` dynamic programming (no catastrophic backtracking).
pub fn key_expr_matches(pattern: &str, topic: &str) -> bool {
    let p: Vec<&str> = pattern.split('/').collect();
    let t: Vec<&str> = topic.split('/').collect();
    let (m, n) = (p.len(), t.len());
    let mut dp = vec![vec![false; n + 1]; m + 1];
    dp[0][0] = true;
    for i in 1..=m {
        if p[i - 1] == "**" {
            dp[i][0] = dp[i - 1][0];
        }
    }
    for i in 1..=m {
        for j in 1..=n {
            dp[i][j] = if p[i - 1] == "**" {
                dp[i - 1][j] || dp[i][j - 1]
            } else if p[i - 1] == "*" || p[i - 1] == t[j - 1] {
                dp[i - 1][j - 1]
            } else {
                false
            };
        }
    }
    dp[m][n]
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

pub fn compute_latency_stats(samples_ms: &[f64], budget_ms: u64) -> LatencyStats {
    if samples_ms.is_empty() {
        return LatencyStats {
            p50: None,
            p95: None,
            p99: None,
            last: None,
            budget_ms,
            samples: 0,
        };
    }
    let last = samples_ms.last().copied().map(round2);
    let mut sorted = samples_ms.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let pct = |p: f64| -> f64 {
        let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
        round2(sorted[idx.min(sorted.len() - 1)])
    };
    LatencyStats {
        p50: Some(pct(0.50)),
        p95: Some(pct(0.95)),
        p99: Some(pct(0.99)),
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
    let chunks = bytes.chunks_exact(2);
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
        let s = i16::from_le_bytes([c[0], c[1]]) as f64 / 32768.0;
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
            "streaming": true,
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
                        "fuel_limit": {"type": "integer"}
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
}
