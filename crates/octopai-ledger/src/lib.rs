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

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chrono::{DateTime, Utc};
use octopai_crypto::{
    blake3_domain_hex, merkle_root_hex, verify_ed25519_hex, Ed25519Identity, HybridIdentity,
    HybridSignature,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const UKEX_PER_KEX: i64 = 1_000_000;
pub const LEDGER_GENESIS_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";
pub const PARENT_ROYALTY_BPS: i64 = 500; // 5.00%
pub const MAX_SAFE_AMOUNT_UKEX: i64 = 1_000_000_000_000_000; // 1B KEX, well within JS MAX_SAFE_INTEGER

#[derive(Debug, Error, PartialEq, Eq)]
pub enum LedgerError {
    #[error("amount must be between 1 and {MAX_SAFE_AMOUNT_UKEX} ukex")]
    InvalidAmount,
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

#[allow(clippy::too_many_arguments)]
pub fn compute_entry_hash(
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
    let mut replayed_balances: std::collections::BTreeMap<&str, i128> =
        std::collections::BTreeMap::new();

    for (idx, e) in entries.iter().enumerate() {
        let expected_seq = (idx as i64) + 1;
        if e.seq != expected_seq {
            issues.push(format!(
                "sequence gap: expected {expected_seq}, got {}",
                e.seq
            ));
        }
        if e.amount_ukex <= 0 {
            issues.push(format!("entry {} has non-positive amount", e.seq));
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
        let recomputed = compute_entry_hash(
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
        if recomputed != e.entry_hash {
            issues.push(format!("entry {} hash mismatch", e.seq));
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
    let mut account_map: std::collections::BTreeMap<&str, i128> = std::collections::BTreeMap::new();
    for a in accounts {
        account_map.insert(a.id.as_str(), a.balance_ukex as i128);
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

pub fn mandate_sign_bytes(
    id: &str,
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
        &mandate.account_id,
        mandate.max_total_ukex,
        mandate.max_per_tx_ukex,
        &mandate.allowed_categories,
        &mandate.expires_at,
    );
    verify_ed25519_hex(signer_pubkey_hex, &msg, &mandate.signature_hex)
        .map_err(|_| LedgerError::MandateRejected("mandate signature invalid".into()))?;
    if !mandate.allowed_categories.is_empty()
        && !mandate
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
pub fn sign_payment_token(
    signer: &Ed25519Identity,
    product_id: &str,
    buyer_account: &str,
    entry_hash: &str,
) -> String {
    let payload = format!("{product_id}|{buyer_account}|{entry_hash}");
    let sig = signer.sign_hex(payload.as_bytes());
    B64.encode(format!("{payload}|{sig}"))
}

pub fn verify_payment_token(
    pubkey_hex: &str,
    token: &str,
    expected_product_id: &str,
) -> Option<(String, String)> {
    let raw = B64.decode(token.trim()).ok()?;
    let text = String::from_utf8(raw).ok()?;
    let parts: Vec<&str> = text.split('|').collect();
    if parts.len() != 4 || parts[0] != expected_product_id {
        return None;
    }
    let payload = format!("{}|{}|{}", parts[0], parts[1], parts[2]);
    verify_ed25519_hex(pubkey_hex, payload.as_bytes(), parts[3]).ok()?;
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
    let created_at = Utc::now().to_rfc3339();
    let sign_msg = format!(
        "octopai-anchor:v1:{node_id}:{fabric_name}:{head_seq}:{head_hash}:{merkle_root}:{total_volume}:{created_at}"
    );
    let signature = identity
        .sign(sign_msg.as_bytes())
        .map_err(|e| LedgerError::Crypto(e.to_string()))?;
    Ok(LedgerAnchor {
        schema: "keyexchange.anchor.v1".into(),
        target_settlement: "polkadot-sdk/substrate-xcm-compatible".into(),
        node_id: node_id.into(),
        node_did: identity.ed25519.did_key(),
        fabric_name: fabric_name.into(),
        entries_count: entries.len(),
        head_seq,
        head_hash,
        merkle_root,
        total_volume_ukex: total_volume.to_string(),
        balanced,
        created_at,
        pq_public_key_fingerprint: identity.pq_public_key_fingerprint(),
        signature,
    })
}

pub fn validate_transfer(from: &str, to: &str, amount_ukex: i64) -> Result<(), LedgerError> {
    if !(1..=MAX_SAFE_AMOUNT_UKEX).contains(&amount_ukex) {
        return Err(LedgerError::InvalidAmount);
    }
    if from.trim() == to.trim() {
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
    }

    #[test]
    fn ap2_mandate_enforces_all_bounds() {
        let id = Ed25519Identity::generate();
        let now = Utc::now();
        let exp = (now + Duration::hours(1)).to_rfc3339();
        let cats = vec!["research".to_string(), "compute".to_string()];
        let sig = id.sign_hex(&mandate_sign_bytes(
            "m1", "acct:op", 10_000, 4_000, &cats, &exp,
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
        let tok = sign_payment_token(&id, "prod_1", "acct:op", "hash123");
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
            "m2", "acct:op", 10_000, 4_000, &cats, &exp,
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
}
