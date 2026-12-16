//! SQLite WAL persistence, schema migrations, genesis bootstrap, and atomic ledger/BFT helpers.
//!
//! All SQL statements use strictly parameterized queries (`params![...]`).
//! Note: SQLite is embedded in-process with file permissions `0600` (no network socket).
//! TODO(security): When adding an external PostgreSQL backend, enforce mTLS and a dedicated
//! least-privilege database role.

use anyhow::{Context, Result};
use chrono::Utc;
use octopai_bft::{BftBlock, FaultMode, SlashEvent, ValidatorSigner};
use octopai_crypto::{Ed25519Identity, HybridIdentity, SecretBox};
use octopai_fabric::{ArmSummary, CANONICAL_ARMS};
use octopai_ledger::{
    compute_entry_hash, format_kex, validate_transfer, Account, Escrow, LedgerEntry, LedgerError,
    Mandate, LEDGER_GENESIS_HASH,
};
use octopai_sandbox::builtin_modules;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use uuid::Uuid;

pub const DEFAULT_WORKSPACE: &str = "ws_default";
pub const ACCT_RESERVE: &str = "acct:genesis-reserve";
pub const ACCT_OPERATOR: &str = "acct:operator";
pub const ACCT_ESCROW: &str = "acct:escrow";
pub const ACCT_SLASH_POOL: &str = "acct:slash-pool";

pub fn open_and_init(
    db_path: &Path,
    secret_box: &SecretBox,
) -> Result<(Connection, HybridIdentity)> {
    if let Some(parent) = db_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let conn =
        Connection::open(db_path).with_context(|| format!("open sqlite {}", db_path.display()))?;
    #[cfg(unix)]
    if db_path.exists() {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(db_path, std::fs::Permissions::from_mode(0o600));
    }
    init_conn(conn, secret_box)
}

pub fn open_memory(secret_box: &SecretBox) -> Result<(Connection, HybridIdentity)> {
    let conn = Connection::open_in_memory()?;
    init_conn(conn, secret_box)
}

fn init_conn(conn: Connection, secret_box: &SecretBox) -> Result<(Connection, HybridIdentity)> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA trusted_schema = OFF;",
    )?;
    migrate(&conn)?;
    let identity = load_or_create_node_identity(&conn, secret_box)?;
    bootstrap_genesis(&conn, secret_box, &identity)?;
    bootstrap_wasm(&conn)?;
    Ok((conn, identity))
}

fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS node_meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS users (
            id TEXT PRIMARY KEY,
            username TEXT NOT NULL UNIQUE,
            display_name TEXT NOT NULL,
            password_hash TEXT NOT NULL,
            role TEXT NOT NULL CHECK(role IN ('admin','operator','agent','viewer')),
            workspace_id TEXT NOT NULL,
            wallet_id TEXT NOT NULL,
            active INTEGER NOT NULL DEFAULT 1,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS sessions (
            token_hash TEXT PRIMARY KEY,
            user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            created_at_unix INTEGER NOT NULL,
            last_seen_unix INTEGER NOT NULL,
            expires_at_unix INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_sessions_user ON sessions(user_id);

        CREATE TABLE IF NOT EXISTS api_keys (
            id TEXT PRIMARY KEY,
            user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            workspace_id TEXT NOT NULL,
            label TEXT NOT NULL,
            role TEXT NOT NULL CHECK(role IN ('admin','operator','agent','viewer')),
            prefix TEXT NOT NULL,
            key_hash TEXT NOT NULL UNIQUE,
            revoked INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS accounts (
            id TEXT PRIMARY KEY,
            label TEXT NOT NULL,
            kind TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            balance_ukex INTEGER NOT NULL,
            allow_negative INTEGER NOT NULL DEFAULT 0,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS ledger_entries (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            id TEXT NOT NULL UNIQUE,
            debit_account TEXT NOT NULL REFERENCES accounts(id),
            credit_account TEXT NOT NULL REFERENCES accounts(id),
            amount_ukex INTEGER NOT NULL CHECK(amount_ukex > 0),
            kind TEXT NOT NULL,
            memo TEXT NOT NULL,
            ref_id TEXT,
            mandate_id TEXT,
            prev_hash TEXT NOT NULL,
            entry_hash TEXT NOT NULL,
            signature_hex TEXT NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS escrows (
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            payer_account TEXT NOT NULL,
            payee_account TEXT,
            amount_ukex INTEGER NOT NULL,
            status TEXT NOT NULL,
            created_at TEXT NOT NULL,
            resolved_at TEXT
        );

        CREATE TABLE IF NOT EXISTS mandates (
            id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            label TEXT NOT NULL,
            account_id TEXT NOT NULL REFERENCES accounts(id),
            max_total_ukex INTEGER NOT NULL,
            max_per_tx_ukex INTEGER NOT NULL,
            spent_ukex INTEGER NOT NULL DEFAULT 0,
            allowed_categories_json TEXT NOT NULL,
            status TEXT NOT NULL,
            expires_at TEXT NOT NULL,
            signature_hex TEXT NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS arms (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            emoji TEXT NOT NULL,
            role TEXT NOT NULL,
            specialty TEXT NOT NULL,
            accent TEXT NOT NULL,
            tier TEXT NOT NULL,
            did TEXT NOT NULL,
            public_key_hex TEXT NOT NULL,
            sealed_seed TEXT NOT NULL,
            capabilities_json TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'healthy',
            trust_score REAL NOT NULL DEFAULT 0.95,
            base_cost_ukex INTEGER NOT NULL,
            stake_ukex INTEGER NOT NULL DEFAULT 10000000,
            wallet_id TEXT NOT NULL REFERENCES accounts(id),
            tasks_completed INTEGER NOT NULL DEFAULT 0,
            tasks_failed INTEGER NOT NULL DEFAULT 0,
            total_latency_ms REAL NOT NULL DEFAULT 0.0,
            last_active_at TEXT,
            circuit_state TEXT NOT NULL DEFAULT 'closed',
            fault_mode TEXT NOT NULL DEFAULT 'none',
            endpoint_url TEXT,
            sort_order INTEGER NOT NULL DEFAULT 100
        );

        CREATE TABLE IF NOT EXISTS bft_blocks (
            height INTEGER PRIMARY KEY,
            block_hash TEXT NOT NULL UNIQUE,
            prev_hash TEXT NOT NULL,
            block_json TEXT NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS bft_slashes (
            id TEXT PRIMARY KEY,
            validator_id TEXT NOT NULL,
            height INTEGER NOT NULL,
            slash_json TEXT NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS tasks (
            id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            record_json TEXT NOT NULL,
            candidates_json TEXT NOT NULL,
            bft_round_json TEXT,
            latency_ms REAL NOT NULL,
            created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_tasks_ws ON tasks(workspace_id, created_at DESC);

        CREATE TABLE IF NOT EXISTS codec_history (
            id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            mode TEXT NOT NULL,
            raw_bytes INTEGER NOT NULL,
            compressed_bytes INTEGER NOT NULL,
            saved_pct REAL NOT NULL,
            elapsed_us INTEGER NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS memories (
            id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            title TEXT NOT NULL,
            content TEXT NOT NULL,
            tier TEXT NOT NULL CHECK(tier IN ('working','semantic','archival')),
            tags_json TEXT NOT NULL,
            salience REAL NOT NULL,
            token_count INTEGER NOT NULL,
            raw_bytes INTEGER NOT NULL,
            stored_bytes INTEGER NOT NULL,
            embedding_blob BLOB NOT NULL,
            binary_code BLOB NOT NULL,
            archival_blob BLOB,
            access_count INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_mem_ws ON memories(workspace_id, tier);

        CREATE TABLE IF NOT EXISTS wasm_modules (
            id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            name TEXT NOT NULL,
            description TEXT NOT NULL,
            builtin INTEGER NOT NULL DEFAULT 0,
            size_bytes INTEGER NOT NULL,
            blake3 TEXT NOT NULL,
            exports_json TEXT NOT NULL,
            wasm_bytes BLOB NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS wasm_runs (
            id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            record_json TEXT NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS products (
            id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            title TEXT NOT NULL,
            summary TEXT NOT NULL,
            category TEXT NOT NULL,
            producer_arm_id TEXT NOT NULL,
            producer_account_id TEXT NOT NULL,
            content TEXT NOT NULL,
            content_hash TEXT NOT NULL,
            base_price_ukex INTEGER NOT NULL,
            compute_tokens INTEGER NOT NULL,
            sales_count INTEGER NOT NULL DEFAULT 0,
            parent_ids_json TEXT NOT NULL,
            ed25519_sig TEXT NOT NULL,
            pq_sig_fingerprint TEXT NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS purchases (
            id TEXT PRIMARY KEY,
            product_id TEXT NOT NULL REFERENCES products(id),
            workspace_id TEXT NOT NULL,
            buyer_account_id TEXT NOT NULL,
            amount_ukex INTEGER NOT NULL,
            entry_id TEXT NOT NULL,
            entry_hash TEXT NOT NULL,
            payment_token TEXT NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS mesh_events (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            id TEXT NOT NULL UNIQUE,
            key_expr TEXT NOT NULL,
            event_type TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS mcp_servers (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            url TEXT NOT NULL,
            description TEXT NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS a2a_tasks (
            id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            status TEXT NOT NULL,
            task_json TEXT NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS peers (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            url TEXT NOT NULL UNIQUE,
            status TEXT NOT NULL DEFAULT 'unknown',
            last_node_id TEXT,
            last_did TEXT,
            last_bft_height INTEGER,
            last_latency_ms REAL,
            last_probed_at TEXT,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS providers (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            kind TEXT NOT NULL,
            base_url TEXT NOT NULL,
            model TEXT NOT NULL,
            sealed_api_key TEXT,
            key_hint TEXT,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS audit_log (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            id TEXT NOT NULL,
            actor TEXT NOT NULL,
            role TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            action TEXT NOT NULL,
            target TEXT NOT NULL,
            outcome TEXT NOT NULL,
            detail TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        ",
    )?;
    Ok(())
}

fn load_or_create_node_identity(conn: &Connection, sb: &SecretBox) -> Result<HybridIdentity> {
    let existing: Option<String> = conn
        .query_row(
            "SELECT value FROM node_meta WHERE key = 'node_ed_seed_sealed'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(ed_sealed) = existing {
        let pq_pk_hex: String = conn.query_row(
            "SELECT value FROM node_meta WHERE key = 'node_pq_pk_hex'",
            [],
            |r| r.get(0),
        )?;
        let pq_sk_sealed: String = conn.query_row(
            "SELECT value FROM node_meta WHERE key = 'node_pq_sk_sealed'",
            [],
            |r| r.get(0),
        )?;
        let ed_seed = sb
            .open(&ed_sealed, b"node:ed25519")
            .context("cannot decrypt node Ed25519 key (check OCTOPAI_MASTER_KEY)")?;
        let ed_arr: [u8; 32] = ed_seed
            .as_slice()
            .try_into()
            .map_err(|_| anyhow::anyhow!("corrupt node Ed25519 seed length"))?;
        let pq_pk = hex::decode(pq_pk_hex)?;
        let pq_sk = sb
            .open(&pq_sk_sealed, b"node:mldsa65")
            .context("cannot decrypt node ML-DSA-65 key")?;
        return HybridIdentity::from_parts(&ed_arr, &pq_pk, &pq_sk)
            .map_err(|e| anyhow::anyhow!("{e}"));
    }

    let id = HybridIdentity::generate().map_err(|e| anyhow::anyhow!("{e}"))?;
    let ed_sealed = sb.seal(id.ed25519.seed_bytes().as_ref(), b"node:ed25519")?;
    let pq_pk_hex = hex::encode(id.pq_public_key_bytes());
    let pq_sk_sealed = sb.seal(id.pq_secret_key_bytes().as_ref(), b"node:mldsa65")?;
    conn.execute(
        "INSERT INTO node_meta (key, value) VALUES ('node_ed_seed_sealed', ?1), ('node_pq_pk_hex', ?2), ('node_pq_sk_sealed', ?3)",
        params![ed_sealed, pq_pk_hex, pq_sk_sealed],
    )?;
    Ok(id)
}

fn bootstrap_genesis(conn: &Connection, sb: &SecretBox, identity: &HybridIdentity) -> Result<()> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM arms", [], |r| r.get(0))?;
    if count > 0 {
        return Ok(());
    }
    let now = Utc::now().to_rfc3339();
    for (id, label, kind, allow_neg) in [
        (ACCT_RESERVE, "Genesis Reserve", "reserve", 1),
        (ACCT_OPERATOR, "Operator Treasury", "operator", 0),
        (ACCT_ESCROW, "Two-Phase Escrow", "escrow", 0),
        (ACCT_SLASH_POOL, "BFT Slash Pool", "slash_pool", 0),
    ] {
        conn.execute(
            "INSERT OR IGNORE INTO accounts (id, label, kind, workspace_id, balance_ukex, allow_negative, updated_at)
             VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6)",
            params![id, label, kind, DEFAULT_WORKSPACE, allow_neg, now],
        )?;
    }
    post_ledger_entry(
        conn,
        &identity.ed25519,
        ACCT_RESERVE,
        ACCT_OPERATOR,
        100_000_000,
        "genesis",
        "Genesis allocation: Operator Treasury (100 KEX)",
        None,
        None,
    )?;

    for (idx, spec) in CANONICAL_ARMS.iter().enumerate() {
        let wallet_id = format!("acct:{}", spec.id);
        conn.execute(
            "INSERT INTO accounts (id, label, kind, workspace_id, balance_ukex, allow_negative, updated_at)
             VALUES (?1, ?2, 'arm', ?3, 0, 0, ?4)",
            params![wallet_id, format!("{} Arm Wallet", spec.name), DEFAULT_WORKSPACE, now],
        )?;
        post_ledger_entry(
            conn,
            &identity.ed25519,
            ACCT_RESERVE,
            &wallet_id,
            25_000_000,
            "genesis",
            &format!("Genesis allocation: {} arm (25 KEX)", spec.name),
            Some(spec.id),
            None,
        )?;
        let arm_id = Ed25519Identity::generate();
        let sealed = sb.seal(
            arm_id.seed_bytes().as_ref(),
            format!("arm:{}", spec.id).as_bytes(),
        )?;
        let caps_json = serde_json::to_string(spec.capabilities)?;
        conn.execute(
            "INSERT INTO arms (id, name, emoji, role, specialty, accent, tier, did, public_key_hex, sealed_seed,
                               capabilities_json, status, trust_score, base_cost_ukex, stake_ukex, wallet_id, sort_order)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'healthy', 0.95, ?12, 10000000, ?13, ?14)",
            params![
                spec.id,
                spec.name,
                spec.emoji,
                spec.role,
                spec.specialty,
                spec.accent,
                spec.tier,
                arm_id.did_key(),
                arm_id.public_key_hex(),
                sealed,
                caps_json,
                spec.base_cost_ukex,
                wallet_id,
                idx as i64,
            ],
        )?;
    }
    Ok(())
}

fn bootstrap_wasm(conn: &Connection) -> Result<()> {
    for (info, bytes) in builtin_modules() {
        let exports_json = serde_json::to_string(&info.exports)?;
        conn.execute(
            "INSERT OR IGNORE INTO wasm_modules (id, workspace_id, name, description, builtin, size_bytes, blake3, exports_json, wasm_bytes, created_at)
             VALUES (?1, 'global', ?2, ?3, 1, ?4, ?5, ?6, ?7, ?8)",
            params![
                info.id,
                info.name,
                info.description,
                info.size_bytes as i64,
                info.blake3,
                exports_json,
                bytes,
                info.created_at,
            ],
        )?;
    }
    Ok(())
}

/// Atomically post a double-entry ledger transfer and append to the BLAKE3-chained journal.
#[allow(clippy::too_many_arguments)]
pub fn post_ledger_entry(
    conn: &Connection,
    signer: &Ed25519Identity,
    debit_account: &str,
    credit_account: &str,
    amount_ukex: i64,
    kind: &str,
    memo: &str,
    ref_id: Option<&str>,
    mandate_id: Option<&str>,
) -> Result<LedgerEntry, anyhow::Error> {
    let tx = conn.unchecked_transaction()?;
    let entry = post_ledger_entry_in_tx(
        &tx,
        signer,
        debit_account,
        credit_account,
        amount_ukex,
        kind,
        memo,
        ref_id,
        mandate_id,
    )?;
    tx.commit()?;
    Ok(entry)
}

/// Post a double-entry ledger transfer within an already-open SQLite transaction.
#[allow(clippy::too_many_arguments)]
pub fn post_ledger_entry_in_tx(
    tx: &Connection,
    signer: &Ed25519Identity,
    debit_account: &str,
    credit_account: &str,
    amount_ukex: i64,
    kind: &str,
    memo: &str,
    ref_id: Option<&str>,
    mandate_id: Option<&str>,
) -> Result<LedgerEntry, anyhow::Error> {
    validate_transfer(debit_account, credit_account, amount_ukex)?;
    let (from_bal, from_allow_neg): (i64, i64) = tx
        .query_row(
            "SELECT balance_ukex, allow_negative FROM accounts WHERE id = ?1",
            params![debit_account],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .with_context(|| format!("unknown debit account '{debit_account}'"))?;
    let to_bal: i64 = tx
        .query_row(
            "SELECT balance_ukex FROM accounts WHERE id = ?1",
            params![credit_account],
            |r| r.get(0),
        )
        .with_context(|| format!("unknown credit account '{credit_account}'"))?;

    if from_allow_neg == 0 && from_bal < amount_ukex {
        return Err(LedgerError::InsufficientBalance {
            available: from_bal,
            required: amount_ukex,
        }
        .into());
    }
    let new_from = from_bal
        .checked_sub(amount_ukex)
        .ok_or(LedgerError::InvalidAmount)?;
    let new_to = to_bal
        .checked_add(amount_ukex)
        .ok_or(LedgerError::InvalidAmount)?;

    let (last_seq, prev_hash): (i64, String) = tx
        .query_row(
            "SELECT seq, entry_hash FROM ledger_entries ORDER BY seq DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or((0, LEDGER_GENESIS_HASH.to_string()));
    let seq = last_seq + 1;
    let id = format!("tx_{}", Uuid::new_v4().simple());
    let now = Utc::now().to_rfc3339();
    let entry_hash = compute_entry_hash(
        seq,
        &id,
        debit_account,
        credit_account,
        amount_ukex,
        kind,
        memo,
        &prev_hash,
        &now,
    );
    let sig = signer.sign_hex(entry_hash.as_bytes());

    tx.execute(
        "UPDATE accounts SET balance_ukex = ?1, updated_at = ?2 WHERE id = ?3",
        params![new_from, now, debit_account],
    )?;
    tx.execute(
        "UPDATE accounts SET balance_ukex = ?1, updated_at = ?2 WHERE id = ?3",
        params![new_to, now, credit_account],
    )?;
    tx.execute(
        "INSERT INTO ledger_entries (seq, id, debit_account, credit_account, amount_ukex, kind, memo, ref_id, mandate_id, prev_hash, entry_hash, signature_hex, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            seq,
            id,
            debit_account,
            credit_account,
            amount_ukex,
            kind,
            memo,
            ref_id,
            mandate_id,
            prev_hash,
            entry_hash,
            sig,
            now
        ],
    )?;

    Ok(LedgerEntry {
        seq,
        id,
        debit_account: debit_account.into(),
        credit_account: credit_account.into(),
        amount_ukex,
        amount_kex: format_kex(amount_ukex),
        kind: kind.into(),
        memo: memo.into(),
        ref_id: ref_id.map(str::to_string),
        mandate_id: mandate_id.map(str::to_string),
        prev_hash,
        entry_hash,
        signature_hex: sig,
        created_at: now,
    })
}

pub fn list_arms(conn: &Connection) -> Result<Vec<ArmSummary>> {
    let mut stmt = conn.prepare(
        "SELECT a.id, a.name, a.emoji, a.role, a.specialty, a.accent, a.tier, a.did, a.public_key_hex,
                a.capabilities_json, a.status, a.trust_score, a.base_cost_ukex, a.stake_ukex,
                a.wallet_id, COALESCE(ac.balance_ukex, 0), a.tasks_completed, a.tasks_failed,
                a.total_latency_ms, a.last_active_at, a.circuit_state, a.fault_mode, a.endpoint_url
         FROM arms a
         LEFT JOIN accounts ac ON ac.id = a.wallet_id
         ORDER BY a.sort_order ASC, a.id ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        let caps_s: String = r.get(9)?;
        let completed: i64 = r.get(16)?;
        let total_lat: f64 = r.get(18)?;
        let fm_s: String = r.get(21)?;
        let avg_lat = if completed > 0 {
            Some(((total_lat / completed as f64) * 100.0).round() / 100.0)
        } else {
            None
        };
        Ok(ArmSummary {
            id: r.get(0)?,
            name: r.get(1)?,
            emoji: r.get(2)?,
            role: r.get(3)?,
            specialty: r.get(4)?,
            accent: r.get(5)?,
            tier: r.get(6)?,
            did: r.get(7)?,
            public_key_hex: r.get(8)?,
            capabilities: serde_json::from_str(&caps_s).unwrap_or_default(),
            status: r.get(10)?,
            trust_score: r.get(11)?,
            base_cost_ukex: r.get(12)?,
            stake_ukex: r.get(13)?,
            wallet_id: r.get(14)?,
            balance_ukex: r.get(15)?,
            tasks_completed: completed,
            tasks_failed: r.get(17)?,
            avg_latency_ms: avg_lat,
            last_active_at: r.get(19)?,
            circuit_state: r.get(20)?,
            fault_mode: FaultMode::parse(&fm_s).unwrap_or(FaultMode::None),
            endpoint_url: r.get(22)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn load_validators(conn: &Connection, sb: &SecretBox) -> Result<Vec<ValidatorSigner>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, sealed_seed, status, fault_mode, stake_ukex
         FROM arms ORDER BY sort_order ASC, id ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, i64>(5)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, name, sealed, status, fm, stake) = row?;
        let seed = sb.open(&sealed, format!("arm:{id}").as_bytes())?;
        let arr: [u8; 32] = seed
            .as_slice()
            .try_into()
            .map_err(|_| anyhow::anyhow!("bad arm seed"))?;
        out.push(ValidatorSigner {
            id,
            name,
            identity: Ed25519Identity::from_seed_bytes(&arr),
            quarantined: status == "quarantined",
            fault_mode: FaultMode::parse(&fm).unwrap_or(FaultMode::None),
            stake_ukex: stake,
        });
    }
    Ok(out)
}

pub fn list_accounts(conn: &Connection) -> Result<Vec<Account>> {
    let mut stmt = conn.prepare(
        "SELECT id, label, kind, workspace_id, balance_ukex, allow_negative, updated_at
         FROM accounts ORDER BY kind ASC, id ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        let bal: i64 = r.get(4)?;
        Ok(Account {
            id: r.get(0)?,
            label: r.get(1)?,
            kind: r.get(2)?,
            workspace_id: r.get(3)?,
            balance_ukex: bal,
            balance_kex: format_kex(bal),
            allow_negative: r.get::<_, i64>(5)? != 0,
            updated_at: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn list_ledger_entries(conn: &Connection, limit: Option<usize>) -> Result<Vec<LedgerEntry>> {
    let sql = if limit.is_some() {
        "SELECT seq, id, debit_account, credit_account, amount_ukex, kind, memo, ref_id, mandate_id, prev_hash, entry_hash, signature_hex, created_at
         FROM ledger_entries ORDER BY seq DESC LIMIT ?1"
    } else {
        "SELECT seq, id, debit_account, credit_account, amount_ukex, kind, memo, ref_id, mandate_id, prev_hash, entry_hash, signature_hex, created_at
         FROM ledger_entries ORDER BY seq ASC"
    };
    let mut stmt = conn.prepare(sql)?;
    let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<LedgerEntry> {
        let amt: i64 = r.get(4)?;
        Ok(LedgerEntry {
            seq: r.get(0)?,
            id: r.get(1)?,
            debit_account: r.get(2)?,
            credit_account: r.get(3)?,
            amount_ukex: amt,
            amount_kex: format_kex(amt),
            kind: r.get(5)?,
            memo: r.get(6)?,
            ref_id: r.get(7)?,
            mandate_id: r.get(8)?,
            prev_hash: r.get(9)?,
            entry_hash: r.get(10)?,
            signature_hex: r.get(11)?,
            created_at: r.get(12)?,
        })
    };
    let rows = if let Some(lim) = limit {
        stmt.query_map(params![lim as i64], map_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?
    } else {
        stmt.query_map([], map_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    Ok(rows)
}

pub fn list_escrows(conn: &Connection, limit: usize) -> Result<Vec<Escrow>> {
    let mut stmt = conn.prepare(
        "SELECT id, task_id, payer_account, payee_account, amount_ukex, status, created_at, resolved_at
         FROM escrows ORDER BY created_at DESC LIMIT ?1",
    )?;
    let rows = stmt.query_map(params![limit as i64], |r| {
        Ok(Escrow {
            id: r.get(0)?,
            task_id: r.get(1)?,
            payer_account: r.get(2)?,
            payee_account: r.get(3)?,
            amount_ukex: r.get(4)?,
            status: r.get(5)?,
            created_at: r.get(6)?,
            resolved_at: r.get(7)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn list_mandates(conn: &Connection, workspace_id: &str) -> Result<Vec<Mandate>> {
    let mut stmt = conn.prepare(
        "SELECT id, workspace_id, label, account_id, max_total_ukex, max_per_tx_ukex, spent_ukex,
                allowed_categories_json, status, expires_at, signature_hex, created_at
         FROM mandates WHERE workspace_id = ?1 ORDER BY created_at DESC",
    )?;
    let rows = stmt.query_map(params![workspace_id], map_mandate)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn get_mandate(conn: &Connection, id: &str, workspace_id: &str) -> Result<Option<Mandate>> {
    Ok(conn
        .query_row(
            "SELECT id, workspace_id, label, account_id, max_total_ukex, max_per_tx_ukex, spent_ukex,
                    allowed_categories_json, status, expires_at, signature_hex, created_at
             FROM mandates WHERE id = ?1 AND workspace_id = ?2",
            params![id, workspace_id],
            map_mandate,
        )
        .optional()?)
}

fn map_mandate(r: &rusqlite::Row<'_>) -> rusqlite::Result<Mandate> {
    let max_total: i64 = r.get(4)?;
    let spent: i64 = r.get(6)?;
    let cats_s: String = r.get(7)?;
    Ok(Mandate {
        id: r.get(0)?,
        workspace_id: r.get(1)?,
        label: r.get(2)?,
        account_id: r.get(3)?,
        max_total_ukex: max_total,
        max_per_tx_ukex: r.get(5)?,
        spent_ukex: spent,
        remaining_ukex: max_total.saturating_sub(spent),
        allowed_categories: serde_json::from_str(&cats_s).unwrap_or_default(),
        status: r.get(8)?,
        expires_at: r.get(9)?,
        signature_hex: r.get(10)?,
        created_at: r.get(11)?,
    })
}

pub fn list_bft_blocks(conn: &Connection, limit_desc: Option<usize>) -> Result<Vec<BftBlock>> {
    let sql = if limit_desc.is_some() {
        "SELECT block_json FROM bft_blocks ORDER BY height DESC LIMIT ?1"
    } else {
        "SELECT block_json FROM bft_blocks ORDER BY height ASC"
    };
    let mut stmt = conn.prepare(sql)?;
    let raw: Vec<String> = if let Some(lim) = limit_desc {
        stmt.query_map(params![lim as i64], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    } else {
        stmt.query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    Ok(raw
        .into_iter()
        .filter_map(|s| serde_json::from_str(&s).ok())
        .collect())
}

pub fn list_slashes(conn: &Connection, limit: usize) -> Result<Vec<SlashEvent>> {
    let mut stmt =
        conn.prepare("SELECT slash_json FROM bft_slashes ORDER BY created_at DESC LIMIT ?1")?;
    let raw: Vec<String> = stmt
        .query_map(params![limit as i64], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(raw
        .into_iter()
        .filter_map(|s| serde_json::from_str(&s).ok())
        .collect())
}

#[allow(clippy::too_many_arguments)]
pub fn record_audit(
    conn: &Connection,
    actor: &str,
    role: &str,
    workspace_id: &str,
    action: &str,
    target: &str,
    outcome: &str,
    detail: &str,
) {
    let _ = conn.execute(
        "INSERT INTO audit_log (id, actor, role, workspace_id, action, target, outcome, detail, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            format!("aud_{}", Uuid::new_v4().simple()),
            actor,
            role,
            workspace_id,
            action,
            target,
            outcome,
            detail,
            Utc::now().to_rfc3339(),
        ],
    );
}
