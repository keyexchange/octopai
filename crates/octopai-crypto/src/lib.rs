//! Cryptographic primitives for OctopAI.
//!
//! Provides:
//! - Classical `Ed25519` signing, verification, and `did:key` identifiers
//! - Post-quantum `ML-DSA-65` (NIST FIPS 204) signing and verification
//! - Hybrid (`Ed25519` + `ML-DSA-65`) signatures for provenance and BFT checkpoints
//! - `BLAKE3` hashing and deterministic binary Merkle trees with inclusion proofs
//! - `Argon2id` memory-hard password hashing and password-strength validation
//! - `AES-256-GCM` authenticated envelope encryption for secrets at rest
//! - Constant-time byte/string equality and OS-CSPRNG token generation
//! - Signed, expiring, attenuable capability grants (UCAN-inspired)

#![forbid(unsafe_code)]

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use fips204::ml_dsa_65;
use fips204::traits::{SerDes, Signer as PqSigner, Verifier as PqVerifier};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;
use thiserror::Error;
use zeroize::Zeroizing;

pub const PQ_ALGORITHM_LABEL: &str = "ML-DSA-65 (FIPS 204) + Ed25519";
pub const MAX_CAPABILITY_CHAIN_DEPTH: usize = 8;
const ML_DSA_CONTEXT: &[u8] = b"octopai-v1";
const ED25519_MULTICODEC_PREFIX: [u8; 2] = [0xed, 0x01];

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CryptoError {
    #[error("invalid key material: {0}")]
    InvalidKey(String),
    #[error("invalid signature: {0}")]
    InvalidSignature(String),
    #[error("encryption failed")]
    EncryptionFailed,
    #[error("decryption failed")]
    DecryptionFailed,
    #[error("password hashing failed")]
    PasswordHashFailed,
    #[error("weak password: {0}")]
    WeakPassword(String),
    #[error("invalid encoding: {0}")]
    InvalidEncoding(String),
    #[error("capability denied: {0}")]
    CapabilityDenied(String),
}

/// Compute a lowercase hex BLAKE3 digest (64 hex chars).
pub fn blake3_hex(data: &[u8]) -> String {
    blake3::hash(data).to_hex().to_string()
}

/// Compute a 32-byte BLAKE3 digest.
pub fn blake3_bytes(data: &[u8]) -> [u8; 32] {
    *blake3::hash(data).as_bytes()
}

/// Compute a domain-separated BLAKE3 digest in hex.
pub fn blake3_domain_hex(domain: &str, parts: &[&[u8]]) -> String {
    let mut hasher = blake3::Hasher::new_derive_key(domain);
    for part in parts {
        hasher.update(&(part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    hasher.finalize().to_hex().to_string()
}

/// Short display fingerprint `blake3:<first 16 hex>`.
pub fn fingerprint(data: &[u8]) -> String {
    let h = blake3_hex(data);
    format!("blake3:{}", &h[..16])
}

/// Generate `len` cryptographically secure random bytes from the OS CSPRNG.
pub fn random_bytes(len: usize) -> Vec<u8> {
    let mut buf = vec![0u8; len];
    OsRng.fill_bytes(&mut buf);
    buf
}

/// Generate a lowercase hex CSPRNG token of `byte_len` bytes (`2 * byte_len` hex chars).
pub fn random_hex(byte_len: usize) -> String {
    hex::encode(random_bytes(byte_len))
}

/// Generate a URL-safe base64 CSPRNG token without padding.
pub fn random_token(byte_len: usize) -> String {
    URL_SAFE_NO_PAD.encode(random_bytes(byte_len))
}

/// Constant-time equality comparison for secrets, tokens, and digests.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.ct_eq(b).into()
}

/// Classical Ed25519 identity used by every OctopAI arm and node.
#[derive(Clone)]
pub struct Ed25519Identity {
    signing: SigningKey,
}

impl Ed25519Identity {
    pub fn generate() -> Self {
        let mut seed = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(seed.as_mut());
        Self {
            signing: SigningKey::from_bytes(&seed),
        }
    }

    pub fn from_seed_bytes(seed: &[u8; 32]) -> Self {
        Self {
            signing: SigningKey::from_bytes(seed),
        }
    }

    pub fn from_seed_hex(seed_hex: &str) -> Result<Self, CryptoError> {
        let raw = Zeroizing::new(
            hex::decode(seed_hex.trim())
                .map_err(|e| CryptoError::InvalidEncoding(e.to_string()))?,
        );
        let arr = Zeroizing::new(
            <[u8; 32]>::try_from(raw.as_slice())
                .map_err(|_| CryptoError::InvalidKey("Ed25519 seed must be 32 bytes".into()))?,
        );
        Ok(Self::from_seed_bytes(&arr))
    }

    pub fn seed_bytes(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.signing.to_bytes())
    }

    pub fn public_key_bytes(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }

    pub fn public_key_hex(&self) -> String {
        hex::encode(self.public_key_bytes())
    }

    /// W3C `did:key` identifier with Ed25519 multicodec header (`0xed01`) and base58btc.
    pub fn did_key(&self) -> String {
        did_key_from_ed25519(&self.public_key_bytes())
    }

    pub fn sign_hex(&self, message: &[u8]) -> String {
        let sig: Signature = self.signing.sign(message);
        hex::encode(sig.to_bytes())
    }
}

pub fn did_key_from_ed25519(pubkey: &[u8; 32]) -> String {
    let mut prefixed = [0u8; 34];
    prefixed[..2].copy_from_slice(&ED25519_MULTICODEC_PREFIX);
    prefixed[2..].copy_from_slice(pubkey);
    format!("did:key:z{}", bs58::encode(prefixed).into_string())
}

pub fn verify_ed25519_hex(
    pubkey_hex: &str,
    message: &[u8],
    sig_hex: &str,
) -> Result<(), CryptoError> {
    let pk_raw =
        hex::decode(pubkey_hex).map_err(|e| CryptoError::InvalidEncoding(e.to_string()))?;
    let pk_arr: [u8; 32] = pk_raw
        .try_into()
        .map_err(|_| CryptoError::InvalidKey("Ed25519 public key must be 32 bytes".into()))?;
    let vk =
        VerifyingKey::from_bytes(&pk_arr).map_err(|e| CryptoError::InvalidKey(e.to_string()))?;
    let sig_raw = hex::decode(sig_hex).map_err(|e| CryptoError::InvalidEncoding(e.to_string()))?;
    let sig_arr: [u8; 64] = sig_raw
        .try_into()
        .map_err(|_| CryptoError::InvalidSignature("Ed25519 signature must be 64 bytes".into()))?;
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify_strict(message, &sig)
        .map_err(|e| CryptoError::InvalidSignature(e.to_string()))
}

/// Post-quantum ML-DSA-65 (NIST FIPS 204) + Ed25519 hybrid node identity.
pub struct HybridIdentity {
    pub ed25519: Ed25519Identity,
    pq_pk: ml_dsa_65::PublicKey,
    pq_sk: ml_dsa_65::PrivateKey,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HybridSignature {
    pub algorithm: String,
    pub ed25519_pubkey_hex: String,
    pub ed25519_sig_hex: String,
    pub ml_dsa_65_sig_b64: String,
    pub pq_sig_fingerprint: String,
}

impl HybridIdentity {
    pub fn generate() -> Result<Self, CryptoError> {
        let ed25519 = Ed25519Identity::generate();
        let (pq_pk, pq_sk) = ml_dsa_65::try_keygen_with_rng(&mut OsRng)
            .map_err(|e| CryptoError::InvalidKey(format!("ML-DSA-65 keygen failed: {e}")))?;
        Ok(Self {
            ed25519,
            pq_pk,
            pq_sk,
        })
    }

    pub fn from_parts(
        ed_seed: &[u8; 32],
        pq_pk_bytes: &[u8],
        pq_sk_bytes: &[u8],
    ) -> Result<Self, CryptoError> {
        let pk_arr: [u8; ml_dsa_65::PK_LEN] = pq_pk_bytes
            .try_into()
            .map_err(|_| CryptoError::InvalidKey("invalid ML-DSA-65 public key length".into()))?;
        let sk_arr = Zeroizing::new(
            <[u8; ml_dsa_65::SK_LEN]>::try_from(pq_sk_bytes).map_err(|_| {
                CryptoError::InvalidKey("invalid ML-DSA-65 secret key length".into())
            })?,
        );
        let pq_pk = ml_dsa_65::PublicKey::try_from_bytes(pk_arr)
            .map_err(|e| CryptoError::InvalidKey(format!("ML-DSA-65 pk: {e}")))?;
        let pq_sk = ml_dsa_65::PrivateKey::try_from_bytes(*sk_arr)
            .map_err(|e| CryptoError::InvalidKey(format!("ML-DSA-65 sk: {e}")))?;
        // The public key is stored next to the secret key. If the two come from different key
        // pairs, every signature made here would fail verification against the public key that
        // peers hold, so refuse to load the pair.
        let derived_pk = pq_sk.get_public_key().into_bytes();
        if !ct_eq(&derived_pk, &pk_arr) {
            return Err(CryptoError::InvalidKey(
                "ML-DSA-65 public key does not match the secret key".into(),
            ));
        }
        Ok(Self {
            ed25519: Ed25519Identity::from_seed_bytes(ed_seed),
            pq_pk,
            pq_sk,
        })
    }

    pub fn pq_public_key_bytes(&self) -> Vec<u8> {
        self.pq_pk.clone().into_bytes().to_vec()
    }

    pub fn pq_public_key_b64(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.pq_public_key_bytes())
    }

    pub fn pq_secret_key_bytes(&self) -> Zeroizing<Vec<u8>> {
        let raw = Zeroizing::new(self.pq_sk.clone().into_bytes());
        Zeroizing::new(raw.as_slice().to_vec())
    }

    pub fn pq_public_key_fingerprint(&self) -> String {
        fingerprint(&self.pq_public_key_bytes())
    }

    pub fn sign(&self, message: &[u8]) -> Result<HybridSignature, CryptoError> {
        let ed_sig = self.ed25519.sign_hex(message);
        let pq_sig = self
            .pq_sk
            .try_sign_with_rng(&mut OsRng, message, ML_DSA_CONTEXT)
            .map_err(|e| CryptoError::InvalidSignature(format!("ML-DSA-65 sign: {e}")))?;
        let fp = fingerprint(&pq_sig);
        Ok(HybridSignature {
            algorithm: PQ_ALGORITHM_LABEL.to_string(),
            ed25519_pubkey_hex: self.ed25519.public_key_hex(),
            ed25519_sig_hex: ed_sig,
            ml_dsa_65_sig_b64: URL_SAFE_NO_PAD.encode(pq_sig),
            pq_sig_fingerprint: fp,
        })
    }

    pub fn verify_pq_b64(&self, message: &[u8], sig_b64: &str) -> Result<(), CryptoError> {
        verify_ml_dsa_65_b64(&self.pq_public_key_b64(), message, sig_b64)
    }
}

pub fn verify_ml_dsa_65_b64(
    pq_pk_b64: &str,
    message: &[u8],
    sig_b64: &str,
) -> Result<(), CryptoError> {
    let pk_raw = URL_SAFE_NO_PAD
        .decode(pq_pk_b64)
        .map_err(|e| CryptoError::InvalidEncoding(e.to_string()))?;
    let pk_arr: [u8; ml_dsa_65::PK_LEN] = pk_raw
        .try_into()
        .map_err(|_| CryptoError::InvalidKey("invalid ML-DSA-65 public key length".into()))?;
    let pk = ml_dsa_65::PublicKey::try_from_bytes(pk_arr)
        .map_err(|e| CryptoError::InvalidKey(format!("ML-DSA-65 pk: {e}")))?;
    let sig_raw = URL_SAFE_NO_PAD
        .decode(sig_b64)
        .map_err(|e| CryptoError::InvalidEncoding(e.to_string()))?;
    let sig_arr: [u8; ml_dsa_65::SIG_LEN] = sig_raw
        .try_into()
        .map_err(|_| CryptoError::InvalidSignature("invalid ML-DSA-65 signature length".into()))?;
    if pk.verify(message, &sig_arr, ML_DSA_CONTEXT) {
        Ok(())
    } else {
        Err(CryptoError::InvalidSignature(
            "ML-DSA-65 verification failed".into(),
        ))
    }
}

/// Verify a hybrid signature against BOTH expected public keys (prevents classical key
/// substitution, algorithm downgrade, and fingerprint forgery).
pub fn verify_hybrid_strict(
    expected_ed25519_pubkey_hex: &str,
    pq_pk_b64: &str,
    message: &[u8],
    sig: &HybridSignature,
) -> Result<(), CryptoError> {
    if sig.algorithm != PQ_ALGORITHM_LABEL {
        return Err(CryptoError::InvalidSignature(
            "unexpected hybrid signature algorithm label".into(),
        ));
    }
    let expected_pk_raw = hex::decode(expected_ed25519_pubkey_hex)
        .map_err(|e| CryptoError::InvalidEncoding(e.to_string()))?;
    let expected_pk_arr: [u8; 32] = expected_pk_raw.try_into().map_err(|_| {
        CryptoError::InvalidKey("expected Ed25519 public key must be 32 bytes".into())
    })?;
    let sig_pk_raw = hex::decode(&sig.ed25519_pubkey_hex)
        .map_err(|e| CryptoError::InvalidEncoding(e.to_string()))?;
    let sig_pk_arr: [u8; 32] = sig_pk_raw.try_into().map_err(|_| {
        CryptoError::InvalidKey("hybrid Ed25519 public key must be 32 bytes".into())
    })?;
    if !ct_eq(&sig_pk_arr, &expected_pk_arr) {
        return Err(CryptoError::InvalidKey(
            "Ed25519 public key in hybrid signature does not match expected key".into(),
        ));
    }
    verify_ed25519_hex(expected_ed25519_pubkey_hex, message, &sig.ed25519_sig_hex)?;
    verify_ml_dsa_65_b64(pq_pk_b64, message, &sig.ml_dsa_65_sig_b64)?;
    let pq_sig_raw = URL_SAFE_NO_PAD
        .decode(&sig.ml_dsa_65_sig_b64)
        .map_err(|e| CryptoError::InvalidEncoding(e.to_string()))?;
    let computed_fp = fingerprint(&pq_sig_raw);
    if !ct_eq(computed_fp.as_bytes(), sig.pq_sig_fingerprint.as_bytes()) {
        return Err(CryptoError::InvalidSignature(
            "ML-DSA-65 signature fingerprint mismatch".into(),
        ));
    }
    Ok(())
}

/// Deterministic domain-separated BLAKE3 Merkle tree root with RFC 6962 odd-node promotion
/// (unpaired trailing nodes are promoted upward without duplication, preventing CVE-2012-2459).
pub fn merkle_root_hex(leaves: &[&[u8]]) -> String {
    if leaves.is_empty() {
        return blake3_hex(b"octopai:merkle:empty");
    }
    let mut level: Vec<[u8; 32]> = leaves.iter().map(|leaf| hash_leaf(leaf)).collect();
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len().div_ceil(2));
        for chunk in level.chunks(2) {
            if chunk.len() == 2 {
                next.push(hash_node(&chunk[0], &chunk[1]));
            } else {
                next.push(chunk[0]);
            }
        }
        level = next;
    }
    hex::encode(level[0])
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MerkleStep {
    pub sibling_hex: String,
    pub sibling_is_left: bool,
}

/// Build an inclusion proof for `index` in `leaves` using RFC 6962 odd-node promotion.
pub fn merkle_proof(leaves: &[&[u8]], mut index: usize) -> Option<Vec<MerkleStep>> {
    if index >= leaves.len() {
        return None;
    }
    let mut level: Vec<[u8; 32]> = leaves.iter().map(|leaf| hash_leaf(leaf)).collect();
    let mut proof = Vec::new();
    while level.len() > 1 {
        let is_right = index % 2 == 1;
        if is_right {
            proof.push(MerkleStep {
                sibling_hex: hex::encode(level[index - 1]),
                sibling_is_left: true,
            });
        } else if index + 1 < level.len() {
            proof.push(MerkleStep {
                sibling_hex: hex::encode(level[index + 1]),
                sibling_is_left: false,
            });
        }
        let mut next = Vec::with_capacity(level.len().div_ceil(2));
        for chunk in level.chunks(2) {
            if chunk.len() == 2 {
                next.push(hash_node(&chunk[0], &chunk[1]));
            } else {
                next.push(chunk[0]);
            }
        }
        level = next;
        index /= 2;
    }
    Some(proof)
}

pub fn verify_merkle_proof(leaf: &[u8], proof: &[MerkleStep], expected_root_hex: &str) -> bool {
    let Ok(expected_raw) = hex::decode(expected_root_hex) else {
        return false;
    };
    let Ok(expected_arr) = <[u8; 32]>::try_from(expected_raw.as_slice()) else {
        return false;
    };
    let mut acc = hash_leaf(leaf);
    for step in proof {
        let Ok(raw) = hex::decode(&step.sibling_hex) else {
            return false;
        };
        let Ok(sib) = <[u8; 32]>::try_from(raw.as_slice()) else {
            return false;
        };
        acc = if step.sibling_is_left {
            hash_node(&sib, &acc)
        } else {
            hash_node(&acc, &sib)
        };
    }
    ct_eq(&acc, &expected_arr)
}

fn hash_leaf(data: &[u8]) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(&[0x00]);
    h.update(data);
    *h.finalize().as_bytes()
}

fn hash_node(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(&[0x01]);
    h.update(left);
    h.update(right);
    *h.finalize().as_bytes()
}

/// AES-256-GCM envelope sealer for encrypting secrets (provider API keys, arm seeds) at rest.
#[derive(Clone)]
pub struct SecretBox {
    key: Zeroizing<[u8; 32]>,
}

impl SecretBox {
    pub fn from_bytes(key: [u8; 32]) -> Self {
        Self {
            key: Zeroizing::new(key),
        }
    }

    pub fn from_hex(hex_key: &str) -> Result<Self, CryptoError> {
        let raw = Zeroizing::new(
            hex::decode(hex_key.trim()).map_err(|e| CryptoError::InvalidEncoding(e.to_string()))?,
        );
        let arr = Zeroizing::new(<[u8; 32]>::try_from(raw.as_slice()).map_err(|_| {
            CryptoError::InvalidKey("master key must be 32 bytes (64 hex chars)".into())
        })?);
        Ok(Self { key: arr })
    }

    pub fn generate() -> Self {
        let mut key = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(key.as_mut());
        Self { key }
    }

    /// Seal `plaintext` with associated data `aad`. Returns `v1:<base64url(nonce || ciphertext)>`.
    pub fn seal(&self, plaintext: &[u8], aad: &[u8]) -> Result<String, CryptoError> {
        let cipher = Aes256Gcm::new_from_slice(self.key.as_ref())
            .map_err(|_| CryptoError::EncryptionFailed)?;
        let mut nonce_bytes = [0u8; 12];
        OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let ct = cipher
            .encrypt(
                nonce,
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| CryptoError::EncryptionFailed)?;
        let mut out = Vec::with_capacity(12 + ct.len());
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ct);
        Ok(format!("v1:{}", URL_SAFE_NO_PAD.encode(out)))
    }

    /// Open a sealed `v1:...` string verifying `aad` and the GCM authentication tag.
    pub fn open(&self, sealed: &str, aad: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
        let body = sealed
            .strip_prefix("v1:")
            .ok_or(CryptoError::DecryptionFailed)?;
        let raw = URL_SAFE_NO_PAD
            .decode(body)
            .map_err(|_| CryptoError::DecryptionFailed)?;
        if raw.len() < 12 + 16 {
            return Err(CryptoError::DecryptionFailed);
        }
        let (nonce_bytes, ct) = raw.split_at(12);
        let cipher = Aes256Gcm::new_from_slice(self.key.as_ref())
            .map_err(|_| CryptoError::DecryptionFailed)?;
        let pt = cipher
            .decrypt(Nonce::from_slice(nonce_bytes), Payload { msg: ct, aad })
            .map_err(|_| CryptoError::DecryptionFailed)?;
        Ok(Zeroizing::new(pt))
    }
}

/// Validate password strength (NIST SP 800-63B aligned: 12..=256 chars, all Unicode allowed,
/// no arbitrary character-class rules, rejects trivial/common passwords and single-char repeats).
/// TODO(security): Integrate optional offline/k-anonymity breached-password list check (e.g. HIBP).
pub fn validate_password_strength(password: &str, username: &str) -> Result<(), CryptoError> {
    let char_count = password.chars().count();
    if char_count < 12 {
        return Err(CryptoError::WeakPassword(
            "Password must be at least 12 characters long.".into(),
        ));
    }
    if char_count > 256 {
        return Err(CryptoError::WeakPassword(
            "Password must be 256 characters or fewer.".into(),
        ));
    }
    let lower = password.to_lowercase();
    let lower_trimmed = password.trim().to_lowercase();
    let trimmed_user = username.trim().to_lowercase();
    if trimmed_user.len() >= 3 && (lower == trimmed_user || lower_trimmed == trimmed_user) {
        return Err(CryptoError::WeakPassword(
            "Password cannot match your username.".into(),
        ));
    }
    let mut unique: Vec<char> = password.chars().collect();
    unique.sort_unstable();
    unique.dedup();
    if unique.len() < 4 {
        return Err(CryptoError::WeakPassword(
            "Password is too repetitive; use a wider mix of characters or a passphrase.".into(),
        ));
    }
    const COMMON: &[&str] = &[
        "password1234",
        "password12345",
        "password123456",
        "123456789012",
        "1234567890123",
        "qwertyuiop12",
        "qwerty123456",
        "letmein12345",
        "admin1234567",
        "administrator",
        "welcome12345",
        "changeme1234",
        "octopai12345",
        "ilovecoding1",
        "trustno12345",
        "passphrase12",
    ];
    if COMMON.contains(&lower_trimmed.as_str()) {
        return Err(CryptoError::WeakPassword(
            "Password is too common; choose a unique passphrase.".into(),
        ));
    }
    Ok(())
}

/// Hash a password using Argon2id (19 MiB, t=2, p=1 — OWASP recommended baseline) and a unique salt.
pub fn hash_password(password: &str) -> Result<String, CryptoError> {
    let salt = SaltString::generate(&mut OsRng);
    let params = Params::new(19_456, 2, 1, None).map_err(|_| CryptoError::PasswordHashFailed)?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    argon2
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|_| CryptoError::PasswordHashFailed)
}

/// Verify a password against a PHC-formatted Argon2id hash (constant-time internally),
/// enforcing Argon2id algorithm identity and OWASP minimum cost parameters.
pub fn verify_password(password: &str, phc_hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(phc_hash) else {
        return false;
    };
    if parsed.algorithm.as_str() != "argon2id" {
        return false;
    }
    let Ok(params) = Params::try_from(&parsed) else {
        return false;
    };
    if params.m_cost() < 19_456 || params.t_cost() < 2 || params.p_cost() < 1 {
        return false;
    }
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

/// Signed, expiring, attenuable capability grant (UCAN-inspired) for agent-to-arm delegation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CapabilityGrant {
    pub issuer_did: String,
    pub issuer_pubkey_hex: String,
    pub subject_did: String,
    pub resource: String,
    pub actions: Vec<String>,
    pub expires_at_unix: i64,
    pub nonce: String,
    pub signature_hex: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<Box<CapabilityGrant>>,
}

impl CapabilityGrant {
    fn digest_hex(&self) -> String {
        let payload = Self::signing_payload(
            &self.issuer_did,
            &self.subject_did,
            &self.resource,
            &self.actions,
            self.expires_at_unix,
            &self.nonce,
            self.parent.as_deref(),
        );
        blake3_domain_hex(
            "octopai.cap.grant.v1",
            &[
                &payload,
                self.issuer_pubkey_hex.as_bytes(),
                self.signature_hex.as_bytes(),
            ],
        )
    }

    fn signing_payload(
        issuer_did: &str,
        subject_did: &str,
        resource: &str,
        actions: &[String],
        expires_at_unix: i64,
        nonce: &str,
        parent: Option<&CapabilityGrant>,
    ) -> Vec<u8> {
        let mut sorted = actions.to_vec();
        sorted.sort();
        sorted.dedup();
        let parent_digest = parent.map(Self::digest_hex).unwrap_or_default();
        let exp_bytes = expires_at_unix.to_le_bytes();
        let act_count = (sorted.len() as u64).to_le_bytes();
        let mut parts: Vec<&[u8]> = Vec::with_capacity(7 + sorted.len());
        parts.push(issuer_did.as_bytes());
        parts.push(subject_did.as_bytes());
        parts.push(resource.as_bytes());
        parts.push(&exp_bytes);
        parts.push(nonce.as_bytes());
        parts.push(parent_digest.as_bytes());
        parts.push(&act_count);
        for act in &sorted {
            parts.push(act.as_bytes());
        }
        blake3_domain_hex("octopai.cap.sign.v2", &parts).into_bytes()
    }

    fn issue_internal(
        issuer: &Ed25519Identity,
        subject_did: impl Into<String>,
        resource: impl Into<String>,
        mut actions: Vec<String>,
        expires_at_unix: i64,
        parent: Option<Box<CapabilityGrant>>,
    ) -> Self {
        let issuer_did = issuer.did_key();
        let subject_did = subject_did.into();
        let resource = resource.into();
        actions.sort();
        actions.dedup();
        let nonce = random_hex(12);
        let payload = Self::signing_payload(
            &issuer_did,
            &subject_did,
            &resource,
            &actions,
            expires_at_unix,
            &nonce,
            parent.as_deref(),
        );
        let signature_hex = issuer.sign_hex(&payload);
        Self {
            issuer_did,
            issuer_pubkey_hex: issuer.public_key_hex(),
            subject_did,
            resource,
            actions,
            expires_at_unix,
            nonce,
            signature_hex,
            parent,
        }
    }

    pub fn issue(
        issuer: &Ed25519Identity,
        subject_did: impl Into<String>,
        resource: impl Into<String>,
        actions: Vec<String>,
        expires_at_unix: i64,
    ) -> Self {
        Self::issue_internal(
            issuer,
            subject_did,
            resource,
            actions,
            expires_at_unix,
            None,
        )
    }

    fn verify_link_signature(&self, now_unix: i64) -> Result<(), CryptoError> {
        if now_unix >= self.expires_at_unix {
            return Err(CryptoError::CapabilityDenied("grant expired".into()));
        }
        if self.actions.is_empty() {
            return Err(CryptoError::CapabilityDenied(
                "grant has no permitted actions".into(),
            ));
        }
        if !is_safe_resource(&self.resource) {
            return Err(CryptoError::CapabilityDenied(
                "invalid resource path".into(),
            ));
        }
        let payload = Self::signing_payload(
            &self.issuer_did,
            &self.subject_did,
            &self.resource,
            &self.actions,
            self.expires_at_unix,
            &self.nonce,
            self.parent.as_deref(),
        );
        verify_ed25519_hex(&self.issuer_pubkey_hex, &payload, &self.signature_hex)?;
        let pk_raw = hex::decode(&self.issuer_pubkey_hex)
            .map_err(|e| CryptoError::InvalidEncoding(e.to_string()))?;
        let pk_arr: [u8; 32] = pk_raw
            .try_into()
            .map_err(|_| CryptoError::InvalidKey("bad issuer pubkey".into()))?;
        if did_key_from_ed25519(&pk_arr) != self.issuer_did {
            return Err(CryptoError::CapabilityDenied("issuer DID mismatch".into()));
        }
        Ok(())
    }

    fn collect_chain(&self) -> Result<Vec<&CapabilityGrant>, CryptoError> {
        let mut chain = Vec::new();
        let mut cursor = Some(self);
        while let Some(grant) = cursor {
            if chain.len() >= MAX_CAPABILITY_CHAIN_DEPTH {
                return Err(CryptoError::CapabilityDenied(format!(
                    "capability delegation chain exceeds maximum depth ({MAX_CAPABILITY_CHAIN_DEPTH})"
                )));
            }
            chain.push(grant);
            cursor = grant.parent.as_deref();
        }
        Ok(chain)
    }

    fn verify_chain_invariants(&self, now_unix: i64) -> Result<&CapabilityGrant, CryptoError> {
        let chain = self.collect_chain()?;
        for grant in &chain {
            grant.verify_link_signature(now_unix)?;
        }
        for pair in chain.windows(2) {
            let child = pair[0];
            let parent = pair[1];
            if child.issuer_did != parent.subject_did {
                return Err(CryptoError::CapabilityDenied(
                    "delegation link broken: child issuer does not match parent subject".into(),
                ));
            }
            if child.expires_at_unix > parent.expires_at_unix {
                return Err(CryptoError::CapabilityDenied(
                    "delegated expiry exceeds parent grant".into(),
                ));
            }
            if !resource_covers(&parent.resource, &child.resource) {
                return Err(CryptoError::CapabilityDenied(
                    "delegated resource widens parent grant".into(),
                ));
            }
            if !child
                .actions
                .iter()
                .all(|act| action_covers(&parent.actions, act))
            {
                return Err(CryptoError::CapabilityDenied(
                    "delegated actions widen parent grant".into(),
                ));
            }
        }
        chain
            .last()
            .copied()
            .ok_or_else(|| CryptoError::CapabilityDenied("empty capability chain".into()))
    }

    /// Verify signature chain up to a trusted root DID, monotonic attenuation at every link,
    /// expiry, resource scope, and requested action.
    pub fn verify(
        &self,
        expected_subject_did: &str,
        requested_resource: &str,
        requested_action: &str,
        now_unix: i64,
        trusted_root_dids: &[&str],
    ) -> Result<(), CryptoError> {
        if trusted_root_dids.is_empty() {
            return Err(CryptoError::CapabilityDenied(
                "trusted_root_dids must not be empty".into(),
            ));
        }
        if self.subject_did != expected_subject_did {
            return Err(CryptoError::CapabilityDenied("subject mismatch".into()));
        }
        if !is_safe_resource(requested_resource) {
            return Err(CryptoError::CapabilityDenied(
                "invalid resource path".into(),
            ));
        }
        let root = self.verify_chain_invariants(now_unix)?;
        if !trusted_root_dids.iter().any(|&did| did == root.issuer_did) {
            return Err(CryptoError::CapabilityDenied(
                "root issuer DID is not in trusted_root_dids".into(),
            ));
        }
        if !resource_covers(&self.resource, requested_resource) {
            return Err(CryptoError::CapabilityDenied(
                "resource out of scope".into(),
            ));
        }
        if !action_covers(&self.actions, requested_action) {
            return Err(CryptoError::CapabilityDenied("action not permitted".into()));
        }
        Ok(())
    }

    /// Derive a strictly narrower (attenuated) grant signed by `delegator` (must be current subject)
    /// while preserving the cryptographic parent chain.
    pub fn attenuate(
        &self,
        delegator: &Ed25519Identity,
        new_subject_did: impl Into<String>,
        new_resource: impl Into<String>,
        new_actions: Vec<String>,
        new_expires_at_unix: i64,
        now_unix: i64,
    ) -> Result<Self, CryptoError> {
        let new_resource = new_resource.into();
        if !is_safe_resource(&new_resource) {
            return Err(CryptoError::CapabilityDenied(
                "invalid attenuated resource path".into(),
            ));
        }
        if new_expires_at_unix <= now_unix {
            return Err(CryptoError::CapabilityDenied(
                "attenuated expiry must be in the future".into(),
            ));
        }
        if new_expires_at_unix > self.expires_at_unix {
            return Err(CryptoError::CapabilityDenied(
                "attenuated expiry cannot exceed parent".into(),
            ));
        }
        if new_actions.is_empty() {
            return Err(CryptoError::CapabilityDenied(
                "attenuated actions cannot be empty".into(),
            ));
        }
        let chain = self.collect_chain()?;
        if chain.len() >= MAX_CAPABILITY_CHAIN_DEPTH {
            return Err(CryptoError::CapabilityDenied(format!(
                "cannot attenuate beyond maximum depth ({MAX_CAPABILITY_CHAIN_DEPTH})"
            )));
        }
        if self.subject_did != delegator.did_key() {
            return Err(CryptoError::CapabilityDenied("subject mismatch".into()));
        }
        self.verify_chain_invariants(now_unix)?;
        if !resource_covers(&self.resource, &new_resource) {
            return Err(CryptoError::CapabilityDenied(
                "attenuated resource exceeds parent scope".into(),
            ));
        }
        for act in &new_actions {
            if !action_covers(&self.actions, act) {
                return Err(CryptoError::CapabilityDenied(
                    "attenuated action not permitted by parent".into(),
                ));
            }
        }
        Ok(Self::issue_internal(
            delegator,
            new_subject_did,
            new_resource,
            new_actions,
            new_expires_at_unix,
            Some(Box::new(self.clone())),
        ))
    }
}

fn resource_covers(parent_res: &str, child_res: &str) -> bool {
    if !is_safe_resource(parent_res) || !is_safe_resource(child_res) {
        return false;
    }
    if parent_res == "*" || parent_res == child_res {
        return true;
    }
    if let Some(prefix) = parent_res.strip_suffix("/*") {
        return child_res
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'));
    }
    false
}

fn action_covers(parent_actions: &[String], child_action: &str) -> bool {
    if child_action.is_empty() {
        return false;
    }
    parent_actions.iter().any(|a| a == "*" || a == child_action)
}

fn is_safe_resource(resource: &str) -> bool {
    if resource.is_empty() || resource.contains('\0') || resource.contains('\\') {
        return false;
    }
    if resource == "*" {
        return true;
    }
    for seg in resource.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ed25519_sign_verify_and_did_roundtrip() {
        let id = Ed25519Identity::generate();
        let seed_hex = hex::encode(*id.seed_bytes());
        let restored = Ed25519Identity::from_seed_hex(&seed_hex).unwrap();
        assert_eq!(id.public_key_hex(), restored.public_key_hex());
        assert!(id.did_key().starts_with("did:key:z6Mk"));

        let msg = b"octopai-cognitive-fabric";
        let sig = id.sign_hex(msg);
        assert!(verify_ed25519_hex(&id.public_key_hex(), msg, &sig).is_ok());
        assert!(verify_ed25519_hex(&id.public_key_hex(), b"tampered", &sig).is_err());
        assert!(verify_ed25519_hex("abcd", msg, &sig).is_err());
        assert!(verify_ed25519_hex(&id.public_key_hex(), msg, "00").is_err());
        assert!(Ed25519Identity::from_seed_hex("deadbeef").is_err());
        assert!(Ed25519Identity::from_seed_hex("not-hex").is_err());
    }

    #[test]
    fn hybrid_ml_dsa_65_sign_verify_and_restore() {
        let id = HybridIdentity::generate().unwrap();
        let restored = HybridIdentity::from_parts(
            &id.ed25519.seed_bytes(),
            &id.pq_public_key_bytes(),
            &id.pq_secret_key_bytes(),
        )
        .unwrap();
        assert_eq!(
            id.pq_public_key_fingerprint(),
            restored.pq_public_key_fingerprint()
        );
        let msg = b"quantum-safe-bft-checkpoint";
        let sig = id.sign(msg).unwrap();
        assert_eq!(sig.algorithm, PQ_ALGORITHM_LABEL);
        assert!(verify_hybrid_strict(
            &id.ed25519.public_key_hex(),
            &id.pq_public_key_b64(),
            msg,
            &sig
        )
        .is_ok());
        // Uppercase hex key must verify cleanly (decoded byte equality)
        assert!(verify_hybrid_strict(
            &id.ed25519.public_key_hex().to_uppercase(),
            &id.pq_public_key_b64(),
            msg,
            &sig
        )
        .is_ok());
        assert!(restored.verify_pq_b64(msg, &sig.ml_dsa_65_sig_b64).is_ok());
        assert!(verify_hybrid_strict(
            &id.ed25519.public_key_hex(),
            &id.pq_public_key_b64(),
            b"other",
            &sig
        )
        .is_err());
        let mut bad_alg = sig.clone();
        bad_alg.algorithm = "none".into();
        assert!(verify_hybrid_strict(
            &id.ed25519.public_key_hex(),
            &id.pq_public_key_b64(),
            msg,
            &bad_alg
        )
        .is_err());
        let mut bad_fp = sig.clone();
        bad_fp.pq_sig_fingerprint = "blake3:0000000000000000".into();
        assert!(verify_hybrid_strict(
            &id.ed25519.public_key_hex(),
            &id.pq_public_key_b64(),
            msg,
            &bad_fp
        )
        .is_err());
        assert!(verify_ml_dsa_65_b64("bad", msg, &sig.ml_dsa_65_sig_b64).is_err());
        assert!(verify_ml_dsa_65_b64(&id.pq_public_key_b64(), msg, "bad").is_err());
        assert!(HybridIdentity::from_parts(&[0u8; 32], &[1, 2], &[3, 4]).is_err());
    }

    #[test]
    fn hybrid_identity_rejects_a_mismatched_ml_dsa_key_pair() {
        let a = HybridIdentity::generate().unwrap();
        let b = HybridIdentity::generate().unwrap();
        let seed = a.ed25519.seed_bytes();

        let mixed =
            HybridIdentity::from_parts(&seed, &a.pq_public_key_bytes(), &b.pq_secret_key_bytes());
        assert!(
            matches!(mixed, Err(CryptoError::InvalidKey(_))),
            "public key of one pair with the secret key of another must be rejected"
        );
        let mixed_other_way =
            HybridIdentity::from_parts(&seed, &b.pq_public_key_bytes(), &a.pq_secret_key_bytes());
        assert!(matches!(mixed_other_way, Err(CryptoError::InvalidKey(_))));

        // A matching pair still loads and its signatures verify against the stored public key.
        let restored =
            HybridIdentity::from_parts(&seed, &a.pq_public_key_bytes(), &a.pq_secret_key_bytes())
                .unwrap();
        let sig = restored.sign(b"checkpoint").unwrap();
        assert!(verify_hybrid_strict(
            &a.ed25519.public_key_hex(),
            &a.pq_public_key_b64(),
            b"checkpoint",
            &sig
        )
        .is_ok());
    }

    #[test]
    fn merkle_tree_and_inclusion_proofs() {
        assert_eq!(merkle_root_hex(&[]), blake3_hex(b"octopai:merkle:empty"));
        assert!(merkle_proof(&[], 0).is_none());
        let items: Vec<&[u8]> = vec![b"a", b"b", b"c", b"d", b"e"];
        let root = merkle_root_hex(&items);
        for (i, item) in items.iter().enumerate() {
            let proof = merkle_proof(&items, i).unwrap();
            assert!(verify_merkle_proof(item, &proof, &root));
            assert!(!verify_merkle_proof(b"forged", &proof, &root));
        }
        assert!(merkle_proof(&items, 99).is_none());
        let bad_step = vec![MerkleStep {
            sibling_hex: "zz".into(),
            sibling_is_left: false,
        }];
        assert!(!verify_merkle_proof(b"a", &bad_step, &root));
    }

    #[test]
    fn secret_box_aes_256_gcm_roundtrip_and_aad_binding() {
        let sb = SecretBox::generate();
        let sealed = sb.seal(b"top-secret-provider-key", b"provider:1").unwrap();
        assert!(sealed.starts_with("v1:"));
        let opened = sb.open(&sealed, b"provider:1").unwrap();
        assert_eq!(opened.as_slice(), b"top-secret-provider-key");
        assert!(sb.open(&sealed, b"provider:2").is_err());
        assert!(sb.open("v2:abc", b"provider:1").is_err());
        assert!(sb.open("v1:AAAA", b"provider:1").is_err());

        let hex_key = random_hex(32);
        let sb2 = SecretBox::from_hex(&hex_key).unwrap();
        let s2 = sb2.seal(b"hello", b"ctx").unwrap();
        assert_eq!(sb2.open(&s2, b"ctx").unwrap().as_slice(), b"hello");
        assert!(SecretBox::from_hex("1234").is_err());
    }

    #[test]
    fn argon2id_and_password_policy() {
        assert!(validate_password_strength("short", "alice").is_err());
        assert!(validate_password_strength("aaaaaaaaaaaa", "alice").is_err());
        assert!(validate_password_strength("password1234", "alice").is_err());
        assert!(validate_password_strength("alicewonder1", "alicewonder1").is_err());
        assert!(validate_password_strength(&"x".repeat(257), "alice").is_err());
        let strong = "coral-reef-lantern-42!";
        assert!(validate_password_strength(strong, "alice").is_ok());
        let hash = hash_password(strong).unwrap();
        assert!(hash.starts_with("$argon2id$"));
        assert!(verify_password(strong, &hash));
        assert!(!verify_password("wrong-password-here", &hash));
        assert!(!verify_password(strong, "not-a-phc-hash"));
    }

    #[test]
    fn capability_grant_verify_and_attenuate() {
        let root = Ed25519Identity::generate();
        let arm = Ed25519Identity::generate();
        let leaf = Ed25519Identity::generate();
        let attacker = Ed25519Identity::generate();
        let root_did = root.did_key();
        let trusted = [root_did.as_str()];
        let now = 1_800_000_000;
        let grant = CapabilityGrant::issue(
            &root,
            arm.did_key(),
            "octopai/memory/*",
            vec!["read".into(), "write".into()],
            now + 600,
        );
        assert!(grant
            .verify(
                &arm.did_key(),
                "octopai/memory/item1",
                "read",
                now,
                &trusted
            )
            .is_ok());
        // Empty trusted_root_dids must be rejected
        assert!(grant
            .verify(&arm.did_key(), "octopai/memory/item1", "read", now, &[])
            .is_err());
        assert!(grant
            .verify(&arm.did_key(), "octopai/ledger/tx", "read", now, &trusted)
            .is_err());
        assert!(grant
            .verify(
                &arm.did_key(),
                "octopai/memory/item1",
                "delete",
                now,
                &trusted
            )
            .is_err());
        assert!(grant
            .verify(
                &leaf.did_key(),
                "octopai/memory/item1",
                "read",
                now,
                &trusted
            )
            .is_err());
        assert!(grant
            .verify(
                &arm.did_key(),
                "octopai/memory/item1",
                "read",
                now + 600,
                &trusted
            )
            .is_err());

        // Self-signed grant from untrusted attacker must be rejected
        let self_signed = CapabilityGrant::issue(
            &attacker,
            attacker.did_key(),
            "*",
            vec!["*".into()],
            now + 600,
        );
        assert!(self_signed
            .verify(
                &attacker.did_key(),
                "octopai/memory/item1",
                "read",
                now,
                &trusted
            )
            .is_err());

        // Multi-hop attenuation preserves parent chain and verifies against trusted root
        let child = grant
            .attenuate(
                &arm,
                leaf.did_key(),
                "octopai/memory/item1",
                vec!["read".into()],
                now + 300,
                now,
            )
            .unwrap();
        assert!(child.parent.is_some());
        assert!(child
            .verify(
                &leaf.did_key(),
                "octopai/memory/item1",
                "read",
                now,
                &trusted
            )
            .is_ok());
        assert!(child
            .verify(
                &leaf.did_key(),
                "octopai/memory/item1",
                "write",
                now,
                &trusted
            )
            .is_err());

        // Forged escalation child (manually built with wider action/resource/expiry) must fail
        let escalated_act = CapabilityGrant::issue_internal(
            &arm,
            leaf.did_key(),
            "octopai/memory/item1",
            vec!["delete".into()],
            now + 300,
            Some(Box::new(grant.clone())),
        );
        assert!(escalated_act
            .verify(
                &leaf.did_key(),
                "octopai/memory/item1",
                "delete",
                now,
                &trusted
            )
            .is_err());
        let escalated_res = CapabilityGrant::issue_internal(
            &arm,
            leaf.did_key(),
            "octopai/*",
            vec!["read".into()],
            now + 300,
            Some(Box::new(grant.clone())),
        );
        assert!(escalated_res
            .verify(&leaf.did_key(), "octopai/ledger/tx", "read", now, &trusted)
            .is_err());
        let escalated_exp = CapabilityGrant::issue_internal(
            &arm,
            leaf.did_key(),
            "octopai/memory/item1",
            vec!["read".into()],
            now + 999,
            Some(Box::new(grant.clone())),
        );
        assert!(escalated_exp
            .verify(
                &leaf.did_key(),
                "octopai/memory/item1",
                "read",
                now,
                &trusted
            )
            .is_err());

        assert!(grant
            .attenuate(
                &arm,
                leaf.did_key(),
                "octopai/memory/item1",
                vec!["read".into()],
                now + 999,
                now
            )
            .is_err());
        assert!(grant
            .attenuate(
                &arm,
                leaf.did_key(),
                "octopai/memory/item1",
                vec![],
                now + 100,
                now
            )
            .is_err());
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"ab", b"abc"));
        assert_eq!(random_token(24).len(), 32);
        assert_eq!(blake3_domain_hex("d", &[b"1", b"2"]).len(), 64);
        assert_eq!(blake3_bytes(b"ok").len(), 32);
    }

    #[test]
    fn regression_ed25519_strict_hybrid_binding_and_capability_traversal() {
        // Strict Ed25519 rejects small-order / identity public key and malleable signatures
        let zero_pk = "00".repeat(32);
        let zero_sig = "00".repeat(64);
        assert!(verify_ed25519_hex(&zero_pk, b"msg", &zero_sig).is_err());

        // Hybrid strict rejects classical public-key substitution
        let victim = HybridIdentity::generate().unwrap();
        let attacker = Ed25519Identity::generate();
        let msg = b"bft-checkpoint-42";
        let mut sig = victim.sign(msg).unwrap();
        assert!(verify_hybrid_strict(
            &victim.ed25519.public_key_hex(),
            &victim.pq_public_key_b64(),
            msg,
            &sig
        )
        .is_ok());
        sig.ed25519_pubkey_hex = attacker.public_key_hex();
        sig.ed25519_sig_hex = attacker.sign_hex(msg);
        assert!(verify_hybrid_strict(
            &victim.ed25519.public_key_hex(),
            &victim.pq_public_key_b64(),
            msg,
            &sig
        )
        .is_err());

        // Capability verify & attenuate reject path traversal (`..`) under wildcard grants
        let root = Ed25519Identity::generate();
        let arm = Ed25519Identity::generate();
        let leaf = Ed25519Identity::generate();
        let root_did = root.did_key();
        let trusted = [root_did.as_str()];
        let now = 1_800_000_000;
        let grant = CapabilityGrant::issue(
            &root,
            arm.did_key(),
            "octopai/memory/*",
            vec!["read".into()],
            now + 600,
        );
        assert!(grant
            .verify(
                &arm.did_key(),
                "octopai/memory/../admin/secret",
                "read",
                now,
                &trusted
            )
            .is_err());
        assert!(grant
            .attenuate(
                &arm,
                leaf.did_key(),
                "octopai/memory/../admin/*",
                vec!["read".into()],
                now + 300,
                now,
            )
            .is_err());
        assert!(grant
            .attenuate(
                &arm,
                leaf.did_key(),
                "octopai/memory/item1",
                vec!["read".into()],
                now,
                now,
            )
            .is_err());

        // Merkle second-preimage resistance, CVE-2012-2459 odd-node promotion, and odd leaf counts
        let leaf_a = hash_leaf(b"a");
        let leaf_b = hash_leaf(b"b");
        let mut concat = Vec::with_capacity(64);
        concat.extend_from_slice(&leaf_a);
        concat.extend_from_slice(&leaf_b);
        let root_two = merkle_root_hex(&[b"a", b"b"]);
        let root_spoof = merkle_root_hex(&[concat.as_slice()]);
        assert_ne!(root_two, root_spoof);
        // CVE-2012-2459: [a, b, c] must NOT equal [a, b, c, c]
        assert_ne!(
            merkle_root_hex(&[b"a", b"b", b"c"]),
            merkle_root_hex(&[b"a", b"b", b"c", b"c"])
        );
        for n in [1usize, 2, 3, 5, 7] {
            let owned: Vec<String> = (0..n).map(|i| format!("leaf-{i}")).collect();
            let refs: Vec<&[u8]> = owned.iter().map(|s| s.as_bytes()).collect();
            let r = merkle_root_hex(&refs);
            for (idx, item) in refs.iter().enumerate() {
                let p = merkle_proof(&refs, idx).unwrap();
                assert!(verify_merkle_proof(item, &p, &r));
                assert!(verify_merkle_proof(item, &p, &r.to_uppercase()));
            }
        }

        // [L-3] Whitespace-padded common password rejected; weak Argon2id params rejected
        assert!(validate_password_strength("  password1234  ", "alice").is_err());
        let salt = SaltString::generate(&mut OsRng);
        let weak_params = Params::new(1024, 1, 1, None).unwrap();
        let weak_hash = Argon2::new(Algorithm::Argon2id, Version::V0x13, weak_params)
            .hash_password(b"coral-reef-lantern-42!", &salt)
            .unwrap()
            .to_string();
        assert!(!verify_password("coral-reef-lantern-42!", &weak_hash));
        let strong_i_params = Params::new(19_456, 2, 1, None).unwrap();
        let argon2i_hash = Argon2::new(Algorithm::Argon2i, Version::V0x13, strong_i_params)
            .hash_password(b"coral-reef-lantern-42!", &salt)
            .unwrap()
            .to_string();
        assert!(!verify_password("coral-reef-lantern-42!", &argon2i_hash));
    }
}
