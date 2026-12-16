//! Three-tier OS-paged cognitive memory for OctopAI.
//!
//! 1. **Working Context**: Hot, bounded by `working_budget_tokens`. When full,
//!    lowest-salience / oldest entries are automatically paged out to Semantic.
//! 2. **Semantic Memory**: 256-d normalized vectors with a **1-bit binary-quantized
//!    code** (32 bytes, popcount Hamming prefilter inspired by RaBitQ/BQ) + exact
//!    cosine rerank + BM25-like lexical overlap.
//! 3. **Archival Storage**: Cold pages serialized to **TOON** and compressed with
//!    **LZ4**, reporting exact saved bytes and supporting instant page-in.

#![forbid(unsafe_code)]

use octopai_codec::{
    cosine_similarity, embed_text_local, encode_toon, estimate_tokens, lz4_compress,
    lz4_decompress, CodecError, EMBED_DIMS,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::time::Instant;

pub const BINARY_CODE_BYTES: usize = EMBED_DIMS / 8; // 32 bytes for 256 dims
pub const MAX_ARCHIVE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MemoryTier {
    Working,
    Semantic,
    Archival,
}

impl MemoryTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Semantic => "semantic",
            Self::Archival => "archival",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "working" => Some(Self::Working),
            "semantic" => Some(Self::Semantic),
            "archival" => Some(Self::Archival),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryItem {
    pub id: String,
    pub workspace_id: String,
    pub title: String,
    pub content: String,
    pub tier: MemoryTier,
    pub tags: Vec<String>,
    pub salience: f64,
    pub token_count: usize,
    pub raw_bytes: usize,
    pub stored_bytes: usize,
    pub access_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryStats {
    pub working_count: usize,
    pub working_tokens: usize,
    pub working_budget_tokens: usize,
    pub semantic_count: usize,
    pub archival_count: usize,
    pub total_count: usize,
    pub archival_saved_bytes: i64,
    pub qdrant_bridge: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemorySearchHit {
    pub item: MemoryItem,
    pub score: f64,
    pub cosine: f64,
    pub lexical: f64,
    pub hamming_similarity: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemorySearchResponse {
    pub results: Vec<MemorySearchHit>,
    pub elapsed_us: u64,
    pub candidates_scanned: usize,
}

/// Pack a 256-d float vector into a 32-byte 1-bit sign code (32x smaller than f32).
pub fn binary_quantize(vec: &[f32]) -> [u8; BINARY_CODE_BYTES] {
    let mut code = [0u8; BINARY_CODE_BYTES];
    for (i, &v) in vec.iter().take(EMBED_DIMS).enumerate() {
        if v >= 0.0 {
            code[i / 8] |= 1 << (i % 8);
        }
    }
    code
}

/// Normalized Hamming similarity in `[0.0, 1.0]` using fast `count_ones` popcount.
pub fn hamming_similarity(a: &[u8], b: &[u8]) -> f64 {
    let len = a.len().min(b.len());
    if len == 0 {
        return 0.0;
    }
    let diff_bits: u32 = a[..len]
        .iter()
        .zip(&b[..len])
        .map(|(&x, &y)| (x ^ y).count_ones())
        .sum();
    let total_bits = (len * 8) as f64;
    1.0 - (diff_bits as f64 / total_bits)
}

/// Tokenize text into lowercase alphanumeric terms for lexical scoring.
fn tokenize(s: &str) -> BTreeSet<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 2)
        .map(str::to_string)
        .collect()
}

pub fn lexical_overlap(
    query_terms: &BTreeSet<String>,
    title: &str,
    content: &str,
    tags: &[String],
) -> f64 {
    if query_terms.is_empty() {
        return 0.0;
    }
    let title_terms = tokenize(title);
    let body_terms = tokenize(content);
    let tag_terms: BTreeSet<String> = tags.iter().flat_map(|t| tokenize(t)).collect();
    let mut hit = 0.0f64;
    for q in query_terms {
        if title_terms.contains(q) || tag_terms.contains(q) {
            hit += 1.0;
        } else if body_terms.contains(q) {
            hit += 0.7;
        }
    }
    (hit / query_terms.len() as f64).clamp(0.0, 1.0)
}

/// Pack a memory entry into TOON + LZ4 archival bytes, returning `(compressed_bytes, raw_json_bytes)`.
pub fn pack_archival(title: &str, content: &str, tags: &[String]) -> (Vec<u8>, usize) {
    let val = serde_json::json!({
        "title": title,
        "content": content,
        "tags": tags,
    });
    let raw_json_len = serde_json::to_string_pretty(&val)
        .map(|s| s.len())
        .unwrap_or(content.len());
    let toon = encode_toon(&val);
    let compressed = lz4_compress(toon.as_bytes());
    (compressed, raw_json_len)
}

/// Unpack a TOON + LZ4 archival blob back into UTF-8 TOON string.
pub fn unpack_archival_toon(blob: &[u8]) -> Result<String, CodecError> {
    let raw = lz4_decompress(blob, MAX_ARCHIVE_BYTES)?;
    String::from_utf8(raw).map_err(|e| CodecError::InvalidPacket(format!("utf8: {e}")))
}

/// Compute token count for a memory item.
pub fn item_tokens(title: &str, content: &str) -> usize {
    estimate_tokens(title) + estimate_tokens(content)
}

/// Choose working-tier item IDs to page out to Semantic so total working tokens fit in `budget`.
/// Never evicts `keep_id` unless it alone exceeds the budget (still kept if it's the only item).
pub fn select_evictions(
    working_items: &[MemoryItem],
    budget_tokens: usize,
    keep_id: &str,
) -> Vec<String> {
    let mut total: usize = working_items.iter().map(|i| i.token_count).sum();
    if total <= budget_tokens {
        return Vec::new();
    }
    let mut candidates: Vec<&MemoryItem> =
        working_items.iter().filter(|i| i.id != keep_id).collect();
    // Evict lowest salience first, then oldest updated_at
    candidates.sort_by(|a, b| {
        a.salience
            .total_cmp(&b.salience)
            .then_with(|| a.updated_at.cmp(&b.updated_at))
    });
    let mut evicted = Vec::new();
    for c in candidates {
        if total <= budget_tokens {
            break;
        }
        total = total.saturating_sub(c.token_count);
        evicted.push(c.id.clone());
    }
    evicted
}

/// Hybrid semantic + 1-bit binary prefilter + lexical search across stored items.
pub fn search_memories(
    items: &[(MemoryItem, Vec<f32>, Vec<u8>)],
    query: &str,
    top_k: usize,
    use_binary_prefilter: bool,
) -> MemorySearchResponse {
    let start = Instant::now();
    let k = top_k.clamp(1, 50);
    let q_vec = embed_text_local(query);
    let q_bin = binary_quantize(&q_vec);
    let q_terms = tokenize(query);

    // Stage 1: fast 1-bit Hamming prefilter when enabled and corpus is larger than 4*k
    let mut pre: Vec<(usize, f64)> = items
        .iter()
        .enumerate()
        .map(|(idx, (_, _, bin))| (idx, hamming_similarity(&q_bin, bin)))
        .collect();

    let shortlist_cap = (k * 4).max(16);
    if use_binary_prefilter && pre.len() > shortlist_cap {
        pre.sort_by(|a, b| b.1.total_cmp(&a.1));
        pre.truncate(shortlist_cap);
    }
    let candidates_scanned = pre.len();

    // Stage 2: exact cosine + lexical + mild salience rerank
    let mut hits: Vec<MemorySearchHit> = pre
        .into_iter()
        .map(|(idx, h_sim)| {
            let (item, vec, _) = &items[idx];
            let cos = cosine_similarity(&q_vec, vec).max(0.0);
            let lex = lexical_overlap(&q_terms, &item.title, &item.content, &item.tags);
            let score =
                0.50 * cos + 0.35 * lex + 0.10 * h_sim + 0.05 * item.salience.clamp(0.0, 1.0);
            MemorySearchHit {
                item: item.clone(),
                score: (score * 10_000.0).round() / 10_000.0,
                cosine: (cos * 10_000.0).round() / 10_000.0,
                lexical: (lex * 10_000.0).round() / 10_000.0,
                hamming_similarity: (h_sim * 10_000.0).round() / 10_000.0,
            }
        })
        .collect();

    hits.sort_by(|a, b| b.score.total_cmp(&a.score));
    hits.truncate(k);

    MemorySearchResponse {
        results: hits,
        elapsed_us: start.elapsed().as_micros() as u64,
        candidates_scanned,
    }
}

pub fn encode_f32_blob(vec: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vec.len() * 4);
    for &v in vec {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

pub fn decode_f32_blob(blob: &[u8]) -> Vec<f32> {
    blob.chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(id: &str, title: &str, content: &str, salience: f64, tokens: usize) -> MemoryItem {
        MemoryItem {
            id: id.into(),
            workspace_id: "ws".into(),
            title: title.into(),
            content: content.into(),
            tier: MemoryTier::Working,
            tags: vec!["octopai".into()],
            salience,
            token_count: tokens,
            raw_bytes: content.len(),
            stored_bytes: content.len(),
            access_count: 0,
            created_at: "2026-12-15T00:00:00Z".into(),
            updated_at: "2026-12-15T00:00:00Z".into(),
        }
    }

    #[test]
    fn binary_quantization_and_hybrid_search() {
        let docs = [
            mk(
                "1",
                "Byzantine consensus",
                "Quorum requires two thirds of validators to sign precommits",
                0.8,
                20,
            ),
            mk(
                "2",
                "Sourdough baking",
                "Ferment flour and water slowly at room temperature",
                0.5,
                20,
            ),
            mk(
                "3",
                "Graphlink compression",
                "Semantic delta pruning reduces vector bandwidth over the mesh",
                0.9,
                20,
            ),
        ];
        let indexed: Vec<_> = docs
            .into_iter()
            .map(|d| {
                let v = embed_text_local(&format!("{} {}", d.title, d.content));
                let b = binary_quantize(&v).to_vec();
                (d, v, b)
            })
            .collect();
        let res = search_memories(&indexed, "Byzantine quorum validators", 2, true);
        assert_eq!(res.results[0].item.id, "1");
        assert!(res.results[0].score > res.results[1].score);

        let blob = encode_f32_blob(&indexed[0].1);
        assert_eq!(decode_f32_blob(&blob), indexed[0].1);
    }

    #[test]
    fn eviction_and_archival_packing() {
        let items = vec![
            mk("low", "a", "a", 0.2, 60),
            mk("high", "b", "b", 0.9, 60),
            mk("new", "c", "c", 0.1, 60),
        ];
        let evicted = select_evictions(&items, 120, "new");
        assert_eq!(evicted, vec!["low".to_string()]);

        let (packed, raw_len) =
            pack_archival("Title", &"repeated context ".repeat(30), &["tag".into()]);
        assert!(packed.len() < raw_len);
        let toon = unpack_archival_toon(&packed).unwrap();
        assert!(toon.contains("Title"));
        assert_eq!(MemoryTier::parse("archival"), Some(MemoryTier::Archival));
        assert_eq!(MemoryTier::parse("nope"), None);
    }
}
