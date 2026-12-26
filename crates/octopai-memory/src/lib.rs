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
    cosine_similarity, embed_text_local, estimate_tokens, lz4_compress, lz4_decompress, CodecError,
    EMBED_DIMS,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

pub const BINARY_CODE_BYTES: usize = EMBED_DIMS / 8; // 32 bytes for 256 dims
pub const MAX_ARCHIVE_BYTES: usize = 4 * 1024 * 1024;
/// Number of distinct query terms the search prefilter looks for in each item: the first
/// `PREFILTER_MAX_QUERY_TERMS` distinct terms in the order they appear in the query. Later
/// terms still count towards the final score of every item that is scored.
pub const PREFILTER_MAX_QUERY_TERMS: usize = 64;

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
    /// Number of items scored in full (cosine, term coverage, salience). Without the prefilter,
    /// or when the query produces an all-zero embedding (for example `"a"` or `"!!!"`, which have
    /// no term of at least two alphanumeric characters), this is the corpus size. With the
    /// prefilter active, this is at most `2 * max(4 * top_k, 16)`.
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
///
/// A zero coordinate is stored as a `1` bit, so two sparse vectors agree on every dimension
/// neither of them uses. `search_memories` therefore compares codes only on the dimensions the
/// query uses (see `masked_hamming_similarity`).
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

/// Bit mask of the dimensions where `vec` is finite and non-zero, in the bit layout of
/// `binary_quantize`.
fn active_mask(vec: &[f32]) -> [u8; BINARY_CODE_BYTES] {
    let mut mask = [0u8; BINARY_CODE_BYTES];
    for (i, &v) in vec.iter().take(EMBED_DIMS).enumerate() {
        if v.is_finite() && v != 0.0 {
            mask[i / 8] |= 1 << (i % 8);
        }
    }
    mask
}

/// Share of the dimensions selected by `mask` on which two sign codes agree, in `[0.0, 1.0]`.
/// Returns `0.0` if the lengths differ or the mask selects nothing.
///
/// With the query's active dimensions as the mask, a document that does not use those
/// dimensions agrees on about half of them, however short it is, and a document that
/// contains the query's features agrees on most of them.
fn masked_hamming_similarity(a: &[u8], b: &[u8], mask: &[u8]) -> f64 {
    if a.len() != b.len() || a.len() != mask.len() {
        return 0.0;
    }
    let selected: u32 = mask.iter().map(|m| m.count_ones()).sum();
    if selected == 0 {
        return 0.0;
    }
    let diff_bits: u32 = a
        .iter()
        .zip(b.iter())
        .zip(mask.iter())
        .map(|((&x, &y), &m)| ((x ^ y) & m).count_ones())
        .sum();
    1.0 - (f64::from(diff_bits) / f64::from(selected))
}

#[cfg(test)]
thread_local! {
    /// Item terms looked up by `matched_query_terms` on this thread. Tests use it to check that
    /// the prefilter's work does not depend on the length of the query.
    static ITEM_TERM_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Call `f` with every term of `text` (using the same rules as `tokenize`), stopping early when
/// `f` returns `false`.
fn for_each_term_while(text: &str, mut f: impl FnMut(&str) -> bool) {
    if text.is_ascii() {
        let mut buf = String::new();
        for raw in text.split(|c: char| !c.is_ascii_alphanumeric()) {
            if raw.len() >= 2 {
                buf.clear();
                buf.push_str(raw);
                buf.make_ascii_lowercase();
                if !f(&buf) {
                    return;
                }
            }
        }
        return;
    }
    let lower = text.to_lowercase();
    for term in lower.split(|c: char| !c.is_alphanumeric()) {
        if term.chars().count() >= 2 && !f(term) {
            return;
        }
    }
}

/// Map the first `PREFILTER_MAX_QUERY_TERMS` distinct terms of `query`, in order of
/// appearance, to bit positions `0..PREFILTER_MAX_QUERY_TERMS`.
fn query_term_bits(query: &str) -> BTreeMap<String, u32> {
    let mut bits = BTreeMap::new();
    for_each_term_while(query, |term| {
        if !bits.contains_key(term) {
            bits.insert(term.to_string(), bits.len() as u32);
        }
        bits.len() < PREFILTER_MAX_QUERY_TERMS
    });
    bits
}

/// Number of distinct query terms (from `query_term_bits`) found in the title, content, or
/// tags of `item`. One pass over the item's text with one map lookup per item term, stopping
/// early once every query term has been seen, so the cost does not grow with the number of query
/// terms.
fn matched_query_terms(item: &MemoryItem, query_bits: &BTreeMap<String, u32>) -> u32 {
    if query_bits.is_empty() {
        return 0;
    }
    let all_mask = if query_bits.len() >= u64::BITS as usize {
        u64::MAX
    } else {
        (1u64 << query_bits.len()) - 1
    };
    let mut seen = 0u64;
    let mut scan = |text: &str| -> bool {
        if seen == all_mask {
            return true;
        }
        for_each_term_while(text, |term| {
            #[cfg(test)]
            ITEM_TERM_LOOKUPS.with(|n| n.set(n.get() + 1));
            if let Some(&bit) = query_bits.get(term) {
                seen |= 1u64 << bit;
            }
            seen != all_mask
        });
        seen == all_mask
    };
    if scan(&item.title) || scan(&item.content) {
        return seen.count_ones();
    }
    for tag in &item.tags {
        if scan(tag) {
            break;
        }
    }
    seen.count_ones()
}

/// Cut `scored` (item index, sign-code agreement with the query) to at most `2 * shortlist`
/// candidates: the `shortlist` items with the highest agreement, plus up to `shortlist` of the
/// remaining items that contain a query term, preferring items that contain more distinct
/// query terms, then higher agreement, then lower index.
fn prefilter_candidates(
    items: &[(MemoryItem, Vec<f32>, Vec<u8>)],
    mut scored: Vec<(usize, f64)>,
    query: &str,
    shortlist: usize,
) -> Vec<(usize, f64)> {
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    let rest = scored.split_off(shortlist.min(scored.len()));
    let query_bits = query_term_bits(query);
    if query_bits.is_empty() || shortlist == 0 {
        return scored;
    }
    let mut matched: Vec<(u32, usize, f64)> = rest
        .into_iter()
        .filter_map(|(idx, agreement)| {
            let terms = matched_query_terms(&items[idx].0, &query_bits);
            (terms > 0).then_some((terms, idx, agreement))
        })
        .collect();
    let best_first = |a: &(u32, usize, f64), b: &(u32, usize, f64)| {
        b.0.cmp(&a.0)
            .then_with(|| b.2.total_cmp(&a.2))
            .then_with(|| a.1.cmp(&b.1))
    };
    if matched.len() > shortlist {
        matched.select_nth_unstable_by(shortlist - 1, best_first);
        matched.truncate(shortlist);
    }
    matched.sort_by(best_first);
    scored.extend(
        matched
            .into_iter()
            .map(|(_, idx, agreement)| (idx, agreement)),
    );
    scored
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
    let toon = octopai_codec::try_encode_toon(&val)
        .map_err(|e| CodecError::InvalidPacket(format!("toon: {e}")))?;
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
///
/// An entry whose TOON encoding exceeds `MAX_ARCHIVE_BYTES` cannot be archived. For such an
/// entry this function returns an empty blob and `0`, which `unpack_archival_toon` rejects.
/// Use `try_pack_archival` to get the error instead.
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
///
/// Let `shortlist = max(4 * top_k, 16)`. With `use_binary_prefilter`, a corpus of more than
/// `2 * shortlist` items is cut before scoring to at most `2 * shortlist` candidates:
/// - the `shortlist` items whose sign codes agree best with the query on the dimensions the
///   query uses, and
/// - up to `shortlist` further items that contain one of the first
///   `PREFILTER_MAX_QUERY_TERMS` distinct query terms, taking the items that contain the most
///   distinct terms first (ties: better sign-code agreement, then earlier position in `items`).
///
/// Finding those items is one pass over the text of the items outside the first group, with
/// one lookup per item term, whatever the length of the query. A smaller corpus is scored in
/// full, as it is without the prefilter. The prefilter never scores more items than a search
/// without it. The reported `hamming_similarity` is the sign-code agreement described above.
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
    let q_mask = active_mask(&q_vec);
    let q_terms = tokenize(query);

    // Stage 1: fast 1-bit prefilter when enabled, query is non-zero, and corpus > 2 * shortlist
    let mut pre: Vec<(usize, f64)> = items
        .iter()
        .enumerate()
        .map(|(idx, (_, _, bin))| {
            let h = if q_nonzero {
                masked_hamming_similarity(&q_bin, bin, &q_mask)
            } else {
                0.0
            };
            (idx, h)
        })
        .collect();

    let shortlist_cap = (k * 4).max(16);
    if use_binary_prefilter && q_nonzero && pre.len() > 2 * shortlist_cap {
        pre = prefilter_candidates(items, pre, query, shortlist_cap);
    }
    let candidates_scanned = pre.len();

    // Stage 2: exact cosine + weighted query-term coverage + mild salience rerank
    // Items are cloned only for the hits that are returned, so a search never copies the corpus.
    let round4 = |x: f64| (x * 10_000.0).round() / 10_000.0;
    let mut ranked: Vec<(usize, f64, f64, f64, f64)> = pre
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
            (
                idx,
                round4(score),
                round4(cos),
                round4(lex),
                round4(h_sim_clean),
            )
        })
        .collect();

    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    ranked.truncate(k);
    let hits = ranked
        .into_iter()
        .map(
            |(idx, score, cosine, lexical, hamming_similarity)| MemorySearchHit {
                item: items[idx].0.clone(),
                score,
                cosine,
                lexical,
                hamming_similarity,
            },
        )
        .collect();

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
    if !blob.len().is_multiple_of(4) {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(blob.len() / 4);
    for c in blob.as_chunks::<4>().0 {
        let v = f32::from_le_bytes(*c);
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
        // The infallible wrapper reports the same condition as an empty blob that cannot be read back.
        let (blob, raw_len) = pack_archival("t", &huge, &[]);
        assert!(blob.is_empty());
        assert_eq!(raw_len, 0);
        assert!(unpack_archival_toon(&blob).is_err());
        let (_, raw_len) = try_pack_archival("t", "body", &[]).unwrap();
        let compact_len =
            serde_json::to_string(&serde_json::json!({"title":"t","content":"body","tags":[]}))
                .unwrap()
                .len();
        assert_eq!(raw_len, compact_len);
    }

    fn indexed(item: MemoryItem) -> (MemoryItem, Vec<f32>, Vec<u8>) {
        let v = embed_text_local(&format!("{} {}", item.title, item.content));
        let b = binary_quantize(&v).to_vec();
        (item, v, b)
    }

    #[test]
    fn prefilter_keeps_a_long_relevant_document_when_the_corpus_exceeds_the_shortlist() {
        let mut corpus = Vec::new();
        for i in 0..60 {
            corpus.push(indexed(mk(
                &format!("short-{i}"),
                &format!("memo{i}"),
                "ok",
                0.5,
                2,
            )));
        }
        let filler: Vec<String> = (0..160).map(|i| format!("term{i} detail{i}")).collect();
        let long = format!(
            "Byzantine quorum validators must sign precommits. {}",
            filler.join(" ")
        );
        corpus.push(indexed(mk(
            "relevant-long",
            "Consensus design notes",
            &long,
            0.5,
            400,
        )));
        let query = "byzantine quorum validators";

        let full = search_memories(&corpus, query, 5, false);
        assert_eq!(full.candidates_scanned, corpus.len());
        assert_eq!(full.results[0].item.id, "relevant-long");

        let filtered = search_memories(&corpus, query, 5, true);
        assert!(
            filtered.candidates_scanned < corpus.len(),
            "the prefilter must have cut the corpus ({} candidates)",
            filtered.candidates_scanned
        );
        assert_eq!(
            filtered.results[0].item.id,
            "relevant-long",
            "prefilter results: {:?}",
            filtered
                .results
                .iter()
                .map(|h| (h.item.id.as_str(), h.score))
                .collect::<Vec<_>>()
        );
        assert_eq!(filtered.results[0].score, full.results[0].score);
    }

    /// 3,000 short items that all mention "report", plus one long item that mentions every
    /// query term, placed in the middle.
    fn common_term_corpus() -> Vec<(MemoryItem, Vec<f32>, Vec<u8>)> {
        let mut corpus: Vec<_> = (0..3_000)
            .map(|i| {
                indexed(mk(
                    &format!("r-{i}"),
                    &format!("memo {i}"),
                    "weekly report",
                    0.5,
                    3,
                ))
            })
            .collect();
        let filler: Vec<String> = (0..60).map(|i| format!("line{i} amount{i}")).collect();
        corpus.insert(
            1_717,
            indexed(mk(
                "best",
                "Quarterly revenue report",
                &filler.join(" "),
                0.5,
                300,
            )),
        );
        corpus
    }

    #[test]
    fn prefilter_scores_at_most_twice_the_shortlist_when_every_item_mentions_a_query_term() {
        let corpus = common_term_corpus();
        let top_k = 5;
        let shortlist = 20; // max(4 * top_k, 16)

        for query in ["quarterly revenue report", "report"] {
            let off = search_memories(&corpus, query, top_k, false);
            assert_eq!(off.candidates_scanned, corpus.len());
            let on = search_memories(&corpus, query, top_k, true);
            assert!(
                on.candidates_scanned <= 2 * shortlist,
                "query {query:?}: {} of {} items scored with the prefilter on",
                on.candidates_scanned,
                corpus.len()
            );
            assert!(on.candidates_scanned <= off.candidates_scanned);
            assert_eq!(on.results.len(), top_k);
        }

        // The one item that mentions all three query terms is kept and ranked first, exactly
        // as without the prefilter.
        let query = "quarterly revenue report";
        let off = search_memories(&corpus, query, top_k, false);
        let on = search_memories(&corpus, query, top_k, true);
        let top = |r: &MemorySearchResponse| -> Vec<(String, f64)> {
            r.results
                .iter()
                .map(|h| (h.item.id.clone(), h.score))
                .collect()
        };
        assert_eq!(off.results[0].item.id, "best", "{:?}", top(&off));
        assert_eq!(on.results[0].item.id, "best", "{:?}", top(&on));
        assert_eq!(on.results[0].score, off.results[0].score);
    }

    fn lookups_during(
        search: impl FnOnce() -> MemorySearchResponse,
    ) -> (usize, MemorySearchResponse) {
        ITEM_TERM_LOOKUPS.with(|n| n.set(0));
        let res = search();
        (ITEM_TERM_LOOKUPS.with(|n| n.get()), res)
    }

    #[test]
    fn prefilter_work_does_not_grow_with_the_number_of_query_terms() {
        // 2,000 items of the same size: two terms in the title, two in the content, one tag.
        let corpus: Vec<_> = (0..2_000)
            .map(|i| {
                indexed(mk(
                    &format!("n-{i}"),
                    &format!("note {i:04}"),
                    "plain text",
                    0.5,
                    4,
                ))
            })
            .collect();
        let top_k = 5;
        let shortlist = 20;
        let outside_shortlist = corpus.len() - shortlist;

        // 4,000 distinct terms, none of which occurs in any item.
        let long_query: String = (0..4_000).map(|i| format!("zq{i:05} ")).collect();
        assert!(long_query.len() >= 32_000);
        assert_eq!(
            query_term_bits(&long_query).len(),
            PREFILTER_MAX_QUERY_TERMS
        );

        let (long_lookups, long_on) =
            lookups_during(|| search_memories(&corpus, &long_query, top_k, true));
        let (short_lookups, short_on) =
            lookups_during(|| search_memories(&corpus, "zq00000", top_k, true));
        // One pass over the items outside the shortlist. Each has five terms (two in the title,
        // two in the content, one tag set by `mk`), and each term is looked up once.
        assert_eq!(long_lookups, 5 * outside_shortlist);
        assert_eq!(short_lookups, long_lookups);
        // Nothing matches, so only the shortlist is scored.
        assert_eq!(long_on.candidates_scanned, shortlist);
        assert_eq!(short_on.candidates_scanned, shortlist);

        // Without the prefilter no item is pre-scanned and every item is scored.
        let (off_lookups, long_off) =
            lookups_during(|| search_memories(&corpus, &long_query, top_k, false));
        assert_eq!(off_lookups, 0);
        assert_eq!(long_off.candidates_scanned, corpus.len());
        assert!(long_on.candidates_scanned <= long_off.candidates_scanned);

        // A corpus of at most twice the shortlist is scored in full with no pre-scan.
        let small = &corpus[..2 * shortlist];
        let (small_lookups, small_on) =
            lookups_during(|| search_memories(small, &long_query, top_k, true));
        assert_eq!(small_lookups, 0);
        assert_eq!(small_on.candidates_scanned, small.len());
    }

    #[test]
    fn prefilter_looks_for_the_first_64_distinct_query_terms() {
        let terms: Vec<String> = (0..70).map(|i| format!("qt{i:02}")).collect();
        // Repeats do not use up places: the 64th distinct term is still "qt63".
        let query = format!("qt00 qt00 QT01 {}", terms.join(", "));
        let bits = query_term_bits(&query);
        assert_eq!(bits.len(), 64);
        assert_eq!(bits.get("qt00"), Some(&0));
        assert_eq!(bits.get("qt01"), Some(&1));
        assert_eq!(bits.get("qt63"), Some(&63));
        assert!(!bits.contains_key("qt64"));

        let item = |content: &str| mk("x", "untitled", content, 0.5, 4);
        assert_eq!(matched_query_terms(&item("has qt63 once"), &bits), 1);
        assert_eq!(matched_query_terms(&item("qt63 QT63 qt00, qt10"), &bits), 3);
        assert_eq!(matched_query_terms(&item("only qt64 and qt69"), &bits), 0);
        // Whole terms only: "qt6" and "xqt63" are different terms.
        assert_eq!(matched_query_terms(&item("qt6 xqt63 qt630"), &bits), 0);
        // Titles and tags count too.
        let mut tagged = mk("y", "qt02 notes", "nothing", 0.5, 4);
        tagged.tags = vec!["qt03".into(), "other".into()];
        assert_eq!(matched_query_terms(&tagged, &bits), 2);
    }

    #[test]
    fn prefilter_prefers_items_that_contain_more_distinct_query_terms() {
        // 300 items contain one query term, 30 contain two, 3 contain three. The sign codes
        // are identical and useless here, so only the term counts decide who is kept.
        let flat_code = vec![0xffu8; BINARY_CODE_BYTES];
        let flat_vec = vec![0.0f32; EMBED_DIMS];
        let mut corpus = Vec::new();
        for i in 0..333 {
            let content = match i {
                i if i % 111 == 7 => "alpha beta gamma",
                i if i % 11 == 3 => "alpha beta",
                _ => "alpha",
            };
            corpus.push((
                mk(&format!("d-{i}"), "untitled", content, 0.5, 3),
                flat_vec.clone(),
                flat_code.clone(),
            ));
        }
        let scored: Vec<(usize, f64)> = (0..corpus.len()).map(|i| (i, 0.5)).collect();
        let shortlist = 20;
        let kept = prefilter_candidates(&corpus, scored.clone(), "alpha beta gamma", shortlist);
        assert_eq!(kept.len(), 2 * shortlist);
        // First group: the first 20 by position (all agreements are equal).
        assert_eq!(
            kept[..shortlist].iter().map(|c| c.0).collect::<Vec<_>>(),
            (0..shortlist).collect::<Vec<_>>()
        );
        // Second group: all three-term items, then two-term items in position order.
        let three: Vec<usize> = (shortlist..333).filter(|i| i % 111 == 7).collect();
        let two: Vec<usize> = (shortlist..333)
            .filter(|i| i % 111 != 7 && i % 11 == 3)
            .collect();
        assert_eq!(three, vec![118, 229]);
        let expected: Vec<usize> = three
            .iter()
            .chain(two.iter())
            .copied()
            .take(shortlist)
            .collect();
        assert_eq!(
            kept[shortlist..].iter().map(|c| c.0).collect::<Vec<_>>(),
            expected
        );
        // Same input, same output.
        assert_eq!(
            prefilter_candidates(&corpus, scored, "alpha beta gamma", shortlist),
            kept
        );
    }

    #[test]
    fn hamming_similarity_does_not_reward_documents_for_being_empty() {
        let query = "byzantine quorum validators";
        let q_vec = embed_text_local(query);
        let active = q_vec.iter().filter(|v| **v != 0.0).count();
        let positive = q_vec.iter().filter(|v| **v > 0.0).count();
        assert!(active > 0 && active < EMBED_DIMS / 2);

        let corpus = vec![
            indexed(mk("empty", "", "", 0.0, 1)),
            indexed(mk("same", "", query, 0.0, 3)),
        ];
        let res = search_memories(&corpus, query, 5, true);
        let sim = |id: &str| {
            res.results
                .iter()
                .find(|h| h.item.id == id)
                .unwrap()
                .hamming_similarity
        };
        // A document with the same text agrees on every dimension the query uses.
        assert_eq!(sim("same"), 1.0);
        // An empty document has an all-ones code. It agrees only where the query happens to be
        // positive, so its similarity is that fraction and not "nearly identical".
        let expected = positive as f64 / active as f64;
        assert!(
            (sim("empty") - expected).abs() < 1e-4,
            "empty document similarity {} but {positive} of {active} query dimensions are positive",
            sim("empty")
        );
    }

    #[test]
    fn prefilter_stops_early_once_query_terms_or_64_term_cap_are_met() {
        // 64 distinct query terms must not shift-overflow and stops scanning after the 64th term.
        let mut terms: Vec<String> = (0..120).map(|i| format!("term{i:03}")).collect();
        let query_64_plus = terms.join(" ");
        let bits = query_term_bits(&query_64_plus);
        assert_eq!(bits.len(), PREFILTER_MAX_QUERY_TERMS);
        for i in 0..PREFILTER_MAX_QUERY_TERMS {
            assert!(bits.contains_key(&format!("term{i:03}")));
        }

        // Item containing all 64 terms at the start plus 500 filler words exits early once all
        // 64 bits are set.
        terms.truncate(PREFILTER_MAX_QUERY_TERMS);
        let mut body = terms.join(" ");
        body.push_str(&" fillerword".repeat(500));
        let item = mk("all64", "", &body, 0.5, 1);
        ITEM_TERM_LOOKUPS.with(|n| n.set(0));
        let matched = matched_query_terms(&item, &bits);
        let lookups = ITEM_TERM_LOOKUPS.with(|n| n.get());
        assert_eq!(matched, PREFILTER_MAX_QUERY_TERMS as u32);
        assert_eq!(lookups, PREFILTER_MAX_QUERY_TERMS);

        // Single-term query stops on the very first matching token in the title.
        let one_bit = query_term_bits("needle");
        let hay = mk("one", "needle", &" haystack".repeat(500), 0.5, 1);
        ITEM_TERM_LOOKUPS.with(|n| n.set(0));
        assert_eq!(matched_query_terms(&hay, &one_bit), 1);
        assert_eq!(ITEM_TERM_LOOKUPS.with(|n| n.get()), 1);

        // Zero-embedding queries skip the prefilter and scan the whole corpus.
        let corpus: Vec<_> = (0..100)
            .map(|i| indexed(mk(&format!("m{i}"), "title", "content", 0.5, 1)))
            .collect();
        let res = search_memories(&corpus, "!!!", 5, true);
        assert_eq!(res.candidates_scanned, corpus.len());

        // Contextual Unicode casing (Greek final sigma before a combining mark) matches tokenize.
        let greek = "ΑΣ\u{0301}Α";
        let expected_tokens = tokenize(greek);
        let got_tokens: BTreeSet<String> = query_term_bits(greek).into_keys().collect();
        assert_eq!(got_tokens, expected_tokens);
    }

    #[test]
    fn hamming_similarity_covers_identical_opposite_partial_and_invalid_slices() {
        assert_eq!(hamming_similarity(&[], &[]), 0.0);
        assert_eq!(hamming_similarity(&[0xFF], &[0xFF, 0x00]), 0.0);
        assert_eq!(hamming_similarity(&[0xAA, 0x55], &[0xAA, 0x55]), 1.0);
        assert_eq!(hamming_similarity(&[0xFF, 0x00], &[0x00, 0xFF]), 0.0);
        assert_eq!(hamming_similarity(&[0xF0], &[0x00]), 0.5);
        assert_eq!(
            hamming_similarity(&[0b1111_1110], &[0b1111_1111]),
            7.0 / 8.0
        );
    }
}
