//! Three-tier OS-paged cognitive memory for OctopAI.
//!
//! 1. **Working Context**: Hot, bounded by `working_budget_tokens`. When full,
//!    lowest-salience / oldest entries are automatically paged out to Semantic.
//! 2. **Semantic Memory**: 256-d normalized vectors with a **1-bit binary-quantized
//!    code** (32 bytes, popcount Hamming prefilter inspired by RaBitQ/BQ) + exact
//!    cosine rerank + weighted query-term coverage.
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

fn sanitize_finite(v: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

/// Normalized Hamming similarity in `[0.0, 1.0]` using fast `count_ones` popcount.
/// Returns `0.0` if either slice is empty or lengths differ.
pub fn hamming_similarity(a: &[u8], b: &[u8]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let diff_bits: u32 = a
        .iter()
        .zip(b.iter())
        .map(|(&x, &y)| (x ^ y).count_ones())
        .sum();
    let total_bits = (a.len() * 8) as f64;
    1.0 - (diff_bits as f64 / total_bits)
}

/// Tokenize text into lowercase alphanumeric terms of at least 2 Unicode scalar values.
fn tokenize(s: &str) -> BTreeSet<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2)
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
/// Rejects payloads whose TOON encoding exceeds `MAX_ARCHIVE_BYTES`.
pub fn try_pack_archival(
    title: &str,
    content: &str,
    tags: &[String],
) -> Result<(Vec<u8>, usize), CodecError> {
    let val = serde_json::json!({
        "title": title,
        "content": content,
        "tags": tags,
    });
    let raw_json_len = serde_json::to_string(&val)
        .map(|s| s.len())
        .unwrap_or(content.len());
    let toon = encode_toon(&val);
    if toon.len() > MAX_ARCHIVE_BYTES {
        return Err(CodecError::InvalidPacket(format!(
            "archival payload exceeds maximum size of {MAX_ARCHIVE_BYTES} bytes ({} bytes)",
            toon.len()
        )));
    }
    let compressed = lz4_compress(toon.as_bytes());
    Ok((compressed, raw_json_len))
}

/// Pack a memory entry into TOON + LZ4 archival bytes, returning `(compressed_bytes, raw_json_bytes)`.
pub fn pack_archival(title: &str, content: &str, tags: &[String]) -> (Vec<u8>, usize) {
    try_pack_archival(title, content, tags).unwrap_or_default()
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
    let mut total: usize = working_items
        .iter()
        .map(|i| i.token_count)
        .fold(0usize, usize::saturating_add);
    if total <= budget_tokens {
        return Vec::new();
    }
    let mut candidates: Vec<&MemoryItem> =
        working_items.iter().filter(|i| i.id != keep_id).collect();
    // Evict lowest sanitized salience first, then oldest updated_at
    candidates.sort_by(|a, b| {
        sanitize_finite(a.salience)
            .total_cmp(&sanitize_finite(b.salience))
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
    let q_nonzero = q_vec.iter().any(|&v| v.is_finite() && v != 0.0);
    let q_bin = binary_quantize(&q_vec);
    let q_terms = tokenize(query);

    // Stage 1: fast 1-bit Hamming prefilter when enabled, query is non-zero, and corpus > 4*k
    let mut pre: Vec<(usize, f64)> = items
        .iter()
        .enumerate()
        .map(|(idx, (_, _, bin))| {
            let h = if q_nonzero {
                hamming_similarity(&q_bin, bin)
            } else {
                0.0
            };
            (idx, h)
        })
        .collect();

    let shortlist_cap = (k * 4).max(16);
    if use_binary_prefilter && q_nonzero && pre.len() > shortlist_cap {
        pre.sort_by(|a, b| b.1.total_cmp(&a.1));
        pre.truncate(shortlist_cap);
    }
    let candidates_scanned = pre.len();

    // Stage 2: exact cosine + weighted query-term coverage + mild salience rerank
    let mut hits: Vec<MemorySearchHit> = pre
        .into_iter()
        .map(|(idx, h_sim)| {
            let (item, vec, _) = &items[idx];
            let cos = sanitize_finite(cosine_similarity(&q_vec, vec)).max(0.0);
            let lex = sanitize_finite(lexical_overlap(
                &q_terms,
                &item.title,
                &item.content,
                &item.tags,
            ))
            .clamp(0.0, 1.0);
            let h_sim_clean = sanitize_finite(h_sim).clamp(0.0, 1.0);
            let salience = sanitize_finite(item.salience).clamp(0.0, 1.0);
            let score =
                sanitize_finite(0.50 * cos + 0.35 * lex + 0.10 * h_sim_clean + 0.05 * salience);
            MemorySearchHit {
                item: item.clone(),
                score: (score * 10_000.0).round() / 10_000.0,
                cosine: (cos * 10_000.0).round() / 10_000.0,
                lexical: (lex * 10_000.0).round() / 10_000.0,
                hamming_similarity: (h_sim_clean * 10_000.0).round() / 10_000.0,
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
    if blob.len() % 4 != 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(blob.len() / 4);
    for c in blob.chunks_exact(4) {
        let v = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        if !v.is_finite() {
            return Vec::new();
        }
        out.push(v);
    }
    out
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

    #[test]
    fn sanitizes_non_finite_salience_and_saturates_eviction_totals() {
        let items = vec![
            mk("nan", "a", "a", f64::NAN, usize::MAX),
            mk("high", "b", "b", 0.9, 10),
            mk("keep", "c", "c", 0.5, 10),
        ];
        // NaN salience is sanitized to 0.0, so "nan" is evicted first without overflowing total.
        let evicted = select_evictions(&items, 20, "keep");
        assert_eq!(evicted, vec!["nan".to_string()]);

        let indexed = vec![(
            mk("nan_doc", "hello world", "some content", f64::NAN, 10),
            embed_text_local("hello world"),
            binary_quantize(&embed_text_local("hello world")).to_vec(),
        )];
        let res = search_memories(&indexed, "hello", 5, true);
        assert!(res.results[0].score.is_finite());
    }

    #[test]
    fn memory_edge_cases_unicode_zero_query_hamming_blob_and_archival_limit() {
        // Single-char multibyte Unicode token is excluded by chars().count() >= 2.
        assert!(tokenize("é").is_empty());
        assert_eq!(tokenize("éa").len(), 1);

        // Hamming similarity rejects empty or mismatched lengths.
        assert_eq!(hamming_similarity(&[], &[]), 0.0);
        assert_eq!(hamming_similarity(&[0xff], &[0xff, 0xff]), 0.0);

        // decode_f32_blob rejects misaligned lengths and non-finite floats.
        assert!(decode_f32_blob(&[1, 2, 3]).is_empty());
        let bad_blob = encode_f32_blob(&[1.0, f32::NAN, 2.0]);
        assert!(decode_f32_blob(&bad_blob).is_empty());
        let inf_blob = encode_f32_blob(&[f32::INFINITY]);
        assert!(decode_f32_blob(&inf_blob).is_empty());

        // All-zero query must not award Hamming similarity to empty docs or prefilter them.
        let empty_vec = vec![0.0f32; EMBED_DIMS];
        let empty_bin = binary_quantize(&empty_vec).to_vec();
        let indexed = vec![(mk("e", "", "", 0.0, 1), empty_vec, empty_bin)];
        let res = search_memories(&indexed, "   ", 5, true);
        assert_eq!(res.results[0].hamming_similarity, 0.0);
        assert_eq!(res.results[0].score, 0.0);

        // try_pack_archival rejects oversized TOON payloads and uses compact JSON for raw_json_len.
        let huge = "a".repeat(MAX_ARCHIVE_BYTES + 128);
        assert!(try_pack_archival("t", &huge, &[]).is_err());
        let (_, raw_len) = try_pack_archival("t", "body", &[]).unwrap();
        let compact_len =
            serde_json::to_string(&serde_json::json!({"title":"t","content":"body","tags":[]}))
                .unwrap()
                .len();
        assert_eq!(raw_len, compact_len);
    }
}
