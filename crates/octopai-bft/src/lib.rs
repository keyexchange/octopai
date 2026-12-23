//! Byzantine Fault Tolerant (BFT) consensus engine for OctopAI.
//!
//! Implements a deterministic `Propose -> Prevote -> Precommit -> Finalize`
//! consensus round (Tendermint/Malachite safety with Simplex-style fast-path
//! view change when a proposer is faulty):
//! - Execution model: `run_consensus_round` executes single-process quorum
//!   consensus using in-memory `ValidatorSigner` instances and simulated
//!   `FaultMode` injection (it does not perform peer-to-peer network transport)
//! - Fault bound: `f = (n - 1) / 3` (for `n = 8`, `f = 2`)
//! - Strict supermajority quorum: `q = (2 * n) / 3 + 1` (for `n = 8`, `q = 6`,
//!   guaranteeing any two quorums intersect in at least `f + 1` validators)
//! - Every vote is signed with the validator's real `Ed25519` key and verified
//! - Equivocation (two distinct signed votes for the same `(height, view, phase)`)
//!   produces verifiable `SlashEvent` evidence and excludes the validator's vote
//! - Finalized blocks are linked via `BLAKE3` and co-signed with the node's
//!   hybrid `Ed25519 + ML-DSA-65 (FIPS 204)` checkpoint signature.

#![forbid(unsafe_code)]

use chrono::Utc;
use octopai_crypto::{
    blake3_domain_hex, blake3_hex, verify_ed25519_hex, verify_ml_dsa_65_b64, Ed25519Identity,
    HybridIdentity,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;
use thiserror::Error;
use uuid::Uuid;

pub const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";
pub const PROTOCOL_NAME: &str = "OctopAI-BFT (Tendermint/Simplex fast-path)";
pub const DEFAULT_SLASH_UKEX: i64 = 2_000_000; // 2.00 KEX

#[derive(Debug, Error)]
pub enum BftError {
    #[error("insufficient validators: need at least 4 for BFT, have {0}")]
    InsufficientValidators(usize),
    #[error("invalid block height: height must be >= 1")]
    InvalidHeight,
    #[error("duplicate validator id: {0}")]
    DuplicateValidatorId(String),
    #[error("duplicate validator public key: {0}")]
    DuplicateValidatorKey(String),
    #[error("cryptographic error: {0}")]
    Crypto(String),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum FaultMode {
    #[default]
    None,
    Equivocate,
    Silent,
    Corrupt,
}

impl FaultMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Equivocate => "equivocate",
            Self::Silent => "silent",
            Self::Corrupt => "corrupt",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "none" => Some(Self::None),
            "equivocate" => Some(Self::Equivocate),
            "silent" => Some(Self::Silent),
            "corrupt" => Some(Self::Corrupt),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum VotePhase {
    #[default]
    Prevote,
    Precommit,
}

impl VotePhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prevote => "prevote",
            Self::Precommit => "precommit",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QuorumInfo {
    pub n: usize,
    pub f: usize,
    pub required: usize,
    pub healthy: usize,
    pub quarantined: usize,
    pub can_finalize: bool,
}

/// Compute BFT quorum parameters for `total_validators` (with `quarantined` count).
pub fn compute_quorum(total_validators: usize, healthy: usize, quarantined: usize) -> QuorumInfo {
    let f = if total_validators == 0 {
        0
    } else {
        (total_validators - 1) / 3
    };
    let required = if total_validators == 0 {
        0
    } else {
        ((2 * (total_validators as u128)) / 3 + 1) as usize
    };
    QuorumInfo {
        n: total_validators,
        f,
        required,
        healthy,
        quarantined,
        can_finalize: total_validators >= 4 && healthy >= required,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SignedVote {
    pub validator_id: String,
    pub validator_name: String,
    pub pubkey_hex: String,
    pub height: u64,
    pub view: u32,
    pub phase: VotePhase,
    pub block_hash: String,
    pub signature_hex: String,
    pub valid: bool,
    pub outcome: String, // "accepted" | "equivocated" | "corrupt_sig" | "silent" | "quarantined"
}

pub fn vote_sign_bytes(height: u64, view: u32, phase: VotePhase, block_hash: &str) -> Vec<u8> {
    format!(
        "octopai-bft:v1:{height}:{view}:{}:{block_hash}",
        phase.as_str()
    )
    .into_bytes()
}

pub fn compute_validator_set_hash(validators: &BTreeMap<String, String>) -> String {
    let count_bytes = (validators.len() as u64).to_le_bytes();
    let mut slices: Vec<&[u8]> = Vec::with_capacity(1 + validators.len() * 2);
    slices.push(&count_bytes);
    for (id, pk) in validators {
        slices.push(id.as_bytes());
        slices.push(pk.as_bytes());
    }
    blake3_domain_hex("octopai.bft.valset.v2", &slices)
}

#[allow(clippy::too_many_arguments)]
pub fn compute_block_hash_v2(
    height: u64,
    prev_hash: &str,
    proposer_id: &str,
    topic: &str,
    payload_hash: &str,
    view: u32,
    timestamp: &str,
    validator_count: usize,
    validator_set_hash: &str,
) -> String {
    blake3_domain_hex(
        "octopai.bft.block.v2",
        &[
            &height.to_le_bytes(),
            prev_hash.as_bytes(),
            proposer_id.as_bytes(),
            topic.as_bytes(),
            payload_hash.as_bytes(),
            &view.to_le_bytes(),
            timestamp.as_bytes(),
            &(validator_count as u64).to_le_bytes(),
            validator_set_hash.as_bytes(),
        ],
    )
}

pub fn compute_block_hash(
    height: u64,
    prev_hash: &str,
    proposer_id: &str,
    topic: &str,
    payload_hash: &str,
    view: u32,
    timestamp: &str,
) -> String {
    blake3_domain_hex(
        "octopai.bft.block.v1",
        &[
            &height.to_le_bytes(),
            prev_hash.as_bytes(),
            proposer_id.as_bytes(),
            topic.as_bytes(),
            payload_hash.as_bytes(),
            &view.to_le_bytes(),
            timestamp.as_bytes(),
        ],
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlashEvent {
    pub id: String,
    pub validator_id: String,
    pub validator_name: String,
    pub height: u64,
    pub view: u32,
    #[serde(default)]
    pub phase: VotePhase,
    pub reason: String, // "equivocation" | "corrupt_signature"
    pub evidence_hash_a: String,
    pub evidence_hash_b: String,
    pub sig_a: String,
    pub sig_b: String,
    pub slashed_ukex: i64,
    pub created_at: String,
}

/// Cryptographically verify that a `SlashEvent` proves equivocation by `pubkey_hex`:
/// two valid Ed25519 signatures over two distinct block hashes for the same
/// `(height, view, phase)`.
pub fn verify_slash_event(slash: &SlashEvent, pubkey_hex: &str) -> bool {
    if slash.height == 0
        || slash.reason != "equivocation"
        || slash.evidence_hash_a.is_empty()
        || slash.evidence_hash_b.is_empty()
        || slash.evidence_hash_a == slash.evidence_hash_b
    {
        return false;
    }
    let msg_a = vote_sign_bytes(
        slash.height,
        slash.view,
        slash.phase,
        &slash.evidence_hash_a,
    );
    let msg_b = vote_sign_bytes(
        slash.height,
        slash.view,
        slash.phase,
        &slash.evidence_hash_b,
    );
    verify_ed25519_hex(pubkey_hex, &msg_a, &slash.sig_a).is_ok()
        && verify_ed25519_hex(pubkey_hex, &msg_b, &slash.sig_b).is_ok()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BftBlock {
    pub height: u64,
    pub view: u32,
    pub prev_hash: String,
    pub block_hash: String,
    pub proposer_id: String,
    pub topic: String,
    pub payload_preview: String,
    pub payload_hash: String,
    pub validator_count: usize,
    pub quorum_required: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validator_set_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validator_ids: Option<Vec<String>>,
    pub precommits: Vec<SignedVote>,
    pub pq_sig_b64: String,
    pub pq_sig_fingerprint: String,
    pub ed25519_checkpoint_sig: String,
    pub timestamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BftRound {
    pub id: String,
    pub height: u64,
    pub views_attempted: u32,
    pub final_view: u32,
    pub proposer_id: String,
    pub proposed_hash: String,
    pub topic: String,
    pub committed: bool,
    pub fast_path: bool,
    pub quorum_required: usize,
    pub validator_count: usize,
    pub prevotes_valid: usize,
    pub precommits_valid: usize,
    pub prevotes: Vec<SignedVote>,
    pub precommits: Vec<SignedVote>,
    pub view_changes: Vec<String>,
    pub failure_reason: Option<String>,
    pub elapsed_us: u64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BftOutcome {
    pub committed: bool,
    pub block: Option<BftBlock>,
    pub round: BftRound,
    pub new_slashes: Vec<SlashEvent>,
}

/// Live validator handle passed into `run_consensus_round`.
pub struct ValidatorSigner {
    pub id: String,
    pub name: String,
    pub identity: Ed25519Identity,
    pub quarantined: bool,
    pub fault_mode: FaultMode,
    pub stake_ukex: i64,
}

/// Execute a complete, cryptographically signed single-process BFT consensus round
/// using in-memory `ValidatorSigner` handles and simulated `FaultMode` injection.
pub fn run_consensus_round(
    height: u64,
    prev_hash: &str,
    topic: &str,
    payload: &str,
    validators: &[ValidatorSigner],
    node_identity: &HybridIdentity,
) -> Result<BftOutcome, BftError> {
    if height == 0 {
        return Err(BftError::InvalidHeight);
    }
    let n = validators.len();
    if n < 4 {
        return Err(BftError::InsufficientValidators(n));
    }
    let mut seen_ids = BTreeSet::new();
    let mut seen_pks = BTreeSet::new();
    for v in validators {
        if !seen_ids.insert(v.id.as_str()) {
            return Err(BftError::DuplicateValidatorId(v.id.clone()));
        }
        let pk_bytes = v.identity.public_key_bytes();
        if !seen_pks.insert(pk_bytes) {
            return Err(BftError::DuplicateValidatorKey(v.identity.public_key_hex()));
        }
    }
    let start = Instant::now();
    let timestamp = Utc::now().to_rfc3339();
    let payload_hash = blake3_hex(payload.as_bytes());
    let quorum = compute_quorum(
        n,
        validators.iter().filter(|v| !v.quarantined).count(),
        validators.iter().filter(|v| v.quarantined).count(),
    );

    // Deterministic leader rotation with Simplex-style fast view-change if proposer is faulty/quarantined.
    let mut view_changes = Vec::new();
    let mut chosen_view = 0u32;
    let base_idx = ((height - 1) % (n as u64)) as usize;
    let mut proposer_idx = base_idx;
    let mut found_leader = false;
    for v in 0..(n as u32) {
        let idx = (base_idx + (v as usize)) % n;
        let cand = &validators[idx];
        if cand.quarantined {
            view_changes.push(format!(
                "view {v}: skipped quarantined proposer {}",
                cand.name
            ));
            continue;
        }
        if cand.fault_mode == FaultMode::Silent {
            view_changes.push(format!(
                "view {v}: nullified silent proposer {} (timeout)",
                cand.name
            ));
            continue;
        }
        chosen_view = v;
        proposer_idx = idx;
        found_leader = true;
        break;
    }

    let valset_map: BTreeMap<String, String> = validators
        .iter()
        .map(|v| (v.id.clone(), v.identity.public_key_hex()))
        .collect();
    let valset_hash = compute_validator_set_hash(&valset_map);
    let valset_ids: Vec<String> = valset_map.keys().cloned().collect();
    let proposer_id = validators[proposer_idx].id.clone();
    let proposed_hash = compute_block_hash_v2(
        height,
        prev_hash,
        &proposer_id,
        topic,
        &payload_hash,
        chosen_view,
        &timestamp,
        n,
        &valset_hash,
    );
    let conflicting_hash = blake3_domain_hex(
        "octopai.bft.conflict.v1",
        &[proposed_hash.as_bytes(), b"fork"],
    );

    if !found_leader {
        let round = BftRound {
            id: format!("rnd_{}", Uuid::new_v4().simple()),
            height,
            views_attempted: n as u32,
            final_view: chosen_view,
            proposer_id,
            proposed_hash,
            topic: topic.to_string(),
            committed: false,
            fast_path: false,
            quorum_required: quorum.required,
            validator_count: n,
            prevotes_valid: 0,
            precommits_valid: 0,
            prevotes: Vec::new(),
            precommits: Vec::new(),
            view_changes,
            failure_reason: Some("No responsive proposer available across all views.".into()),
            elapsed_us: start.elapsed().as_micros() as u64,
            created_at: timestamp,
        };
        return Ok(BftOutcome {
            committed: false,
            block: None,
            round,
            new_slashes: Vec::new(),
        });
    }

    let mut new_slashes = Vec::new();
    let mut slashed_ids = BTreeSet::new();

    // Phase 1: Prevote (Notarize)
    let prevotes = collect_phase_votes(
        validators,
        height,
        chosen_view,
        VotePhase::Prevote,
        &proposed_hash,
        &conflicting_hash,
        &timestamp,
        &mut slashed_ids,
        &mut new_slashes,
    );
    let prevotes_valid = prevotes.iter().filter(|v| v.valid).count();

    if prevotes_valid < quorum.required {
        let round = BftRound {
            id: format!("rnd_{}", Uuid::new_v4().simple()),
            height,
            views_attempted: chosen_view + 1,
            final_view: chosen_view,
            proposer_id,
            proposed_hash,
            topic: topic.to_string(),
            committed: false,
            fast_path: false,
            quorum_required: quorum.required,
            validator_count: n,
            prevotes_valid,
            precommits_valid: 0,
            prevotes,
            precommits: Vec::new(),
            view_changes,
            failure_reason: Some(format!(
                "Prevote quorum not reached: {prevotes_valid}/{} valid votes (need {}).",
                n, quorum.required
            )),
            elapsed_us: start.elapsed().as_micros() as u64,
            created_at: timestamp,
        };
        return Ok(BftOutcome {
            committed: false,
            block: None,
            round,
            new_slashes,
        });
    }

    // Phase 2: Precommit (Finalize) — already-slashed equivocators are excluded
    let precommits = collect_phase_votes(
        validators,
        height,
        chosen_view,
        VotePhase::Precommit,
        &proposed_hash,
        &conflicting_hash,
        &timestamp,
        &mut slashed_ids,
        &mut new_slashes,
    );
    let precommits_valid = precommits.iter().filter(|v| v.valid).count();
    let committed = precommits_valid >= quorum.required;

    let block = if committed {
        let hybrid = node_identity
            .sign(proposed_hash.as_bytes())
            .map_err(|e| BftError::Crypto(e.to_string()))?;
        let preview: String = payload.chars().take(180).collect();
        Some(BftBlock {
            height,
            view: chosen_view,
            prev_hash: prev_hash.to_string(),
            block_hash: proposed_hash.clone(),
            proposer_id: proposer_id.clone(),
            topic: topic.to_string(),
            payload_preview: preview,
            payload_hash,
            validator_count: n,
            quorum_required: quorum.required,
            validator_set_hash: Some(valset_hash),
            validator_ids: Some(valset_ids),
            precommits: precommits.iter().filter(|v| v.valid).cloned().collect(),
            pq_sig_b64: hybrid.ml_dsa_65_sig_b64,
            pq_sig_fingerprint: hybrid.pq_sig_fingerprint,
            ed25519_checkpoint_sig: hybrid.ed25519_sig_hex,
            timestamp: timestamp.clone(),
        })
    } else {
        None
    };

    let round = BftRound {
        id: format!("rnd_{}", Uuid::new_v4().simple()),
        height,
        views_attempted: chosen_view + 1,
        final_view: chosen_view,
        proposer_id,
        proposed_hash,
        topic: topic.to_string(),
        committed,
        fast_path: committed && chosen_view == 0 && new_slashes.is_empty(),
        quorum_required: quorum.required,
        validator_count: n,
        prevotes_valid,
        precommits_valid,
        prevotes,
        precommits,
        view_changes,
        failure_reason: if committed {
            None
        } else {
            Some(format!(
                "Precommit quorum not reached: {precommits_valid}/{} valid votes (need {}).",
                n, quorum.required
            ))
        },
        elapsed_us: start.elapsed().as_micros() as u64,
        created_at: timestamp,
    };

    Ok(BftOutcome {
        committed,
        block,
        round,
        new_slashes,
    })
}

#[allow(clippy::too_many_arguments)]
fn collect_phase_votes(
    validators: &[ValidatorSigner],
    height: u64,
    view: u32,
    phase: VotePhase,
    proposed_hash: &str,
    conflicting_hash: &str,
    timestamp: &str,
    slashed_ids: &mut BTreeSet<String>,
    new_slashes: &mut Vec<SlashEvent>,
) -> Vec<SignedVote> {
    let msg_a = vote_sign_bytes(height, view, phase, proposed_hash);
    let msg_b = vote_sign_bytes(height, view, phase, conflicting_hash);
    let mut votes = Vec::with_capacity(validators.len());

    for v in validators {
        let pk = v.identity.public_key_hex();
        if v.quarantined || slashed_ids.contains(&v.id) {
            votes.push(SignedVote {
                validator_id: v.id.clone(),
                validator_name: v.name.clone(),
                pubkey_hex: pk,
                height,
                view,
                phase,
                block_hash: String::new(),
                signature_hex: String::new(),
                valid: false,
                outcome: "quarantined".into(),
            });
            continue;
        }
        match v.fault_mode {
            FaultMode::None => {
                let sig = v.identity.sign_hex(&msg_a);
                let ok = verify_ed25519_hex(&pk, &msg_a, &sig).is_ok();
                votes.push(SignedVote {
                    validator_id: v.id.clone(),
                    validator_name: v.name.clone(),
                    pubkey_hex: pk,
                    height,
                    view,
                    phase,
                    block_hash: proposed_hash.to_string(),
                    signature_hex: sig,
                    valid: ok,
                    outcome: if ok { "accepted" } else { "corrupt_sig" }.into(),
                });
            }
            FaultMode::Silent => {
                votes.push(SignedVote {
                    validator_id: v.id.clone(),
                    validator_name: v.name.clone(),
                    pubkey_hex: pk,
                    height,
                    view,
                    phase,
                    block_hash: String::new(),
                    signature_hex: String::new(),
                    valid: false,
                    outcome: "silent".into(),
                });
            }
            FaultMode::Corrupt => {
                let mut sig = v.identity.sign_hex(&msg_a);
                // Flip the final nibble so signature verification deterministically rejects it.
                let replacement = if sig.ends_with('0') { '1' } else { '0' };
                sig.pop();
                sig.push(replacement);
                let ok = verify_ed25519_hex(&pk, &msg_a, &sig).is_ok();
                votes.push(SignedVote {
                    validator_id: v.id.clone(),
                    validator_name: v.name.clone(),
                    pubkey_hex: pk,
                    height,
                    view,
                    phase,
                    block_hash: proposed_hash.to_string(),
                    signature_hex: sig,
                    valid: ok,
                    outcome: "corrupt_sig".into(),
                });
            }
            FaultMode::Equivocate => {
                // Validator double-signs two distinct block hashes in the same (height, view, phase).
                let sig_a = v.identity.sign_hex(&msg_a);
                let sig_b = v.identity.sign_hex(&msg_b);
                let both_valid = verify_ed25519_hex(&pk, &msg_a, &sig_a).is_ok()
                    && verify_ed25519_hex(&pk, &msg_b, &sig_b).is_ok();
                if both_valid && slashed_ids.insert(v.id.clone()) {
                    let slash_amt = DEFAULT_SLASH_UKEX.min(v.stake_ukex.max(0));
                    new_slashes.push(SlashEvent {
                        id: format!("sl_{}", Uuid::new_v4().simple()),
                        validator_id: v.id.clone(),
                        validator_name: v.name.clone(),
                        height,
                        view,
                        phase,
                        reason: "equivocation".into(),
                        evidence_hash_a: proposed_hash.to_string(),
                        evidence_hash_b: conflicting_hash.to_string(),
                        sig_a,
                        sig_b: sig_b.clone(),
                        slashed_ukex: slash_amt,
                        created_at: timestamp.to_string(),
                    });
                }
                votes.push(SignedVote {
                    validator_id: v.id.clone(),
                    validator_name: v.name.clone(),
                    pubkey_hex: pk,
                    height,
                    view,
                    phase,
                    block_hash: conflicting_hash.to_string(),
                    signature_hex: sig_b,
                    valid: false,
                    outcome: "equivocated".into(),
                });
            }
        }
    }
    votes
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChainVerifyReport {
    pub valid: bool,
    pub blocks_checked: usize,
    pub signatures_verified: usize,
    pub head_hash: String,
    pub issues: Vec<String>,
}

/// Verify the entire finalized BFT chain from height 1 to head, including every
/// block hash, parent link, distinct validator Ed25519 precommit signature,
/// node Ed25519 checkpoint, and FIPS 204 ML-DSA-65 checkpoint signature.
///
/// `known_validators` is the validator set as it is today. Validators may have
/// been added since older blocks were committed, so the rules are:
/// - every block needs the quorum of the validator set bound into its own hash;
/// - the bound set may grow from one block to the next but never lose a member;
/// - the validator set of block 1 is the starting set of the chain;
/// - only the newest bound block is compared with today's set: its quorum must be
///   larger than the number of validators today's set tolerates as faulty
///   (`f = (n - 1) / 3`), so it cannot have been signed by faulty validators alone.
///   Older blocks are covered by the block hashes that link them to the newest one.
///
/// # Limits
///
/// - The check on the newest block shows only that it was not signed by faulty
///   validators alone. It is weaker than requiring a two-thirds quorum of today's
///   set, because validators can be added without committing a block.
/// - The fewest signatures on a newest block that verifies is therefore `f + 1` of
///   today's set (about a third of it plus one), not two thirds.
/// - If today's set has at least `3 * q + 1` members, where `q` is the quorum of the
///   newest block's own set, the chain is reported invalid until the larger set
///   commits a block. That is 10 validators for a newest block bound to 4, 19 for
///   8, 34 for 16: a little more than twice the newest block's set.
/// - Legacy blocks that carry no bound validator set are compared with today's
///   validator count instead. A chain that contains one is reported invalid as
///   soon as any validator is added, and committing new blocks does not change that.
pub fn verify_chain(
    blocks: &[BftBlock],
    known_validators: &BTreeMap<String, String>,
    node_ed_pubkey_hex: &str,
    node_pq_pubkey_b64: &str,
) -> ChainVerifyReport {
    let mut issues = Vec::new();
    let mut expected_prev = GENESIS_HASH.to_string();
    let mut sigs_verified = 0usize;

    if !blocks.is_empty() && known_validators.len() < 4 {
        issues.push(format!(
            "insufficient known validators for BFT: {} < 4",
            known_validators.len()
        ));
    }
    let min_bft_quorum = compute_quorum(4, 4, 0).required;
    let known_n = known_validators.len();
    let known_q = compute_quorum(known_n.max(4), known_n.max(4), 0);
    let mut prev_bound_members: Option<BTreeSet<String>> = None;
    // (height, validator_count, quorum) of the newest block with a bound validator set.
    let mut newest_bound: Option<(u64, usize, usize)> = None;

    for (idx, blk) in blocks.iter().enumerate() {
        let expected_h = (idx as u64) + 1;
        if blk.height != expected_h {
            issues.push(format!(
                "height gap: expected {expected_h}, found {}",
                blk.height
            ));
        }
        if blk.prev_hash != expected_prev {
            issues.push(format!("block {} prev_hash mismatch", blk.height));
        }
        let (recomputed, expected_quorum, bound_members): (String, usize, Option<BTreeSet<&str>>) =
            if let Some(ref vset_hash) = blk.validator_set_hash {
                let h = compute_block_hash_v2(
                    blk.height,
                    &blk.prev_hash,
                    &blk.proposer_id,
                    &blk.topic,
                    &blk.payload_hash,
                    blk.view,
                    &blk.timestamp,
                    blk.validator_count,
                    vset_hash,
                );
                if blk.validator_count < 4 {
                    issues.push(format!(
                        "block {} bound validator_count {} < 4",
                        blk.height, blk.validator_count
                    ));
                }
                let mut members = BTreeSet::new();
                let mut subset_map = BTreeMap::new();
                match blk.validator_ids.as_ref() {
                    Some(ids) => {
                        if ids.len() != blk.validator_count {
                            issues.push(format!(
                                "block {} validator_ids length {} != validator_count {}",
                                blk.height,
                                ids.len(),
                                blk.validator_count
                            ));
                        }
                        if !ids.windows(2).all(|w| w[0] < w[1]) {
                            issues.push(format!(
                                "block {} validator_ids must be strictly sorted and unique",
                                blk.height
                            ));
                        }
                        for id in ids {
                            if !members.insert(id.as_str()) {
                                issues.push(format!(
                                    "block {} duplicate validator_id {}",
                                    blk.height, id
                                ));
                                continue;
                            }
                            if let Some(pk) = known_validators.get(id) {
                                subset_map.insert(id.clone(), pk.clone());
                            } else {
                                issues.push(format!(
                                    "block {} bound validator {} not in known_validators",
                                    blk.height, id
                                ));
                            }
                        }
                        if !members.contains(blk.proposer_id.as_str()) {
                            issues.push(format!(
                                "block {} proposer {} not in bound validator_ids",
                                blk.height, blk.proposer_id
                            ));
                        }
                        let recomputed_vset = compute_validator_set_hash(&subset_map);
                        if recomputed_vset != *vset_hash {
                            issues
                                .push(format!("block {} validator_set_hash mismatch", blk.height));
                        }
                        if let Some(ref prev_set) = prev_bound_members {
                            let dropped = prev_set
                                .iter()
                                .any(|prev_id| !members.contains(prev_id.as_str()));
                            if dropped {
                                issues.push(format!(
                                    "block {} validator set shrank or dropped prior members",
                                    blk.height
                                ));
                            }
                        }
                        prev_bound_members =
                            Some(members.iter().map(|s| (*s).to_string()).collect());
                    }
                    None => {
                        issues.push(format!(
                            "block {} missing validator_ids for bound validator_set_hash",
                            blk.height
                        ));
                    }
                }
                let exp_q =
                    compute_quorum(blk.validator_count.max(4), blk.validator_count.max(4), 0)
                        .required
                        .max(min_bft_quorum);
                newest_bound = Some((blk.height, blk.validator_count, exp_q));
                (h, exp_q, Some(members))
            } else {
                // Legacy v1 block without bound validator_set_hash: verify v1 hash and
                // enforce quorum derived from known_validators.len() rather than trusting
                // unauthenticated blk.validator_count.
                let h = compute_block_hash(
                    blk.height,
                    &blk.prev_hash,
                    &blk.proposer_id,
                    &blk.topic,
                    &blk.payload_hash,
                    blk.view,
                    &blk.timestamp,
                );
                if blk.validator_count < 4 {
                    issues.push(format!(
                        "block {} legacy validator_count {} < 4",
                        blk.height, blk.validator_count
                    ));
                }
                if known_n >= 4 && blk.validator_count < known_n {
                    issues.push(format!(
                        "block {} legacy validator_count {} < known_validators {}",
                        blk.height, blk.validator_count, known_n
                    ));
                }
                let effective_n = known_n.max(4).max(blk.validator_count);
                let exp_q = compute_quorum(effective_n, effective_n, 0)
                    .required
                    .max(min_bft_quorum);
                (h, exp_q, None)
            };
        if recomputed != blk.block_hash {
            issues.push(format!("block {} hash mismatch", blk.height));
        }

        let mut seen = BTreeSet::new();
        let mut valid_votes = 0usize;
        let msg = vote_sign_bytes(blk.height, blk.view, VotePhase::Precommit, &blk.block_hash);
        for vote in &blk.precommits {
            if !seen.insert(vote.validator_id.clone()) {
                issues.push(format!(
                    "block {} duplicate precommit from {}",
                    blk.height, vote.validator_id
                ));
                continue;
            }
            if let Some(ref members) = bound_members {
                if !members.contains(vote.validator_id.as_str()) {
                    issues.push(format!(
                        "block {} precommit from validator {} outside bound set",
                        blk.height, vote.validator_id
                    ));
                    continue;
                }
            }
            let Some(expected_pk) = known_validators.get(&vote.validator_id) else {
                issues.push(format!(
                    "block {} unknown validator {}",
                    blk.height, vote.validator_id
                ));
                continue;
            };
            if !vote.valid || vote.outcome != "accepted" {
                issues.push(format!(
                    "block {} precommit from {} is not marked valid/accepted",
                    blk.height, vote.validator_id
                ));
                continue;
            }
            if vote.pubkey_hex.len() != 64
                || !vote.pubkey_hex.bytes().all(|b| b.is_ascii_hexdigit())
                || !vote.pubkey_hex.eq_ignore_ascii_case(expected_pk)
            {
                issues.push(format!(
                    "block {} precommit pubkey_hex mismatch for {}",
                    blk.height, vote.validator_id
                ));
                continue;
            }
            if vote.height != blk.height
                || vote.view != blk.view
                || vote.phase != VotePhase::Precommit
                || vote.block_hash != blk.block_hash
            {
                issues.push(format!(
                    "block {} mismatched precommit metadata from {}",
                    blk.height, vote.validator_id
                ));
                continue;
            }
            if verify_ed25519_hex(expected_pk, &msg, &vote.signature_hex).is_ok() {
                valid_votes += 1;
                sigs_verified += 1;
            } else {
                issues.push(format!(
                    "block {} invalid precommit sig from {}",
                    blk.height, vote.validator_id
                ));
            }
        }
        let min_required = expected_quorum.max(blk.quorum_required);
        if blk.quorum_required < expected_quorum {
            issues.push(format!(
                "block {} forged quorum_required {} < expected {}",
                blk.height, blk.quorum_required, expected_quorum
            ));
        }
        if valid_votes < min_required {
            issues.push(format!(
                "block {} quorum shortfall: {valid_votes} < {min_required}",
                blk.height
            ));
        }
        if verify_ed25519_hex(
            node_ed_pubkey_hex,
            blk.block_hash.as_bytes(),
            &blk.ed25519_checkpoint_sig,
        )
        .is_ok()
        {
            sigs_verified += 1;
        } else {
            issues.push(format!("block {} invalid Ed25519 checkpoint", blk.height));
        }
        if verify_ml_dsa_65_b64(
            node_pq_pubkey_b64,
            blk.block_hash.as_bytes(),
            &blk.pq_sig_b64,
        )
        .is_ok()
        {
            sigs_verified += 1;
        } else {
            issues.push(format!("block {} invalid ML-DSA-65 checkpoint", blk.height));
        }
        expected_prev = blk.block_hash.clone();
    }

    // A subset of today's validators that is small enough to consist only of faulty members
    // (for example 3 of 12 signing a block bound to 4 validators) must not be able to present
    // its own block as the chain head. Blocks below the head are not compared with today's set:
    // they were signed before later validators joined, and each is fixed by the hash links up
    // to the head.
    if let Some((height, count, quorum)) = newest_bound {
        if known_n >= 4 && quorum <= known_q.f {
            issues.push(format!(
                "block {height} could have been signed by faulty validators alone: its validator set of {count} needs {quorum} signatures, and today's set of {known_n} tolerates {} faulty validators",
                known_q.f
            ));
        }
    }

    ChainVerifyReport {
        valid: issues.is_empty(),
        blocks_checked: blocks.len(),
        signatures_verified: sigs_verified,
        head_hash: expected_prev,
        issues,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_validators(n: usize) -> Vec<ValidatorSigner> {
        (0..n)
            .map(|i| ValidatorSigner {
                id: format!("arm-{i}"),
                name: format!("Arm {i}"),
                identity: Ed25519Identity::generate(),
                quarantined: false,
                fault_mode: FaultMode::None,
                stake_ukex: 10_000_000,
            })
            .collect()
    }

    #[test]
    fn quorum_math_guarantees_intersection() {
        let q8 = compute_quorum(8, 8, 0);
        assert_eq!((q8.n, q8.f, q8.required, q8.can_finalize), (8, 2, 6, true));
        let q4 = compute_quorum(4, 4, 0);
        assert_eq!((q4.f, q4.required), (1, 3));
        let q7 = compute_quorum(7, 7, 0);
        assert_eq!((q7.f, q7.required), (2, 5));
        // 2*q - n >= f + 1 for all n in 4..=32
        for n in 4..=32 {
            let q = compute_quorum(n, n, 0);
            assert!(2 * q.required - n > q.f, "n={n}");
        }
        // Extreme validator counts must not overflow usize in 2 * n.
        let high = 1usize << (usize::BITS - 1);
        let q_high = compute_quorum(high, high, 0);
        assert_eq!(q_high.required as u128, (2 * (high as u128)) / 3 + 1);
        let q_max = compute_quorum(usize::MAX, usize::MAX, 0);
        assert_eq!(q_max.required as u128, (2 * (usize::MAX as u128)) / 3 + 1);
    }

    #[test]
    fn commits_with_two_byzantine_arms_and_slashes_equivocator() {
        let node = HybridIdentity::generate().unwrap();
        let mut vals = make_validators(8);
        vals[0].fault_mode = FaultMode::Silent; // triggers view change!
        vals[3].fault_mode = FaultMode::Equivocate; // gets slashed!

        let out =
            run_consensus_round(1, GENESIS_HASH, "task.commit", "hello", &vals, &node).unwrap();
        assert!(out.committed);
        assert_eq!(out.round.final_view, 1);
        assert_eq!(out.round.view_changes.len(), 1);
        assert_eq!(out.round.precommits_valid, 6);
        assert_eq!(out.new_slashes.len(), 1);
        assert_eq!(out.new_slashes[0].validator_id, "arm-3");
        assert_eq!(out.new_slashes[0].slashed_ukex, DEFAULT_SLASH_UKEX);

        let known: BTreeMap<String, String> = vals
            .iter()
            .map(|v| (v.id.clone(), v.identity.public_key_hex()))
            .collect();
        let blk = out.block.unwrap();
        let rep = verify_chain(
            std::slice::from_ref(&blk),
            &known,
            &node.ed25519.public_key_hex(),
            &node.pq_public_key_b64(),
        );
        assert!(rep.valid, "issues={:?}", rep.issues);
        assert_eq!(rep.signatures_verified, 8); // 6 precommits + 1 ed25519 + 1 ML-DSA-65

        // Tamper block topic -> verification fails
        let mut bad = blk;
        bad.topic = "forged".into();
        let bad_rep = verify_chain(
            &[bad],
            &known,
            &node.ed25519.public_key_hex(),
            &node.pq_public_key_b64(),
        );
        assert!(!bad_rep.valid);
    }

    #[test]
    fn fails_closed_when_three_of_eight_are_faulty() {
        let node = HybridIdentity::generate().unwrap();
        let mut vals = make_validators(8);
        vals[1].fault_mode = FaultMode::Equivocate;
        vals[2].fault_mode = FaultMode::Corrupt;
        vals[5].fault_mode = FaultMode::Silent;

        let out =
            run_consensus_round(1, GENESIS_HASH, "task.commit", "hello", &vals, &node).unwrap();
        assert!(!out.committed);
        assert!(out.block.is_none());
        assert_eq!(out.round.prevotes_valid, 5);
        assert_eq!(out.new_slashes.len(), 1);
    }

    #[test]
    fn rejects_fewer_than_four_validators_and_all_silent() {
        let node = HybridIdentity::generate().unwrap();
        assert!(
            run_consensus_round(1, GENESIS_HASH, "t", "p", &make_validators(3), &node).is_err()
        );
        let mut vals = make_validators(4);
        for v in &mut vals {
            v.fault_mode = FaultMode::Silent;
        }
        let out = run_consensus_round(1, GENESIS_HASH, "t", "p", &vals, &node).unwrap();
        assert!(!out.committed);
        assert_eq!(FaultMode::parse("equivocate"), Some(FaultMode::Equivocate));
        assert_eq!(FaultMode::parse("bogus"), None);
    }

    #[test]
    fn regression_verify_chain_rejects_forged_quorum_and_replayed_prevote() {
        let node = HybridIdentity::generate().unwrap();
        let vals = make_validators(8);
        let known: BTreeMap<String, String> = vals
            .iter()
            .map(|v| (v.id.clone(), v.identity.public_key_hex()))
            .collect();
        let out =
            run_consensus_round(1, GENESIS_HASH, "task.commit", "payload", &vals, &node).unwrap();
        let blk = out.block.unwrap();

        // 1. Forging quorum_required=0 and stripping precommits must fail verification
        let mut forged = blk.clone();
        forged.quorum_required = 0;
        forged.precommits.clear();
        let rep = verify_chain(
            &[forged],
            &known,
            &node.ed25519.public_key_hex(),
            &node.pq_public_key_b64(),
        );
        assert!(!rep.valid, "forged quorum_required=0 must be rejected");
        assert!(rep.issues.iter().any(|i| i.contains("quorum")));

        // 2. Mutating vote metadata (view/phase/height) while keeping a valid precommit signature
        //    for the block's message must still be rejected by the metadata guard.
        let mut bad_meta = blk.clone();
        bad_meta.precommits.truncate(6); // exactly quorum
        bad_meta.precommits[0].view = blk.view + 1;
        bad_meta.precommits[0].phase = VotePhase::Prevote;
        bad_meta.precommits[0].height = blk.height + 1;
        let rep2 = verify_chain(
            &[bad_meta],
            &known,
            &node.ed25519.public_key_hex(),
            &node.pq_public_key_b64(),
        );
        assert!(
            !rep2.valid,
            "mismatched vote metadata with valid sig must be rejected"
        );
        assert!(
            rep2.issues
                .iter()
                .any(|i| i.contains("mismatched precommit metadata")),
            "expected metadata mismatch issue, got: {:?}",
            rep2.issues
        );

        // 3. Adding a 9th known validator after committing with 8 must keep historical blocks valid
        let mut expanded_known = known.clone();
        let extra = Ed25519Identity::generate();
        expanded_known.insert("arm-8".into(), extra.public_key_hex());
        let rep3 = verify_chain(
            std::slice::from_ref(&blk),
            &expanded_known,
            &node.ed25519.public_key_hex(),
            &node.pq_public_key_b64(),
        );
        assert!(
            rep3.valid,
            "adding a 9th validator after commit must keep historical block valid: {:?}",
            rep3.issues
        );

        // 4. Forging a lower validator_count / quorum_required on a bound v2 block must fail
        let mut forged_bound = blk.clone();
        forged_bound.validator_count = 4;
        forged_bound.quorum_required = 3;
        forged_bound.precommits.truncate(3);
        let rep4 = verify_chain(
            &[forged_bound],
            &known,
            &node.ed25519.public_key_hex(),
            &node.pq_public_key_b64(),
        );
        assert!(
            !rep4.valid,
            "forged lower bound validator_count/quorum_required must fail"
        );
        assert!(
            rep4.issues.iter().any(|i| i.contains("hash mismatch")),
            "expected bound header hash mismatch, got: {:?}",
            rep4.issues
        );

        // 5. Legacy v1 block (no validator_set_hash / validator_ids in JSON) loads & verifies,
        //    and rejects forged quorum below compute_quorum(4).
        let legacy_hash = compute_block_hash(
            1,
            GENESIS_HASH,
            &vals[0].id,
            "legacy.topic",
            &blake3_hex(b"legacy"),
            0,
            "2026-12-15T00:00:00Z",
        );
        let legacy_msg = vote_sign_bytes(1, 0, VotePhase::Precommit, &legacy_hash);
        let legacy_precommits: Vec<SignedVote> = vals
            .iter()
            .take(6)
            .map(|v| SignedVote {
                validator_id: v.id.clone(),
                validator_name: v.name.clone(),
                pubkey_hex: v.identity.public_key_hex(),
                height: 1,
                view: 0,
                phase: VotePhase::Precommit,
                block_hash: legacy_hash.clone(),
                signature_hex: v.identity.sign_hex(&legacy_msg),
                valid: true,
                outcome: "accepted".into(),
            })
            .collect();
        let legacy_sig = node.sign(legacy_hash.as_bytes()).unwrap();
        let legacy_json = serde_json::json!({
            "height": 1,
            "view": 0,
            "prev_hash": GENESIS_HASH,
            "block_hash": legacy_hash,
            "proposer_id": vals[0].id,
            "topic": "legacy.topic",
            "payload_preview": "legacy",
            "payload_hash": blake3_hex(b"legacy"),
            "validator_count": 8,
            "quorum_required": 6,
            "precommits": legacy_precommits,
            "pq_sig_b64": legacy_sig.ml_dsa_65_sig_b64,
            "pq_sig_fingerprint": legacy_sig.pq_sig_fingerprint,
            "ed25519_checkpoint_sig": legacy_sig.ed25519_sig_hex,
            "timestamp": "2026-12-15T00:00:00Z"
        });
        let legacy_blk: BftBlock = serde_json::from_value(legacy_json).unwrap();
        assert!(legacy_blk.validator_set_hash.is_none());
        let rep5 = verify_chain(
            std::slice::from_ref(&legacy_blk),
            &known,
            &node.ed25519.public_key_hex(),
            &node.pq_public_key_b64(),
        );
        assert!(
            rep5.valid,
            "intact legacy v1 block must verify against matching validator set: {:?}",
            rep5.issues
        );
        let mut forged_legacy = legacy_blk.clone();
        forged_legacy.quorum_required = 2;
        forged_legacy.precommits.truncate(2);
        let rep6 = verify_chain(
            &[forged_legacy],
            &known,
            &node.ed25519.public_key_hex(),
            &node.pq_public_key_b64(),
        );
        assert!(
            !rep6.valid,
            "legacy v1 block with forged quorum < compute_quorum(4) must fail"
        );

        // 6. Legacy v1 quorum downgrade: reducing unauthenticated validator_count from 8 -> 4
        //    and quorum_required from 6 -> 3 with only 3 precommits must fail against 8 known validators.
        let mut downgraded_legacy = legacy_blk;
        downgraded_legacy.validator_count = 4;
        downgraded_legacy.quorum_required = 3;
        downgraded_legacy.precommits.truncate(3);
        let rep7 = verify_chain(
            &[downgraded_legacy],
            &known,
            &node.ed25519.public_key_hex(),
            &node.pq_public_key_b64(),
        );
        assert!(
            !rep7.valid,
            "legacy v1 quorum downgrade to 3-of-4 against 8 known validators must fail"
        );
    }

    #[test]
    fn regression_c3_v2_byzantine_subset_and_set_continuity() {
        let node = HybridIdentity::generate().unwrap();
        let vals12 = make_validators(12);
        let known12: BTreeMap<String, String> = vals12
            .iter()
            .map(|v| (v.id.clone(), v.identity.public_key_hex()))
            .collect();

        // Byzantine 3-of-12 coalition constructs a 4-member v2 block (quorum 3)
        // with valid v2 hash, 3 valid precommits, and valid node checkpoints.
        let subset4 = &vals12[..4];
        let out_sub =
            run_consensus_round(1, GENESIS_HASH, "forged.subset", "p", subset4, &node).unwrap();
        let mut forged_sub_blk = out_sub.block.unwrap();
        forged_sub_blk.precommits.truncate(3);
        let rep_sub = verify_chain(
            &[forged_sub_blk],
            &known12,
            &node.ed25519.public_key_hex(),
            &node.pq_public_key_b64(),
        );
        assert!(
            !rep_sub.valid,
            "3-of-12 Byzantine subset block must be rejected against 12 known validators"
        );
        assert!(
            rep_sub
                .issues
                .iter()
                .any(|i| i.contains("signed by faulty validators alone")),
            "expected a faulty-signers issue, got: {:?}",
            rep_sub.issues
        );

        // Validator-set continuity: monotonic growth (8 -> 9) is valid, shrinking (9 -> 8) is rejected.
        let vals9 = make_validators(9);
        let known9: BTreeMap<String, String> = vals9
            .iter()
            .map(|v| (v.id.clone(), v.identity.public_key_hex()))
            .collect();
        let b1 = run_consensus_round(1, GENESIS_HASH, "t1", "p1", &vals9[..8], &node)
            .unwrap()
            .block
            .unwrap();
        let b2 = run_consensus_round(2, &b1.block_hash, "t2", "p2", &vals9, &node)
            .unwrap()
            .block
            .unwrap();
        let rep_grow = verify_chain(
            &[b1, b2],
            &known9,
            &node.ed25519.public_key_hex(),
            &node.pq_public_key_b64(),
        );
        assert!(
            rep_grow.valid,
            "monotonic growth 8 -> 9 must verify: {:?}",
            rep_grow.issues
        );

        let b1_full = run_consensus_round(1, GENESIS_HASH, "t1", "p1", &vals9, &node)
            .unwrap()
            .block
            .unwrap();
        let b2_shrunk = run_consensus_round(2, &b1_full.block_hash, "t2", "p2", &vals9[..8], &node)
            .unwrap()
            .block
            .unwrap();
        let rep_shrink = verify_chain(
            &[b1_full, b2_shrunk],
            &known9,
            &node.ed25519.public_key_hex(),
            &node.pq_public_key_b64(),
        );
        assert!(
            !rep_shrink.valid,
            "shrinking validator set 9 -> 8 must fail"
        );
        assert!(
            rep_shrink
                .issues
                .iter()
                .any(|i| i.contains("shrank or dropped")),
            "expected shrinkage issue, got: {:?}",
            rep_shrink.issues
        );
    }

    #[test]
    fn regression_h5_m5_l5_inputs_slash_verification_valset_and_vote_fields() {
        let node = HybridIdentity::generate().unwrap();
        let vals = make_validators(4);

        // H-5: height == 0 rejected
        assert!(matches!(
            run_consensus_round(0, GENESIS_HASH, "t", "p", &vals, &node),
            Err(BftError::InvalidHeight)
        ));

        // H-5: duplicate validator id rejected
        let mut dup_id = make_validators(4);
        dup_id[1].id = dup_id[0].id.clone();
        assert!(matches!(
            run_consensus_round(1, GENESIS_HASH, "t", "p", &dup_id, &node),
            Err(BftError::DuplicateValidatorId(_))
        ));

        // H-5: duplicate validator pubkey rejected
        let mut dup_pk = make_validators(4);
        dup_pk[1].identity = dup_pk[0].identity.clone();
        assert!(matches!(
            run_consensus_round(1, GENESIS_HASH, "t", "p", &dup_pk, &node),
            Err(BftError::DuplicateValidatorKey(_))
        ));

        // H-5: extreme height u64::MAX must not overflow leader index calculation
        let extreme = run_consensus_round(u64::MAX, GENESIS_HASH, "t", "p", &vals, &node).unwrap();
        assert!(extreme.committed);

        // H-5: SlashEvent carries VotePhase, verify_slash_event works, and equivocated
        // SignedVote pairs conflicting_hash with sig_b (not sig_a).
        let mut eq_vals = make_validators(4);
        eq_vals[2].fault_mode = FaultMode::Equivocate;
        let eq_out = run_consensus_round(1, GENESIS_HASH, "t", "p", &eq_vals, &node).unwrap();
        assert!(eq_out.committed);
        assert_eq!(eq_out.new_slashes.len(), 1);
        let slash = &eq_out.new_slashes[0];
        assert_eq!(slash.phase, VotePhase::Prevote);
        let eq_pk = eq_vals[2].identity.public_key_hex();
        assert!(verify_slash_event(slash, &eq_pk));
        assert!(!verify_slash_event(
            slash,
            &eq_vals[0].identity.public_key_hex()
        ));
        let mut bad_slash = slash.clone();
        bad_slash.evidence_hash_b = bad_slash.evidence_hash_a.clone();
        assert!(!verify_slash_event(&bad_slash, &eq_pk));
        let mut bad_phase = slash.clone();
        bad_phase.phase = VotePhase::Precommit;
        assert!(!verify_slash_event(&bad_phase, &eq_pk));

        let eq_vote = eq_out
            .round
            .prevotes
            .iter()
            .find(|v| v.validator_id == "arm-2")
            .unwrap();
        assert_eq!(eq_vote.outcome, "equivocated");
        assert_eq!(eq_vote.block_hash, slash.evidence_hash_b);
        assert_eq!(eq_vote.signature_hex, slash.sig_b);
        let conflict_msg = vote_sign_bytes(
            eq_vote.height,
            eq_vote.view,
            eq_vote.phase,
            &eq_vote.block_hash,
        );
        assert!(verify_ed25519_hex(&eq_pk, &conflict_msg, &eq_vote.signature_hex).is_ok());

        // M-5: compute_validator_set_hash prevents delimiter collisions
        let mut map_a = BTreeMap::new();
        map_a.insert("a=b".to_string(), "c".to_string());
        let mut map_b = BTreeMap::new();
        map_b.insert("a".to_string(), "b=c".to_string());
        assert_ne!(
            compute_validator_set_hash(&map_a),
            compute_validator_set_hash(&map_b)
        );
        let mut map_c = BTreeMap::new();
        map_c.insert("a".to_string(), "1\nb=2".to_string());
        let mut map_d = BTreeMap::new();
        map_d.insert("a".to_string(), "1".to_string());
        map_d.insert("b".to_string(), "2".to_string());
        assert_ne!(
            compute_validator_set_hash(&map_c),
            compute_validator_set_hash(&map_d)
        );

        // L-5: verify_chain rejects invalid vote.valid, non-accepted outcome, or mismatched pubkey_hex
        let known4: BTreeMap<String, String> = vals
            .iter()
            .map(|v| (v.id.clone(), v.identity.public_key_hex()))
            .collect();
        let clean_blk = run_consensus_round(1, GENESIS_HASH, "t", "p", &vals, &node)
            .unwrap()
            .block
            .unwrap();

        let mut bad_valid = clean_blk.clone();
        bad_valid.precommits.truncate(3);
        bad_valid.precommits[0].valid = false;
        assert!(
            !verify_chain(
                &[bad_valid],
                &known4,
                &node.ed25519.public_key_hex(),
                &node.pq_public_key_b64()
            )
            .valid
        );

        let mut bad_outcome = clean_blk.clone();
        bad_outcome.precommits.truncate(3);
        bad_outcome.precommits[0].outcome = "equivocated".into();
        assert!(
            !verify_chain(
                &[bad_outcome],
                &known4,
                &node.ed25519.public_key_hex(),
                &node.pq_public_key_b64()
            )
            .valid
        );

        let mut bad_pk = clean_blk;
        bad_pk.precommits.truncate(3);
        bad_pk.precommits[0].pubkey_hex = vals[3].identity.public_key_hex();
        let rep_pk = verify_chain(
            &[bad_pk],
            &known4,
            &node.ed25519.public_key_hex(),
            &node.pq_public_key_b64(),
        );
        assert!(!rep_pk.valid);
        assert!(rep_pk
            .issues
            .iter()
            .any(|i| i.contains("pubkey_hex mismatch")));
    }

    /// A block in the old format: no validator set bound into the hash, signed by all of `vals`.
    fn legacy_block(vals: &[ValidatorSigner], node: &HybridIdentity) -> BftBlock {
        let timestamp = "2026-12-15T00:00:00Z";
        let payload_hash = blake3_hex(b"legacy");
        let block_hash = compute_block_hash(
            1,
            GENESIS_HASH,
            &vals[0].id,
            "legacy.topic",
            &payload_hash,
            0,
            timestamp,
        );
        let msg = vote_sign_bytes(1, 0, VotePhase::Precommit, &block_hash);
        let precommits = vals
            .iter()
            .map(|v| SignedVote {
                validator_id: v.id.clone(),
                validator_name: v.name.clone(),
                pubkey_hex: v.identity.public_key_hex(),
                height: 1,
                view: 0,
                phase: VotePhase::Precommit,
                block_hash: block_hash.clone(),
                signature_hex: v.identity.sign_hex(&msg),
                valid: true,
                outcome: "accepted".into(),
            })
            .collect();
        let sig = node.sign(block_hash.as_bytes()).unwrap();
        BftBlock {
            height: 1,
            view: 0,
            prev_hash: GENESIS_HASH.into(),
            block_hash,
            proposer_id: vals[0].id.clone(),
            topic: "legacy.topic".into(),
            payload_preview: "legacy".into(),
            payload_hash,
            validator_count: vals.len(),
            quorum_required: compute_quorum(vals.len(), vals.len(), 0).required,
            validator_set_hash: None,
            validator_ids: None,
            precommits,
            pq_sig_b64: sig.ml_dsa_65_sig_b64,
            pq_sig_fingerprint: sig.pq_sig_fingerprint,
            ed25519_checkpoint_sig: sig.ed25519_sig_hex,
            timestamp: timestamp.into(),
        }
    }

    #[test]
    fn legacy_blocks_without_a_bound_validator_set_report_invalid_after_a_validator_is_added() {
        let node = HybridIdentity::generate().unwrap();
        let vals = make_validators(9);
        let mut chain = vec![legacy_block(&vals[..8], &node)];

        // Against the 8 validators that signed it, the legacy block verifies.
        let rep = verify_with(&chain, &vals[..8], &node);
        assert!(rep.valid, "{:?}", rep.issues);

        // One validator is added: the legacy block is now reported invalid, although all 8
        // signatures are intact. This is the documented limit, not a detected forgery.
        let after_growth = vec![
            "block 1 legacy validator_count 8 < known_validators 9".to_string(),
            "block 1 forged quorum_required 6 < expected 7".to_string(),
        ];
        let rep = verify_with(&chain, &vals, &node);
        assert!(!rep.valid);
        assert_eq!(rep.issues, after_growth);

        // Committing a block with the new set on top does not clear it.
        commit_next(&mut chain, &vals, &node);
        let rep = verify_with(&chain, &vals, &node);
        assert_eq!(rep.issues, after_growth);
    }

    fn known_of(vals: &[ValidatorSigner]) -> BTreeMap<String, String> {
        vals.iter()
            .map(|v| (v.id.clone(), v.identity.public_key_hex()))
            .collect()
    }

    fn verify_with(
        blocks: &[BftBlock],
        vals: &[ValidatorSigner],
        node: &HybridIdentity,
    ) -> ChainVerifyReport {
        verify_chain(
            blocks,
            &known_of(vals),
            &node.ed25519.public_key_hex(),
            &node.pq_public_key_b64(),
        )
    }

    fn commit_next(chain: &mut Vec<BftBlock>, vals: &[ValidatorSigner], node: &HybridIdentity) {
        let height = chain.len() as u64 + 1;
        let prev = chain
            .last()
            .map_or_else(|| GENESIS_HASH.to_string(), |b| b.block_hash.clone());
        let out = run_consensus_round(height, &prev, "chain.step", "payload", vals, node).unwrap();
        chain.push(out.block.expect("round must commit"));
    }

    #[test]
    fn chain_stays_valid_while_the_validator_set_grows() {
        let growth_paths: [&[usize]; 4] = [&[8, 10], &[4, 5], &[8, 16], &[4, 5, 8, 10, 16]];
        for path in growth_paths {
            let node = HybridIdentity::generate().unwrap();
            let vals = make_validators(*path.last().unwrap());
            let mut chain = Vec::new();
            for (step, &n) in path.iter().enumerate() {
                if step > 0 {
                    // Validators were just added and no block has been committed since:
                    // the blocks signed by the smaller set must still verify.
                    let rep = verify_with(&chain, &vals[..n], &node);
                    assert!(
                        rep.valid,
                        "path {path:?}: history invalid right after growing to {n}: {:?}",
                        rep.issues
                    );
                }
                commit_next(&mut chain, &vals[..n], &node);
                commit_next(&mut chain, &vals[..n], &node);
                let rep = verify_with(&chain, &vals[..n], &node);
                assert!(
                    rep.valid,
                    "path {path:?}: chain invalid after committing with {n} validators: {:?}",
                    rep.issues
                );
                assert_eq!(rep.blocks_checked, chain.len());
            }
        }

        // Tripling the set in one step: the newest block was signed by 3 validators, which the
        // 12 current validators could lose to faults, so it is flagged until the larger set
        // commits a block on top of it.
        let node = HybridIdentity::generate().unwrap();
        let vals = make_validators(12);
        let mut chain = Vec::new();
        commit_next(&mut chain, &vals[..4], &node);
        commit_next(&mut chain, &vals[..4], &node);
        let pending = verify_with(&chain, &vals, &node);
        assert!(!pending.valid);
        assert_eq!(pending.issues.len(), 1, "{:?}", pending.issues);
        assert!(pending.issues[0].contains("block 2 "));
        commit_next(&mut chain, &vals, &node);
        let rep = verify_with(&chain, &vals, &node);
        assert!(rep.valid, "{:?}", rep.issues);
    }

    #[test]
    fn undersized_quorum_is_rejected_at_every_position() {
        let node = HybridIdentity::generate().unwrap();
        let vals = make_validators(16);
        let mut chain = Vec::new();
        for n in [8usize, 8, 10, 10, 16, 16] {
            commit_next(&mut chain, &vals[..n], &node);
        }
        assert!(verify_with(&chain, &vals, &node).valid);

        for pos in 0..chain.len() {
            let height = chain[pos].height;

            // Too few precommits for the block's own quorum.
            let mut short = chain.clone();
            let keep = short[pos].quorum_required - 1;
            short[pos].precommits.truncate(keep);
            let rep = verify_with(&short, &vals, &node);
            assert!(!rep.valid, "position {pos}: missing precommit accepted");
            assert!(
                rep.issues
                    .iter()
                    .any(|i| i.contains(&format!("block {height} quorum shortfall"))),
                "position {pos}: {:?}",
                rep.issues
            );

            // Same, with the declared quorum lowered to match.
            let mut lowered = short.clone();
            lowered[pos].quorum_required = keep;
            let rep = verify_with(&lowered, &vals, &node);
            assert!(!rep.valid, "position {pos}: lowered quorum accepted");
            assert!(
                rep.issues
                    .iter()
                    .any(|i| i.contains(&format!("block {height} forged quorum_required"))),
                "position {pos}: {:?}",
                rep.issues
            );

            // Declaring a 4-validator set with 3 precommits breaks the signed block hash.
            let mut shrunk_header = chain.clone();
            shrunk_header[pos].validator_count = 4;
            shrunk_header[pos].quorum_required = 3;
            shrunk_header[pos].precommits.truncate(3);
            let rep = verify_with(&shrunk_header, &vals, &node);
            assert!(!rep.valid, "position {pos}: rewritten header accepted");
            assert!(
                rep.issues
                    .iter()
                    .any(|i| i.contains(&format!("block {height} hash mismatch"))),
                "position {pos}: {:?}",
                rep.issues
            );
        }
    }

    #[test]
    fn block_signed_by_a_shrunken_subset_is_rejected_at_every_position() {
        let node = HybridIdentity::generate().unwrap();
        let vals = make_validators(12);
        let len = 5;

        // A lone block signed by 4 of today's 12 validators is rejected.
        let mut lone = Vec::new();
        commit_next(&mut lone, &vals[..4], &node);
        let rep = verify_with(&lone, &vals, &node);
        assert!(!rep.valid);
        assert!(rep
            .issues
            .iter()
            .any(|i| i.contains("signed by faulty validators alone")));

        for pos in 1..len {
            let mut chain = Vec::new();
            for idx in 0..len {
                let signers = if idx == pos { &vals[..4] } else { &vals[..] };
                commit_next(&mut chain, signers, &node);
            }
            let rep = verify_with(&chain, &vals, &node);
            assert!(!rep.valid, "position {pos}: subset block accepted");
            assert!(
                rep.issues.iter().any(|i| i.contains(&format!(
                    "block {} validator set shrank or dropped prior members",
                    pos + 1
                ))),
                "position {pos}: {:?}",
                rep.issues
            );
            if pos == len - 1 {
                assert!(rep
                    .issues
                    .iter()
                    .any(|i| i.contains("signed by faulty validators alone")));
            }
        }
    }

    #[test]
    fn newest_block_quorum_must_exceed_the_fault_bound_of_current_validators() {
        let node = HybridIdentity::generate().unwrap();
        let vals = make_validators(19);
        // (validators that signed the newest block, validators known today, accepted)
        let cases = [
            (4usize, 4usize, true),
            (4, 9, true),
            (4, 10, false),
            (5, 12, true),
            (5, 13, false),
            (8, 18, true),
            (8, 19, false),
        ];
        for (signers, known, accepted) in cases {
            let mut chain = Vec::new();
            commit_next(&mut chain, &vals[..signers], &node);
            let rep = verify_with(&chain, &vals[..known], &node);
            assert_eq!(
                rep.valid, accepted,
                "{signers} signers against {known} known validators: {:?}",
                rep.issues
            );
            if !accepted {
                assert!(rep
                    .issues
                    .iter()
                    .any(|i| i.contains("signed by faulty validators alone")));
            }
        }
    }

    #[test]
    fn quarantined_validators_do_not_break_chain_verification() {
        let node = HybridIdentity::generate().unwrap();
        let mut vals = make_validators(10);
        let mut chain = Vec::new();

        // Block 1: one validator equivocates and is slashed.
        vals[3].fault_mode = FaultMode::Equivocate;
        let out = run_consensus_round(1, GENESIS_HASH, "t", "p", &vals[..8], &node).unwrap();
        assert_eq!(out.new_slashes.len(), 1);
        chain.push(out.block.unwrap());

        // The equivocator is quarantined but stays in the validator set.
        vals[3].fault_mode = FaultMode::None;
        vals[3].quarantined = true;
        commit_next(&mut chain, &vals[..8], &node);
        vals[5].quarantined = true;
        commit_next(&mut chain, &vals[..8], &node);
        let rep = verify_with(&chain, &vals[..8], &node);
        assert!(rep.valid, "{:?}", rep.issues);
        assert_eq!(chain[2].precommits.len(), 6);

        // Two validators join while two are quarantined.
        let rep = verify_with(&chain, &vals, &node);
        assert!(rep.valid, "{:?}", rep.issues);
        commit_next(&mut chain, &vals, &node);
        let rep = verify_with(&chain, &vals, &node);
        assert!(rep.valid, "{:?}", rep.issues);
        assert_eq!(chain[3].validator_count, 10);
        assert_eq!(chain[3].precommits.len(), 8);

        // A third quarantine in the original set of 8 leaves 5 healthy, below the quorum of 6.
        vals[6].quarantined = true;
        let stalled = run_consensus_round(9, "x", "t", "p", &vals[..8], &node).unwrap();
        assert!(!stalled.committed);
    }
}
