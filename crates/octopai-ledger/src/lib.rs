//! KeyExchange economic layer primitives for OctopAI.
//!
//! - Exact integer accounting in micro-KEX (`1 KEX = 1_000_000 ukex`), using `i128`
//!   for overflow-safe invariant summation (`sum(debits) == sum(credits)`).
//! - Immutable `BLAKE3` hash-chained journal entries signed with `Ed25519`.
//! - **AP2-style** signed spending mandates (total ceiling, per-tx ceiling,
//!   allowed categories, expiry, revocation).
//! - **x402** HTTP `402 Payment Required` challenge/receipt encoding (`PAYMENT-REQUIRED`).
//! - Dynamic scarcity & compute pricing plus 5% parent-provenance royalty splitting.
//! - **Substrate / Polkadot-SDK-ready** hybrid-signed (`Ed25519 + ML-DSA-65`) Merkle anchor.

#![forbid(unsafe_code)]

use base64::engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD};
use base64::Engine;
use chrono::{DateTime, Utc};
use octopai_crypto::{
    blake3_domain_hex, did_key_from_ed25519, fingerprint, merkle_root_hex, verify_ed25519_hex,
    verify_hybrid_strict, Ed25519Identity, HybridIdentity, HybridSignature,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

/// Number of micro-KEX (`ukex`) in `1.000000 KEX`.
pub const UKEX_PER_KEX: i64 = 1_000_000;
/// Genesis `prev_hash` for sequence 1 in a new ledger journal.
pub const LEDGER_GENESIS_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";
/// Combined parent-provenance royalty pool in basis points (`500` = `5.00%`).
pub const PARENT_ROYALTY_BPS: i64 = 500; // 5.00%
/// Maximum single-entry amount (`1,000,000,000 KEX`), safely within IEEE 754 `MAX_SAFE_INTEGER`.
pub const MAX_SAFE_AMOUNT_UKEX: i64 = 1_000_000_000_000_000; // 1B KEX, well within JS MAX_SAFE_INTEGER

/// Errors returned by double-entry ledger, mandate, and x402 payment-token operations.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum LedgerError {
    #[error("amount must be between 1 and {MAX_SAFE_AMOUNT_UKEX} ukex")]
    InvalidAmount,
    #[error("source and destination accounts must be non-empty")]
    InvalidAccount,
    #[error("source and destination accounts must differ")]
    SelfTransfer,
    #[error("insufficient balance: have {available} ukex, need {required} ukex")]
    InsufficientBalance { available: i64, required: i64 },
    #[error("mandate rejected: {0}")]
    MandateRejected(String),
    #[error("cryptographic error: {0}")]
    Crypto(String),
}

/// Format micro-KEX as a fixed 6-decimal KEX string (e.g. `100.000000`).
pub fn format_kex(ukex: i64) -> String {
    let neg = ukex < 0;
    let abs = (ukex as i128).unsigned_abs();
    let whole = abs / (UKEX_PER_KEX as u128);
    let frac = abs % (UKEX_PER_KEX as u128);
    if neg {
        format!("-{whole}.{frac:06}")
    } else {
        format!("{whole}.{frac:06}")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub label: String,
    pub kind: String, // "reserve" | "operator" | "arm" | "escrow" | "slash_pool" | "workspace"
    pub workspace_id: String,
    pub balance_ukex: i64,
    pub balance_kex: String,
    pub allow_negative: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LedgerEntry {
    pub seq: i64,
    pub id: String,
    pub debit_account: String,
    pub credit_account: String,
    pub amount_ukex: i64,
    pub amount_kex: String,
    pub kind: String, // "genesis" | "transfer" | "escrow_hold" | "escrow_release" | "escrow_void" | "purchase" | "royalty" | "slash"
    pub memo: String,
    pub ref_id: Option<String>,
    pub mandate_id: Option<String>,
    pub prev_hash: String,
    pub entry_hash: String,
    pub signature_hex: String,
    pub created_at: String,
}

/// Compute the domain-separated `BLAKE3` hash (`octopai.ledger.entry.v2`) for a ledger entry.
///
/// Every field that is stored and not derived from another is covered, including `ref_id` and
/// `mandate_id`. An absent value and an empty one hash differently.
#[allow(clippy::too_many_arguments)]
pub fn compute_entry_hash(
    seq: i64,
    id: &str,
    debit_account: &str,
    credit_account: &str,
    amount_ukex: i64,
    kind: &str,
    memo: &str,
    ref_id: Option<&str>,
    mandate_id: Option<&str>,
    prev_hash: &str,
    created_at: &str,
) -> String {
    let present = |v: Option<&str>| [u8::from(v.is_some())];
    blake3_domain_hex(
        "octopai.ledger.entry.v2",
        &[
            &seq.to_le_bytes(),
            id.as_bytes(),
            debit_account.as_bytes(),
            credit_account.as_bytes(),
            &amount_ukex.to_le_bytes(),
            kind.as_bytes(),
            memo.as_bytes(),
            &present(ref_id),
            ref_id.unwrap_or_default().as_bytes(),
            &present(mandate_id),
            mandate_id.unwrap_or_default().as_bytes(),
            prev_hash.as_bytes(),
            created_at.as_bytes(),
        ],
    )
}

/// Compute the hash that releases before 2.0.0 gave a ledger entry (`octopai.ledger.entry.v1`).
///
/// It leaves out `ref_id` and `mandate_id`. Use it only to check old entries: they keep their
/// hash and signature, because receipts and exported anchors refer to them.
#[allow(clippy::too_many_arguments)]
pub fn compute_entry_hash_v1(
    seq: i64,
    id: &str,
    debit_account: &str,
    credit_account: &str,
    amount_ukex: i64,
    kind: &str,
    memo: &str,
    prev_hash: &str,
    created_at: &str,
) -> String {
    blake3_domain_hex(
        "octopai.ledger.entry.v1",
        &[
            &seq.to_le_bytes(),
            id.as_bytes(),
            debit_account.as_bytes(),
            credit_account.as_bytes(),
            &amount_ukex.to_le_bytes(),
            kind.as_bytes(),
            memo.as_bytes(),
            prev_hash.as_bytes(),
            created_at.as_bytes(),
        ],
    )
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Escrow {
    pub id: String,
    pub task_id: String,
    pub payer_account: String,
    pub payee_account: Option<String>,
    pub amount_ukex: i64,
    pub status: String, // "pending" | "committed" | "voided"
    pub created_at: String,
    pub resolved_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LedgerInvariant {
    pub balanced: bool,
    pub total_debits_ukex: String,
    pub total_credits_ukex: String,
    pub net_account_sum_ukex: String,
    pub entries_count: usize,
    pub head_hash: String,
    pub chain_valid: bool,
    pub signatures_verified: usize,
    /// Entries written by a release before 2.0.0, whose hash does not cover `ref_id` and
    /// `mandate_id`. They are accepted anywhere in the chain: each needs the node's signature, and
    /// refusing them would leave a node unready for good if 1.x ever ran on its database again.
    #[serde(default)]
    pub legacy_hash_entries: usize,
    pub issues: Vec<String>,
}

/// Verify double-entry conservation (using `i128`), BLAKE3 hash chain, and Ed25519 signatures.
pub fn verify_ledger(
    accounts: &[Account],
    entries: &[LedgerEntry],
    signer_pubkey_hex: &str,
) -> LedgerInvariant {
    let mut issues = Vec::new();
    let mut total_debits: i128 = 0;
    let mut total_credits: i128 = 0;
    let mut expected_prev = LEDGER_GENESIS_HASH.to_string();
    let mut sigs_verified = 0usize;
    let mut legacy_hash_entries = 0usize;
    let mut replayed_balances: BTreeMap<&str, i128> = BTreeMap::new();
    let mut seen_entry_ids: BTreeSet<&str> = BTreeSet::new();

    for (idx, e) in entries.iter().enumerate() {
        let expected_seq = (idx as i64) + 1;
        if e.seq != expected_seq {
            issues.push(format!(
                "sequence gap: expected {expected_seq}, got {}",
                e.seq
            ));
        }
        if !seen_entry_ids.insert(e.id.as_str()) {
            issues.push(format!("duplicate entry id {}", e.id));
        }
        if e.amount_ukex <= 0 {
            issues.push(format!("entry {} has non-positive amount", e.seq));
        } else if e.amount_ukex > MAX_SAFE_AMOUNT_UKEX {
            issues.push(format!(
                "entry {} amount {} exceeds MAX_SAFE_AMOUNT_UKEX ({MAX_SAFE_AMOUNT_UKEX})",
                e.seq, e.amount_ukex
            ));
        }
        let expected_amount_kex = format_kex(e.amount_ukex);
        if e.amount_kex != expected_amount_kex {
            issues.push(format!(
                "entry {} amount_kex '{}' does not match amount_ukex ({expected_amount_kex})",
                e.seq, e.amount_kex
            ));
        }
        if e.debit_account == e.credit_account {
            issues.push(format!(
                "entry {} has identical debit and credit account",
                e.seq
            ));
        }
        total_debits += e.amount_ukex as i128;
        total_credits += e.amount_ukex as i128;
        *replayed_balances
            .entry(e.debit_account.as_str())
            .or_insert(0) -= e.amount_ukex as i128;
        *replayed_balances
            .entry(e.credit_account.as_str())
            .or_insert(0) += e.amount_ukex as i128;
        if e.prev_hash != expected_prev {
            issues.push(format!("entry {} prev_hash mismatch", e.seq));
        }
        let current = compute_entry_hash(
            e.seq,
            &e.id,
            &e.debit_account,
            &e.credit_account,
            e.amount_ukex,
            &e.kind,
            &e.memo,
            e.ref_id.as_deref(),
            e.mandate_id.as_deref(),
            &e.prev_hash,
            &e.created_at,
        );
        // The two hashes use different domains, so an entry cannot pass as the other kind: a
        // changed reference on a new entry matches neither.
        if e.entry_hash != current {
            let before_2_0 = compute_entry_hash_v1(
                e.seq,
                &e.id,
                &e.debit_account,
                &e.credit_account,
                e.amount_ukex,
                &e.kind,
                &e.memo,
                &e.prev_hash,
                &e.created_at,
            );
            if e.entry_hash == before_2_0 {
                legacy_hash_entries += 1;
            } else {
                issues.push(format!("entry {} hash mismatch", e.seq));
            }
        }
        if verify_ed25519_hex(signer_pubkey_hex, e.entry_hash.as_bytes(), &e.signature_hex).is_ok()
        {
            sigs_verified += 1;
        } else {
            issues.push(format!("entry {} invalid signature", e.seq));
        }
        expected_prev = e.entry_hash.clone();
    }

    let net_sum: i128 = accounts.iter().map(|a| a.balance_ukex as i128).sum();
    if net_sum != 0 {
        issues.push(format!(
            "account balances do not sum to zero (net={net_sum} ukex)"
        ));
    }
    let mut account_map: BTreeMap<&str, i128> = BTreeMap::new();
    for a in accounts {
        if account_map
            .insert(a.id.as_str(), a.balance_ukex as i128)
            .is_some()
        {
            issues.push(format!("duplicate account id {}", a.id));
        }
        let expected_bal_kex = format_kex(a.balance_ukex);
        if a.balance_kex != expected_bal_kex {
            issues.push(format!(
                "account {} balance_kex '{}' does not match balance_ukex ({expected_bal_kex})",
                a.id, a.balance_kex
            ));
        }
        if !a.allow_negative && a.balance_ukex < 0 {
            issues.push(format!(
                "account {} has negative balance {}",
                a.id, a.balance_ukex
            ));
        }
        let expected_bal = replayed_balances.get(a.id.as_str()).copied().unwrap_or(0);
        if a.balance_ukex as i128 != expected_bal {
            issues.push(format!(
                "account {} balance {} does not match journal replay {}",
                a.id, a.balance_ukex, expected_bal
            ));
        }
    }
    for (acct_id, bal) in &replayed_balances {
        if !account_map.contains_key(acct_id) && *bal != 0 {
            issues.push(format!(
                "journal references missing account {acct_id} with non-zero balance {bal}"
            ));
        }
    }

    let balanced = total_debits == total_credits && net_sum == 0;
    LedgerInvariant {
        balanced,
        total_debits_ukex: total_debits.to_string(),
        total_credits_ukex: total_credits.to_string(),
        net_account_sum_ukex: net_sum.to_string(),
        entries_count: entries.len(),
        head_hash: expected_prev,
        chain_valid: issues.is_empty(),
        signatures_verified: sigs_verified,
        legacy_hash_entries,
        issues,
    }
}

/// AP2-style signed spending mandate delegating bounded authority to an agent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Mandate {
    pub id: String,
    pub workspace_id: String,
    pub label: String,
    pub account_id: String,
    pub max_total_ukex: i64,
    pub max_per_tx_ukex: i64,
    pub spent_ukex: i64,
    pub remaining_ukex: i64,
    pub allowed_categories: Vec<String>,
    pub status: String, // "active" | "revoked" | "expired"
    pub expires_at: String,
    pub signature_hex: String,
    pub created_at: String,
}

#[allow(clippy::too_many_arguments)]
pub fn mandate_sign_bytes(
    id: &str,
    workspace_id: &str,
    account_id: &str,
    max_total_ukex: i64,
    max_per_tx_ukex: i64,
    allowed_categories: &[String],
    expires_at: &str,
) -> Vec<u8> {
    let mut cats = allowed_categories.to_vec();
    cats.sort();
    serde_json::json!({
        "protocol": "ap2-intent-mandate/1.0",
        "id": id,
        "workspace_id": workspace_id,
        "account_id": account_id,
        "max_total_ukex": max_total_ukex,
        "max_per_tx_ukex": max_per_tx_ukex,
        "allowed_categories": cats,
        "expires_at": expires_at,
    })
    .to_string()
    .into_bytes()
}

pub fn check_mandate(
    mandate: &Mandate,
    account_id: &str,
    amount_ukex: i64,
    category: &str,
    signer_pubkey_hex: &str,
    now: DateTime<Utc>,
) -> Result<(), LedgerError> {
    if mandate.status != "active" {
        return Err(LedgerError::MandateRejected(format!(
            "mandate is {}",
            mandate.status
        )));
    }
    if !(1..=MAX_SAFE_AMOUNT_UKEX).contains(&amount_ukex) {
        return Err(LedgerError::InvalidAmount);
    }
    if mandate.max_total_ukex <= 0 || mandate.max_per_tx_ukex <= 0 || mandate.spent_ukex < 0 {
        return Err(LedgerError::MandateRejected(
            "mandate has invalid bounds".into(),
        ));
    }
    if mandate.account_id != account_id {
        return Err(LedgerError::MandateRejected(
            "mandate does not cover this account".into(),
        ));
    }
    let exp = DateTime::parse_from_rfc3339(&mandate.expires_at)
        .map_err(|_| LedgerError::MandateRejected("invalid expiry".into()))?
        .with_timezone(&Utc);
    if now >= exp {
        return Err(LedgerError::MandateRejected("mandate has expired".into()));
    }
    let msg = mandate_sign_bytes(
        &mandate.id,
        &mandate.workspace_id,
        &mandate.account_id,
        mandate.max_total_ukex,
        mandate.max_per_tx_ukex,
        &mandate.allowed_categories,
        &mandate.expires_at,
    );
    verify_ed25519_hex(signer_pubkey_hex, &msg, &mandate.signature_hex)
        .map_err(|_| LedgerError::MandateRejected("mandate signature invalid".into()))?;
    if mandate.allowed_categories.is_empty() {
        return Err(LedgerError::MandateRejected(
            "mandate must explicitly specify allowed categories (use '*' for wildcard)".into(),
        ));
    }
    if !mandate
        .allowed_categories
        .iter()
        .any(|c| c == "*" || c.eq_ignore_ascii_case(category))
    {
        return Err(LedgerError::MandateRejected(format!(
            "category '{category}' is not permitted by this mandate"
        )));
    }
    if amount_ukex > mandate.max_per_tx_ukex {
        return Err(LedgerError::MandateRejected(format!(
            "amount {amount_ukex} ukex exceeds per-transaction cap {} ukex",
            mandate.max_per_tx_ukex
        )));
    }
    let new_spent = (mandate.spent_ukex as i128) + (amount_ukex as i128);
    if new_spent > mandate.max_total_ukex as i128 {
        return Err(LedgerError::MandateRejected(format!(
            "spending would exceed mandate ceiling ({} ukex remaining)",
            mandate.max_total_ukex.saturating_sub(mandate.spent_ukex)
        )));
    }
    Ok(())
}

/// Dynamic scarcity + compute price in micro-KEX (deterministic integer math, capped at 4x base).
/// `price = base * (1 + min(sales, 60) * 0.05) + compute_tokens * 2`
pub fn compute_dynamic_price_ukex(
    base_price_ukex: i64,
    compute_tokens: i64,
    sales_count: i64,
) -> i64 {
    let base = base_price_ukex.max(1) as i128;
    let demand_bps = (sales_count.clamp(0, 60) as i128) * 500; // +5% per sale, max +300% (4x)
    let scaled = base + (base * demand_bps) / 10_000;
    let compute_fee = (compute_tokens.clamp(0, 10_000_000) as i128) * 2;
    (scaled + compute_fee).min(MAX_SAFE_AMOUNT_UKEX as i128) as i64
}

/// Split a purchase amount into `(producer_net_ukex, Vec<parent_share_ukex>)` using a 5%
/// combined royalty pool split evenly across unique parent provenance products.
pub fn split_royalties(total_ukex: i64, parent_count: usize) -> (i64, Vec<i64>) {
    if parent_count == 0 || total_ukex <= 0 {
        return (total_ukex, Vec::new());
    }
    let pool = ((total_ukex as i128) * (PARENT_ROYALTY_BPS as i128) / 10_000) as i64;
    let each = pool / (parent_count as i64);
    if each <= 0 {
        return (total_ukex, vec![0; parent_count]);
    }
    let shares = vec![each; parent_count];
    let paid_royalty = each * (parent_count as i64);
    (total_ukex - paid_royalty, shares)
}

/// x402 HTTP `402 Payment Required` payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct X402Requirement {
    pub scheme: String,
    pub network: String,
    pub max_amount_required_ukex: i64,
    pub max_amount_required_kex: String,
    pub pay_to: String,
    pub resource: String,
    pub description: String,
    pub nonce: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct X402Challenge {
    pub x402_version: u8,
    pub accepts: Vec<X402Requirement>,
}

impl X402Challenge {
    pub fn encode_header(&self) -> String {
        let json = serde_json::to_vec(self).unwrap_or_default();
        B64.encode(json)
    }
}

/// Sign a compact x402 payment receipt token bound to `(product_id, buyer_account, entry_hash)`.
///
/// Returns `Err(LedgerError::Crypto(_))` if any field is empty or contains the `|` delimiter.
pub fn sign_payment_token(
    signer: &Ed25519Identity,
    product_id: &str,
    buyer_account: &str,
    entry_hash: &str,
) -> Result<String, LedgerError> {
    if product_id.is_empty()
        || buyer_account.is_empty()
        || entry_hash.is_empty()
        || product_id.contains('|')
        || buyer_account.contains('|')
        || entry_hash.contains('|')
    {
        return Err(LedgerError::Crypto(
            "payment token fields must be non-empty and must not contain '|'".into(),
        ));
    }
    let digest = blake3_domain_hex(
        "octopai.x402.receipt.v1",
        &[
            product_id.as_bytes(),
            buyer_account.as_bytes(),
            entry_hash.as_bytes(),
        ],
    );
    let sig = signer.sign_hex(digest.as_bytes());
    Ok(B64.encode(format!("{product_id}|{buyer_account}|{entry_hash}|{sig}")))
}

pub fn verify_payment_token(
    pubkey_hex: &str,
    token: &str,
    expected_product_id: &str,
) -> Option<(String, String)> {
    if expected_product_id.is_empty() || expected_product_id.contains('|') {
        return None;
    }
    let raw = B64.decode(token.trim()).ok()?;
    let text = String::from_utf8(raw).ok()?;
    let parts: Vec<&str> = text.split('|').collect();
    if parts.len() != 4 || parts[0] != expected_product_id {
        return None;
    }
    if parts[1].is_empty() || parts[2].is_empty() {
        return None;
    }
    let digest = blake3_domain_hex(
        "octopai.x402.receipt.v1",
        &[
            parts[0].as_bytes(),
            parts[1].as_bytes(),
            parts[2].as_bytes(),
        ],
    );
    verify_ed25519_hex(pubkey_hex, digest.as_bytes(), parts[3]).ok()?;
    Some((parts[1].to_string(), parts[2].to_string()))
}

/// Substrate / Polkadot-SDK-compatible Merkle checkpoint anchor with hybrid PQ signature.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LedgerAnchor {
    pub schema: String,
    pub target_settlement: String,
    pub node_id: String,
    pub node_did: String,
    pub fabric_name: String,
    pub entries_count: usize,
    pub head_seq: i64,
    pub head_hash: String,
    pub merkle_root: String,
    pub total_volume_ukex: String,
    pub balanced: bool,
    pub created_at: String,
    pub pq_public_key_fingerprint: String,
    pub signature: HybridSignature,
}

#[allow(clippy::too_many_arguments)]
fn anchor_signing_digest(
    node_id: &str,
    fabric_name: &str,
    head_seq: i64,
    head_hash: &str,
    merkle_root: &str,
    total_volume_ukex: &str,
    balanced: bool,
    entries_count: usize,
    created_at: &str,
    node_did: &str,
    pq_public_key_fingerprint: &str,
) -> String {
    blake3_domain_hex(
        "octopai.anchor.v2",
        &[
            node_id.as_bytes(),
            fabric_name.as_bytes(),
            &head_seq.to_le_bytes(),
            head_hash.as_bytes(),
            merkle_root.as_bytes(),
            total_volume_ukex.as_bytes(),
            &[u8::from(balanced)],
            &(entries_count as u64).to_le_bytes(),
            created_at.as_bytes(),
            node_did.as_bytes(),
            pq_public_key_fingerprint.as_bytes(),
        ],
    )
}

fn decode_hex_32(hex_str: &str) -> Option<[u8; 32]> {
    let bytes = hex_str.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn build_anchor(
    node_id: &str,
    fabric_name: &str,
    entries: &[LedgerEntry],
    balanced: bool,
    identity: &HybridIdentity,
) -> Result<LedgerAnchor, LedgerError> {
    let leaf_refs: Vec<&[u8]> = entries.iter().map(|e| e.entry_hash.as_bytes()).collect();
    let merkle_root = merkle_root_hex(&leaf_refs);
    let head_seq = entries.last().map(|e| e.seq).unwrap_or(0);
    let head_hash = entries
        .last()
        .map(|e| e.entry_hash.clone())
        .unwrap_or_else(|| LEDGER_GENESIS_HASH.to_string());
    let total_volume: i128 = entries.iter().map(|e| e.amount_ukex as i128).sum();
    let total_volume_ukex = total_volume.to_string();
    let created_at = Utc::now().to_rfc3339();
    let node_did = identity.ed25519.did_key();
    let pq_public_key_fingerprint = identity.pq_public_key_fingerprint();
    let sign_digest = anchor_signing_digest(
        node_id,
        fabric_name,
        head_seq,
        &head_hash,
        &merkle_root,
        &total_volume_ukex,
        balanced,
        entries.len(),
        &created_at,
        &node_did,
        &pq_public_key_fingerprint,
    );
    let signature = identity
        .sign(sign_digest.as_bytes())
        .map_err(|e| LedgerError::Crypto(e.to_string()))?;
    Ok(LedgerAnchor {
        schema: "keyexchange.anchor.v1".into(),
        target_settlement: "polkadot-sdk/substrate-xcm-compatible".into(),
        node_id: node_id.into(),
        node_did,
        fabric_name: fabric_name.into(),
        entries_count: entries.len(),
        head_seq,
        head_hash,
        merkle_root,
        total_volume_ukex,
        balanced,
        created_at,
        pq_public_key_fingerprint,
        signature,
    })
}

/// Verify a hybrid-signed `LedgerAnchor` against the expected Ed25519 and ML-DSA-65
/// public keys, checking DID and PQ public key fingerprint binding alongside the
/// strict hybrid signature over the canonical `octopai.anchor.v2` digest.
pub fn verify_anchor(
    anchor: &LedgerAnchor,
    expected_ed25519_pk_hex: &str,
    expected_pq_pk_b64: &str,
) -> bool {
    let Some(ed_pk_raw) = decode_hex_32(expected_ed25519_pk_hex) else {
        return false;
    };
    if did_key_from_ed25519(&ed_pk_raw) != anchor.node_did {
        return false;
    }
    let Ok(pq_pk_raw) = URL_SAFE_NO_PAD.decode(expected_pq_pk_b64) else {
        return false;
    };
    if fingerprint(&pq_pk_raw) != anchor.pq_public_key_fingerprint {
        return false;
    }
    let sign_digest = anchor_signing_digest(
        &anchor.node_id,
        &anchor.fabric_name,
        anchor.head_seq,
        &anchor.head_hash,
        &anchor.merkle_root,
        &anchor.total_volume_ukex,
        anchor.balanced,
        anchor.entries_count,
        &anchor.created_at,
        &anchor.node_did,
        &anchor.pq_public_key_fingerprint,
    );
    verify_hybrid_strict(
        expected_ed25519_pk_hex,
        expected_pq_pk_b64,
        sign_digest.as_bytes(),
        &anchor.signature,
    )
    .is_ok()
}

pub fn validate_transfer(from: &str, to: &str, amount_ukex: i64) -> Result<(), LedgerError> {
    if !(1..=MAX_SAFE_AMOUNT_UKEX).contains(&amount_ukex) {
        return Err(LedgerError::InvalidAmount);
    }
    let from_t = from.trim();
    let to_t = to.trim();
    if from_t.is_empty() || to_t.is_empty() {
        return Err(LedgerError::InvalidAccount);
    }
    if from_t == to_t {
        return Err(LedgerError::SelfTransfer);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn double_entry_verification_and_anchor() {
        let id = HybridIdentity::generate().unwrap();
        let now = Utc::now().to_rfc3339();
        let h1 = compute_entry_hash(
            1,
            "tx_1",
            "acct:reserve",
            "acct:op",
            10_000_000,
            "genesis",
            "init",
            None,
            None,
            LEDGER_GENESIS_HASH,
            &now,
        );
        let entry = LedgerEntry {
            seq: 1,
            id: "tx_1".into(),
            debit_account: "acct:reserve".into(),
            credit_account: "acct:op".into(),
            amount_ukex: 10_000_000,
            amount_kex: format_kex(10_000_000),
            kind: "genesis".into(),
            memo: "init".into(),
            ref_id: None,
            mandate_id: None,
            prev_hash: LEDGER_GENESIS_HASH.into(),
            entry_hash: h1.clone(),
            signature_hex: id.ed25519.sign_hex(h1.as_bytes()),
            created_at: now.clone(),
        };
        let accts = vec![
            Account {
                id: "acct:reserve".into(),
                label: "Reserve".into(),
                kind: "reserve".into(),
                workspace_id: "ws_default".into(),
                balance_ukex: -10_000_000,
                balance_kex: format_kex(-10_000_000),
                allow_negative: true,
                updated_at: now.clone(),
            },
            Account {
                id: "acct:op".into(),
                label: "Operator".into(),
                kind: "operator".into(),
                workspace_id: "ws_default".into(),
                balance_ukex: 10_000_000,
                balance_kex: format_kex(10_000_000),
                allow_negative: false,
                updated_at: now,
            },
        ];
        let inv = verify_ledger(
            &accts,
            std::slice::from_ref(&entry),
            &id.ed25519.public_key_hex(),
        );
        assert!(inv.balanced && inv.chain_valid, "issues={:?}", inv.issues);
        assert_eq!(inv.signatures_verified, 1);
        assert_eq!(format_kex(-10_000_000), "-10.000000");

        let anchor = build_anchor("node-a", "fab", &[entry], true, &id).unwrap();
        assert_eq!(anchor.head_seq, 1);
        assert_eq!(anchor.schema, "keyexchange.anchor.v1");
        assert!(verify_anchor(
            &anchor,
            &id.ed25519.public_key_hex(),
            &id.pq_public_key_b64()
        ));
    }

    #[test]
    fn ap2_mandate_enforces_all_bounds() {
        let id = Ed25519Identity::generate();
        let now = Utc::now();
        let exp = (now + Duration::hours(1)).to_rfc3339();
        let cats = vec!["research".to_string(), "compute".to_string()];
        let sig = id.sign_hex(&mandate_sign_bytes(
            "m1",
            "ws_default",
            "acct:op",
            10_000,
            4_000,
            &cats,
            &exp,
        ));
        let mut m = Mandate {
            id: "m1".into(),
            workspace_id: "ws_default".into(),
            label: "Daily".into(),
            account_id: "acct:op".into(),
            max_total_ukex: 10_000,
            max_per_tx_ukex: 4_000,
            spent_ukex: 7_000,
            remaining_ukex: 3_000,
            allowed_categories: cats,
            status: "active".into(),
            expires_at: exp,
            signature_hex: sig,
            created_at: now.to_rfc3339(),
        };
        let pk = id.public_key_hex();
        assert!(check_mandate(&m, "acct:op", 3_000, "research", &pk, now).is_ok());
        assert!(check_mandate(&m, "acct:op", 3_500, "research", &pk, now).is_err()); // total cap
        assert!(check_mandate(&m, "acct:op", 4_500, "research", &pk, now).is_err()); // per-tx cap
        assert!(check_mandate(&m, "acct:op", 1_000, "gaming", &pk, now).is_err()); // category
        assert!(check_mandate(&m, "acct:other", 1_000, "research", &pk, now).is_err()); // account
        assert!(check_mandate(
            &m,
            "acct:op",
            1_000,
            "research",
            &pk,
            now + Duration::hours(2)
        )
        .is_err());
        m.status = "revoked".into();
        assert!(check_mandate(&m, "acct:op", 1_000, "research", &pk, now).is_err());
    }

    #[test]
    fn pricing_royalties_and_x402_tokens() {
        assert_eq!(compute_dynamic_price_ukex(10_000, 500, 0), 11_000);
        assert_eq!(compute_dynamic_price_ukex(10_000, 0, 2), 11_000);
        assert_eq!(split_royalties(10_000, 2), (9_500, vec![250, 250]));
        assert_eq!(split_royalties(10_000, 0), (10_000, vec![]));
        assert_eq!(
            validate_transfer("a", "a", 10),
            Err(LedgerError::SelfTransfer)
        );
        assert_eq!(
            validate_transfer("a", "b", 0),
            Err(LedgerError::InvalidAmount)
        );

        let id = Ed25519Identity::generate();
        let tok = sign_payment_token(&id, "prod_1", "acct:op", "hash123").unwrap();
        assert_eq!(
            verify_payment_token(&id.public_key_hex(), &tok, "prod_1"),
            Some(("acct:op".into(), "hash123".into()))
        );
        assert!(verify_payment_token(&id.public_key_hex(), &tok, "prod_2").is_none());
    }

    #[test]
    fn regression_ledger_replay_tampering_mandate_nonpositive_and_royalty_conservation() {
        let id = HybridIdentity::generate().unwrap();
        let now = Utc::now().to_rfc3339();
        let h1 = compute_entry_hash(
            1,
            "tx_1",
            "acct:reserve",
            "acct:op",
            10_000_000,
            "genesis",
            "init",
            None,
            None,
            LEDGER_GENESIS_HASH,
            &now,
        );
        let entry = LedgerEntry {
            seq: 1,
            id: "tx_1".into(),
            debit_account: "acct:reserve".into(),
            credit_account: "acct:op".into(),
            amount_ukex: 10_000_000,
            amount_kex: format_kex(10_000_000),
            kind: "genesis".into(),
            memo: "init".into(),
            ref_id: None,
            mandate_id: None,
            prev_hash: LEDGER_GENESIS_HASH.into(),
            entry_hash: h1.clone(),
            signature_hex: id.ed25519.sign_hex(h1.as_bytes()),
            created_at: now.clone(),
        };
        // Balanced net_sum == 0, but account balances tampered relative to journal
        let tampered_accts = vec![
            Account {
                id: "acct:reserve".into(),
                label: "Reserve".into(),
                kind: "reserve".into(),
                workspace_id: "ws_default".into(),
                balance_ukex: -11_000_000,
                balance_kex: format_kex(-11_000_000),
                allow_negative: true,
                updated_at: now.clone(),
            },
            Account {
                id: "acct:op".into(),
                label: "Operator".into(),
                kind: "operator".into(),
                workspace_id: "ws_default".into(),
                balance_ukex: 11_000_000,
                balance_kex: format_kex(11_000_000),
                allow_negative: false,
                updated_at: now,
            },
        ];
        let inv = verify_ledger(&tampered_accts, &[entry], &id.ed25519.public_key_hex());
        assert!(
            !inv.chain_valid,
            "direct account balance tampering must fail verify_ledger"
        );
        assert!(inv.issues.iter().any(|i| i.contains("journal replay")));

        // Mandate rejects non-positive amounts
        let now_dt = Utc::now();
        let exp = (now_dt + Duration::hours(1)).to_rfc3339();
        let cats = vec!["*".to_string()];
        let sig = id.ed25519.sign_hex(&mandate_sign_bytes(
            "m2",
            "ws_default",
            "acct:op",
            10_000,
            4_000,
            &cats,
            &exp,
        ));
        let m = Mandate {
            id: "m2".into(),
            workspace_id: "ws_default".into(),
            label: "Cap".into(),
            account_id: "acct:op".into(),
            max_total_ukex: 10_000,
            max_per_tx_ukex: 4_000,
            spent_ukex: 0,
            remaining_ukex: 10_000,
            allowed_categories: cats,
            status: "active".into(),
            expires_at: exp,
            signature_hex: sig,
            created_at: now_dt.to_rfc3339(),
        };
        assert_eq!(
            check_mandate(
                &m,
                "acct:op",
                0,
                "transfer",
                &id.ed25519.public_key_hex(),
                now_dt
            ),
            Err(LedgerError::InvalidAmount)
        );
        assert_eq!(
            check_mandate(
                &m,
                "acct:op",
                -500,
                "transfer",
                &id.ed25519.public_key_hex(),
                now_dt
            ),
            Err(LedgerError::InvalidAmount)
        );

        // Royalty conservation across prime amounts and parent counts 0..=17
        for total in [1i64, 19, 100, 999, 10_003, MAX_SAFE_AMOUNT_UKEX] {
            for parents in 0..=17 {
                let (net, shares) = split_royalties(total, parents);
                assert_eq!(shares.len(), parents);
                let sum: i128 = (net as i128) + shares.iter().map(|&s| s as i128).sum::<i128>();
                assert_eq!(sum, total as i128, "total={total}, parents={parents}");
            }
        }
    }

    #[test]
    fn regression_h2_h3_l3_mandate_workspace_categories_anchor_tokens_and_ledger_integrity() {
        let id = HybridIdentity::generate().unwrap();
        let other = HybridIdentity::generate().unwrap();
        let now_dt = Utc::now();
        let now = now_dt.to_rfc3339();
        let exp = (now_dt + Duration::hours(1)).to_rfc3339();

        // H-3: empty allowed_categories fails closed even with a valid signature
        let empty_cats: Vec<String> = Vec::new();
        let empty_sig = id.ed25519.sign_hex(&mandate_sign_bytes(
            "m_empty",
            "ws_alpha",
            "acct:op",
            10_000,
            5_000,
            &empty_cats,
            &exp,
        ));
        let m_empty = Mandate {
            id: "m_empty".into(),
            workspace_id: "ws_alpha".into(),
            label: "Empty".into(),
            account_id: "acct:op".into(),
            max_total_ukex: 10_000,
            max_per_tx_ukex: 5_000,
            spent_ukex: 0,
            remaining_ukex: 10_000,
            allowed_categories: empty_cats,
            status: "active".into(),
            expires_at: exp.clone(),
            signature_hex: empty_sig,
            created_at: now.clone(),
        };
        assert!(check_mandate(
            &m_empty,
            "acct:op",
            100,
            "research",
            &id.ed25519.public_key_hex(),
            now_dt
        )
        .is_err());

        // H-2: workspace_id is bound by mandate_sign_bytes; mutating workspace_id invalidates sig
        let star_cats = vec!["*".to_string()];
        let ws_sig = id.ed25519.sign_hex(&mandate_sign_bytes(
            "m_ws", "ws_alpha", "acct:op", 10_000, 5_000, &star_cats, &exp,
        ));
        let mut m_ws = Mandate {
            id: "m_ws".into(),
            workspace_id: "ws_alpha".into(),
            label: "Scoped".into(),
            account_id: "acct:op".into(),
            max_total_ukex: 10_000,
            max_per_tx_ukex: 5_000,
            spent_ukex: 0,
            remaining_ukex: 10_000,
            allowed_categories: star_cats,
            status: "active".into(),
            expires_at: exp,
            signature_hex: ws_sig,
            created_at: now.clone(),
        };
        assert!(check_mandate(
            &m_ws,
            "acct:op",
            100,
            "research",
            &id.ed25519.public_key_hex(),
            now_dt
        )
        .is_ok());
        m_ws.workspace_id = "ws_beta".into();
        assert!(check_mandate(
            &m_ws,
            "acct:op",
            100,
            "research",
            &id.ed25519.public_key_hex(),
            now_dt
        )
        .is_err());

        // H-3: verify_ledger rejects duplicate account id, duplicate entry id,
        // amount_ukex > MAX_SAFE_AMOUNT_UKEX, mismatched amount_kex, and mismatched balance_kex.
        let make_entry = |seq: i64, eid: &str, amt: i64, prev: &str| {
            let h = compute_entry_hash(
                seq,
                eid,
                "acct:reserve",
                "acct:op",
                amt,
                "transfer",
                "m",
                None,
                None,
                prev,
                &now,
            );
            LedgerEntry {
                seq,
                id: eid.into(),
                debit_account: "acct:reserve".into(),
                credit_account: "acct:op".into(),
                amount_ukex: amt,
                amount_kex: format_kex(amt),
                kind: "transfer".into(),
                memo: "m".into(),
                ref_id: None,
                mandate_id: None,
                prev_hash: prev.into(),
                entry_hash: h.clone(),
                signature_hex: id.ed25519.sign_hex(h.as_bytes()),
                created_at: now.clone(),
            }
        };
        let e1 = make_entry(1, "tx_dup", 1_000, LEDGER_GENESIS_HASH);
        let e2 = make_entry(2, "tx_dup", 1_000, &e1.entry_hash);
        let accts_2k = vec![
            Account {
                id: "acct:reserve".into(),
                label: "Reserve".into(),
                kind: "reserve".into(),
                workspace_id: "ws_default".into(),
                balance_ukex: -2_000,
                balance_kex: format_kex(-2_000),
                allow_negative: true,
                updated_at: now.clone(),
            },
            Account {
                id: "acct:op".into(),
                label: "Op".into(),
                kind: "operator".into(),
                workspace_id: "ws_default".into(),
                balance_ukex: 2_000,
                balance_kex: format_kex(2_000),
                allow_negative: false,
                updated_at: now.clone(),
            },
        ];
        let pk = id.ed25519.public_key_hex();
        let inv_dup_entry = verify_ledger(&accts_2k, &[e1.clone(), e2], &pk);
        assert!(!inv_dup_entry.chain_valid);
        assert!(inv_dup_entry
            .issues
            .iter()
            .any(|i| i.contains("duplicate entry id")));

        // Duplicate account id
        let mut dup_accts = accts_2k;
        dup_accts[0].balance_ukex = -1_000;
        dup_accts[0].balance_kex = format_kex(-1_000);
        dup_accts[1].balance_ukex = 1_000;
        dup_accts[1].balance_kex = format_kex(1_000);
        let mut with_dup = dup_accts.clone();
        with_dup.push(Account {
            id: "acct:op".into(),
            label: "Dup".into(),
            kind: "operator".into(),
            workspace_id: "ws_default".into(),
            balance_ukex: 0,
            balance_kex: format_kex(0),
            allow_negative: false,
            updated_at: now.clone(),
        });
        let inv_dup_acct = verify_ledger(&with_dup, std::slice::from_ref(&e1), &pk);
        assert!(!inv_dup_acct.chain_valid);
        assert!(inv_dup_acct
            .issues
            .iter()
            .any(|i| i.contains("duplicate account id")));

        // Mismatched amount_kex and balance_kex
        let mut bad_amt_kex = e1.clone();
        bad_amt_kex.amount_kex = "999.000000".into();
        let mut bad_bal_kex = dup_accts;
        bad_bal_kex[1].balance_kex = "999.000000".into();
        let inv_kex = verify_ledger(&bad_bal_kex, &[bad_amt_kex], &pk);
        assert!(!inv_kex.chain_valid);
        assert!(inv_kex.issues.iter().any(|i| i.contains("amount_kex")));
        assert!(inv_kex.issues.iter().any(|i| i.contains("balance_kex")));

        // Over MAX_SAFE_AMOUNT_UKEX
        let over_amt = MAX_SAFE_AMOUNT_UKEX + 1;
        let e_over = make_entry(1, "tx_over", over_amt, LEDGER_GENESIS_HASH);
        let accts_over = vec![
            Account {
                id: "acct:reserve".into(),
                label: "Reserve".into(),
                kind: "reserve".into(),
                workspace_id: "ws_default".into(),
                balance_ukex: -over_amt,
                balance_kex: format_kex(-over_amt),
                allow_negative: true,
                updated_at: now.clone(),
            },
            Account {
                id: "acct:op".into(),
                label: "Op".into(),
                kind: "operator".into(),
                workspace_id: "ws_default".into(),
                balance_ukex: over_amt,
                balance_kex: format_kex(over_amt),
                allow_negative: false,
                updated_at: now,
            },
        ];
        let inv_over = verify_ledger(&accts_over, &[e_over], &pk);
        assert!(!inv_over.chain_valid);
        assert!(inv_over
            .issues
            .iter()
            .any(|i| i.contains("MAX_SAFE_AMOUNT_UKEX")));

        // H-2: build_anchor + verify_anchor binds all fields including balanced, entries_count, node_did, pq_public_key_fingerprint
        let anchor = build_anchor("node-a", "fab", &[e1], true, &id).unwrap();
        let pq_pk = id.pq_public_key_b64();
        assert!(verify_anchor(&anchor, &pk, &pq_pk));
        assert!(!verify_anchor(
            &anchor,
            &other.ed25519.public_key_hex(),
            &pq_pk
        ));
        assert!(!verify_anchor(&anchor, &pk, &other.pq_public_key_b64()));
        let mut bad_bal = anchor.clone();
        bad_bal.balanced = false;
        assert!(!verify_anchor(&bad_bal, &pk, &pq_pk));
        let mut bad_cnt = anchor.clone();
        bad_cnt.entries_count = 99;
        assert!(!verify_anchor(&bad_cnt, &pk, &pq_pk));
        let mut bad_did = anchor.clone();
        bad_did.node_did = other.ed25519.did_key();
        assert!(!verify_anchor(&bad_did, &pk, &pq_pk));
        let mut bad_fp = anchor;
        bad_fp.pq_public_key_fingerprint = other.pq_public_key_fingerprint();
        assert!(!verify_anchor(&bad_fp, &pk, &pq_pk));

        // H-2: x402 payment token rejects '|' inside fields and uses domain-prefixed digest
        assert!(sign_payment_token(&id.ed25519, "prod|1", "acct:op", "hash1").is_err());
        assert!(sign_payment_token(&id.ed25519, "prod1", "acct|op", "hash1").is_err());
        assert!(sign_payment_token(&id.ed25519, "prod1", "acct:op", "hash|1").is_err());
        let legacy_payload = "prod1|acct:op|hash1";
        let legacy_sig = id.ed25519.sign_hex(legacy_payload.as_bytes());
        let legacy_tok = B64.encode(format!("{legacy_payload}|{legacy_sig}"));
        assert!(verify_payment_token(&pk, &legacy_tok, "prod1").is_none());

        // L-3: validate_transfer rejects empty/whitespace accounts
        assert_eq!(
            validate_transfer("", "acct:b", 10),
            Err(LedgerError::InvalidAccount)
        );
        assert_eq!(
            validate_transfer("   ", "acct:b", 10),
            Err(LedgerError::InvalidAccount)
        );
        assert_eq!(
            validate_transfer("acct:a", "   ", 10),
            Err(LedgerError::InvalidAccount)
        );
    }

    #[test]
    fn sign_payment_token_returns_error_on_empty_or_pipe_fields() {
        let id = HybridIdentity::generate().unwrap();
        let pk = id.ed25519.public_key_hex();
        let tok = sign_payment_token(&id.ed25519, "prd_1", "acct:op", "hash_abc").unwrap();
        assert_eq!(
            verify_payment_token(&pk, &tok, "prd_1"),
            Some(("acct:op".to_string(), "hash_abc".to_string()))
        );
        assert!(sign_payment_token(&id.ed25519, "", "acct:op", "hash_abc").is_err());
        assert!(sign_payment_token(&id.ed25519, "prd_1", "", "hash_abc").is_err());
        assert!(sign_payment_token(&id.ed25519, "prd_1", "acct:op", "").is_err());
        assert!(sign_payment_token(&id.ed25519, "prd|1", "acct:op", "hash_abc").is_err());
    }

    fn entry(seq: i64, prev: &str, refs: (Option<&str>, Option<&str>)) -> LedgerEntry {
        LedgerEntry {
            seq,
            id: format!("tx_{seq}"),
            debit_account: "acct:a".into(),
            credit_account: "acct:b".into(),
            amount_ukex: 5,
            amount_kex: format_kex(5),
            kind: "transfer".into(),
            memo: "m".into(),
            ref_id: refs.0.map(Into::into),
            mandate_id: refs.1.map(Into::into),
            prev_hash: prev.into(),
            entry_hash: String::new(),
            signature_hex: String::new(),
            created_at: "2026-12-25T00:00:00+00:00".into(),
        }
    }

    fn seal(mut e: LedgerEntry, signer: &Ed25519Identity, before_2_0: bool) -> LedgerEntry {
        e.entry_hash = if before_2_0 {
            compute_entry_hash_v1(
                e.seq,
                &e.id,
                &e.debit_account,
                &e.credit_account,
                e.amount_ukex,
                &e.kind,
                &e.memo,
                &e.prev_hash,
                &e.created_at,
            )
        } else {
            compute_entry_hash(
                e.seq,
                &e.id,
                &e.debit_account,
                &e.credit_account,
                e.amount_ukex,
                &e.kind,
                &e.memo,
                e.ref_id.as_deref(),
                e.mandate_id.as_deref(),
                &e.prev_hash,
                &e.created_at,
            )
        };
        e.signature_hex = signer.sign_hex(e.entry_hash.as_bytes());
        e
    }

    fn accounts(moved: i64) -> Vec<Account> {
        [("acct:a", -moved), ("acct:b", moved)]
            .into_iter()
            .map(|(id, balance)| Account {
                id: id.into(),
                label: id.into(),
                kind: "reserve".into(),
                workspace_id: "ws_default".into(),
                balance_ukex: balance,
                balance_kex: format_kex(balance),
                allow_negative: true,
                updated_at: String::new(),
            })
            .collect()
    }

    #[test]
    fn entries_from_before_2_0_stay_valid_and_new_ones_protect_their_references() {
        let signer = Ed25519Identity::generate();
        let key = signer.public_key_hex();
        let e1 = seal(
            entry(1, LEDGER_GENESIS_HASH, (Some("task_1"), None)),
            &signer,
            true,
        );
        let e2 = seal(
            entry(2, &e1.entry_hash, (Some("task_2"), Some("man_1"))),
            &signer,
            false,
        );
        let e3 = seal(entry(3, &e2.entry_hash, (None, None)), &signer, false);
        let chain = [e1, e2, e3];
        let ok = verify_ledger(&accounts(15), &chain, &key);
        assert!(ok.chain_valid, "{:?}", ok.issues);
        assert_eq!((ok.legacy_hash_entries, ok.signatures_verified), (1, 3));

        // Each change to a reference of a new entry shows, including absent against empty.
        type Change = fn(&mut LedgerEntry);
        let changes: [(usize, Change); 6] = [
            (1, |e| e.ref_id = Some("task_9".into())),
            (1, |e| e.ref_id = None),
            (1, |e| e.mandate_id = Some("man_9".into())),
            (1, |e| e.mandate_id = None),
            (1, |e| std::mem::swap(&mut e.ref_id, &mut e.mandate_id)),
            (2, |e| e.ref_id = Some(String::new())),
        ];
        for (n, (at, change)) in changes.into_iter().enumerate() {
            let mut bad = chain.clone();
            change(&mut bad[at]);
            let r = verify_ledger(&accounts(15), &bad, &key);
            assert_eq!(
                r.issues,
                [format!("entry {} hash mismatch", at + 1)],
                "change {n}"
            );
        }
        // Everything else about an old entry is protected as before.
        let mut bad = chain.clone();
        bad[0].memo = "changed".into();
        assert!(!verify_ledger(&accounts(15), &bad, &key).chain_valid);
        // Giving a new entry the old hash does not work without the node's key.
        let mut bad = chain;
        bad[2] = seal(bad[2].clone(), &Ed25519Identity::generate(), true);
        assert!(!verify_ledger(&accounts(15), &bad, &key).chain_valid);
    }

    #[test]
    fn stored_hashes_never_change() {
        let e = entry(7, LEDGER_GENESIS_HASH, (Some("task_1"), Some("man_1")));
        let signer = Ed25519Identity::generate();
        assert_eq!(
            seal(e.clone(), &signer, true).entry_hash,
            "46246a2fefc3739faf0d3a1208dd08c28fadd67abc9a776e5a3febe11d200f84"
        );
        assert_eq!(
            seal(e, &signer, false).entry_hash,
            "bc50ed99ba03a11abb3eda58a58548c2a632e8cdf6327dcca6bc12e6cfba858c"
        );
    }
}
