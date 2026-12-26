//! Opening a database from before 2.0.0, whose ledger hashes leave out the references, and
//! refusing one from a newer release.

#![forbid(unsafe_code)]

use octopai_crypto::SecretBox;
use octopai_ledger::{compute_entry_hash_v1, verify_ledger, LedgerInvariant, LEDGER_GENESIS_HASH};
use octopai_node::db;
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("octopai_ledger_{}", octopai_crypto::random_hex(6)));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn verify(conn: &Connection, key: &str) -> LedgerInvariant {
    let accounts = db::list_accounts(conn).unwrap();
    let entries = db::list_ledger_entries(conn, None).unwrap();
    verify_ledger(&accounts, &entries, key)
}

fn format(path: &Path) -> String {
    Connection::open(path)
        .unwrap()
        .query_row(
            "SELECT value FROM node_meta WHERE key = 'data_format'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn a_ledger_from_before_2_0_verifies_and_grows_after_the_upgrade() {
    let folder = Folder::new();
    let path = folder.0.join("octopai.sqlite3");
    let secrets = SecretBox::generate();
    let post = |conn: &Connection, id: &octopai_crypto::HybridIdentity, task: &str| {
        db::post_ledger_entry(
            conn,
            &id.ed25519,
            db::ACCT_OPERATOR,
            db::ACCT_ESCROW,
            7,
            "transfer",
            "m",
            Some(task),
            Some("man_1"),
        )
        .unwrap()
    };

    // Turn every entry into what 1.1.1 wrote: the old hash, signed again, and format 2.
    let old: Vec<String> = {
        let (conn, id) = db::open_and_init(&path, &secrets).unwrap();
        post(&conn, &id, "task_old");
        conn.execute_batch("DROP TRIGGER ledger_entries_no_update;")
            .unwrap();
        let mut prev = LEDGER_GENESIS_HASH.to_string();
        for e in db::list_ledger_entries(&conn, None).unwrap() {
            let hash = compute_entry_hash_v1(
                e.seq,
                &e.id,
                &e.debit_account,
                &e.credit_account,
                e.amount_ukex,
                &e.kind,
                &e.memo,
                &prev,
                &e.created_at,
            );
            conn.execute(
                "UPDATE ledger_entries SET prev_hash = ?1, entry_hash = ?2, signature_hex = ?3 WHERE seq = ?4",
                params![prev, hash, id.ed25519.sign_hex(hash.as_bytes()), e.seq],
            )
            .unwrap();
            prev = hash;
        }
        conn.execute(
            "UPDATE node_meta SET value = '2' WHERE key = 'data_format'",
            [],
        )
        .unwrap();
        db::list_ledger_entries(&conn, None)
            .unwrap()
            .into_iter()
            .map(|e| e.entry_hash)
            .collect()
    };

    for round in 1..=2 {
        let (conn, id) = db::open_and_init(&path, &secrets).unwrap();
        post(&conn, &id, "task_new");
        let check = verify(&conn, &id.ed25519.public_key_hex());
        assert!(check.chain_valid && check.balanced, "{:?}", check.issues);
        assert_eq!(check.legacy_hash_entries, old.len());
        assert_eq!(check.entries_count, old.len() + round);
        let kept = db::list_ledger_entries(&conn, None).unwrap();
        assert!(
            kept.iter().zip(&old).all(|(e, hash)| e.entry_hash == *hash),
            "old entries keep their hash"
        );
        drop(conn);
        assert_eq!(format(&path), "3");
    }

    // The references of a new entry can no longer be changed unnoticed.
    let (conn, id) = db::open_and_init(&path, &secrets).unwrap();
    conn.execute_batch(
        "DROP TRIGGER ledger_entries_no_update;
         UPDATE ledger_entries SET mandate_id = 'man_2' WHERE seq = (SELECT MAX(seq) FROM ledger_entries);",
    )
    .unwrap();
    assert!(!verify(&conn, &id.ed25519.public_key_hex()).chain_valid);
}

/// Name, content and mode of every file in a folder.
fn snapshot(folder: &Path) -> Vec<(String, Vec<u8>, u32)> {
    let mut all: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            #[cfg(unix)]
            let mode =
                std::os::unix::fs::PermissionsExt::mode(&entry.metadata().unwrap().permissions());
            #[cfg(not(unix))]
            let mode = 0;
            let name = entry.file_name().into_string().unwrap();
            (name, std::fs::read(entry.path()).unwrap(), mode)
        })
        // Readers may use the shared memory file. It holds no data.
        .filter(|(name, _, _)| !name.ends_with("-shm"))
        .collect();
    all.sort();
    all
}

#[test]
fn a_database_from_a_newer_release_is_refused_and_left_alone() {
    let folder = Folder::new();
    let path = folder.0.join("octopai.sqlite3");
    let secrets = SecretBox::generate();
    let (conn, _) = db::open_and_init(&path, &secrets).unwrap();
    for newer in ["4", "2028a"] {
        conn.execute(
            "UPDATE node_meta SET value = ?1 WHERE key = 'data_format'",
            params![newer],
        )
        .unwrap();
        // Copied while open, so the copy looks like the files of a node that crashed.
        let crashed = Folder::new();
        for entry in std::fs::read_dir(&folder.0).unwrap() {
            let from = entry.unwrap().path();
            if from.to_string_lossy().ends_with("-shm") {
                continue; // Windows keeps it locked, and SQLite makes a new one.
            }
            let to = crashed.0.join(from.file_name().unwrap());
            std::fs::copy(&from, &to).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o640)).unwrap();
            }
        }
        let before = snapshot(&crashed.0);
        assert!(before
            .iter()
            .any(|(n, data, _)| n.ends_with("-wal") && !data.is_empty()));
        let copy = crashed.0.join("octopai.sqlite3");
        let error = db::open_and_init(&copy, &secrets).err().unwrap();
        assert!(
            format!("{error:#}").contains("written by a newer OctopAI"),
            "{error:#}"
        );
        assert!(before == snapshot(&crashed.0), "{newer}: a file changed");
    }
}
