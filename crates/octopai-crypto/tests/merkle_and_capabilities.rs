// OctopAI — RFC 6962 Merkle tree and capability delegation chain integration tests.
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

use octopai_crypto::*;
use std::collections::BTreeSet;

fn leaf_hash(data: &[u8]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&[0]);
    hasher.update(data);
    *hasher.finalize().as_bytes()
}

fn node_hash(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&[1]);
    hasher.update(left);
    hasher.update(right);
    *hasher.finalize().as_bytes()
}

/// Independent RFC 6962 section 2.1 Merkle Tree Hash: split at the largest power of two
/// strictly less than `leaves.len()`.
fn rfc6962_mth(leaves: &[&[u8]]) -> [u8; 32] {
    if leaves.len() == 1 {
        return leaf_hash(leaves[0]);
    }
    let mut split = 1usize;
    while split * 2 < leaves.len() {
        split *= 2;
    }
    node_hash(
        &rfc6962_mth(&leaves[..split]),
        &rfc6962_mth(&leaves[split..]),
    )
}

fn expected_audit_path_len(index: usize, count: usize) -> usize {
    if count == 1 {
        return 0;
    }
    let mut split = 1usize;
    while split * 2 < count {
        split *= 2;
    }
    if index < split {
        1 + expected_audit_path_len(index, split)
    } else {
        1 + expected_audit_path_len(index - split, count - split)
    }
}

#[test]
fn merkle_roots_and_proofs_match_rfc6962_for_sizes_one_to_seventy() {
    let owned: Vec<Vec<u8>> = (0..70u32)
        .map(|i| format!("leaf-{i}").into_bytes())
        .collect();
    let mut roots = BTreeSet::new();
    let mut proofs_checked = 0usize;

    for n in 1..=70usize {
        let refs: Vec<&[u8]> = owned[..n].iter().map(Vec::as_slice).collect();
        let root = merkle_root_hex(&refs);
        assert_eq!(
            root,
            hex::encode(rfc6962_mth(&refs)),
            "root differs from RFC 6962 MTH at n={n}"
        );
        assert!(
            roots.insert(root.clone()),
            "root collision across sizes at n={n}"
        );

        // Appending a duplicate of the last leaf must change the root (no CVE-2012-2459 promotion bug).
        let mut dup = refs.clone();
        dup.push(refs[n - 1]);
        assert_ne!(merkle_root_hex(&dup), root);

        for i in 0..n {
            let proof = merkle_proof(&refs, i).expect("proof must exist for in-range index");
            assert_eq!(
                proof.len(),
                expected_audit_path_len(i, n),
                "audit path length mismatch at n={n} i={i}"
            );
            assert!(verify_merkle_proof(refs[i], &proof, &root));
            proofs_checked += 1;

            if n > 1 {
                let other = (i + 1) % n;
                assert!(
                    !verify_merkle_proof(refs[other], &proof, &root),
                    "proof for {i} verified leaf {other} at n={n}"
                );
            }
            if !proof.is_empty() {
                let sibling = hex::decode(&proof[0].sibling_hex).unwrap();
                assert!(!verify_merkle_proof(&sibling, &proof[1..], &root));
            }
        }
        assert!(merkle_proof(&refs, n).is_none());
    }

    assert_eq!(proofs_checked, 70 * 71 / 2);

    // Second-preimage check: a 64-byte leaf equal to two concatenated child hashes must differ.
    let left = leaf_hash(b"a");
    let right = leaf_hash(b"b");
    let mut concatenated = Vec::with_capacity(64);
    concatenated.extend_from_slice(&left);
    concatenated.extend_from_slice(&right);
    assert_ne!(
        merkle_root_hex(&[b"a", b"b"]),
        merkle_root_hex(&[concatenated.as_slice()])
    );
    assert!(!verify_merkle_proof(
        &concatenated,
        &[],
        &merkle_root_hex(&[b"a", b"b"])
    ));
    assert!(!verify_merkle_proof(b"x", &[], &merkle_root_hex(&[])));
}

#[test]
fn capability_delegation_chain_enforces_depth_expiry_and_tamper_resistance() {
    let now = 1_800_000_000i64;
    let ids: Vec<Ed25519Identity> = (0..12).map(|_| Ed25519Identity::generate()).collect();
    let root_did = ids[0].did_key();
    let trusted = [root_did.as_str()];

    let mut grant = CapabilityGrant::issue(
        &ids[0],
        ids[1].did_key(),
        "octopai/memory/*",
        vec!["read".into(), "write".into()],
        now + 1000,
    );
    let mut depth = 1usize;
    let mut last_ok = 1usize;
    for i in 1..11 {
        match grant.attenuate(
            &ids[i],
            ids[i + 1].did_key(),
            "octopai/memory/*",
            vec!["read".into()],
            now + 1000 - i as i64,
            now,
        ) {
            Ok(child) => {
                grant = child;
                depth += 1;
                assert!(grant
                    .verify(
                        &ids[i + 1].did_key(),
                        "octopai/memory/x",
                        "read",
                        now,
                        &trusted
                    )
                    .is_ok());
                last_ok = i + 1;
            }
            Err(_) => break,
        }
    }
    assert_eq!(depth, MAX_CAPABILITY_CHAIN_DEPTH);

    let holder = ids[last_ok].did_key();
    let serialized = serde_json::to_string(&grant).unwrap();
    let roundtrip: CapabilityGrant = serde_json::from_str(&serialized).unwrap();
    assert!(roundtrip
        .verify(&holder, "octopai/memory/x", "read", now, &trusted)
        .is_ok());

    // Tampering with any signed field at any depth in the chain must fail verification.
    let mut value: serde_json::Value = serde_json::from_str(&serialized).unwrap();
    for level in 0..depth {
        for field in [
            "resource",
            "actions",
            "expires_at_unix",
            "subject_did",
            "nonce",
            "issuer_did",
            "issuer_pubkey_hex",
        ] {
            let mut tampered = value.clone();
            let mut cursor = &mut tampered;
            for _ in 0..level {
                cursor = cursor.get_mut("parent").unwrap();
            }
            match field {
                "resource" => cursor["resource"] = "*".into(),
                "actions" => cursor["actions"] = serde_json::json!(["*"]),
                "expires_at_unix" => cursor["expires_at_unix"] = (now + 999_999).into(),
                "subject_did" => cursor["subject_did"] = ids[11].did_key().into(),
                "nonce" => cursor["nonce"] = "00".into(),
                "issuer_did" => cursor["issuer_did"] = ids[11].did_key().into(),
                _ => cursor["issuer_pubkey_hex"] = ids[11].public_key_hex().into(),
            }
            let tg: CapabilityGrant = serde_json::from_value(tampered).unwrap();
            let subj = tg.subject_did.clone();
            assert!(
                tg.verify(&subj, "octopai/ledger/x", "write", now, &trusted)
                    .is_err(),
                "tampered {field} at level {level} was accepted for escalated scope"
            );
            assert!(
                tg.verify(&subj, "octopai/memory/x", "read", now, &trusted)
                    .is_err(),
                "tampered {field} at level {level} was accepted for original scope"
            );
        }
    }

    // Re-rooting at an untrusted intermediate link must fail.
    let mut cursor = &mut value;
    for _ in 0..depth - 2 {
        cursor = cursor.get_mut("parent").unwrap();
    }
    cursor.as_object_mut().unwrap().remove("parent");
    let rerooted: CapabilityGrant = serde_json::from_value(value).unwrap();
    assert!(rerooted
        .verify(&holder, "octopai/memory/x", "read", now, &trusted)
        .is_err());

    // An expired child/ancestor link must reject the chain.
    assert!(grant
        .verify(&holder, "octopai/memory/x", "read", now + 995, &trusted)
        .is_err());

    // Deeply nested untrusted delegation chains are rejected without overflowing the stack.
    let mut deep = serde_json::to_value(CapabilityGrant::issue(
        &ids[0],
        ids[1].did_key(),
        "*",
        vec!["*".into()],
        now + 10,
    ))
    .unwrap();
    for _ in 0..100 {
        let mut outer = deep.clone();
        outer["parent"] = deep;
        deep = outer;
    }
    if let Ok(parsed) = serde_json::from_value::<CapabilityGrant>(deep) {
        assert!(parsed
            .verify(&ids[1].did_key(), "a", "b", now, &trusted)
            .is_err());
    }
}
