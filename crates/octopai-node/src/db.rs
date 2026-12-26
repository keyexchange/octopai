//! SQLite WAL persistence, schema migrations, genesis bootstrap, and atomic ledger/BFT helpers.
//!
//! All SQL statements use strictly parameterized queries (`params![...]`).
//! Note: SQLite is embedded in-process with file permissions `0600` (no network socket).
//! TODO(security): When adding an external PostgreSQL backend, enforce mTLS and a dedicated
//! least-privilege database role.

use anyhow::{Context, Result};
use chrono::Utc;
use octopai_bft::{BftBlock, FaultMode, SlashEvent, ValidatorSigner};
use octopai_crypto::{blake3_domain_hex, Ed25519Identity, HybridIdentity, SecretBox};
use octopai_fabric::{ArmSummary, CANONICAL_ARMS};
use octopai_ledger::{
    compute_entry_hash, format_kex, validate_transfer, Account, Escrow, LedgerEntry, LedgerError,
    Mandate, LEDGER_GENESIS_HASH,
};
use octopai_sandbox::builtin_modules;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::Path;
use uuid::Uuid;

pub const DEFAULT_WORKSPACE: &str = "ws_default";
pub const ACCT_RESERVE: &str = "acct:genesis-reserve";
pub const ACCT_OPERATOR: &str = "acct:operator";
pub const ACCT_ESCROW: &str = "acct:escrow";
pub const ACCT_SLASH_POOL: &str = "acct:slash-pool";

/// Value of the `data_format` row in `node_meta`. Databases written by 1.0.x have no such row,
/// and 1.1.x wrote 2. From 3 on, ledger hashes also cover `ref_id` and `mandate_id`.
pub const DATA_FORMAT: u32 = 3;

/// Most memory items one workspace may store.
pub const MAX_MEMORIES_PER_WORKSPACE: i64 = 2_000;
/// Most memory content one workspace may store, in bytes (title, content, and tags).
pub const MAX_MEMORY_BYTES_PER_WORKSPACE: i64 = 16 * 1024 * 1024;
/// Most uploaded Wasm modules one workspace may keep.
pub const MAX_WASM_MODULES_PER_WORKSPACE: i64 = 50;
/// Most active spending mandates one workspace may hold.
pub const MAX_ACTIVE_MANDATES_PER_WORKSPACE: i64 = 100;
/// Most marketplace products one workspace may publish.
pub const MAX_PRODUCTS_PER_WORKSPACE: i64 = 200;
/// Lifetime of an issued HTTP 402 (`x402`) purchase challenge, in seconds (10 minutes).
pub const X402_CHALLENGE_TTL_SECS: i64 = 600;
/// Most unexpired, unused x402 purchase challenges one user may hold at once.
pub const MAX_OPEN_X402_CHALLENGES_PER_USER: i64 = 32;
/// Most unexpired, consumed x402 challenge tombstones retained per user for replay diagnostics.
pub const MAX_USED_X402_CHALLENGES_PER_USER: i64 = 64;
/// Global cap on stored x402 challenge rows across all users.
pub const MAX_X402_CHALLENGES_TOTAL: i64 = 10_000;

/// A stored row that should be valid JSON for its table but cannot be read back.
#[derive(Debug)]
pub struct UnreadableRow {
    pub table: &'static str,
    pub key: String,
    pub reason: String,
}

impl std::fmt::Display for UnreadableRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "stored {} row {} cannot be read: {}",
            self.table, self.key, self.reason
        )
    }
}

impl std::error::Error for UnreadableRow {}

/// Open (or create) the node database, migrate it, and run startup recovery.
///
/// Recovery refunds every escrow still `pending`, so call this only at node start, and never run
/// two nodes against the same `data_dir`: a second opener would refund the first node's in-flight
/// tasks.
pub fn open_and_init(
    db_path: &Path,
    secret_box: &SecretBox,
) -> Result<(Connection, HybridIdentity)> {
    if let Some(parent) = db_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
            }
        }
    }
    // Inspect an existing file read-only before opening read-write or changing mode bits so a
    // refused database is left untouched on disk (no WAL checkpoint or chmod). The one
    // exception is a file whose rollback journal SQLite has to recover first.
    if db_path.exists() {
        if let Ok(ro) = Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) {
            if let Err(e) =
                ro.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA trusted_schema = OFF;")
            {
                tracing::warn!(error = %e, "failed to set read-only SQLite pragmas during preflight");
            }
            let refusal =
                refuse_newer_database(&ro).and_then(|()| refuse_unmigrated_1_0_database(&ro));
            if let Err(e) = refusal {
                if e.downcast_ref::<rusqlite::Error>().is_none() {
                    return Err(e); // too new, or from 1.0.x
                }
                // For example, a rollback journal left by a crash: SQLite can only recover it
                // through a read-write connection. `init_conn` repeats the check on that one.
                tracing::warn!(error = %e, "could not check the database read-only; continuing with the normal open");
            }
        }
    }
    let conn =
        Connection::open(db_path).with_context(|| format!("open sqlite {}", db_path.display()))?;
    // Restrict the file before anything is written to it: `init_conn` stores the identity keys.
    // SQLite gives new `-wal` and `-shm` files the mode of the main file.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(db_path, std::fs::Permissions::from_mode(0o600));
    }
    let res = init_conn(conn, secret_box)?;
    // Side files that already existed keep their old mode, so set all three.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for suffix in ["", "-wal", "-shm"] {
            let mut os = db_path.as_os_str().to_os_string();
            os.push(suffix);
            let p = std::path::PathBuf::from(os);
            if p.exists() {
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
    Ok(res)
}

pub fn open_memory(secret_box: &SecretBox) -> Result<(Connection, HybridIdentity)> {
    let conn = Connection::open_in_memory()?;
    init_conn(conn, secret_box)
}

fn init_conn(conn: Connection, secret_box: &SecretBox) -> Result<(Connection, HybridIdentity)> {
    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;
         PRAGMA trusted_schema = OFF;",
    )?;
    // Repeated here for a file that could not be checked read-only.
    refuse_newer_database(&conn)?;
    refuse_unmigrated_1_0_database(&conn)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;",
    )?;
    migrate(&conn)?;
    stamp_data_format(&conn)?;
    let identity = load_or_create_node_identity(&conn, secret_box)?;
    bootstrap_genesis(&conn, secret_box, &identity)?;
    bootstrap_wasm(&conn)?;
    seed_arm_briefs(&conn)?;
    let report = recover_interrupted_tasks(&conn, &identity.ed25519)?;
    if report.escrows_refunded + report.tasks_interrupted + report.model_calls_interrupted > 0 {
        tracing::warn!(
            escrows_refunded = report.escrows_refunded,
            tasks_interrupted = report.tasks_interrupted,
            model_calls_interrupted = report.model_calls_interrupted,
            "recovered work left unfinished by a previous run"
        );
    }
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
            workspace_id TEXT NOT NULL DEFAULT '',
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
    migrate_v1_1(conn)?;
    Ok(())
}

fn table_exists(conn: &Connection, table: &str) -> Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        params![table],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

fn column_exists(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    Ok(conn
        .prepare(&format!("PRAGMA table_info({table})"))?
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(std::result::Result::ok)
        .any(|c| c == column))
}

/// Stop before touching a database that a newer release wrote. This one might not understand its
/// ledger and would add entries that do not belong.
fn refuse_newer_database(conn: &Connection) -> Result<()> {
    if !table_exists(conn, "node_meta")? {
        return Ok(());
    }
    let stamped: Option<String> = conn
        .query_row(
            "SELECT value FROM node_meta WHERE key = 'data_format'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let Some(stamped) = stamped else {
        return Ok(());
    };
    match stamped.parse::<u32>() {
        Ok(format) if format <= DATA_FORMAT => Ok(()),
        _ => anyhow::bail!(
            "this database has data format '{stamped}', and this release knows formats up to {DATA_FORMAT}. \
             It was written by a newer OctopAI. Nothing was changed. Use that release, or restore a backup \
             made before the upgrade."
        ),
    }
}

/// Stop before touching a database that OctopAI 1.0.x wrote and 1.1 has never opened.
///
/// 1.1.0 changed how BFT blocks and spending mandates are signed, so 1.0.x blocks and mandates
/// fail verification for good. Such a database is recognised, before any migration runs, by
/// having no `data_format` row and a `mesh_events` table without the `workspace_id` column that
/// 1.1.0 added on first open. A database 1.1.0 created or already opened has that column and is
/// accepted (and stamped by [`stamp_data_format`]). A 1.0.x database with no blocks and no
/// mandates has nothing that would fail, so it is accepted too.
fn refuse_unmigrated_1_0_database(conn: &Connection) -> Result<()> {
    if !table_exists(conn, "node_meta")? || !table_exists(conn, "mesh_events")? {
        return Ok(()); // new, empty database
    }
    let stamped: Option<String> = conn
        .query_row(
            "SELECT value FROM node_meta WHERE key = 'data_format'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if stamped.is_some() || column_exists(conn, "mesh_events", "workspace_id")? {
        return Ok(());
    }
    let count = |table: &str| -> Result<i64> {
        if !table_exists(conn, table)? {
            return Ok(0);
        }
        Ok(conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?)
    };
    let (blocks, mandates) = (count("bft_blocks")?, count("mandates")?);
    if blocks == 0 && mandates == 0 {
        return Ok(());
    }
    anyhow::bail!(
        "this database was written by OctopAI 1.0.x and holds {blocks} BFT block(s) and {mandates} spending \
         mandate(s) signed in a format that 1.1 does not accept, so they would fail verification from now on. \
         Nothing was converted. Either keep running 1.0.x on it, or move the data directory aside and start \
         1.1 with an empty one (see the 1.1.0 upgrade note in CHANGELOG.md)."
    )
}

/// Record the data format in `node_meta` so later releases can tell which release wrote the data.
/// Never lowers it.
fn stamp_data_format(conn: &Connection) -> Result<()> {
    conn.execute(
        "INSERT INTO node_meta (key, value) VALUES ('data_format', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value
         WHERE CAST(value AS INTEGER) < CAST(excluded.value AS INTEGER)",
        params![DATA_FORMAT.to_string()],
    )?;
    Ok(())
}

fn add_column_if_missing(conn: &Connection, table: &str, column: &str, decl: &str) -> Result<()> {
    if !column_exists(conn, table, column)? {
        conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl};"))?;
    }
    Ok(())
}

/// Additive, idempotent v1.1 schema: escrow/mandate linkage, task lifecycle status, real model-call
/// accounting, dated price list, versioned arm briefs, signed answer reviews, and append-only
/// triggers on the tamper-evident tables.
fn migrate_v1_1(conn: &Connection) -> Result<()> {
    add_column_if_missing(conn, "escrows", "mandate_id", "TEXT")?;
    add_column_if_missing(conn, "escrows", "workspace_id", "TEXT")?;
    add_column_if_missing(conn, "tasks", "status", "TEXT")?;
    add_column_if_missing(conn, "arms", "default_provider_id", "TEXT")?;
    add_column_if_missing(conn, "arms", "default_model", "TEXT")?;
    add_column_if_missing(
        conn,
        "mesh_events",
        "workspace_id",
        "TEXT NOT NULL DEFAULT ''",
    )?;
    add_column_if_missing(conn, "sessions", "csrf_hash", "TEXT NOT NULL DEFAULT ''")?;
    add_column_if_missing(conn, "a2a_tasks", "message_key", "TEXT")?;
    add_column_if_missing(conn, "a2a_tasks", "message_hash", "TEXT")?;
    add_column_if_missing(conn, "a2a_tasks", "task_id", "TEXT")?;
    add_column_if_missing(conn, "tasks", "idempotency_key", "TEXT")?;
    add_column_if_missing(conn, "tasks", "request_hash", "TEXT")?;
    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_a2a_message ON a2a_tasks(workspace_id, message_key)
         WHERE message_key IS NOT NULL;
         CREATE UNIQUE INDEX IF NOT EXISTS idx_tasks_idempotency ON tasks(workspace_id, idempotency_key)
         WHERE idempotency_key IS NOT NULL;",
    )?;
    conn.execute_batch(
        "
        UPDATE tasks SET status = COALESCE(json_extract(record_json, '$.status'), 'completed')
         WHERE status IS NULL;
        CREATE INDEX IF NOT EXISTS idx_tasks_status ON tasks(status);
        CREATE INDEX IF NOT EXISTS idx_escrows_status ON escrows(status);

        CREATE TABLE IF NOT EXISTS model_calls (
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            purpose TEXT NOT NULL CHECK(purpose IN ('execute','review')),
            arm_id TEXT NOT NULL,
            provider_id TEXT,
            provider_name TEXT NOT NULL,
            provider_kind TEXT NOT NULL,
            model TEXT NOT NULL,
            reported_model TEXT,
            status TEXT NOT NULL CHECK(status IN ('started','completed','failed','interrupted')),
            input_tokens INTEGER,
            output_tokens INTEGER,
            price_id TEXT,
            cost_usd_micros INTEGER,
            error TEXT,
            latency_ms REAL,
            started_at TEXT NOT NULL,
            completed_at TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_model_calls_task ON model_calls(task_id);
        CREATE INDEX IF NOT EXISTS idx_model_calls_started ON model_calls(started_at);
        CREATE INDEX IF NOT EXISTS idx_model_calls_ws ON model_calls(workspace_id, started_at DESC);

        CREATE TABLE IF NOT EXISTS model_prices (
            id TEXT PRIMARY KEY,
            model TEXT NOT NULL,
            provider_kind TEXT,
            input_usd_micros_per_mtok INTEGER NOT NULL CHECK(input_usd_micros_per_mtok >= 0),
            output_usd_micros_per_mtok INTEGER NOT NULL CHECK(output_usd_micros_per_mtok >= 0),
            effective_from TEXT NOT NULL,
            note TEXT NOT NULL DEFAULT '',
            created_by TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_model_prices_model ON model_prices(model, effective_from DESC);

        CREATE TABLE IF NOT EXISTS arm_briefs (
            id TEXT PRIMARY KEY,
            arm_id TEXT NOT NULL REFERENCES arms(id),
            version INTEGER NOT NULL,
            purpose TEXT NOT NULL,
            refuse TEXT NOT NULL,
            good_result TEXT NOT NULL,
            brief_hash TEXT NOT NULL,
            created_by TEXT NOT NULL,
            created_at TEXT NOT NULL,
            UNIQUE(arm_id, version)
        );

        CREATE TABLE IF NOT EXISTS task_reviews (
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            reviewer_arm_id TEXT NOT NULL,
            job TEXT NOT NULL,
            verdict TEXT NOT NULL CHECK(verdict IN ('approve','reject','abstain')),
            reason TEXT NOT NULL,
            model_call_id TEXT,
            provider_kind TEXT,
            model TEXT,
            same_model_as_executor INTEGER NOT NULL,
            brief_version INTEGER,
            review_hash TEXT NOT NULL,
            signature_hex TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_task_reviews_task ON task_reviews(task_id);
        CREATE INDEX IF NOT EXISTS idx_task_reviews_arm ON task_reviews(reviewer_arm_id);
        CREATE INDEX IF NOT EXISTS idx_task_reviews_ws_arm ON task_reviews(workspace_id, reviewer_arm_id);

        -- Append-only guards. Corrections are new, opposite entries; never edits or deletes.
        CREATE TRIGGER IF NOT EXISTS ledger_entries_no_update BEFORE UPDATE ON ledger_entries
        BEGIN SELECT RAISE(ABORT, 'ledger_entries is append-only: post a reversing entry instead'); END;
        CREATE TRIGGER IF NOT EXISTS ledger_entries_no_delete BEFORE DELETE ON ledger_entries
        BEGIN SELECT RAISE(ABORT, 'ledger_entries is append-only: post a reversing entry instead'); END;
        CREATE TRIGGER IF NOT EXISTS bft_blocks_no_update BEFORE UPDATE ON bft_blocks
        BEGIN SELECT RAISE(ABORT, 'bft_blocks is append-only'); END;
        CREATE TRIGGER IF NOT EXISTS bft_blocks_no_delete BEFORE DELETE ON bft_blocks
        BEGIN SELECT RAISE(ABORT, 'bft_blocks is append-only'); END;
        CREATE TRIGGER IF NOT EXISTS model_prices_no_update BEFORE UPDATE ON model_prices
        BEGIN SELECT RAISE(ABORT, 'model_prices is append-only: add a new dated price'); END;
        CREATE TRIGGER IF NOT EXISTS model_prices_no_delete BEFORE DELETE ON model_prices
        BEGIN SELECT RAISE(ABORT, 'model_prices is append-only: add a new dated price'); END;
        CREATE TRIGGER IF NOT EXISTS arm_briefs_no_update BEFORE UPDATE ON arm_briefs
        BEGIN SELECT RAISE(ABORT, 'arm_briefs is append-only: add a new version'); END;
        CREATE TRIGGER IF NOT EXISTS arm_briefs_no_delete BEFORE DELETE ON arm_briefs
        BEGIN SELECT RAISE(ABORT, 'arm_briefs is append-only: add a new version'); END;
        CREATE TRIGGER IF NOT EXISTS task_reviews_no_update BEFORE UPDATE ON task_reviews
        BEGIN SELECT RAISE(ABORT, 'task_reviews is append-only'); END;
        CREATE TRIGGER IF NOT EXISTS task_reviews_no_delete BEFORE DELETE ON task_reviews
        BEGIN SELECT RAISE(ABORT, 'task_reviews is append-only'); END;
        CREATE TRIGGER IF NOT EXISTS model_calls_final BEFORE UPDATE ON model_calls
        WHEN OLD.status <> 'started'
        BEGIN SELECT RAISE(ABORT, 'model_calls rows are final once completed, failed, or interrupted'); END;
        CREATE TRIGGER IF NOT EXISTS model_calls_no_delete BEFORE DELETE ON model_calls
        BEGIN SELECT RAISE(ABORT, 'model_calls is append-only'); END;
        CREATE TRIGGER IF NOT EXISTS audit_log_no_update BEFORE UPDATE ON audit_log
        BEGIN SELECT RAISE(ABORT, 'audit_log is append-only'); END;
        CREATE TRIGGER IF NOT EXISTS audit_log_no_delete BEFORE DELETE ON audit_log
        BEGIN SELECT RAISE(ABORT, 'audit_log is append-only'); END;
        ",
    )?;
    add_column_if_missing(conn, "model_calls", "reserved_usd_micros", "INTEGER")?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS x402_challenges (
            nonce_hash TEXT PRIMARY KEY,
            product_id TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            price_ukex INTEGER NOT NULL CHECK(price_ukex > 0),
            expires_at_unix INTEGER NOT NULL,
            used_at_unix INTEGER,
            created_at_unix INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_x402_challenges_expires ON x402_challenges(expires_at_unix);
        CREATE INDEX IF NOT EXISTS idx_x402_challenges_user ON x402_challenges(user_id, created_at_unix ASC);
        CREATE INDEX IF NOT EXISTS idx_x402_challenges_used ON x402_challenges(used_at_unix) WHERE used_at_unix IS NOT NULL;
        CREATE TRIGGER IF NOT EXISTS x402_challenges_no_unuse BEFORE UPDATE ON x402_challenges
        WHEN OLD.used_at_unix IS NOT NULL
        BEGIN SELECT RAISE(ABORT, 'x402_challenges rows cannot be modified once consumed'); END;",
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

    // Generate ML-DSA-65 on an 8 MiB stack thread so unoptimized Windows debug builds do not
    // overflow the default 1 MiB main thread stack on first startup.
    let id = std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(HybridIdentity::generate)
        .context("cannot start node identity keygen thread")?
        .join()
        .map_err(|_| anyhow::anyhow!("node identity keygen thread panicked"))?
        .map_err(|e| anyhow::anyhow!("{e}"))?;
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
            "INSERT INTO wasm_modules (id, workspace_id, name, description, builtin, size_bytes, blake3, exports_json, wasm_bytes, created_at)
             VALUES (?1, 'global', ?2, ?3, 1, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                 workspace_id = 'global',
                 name = excluded.name,
                 description = excluded.description,
                 size_bytes = excluded.size_bytes,
                 blake3 = excluded.blake3,
                 exports_json = excluded.exports_json,
                 wasm_bytes = excluded.wasm_bytes
             WHERE wasm_modules.builtin = 1 AND wasm_modules.blake3 != excluded.blake3",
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
        ref_id,
        mandate_id,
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

pub fn list_escrows_for_workspace(
    conn: &Connection,
    workspace_id: &str,
    limit: usize,
) -> Result<Vec<Escrow>> {
    let mut stmt = conn.prepare(
        "SELECT id, task_id, payer_account, payee_account, amount_ukex, status, created_at, resolved_at
         FROM escrows WHERE workspace_id = ?1 ORDER BY created_at DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![workspace_id, limit as i64], |r| {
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
    let mut status: String = r.get(8)?;
    let expires_at: String = r.get(9)?;
    if status == "active"
        && chrono::DateTime::parse_from_rfc3339(&expires_at).is_ok_and(|dt| dt <= Utc::now())
    {
        status = "expired".to_string();
    }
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
        status,
        expires_at,
        signature_hex: r.get(10)?,
        created_at: r.get(11)?,
    })
}

pub fn list_bft_blocks(conn: &Connection, limit_desc: Option<usize>) -> Result<Vec<BftBlock>> {
    let sql = if limit_desc.is_some() {
        "SELECT height, block_json FROM bft_blocks ORDER BY height DESC LIMIT ?1"
    } else {
        "SELECT height, block_json FROM bft_blocks ORDER BY height ASC"
    };
    let mut stmt = conn.prepare(sql)?;
    let map = |r: &rusqlite::Row<'_>| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?));
    let raw: Vec<(i64, String)> = if let Some(lim) = limit_desc {
        stmt.query_map(params![lim as i64], map)?
            .collect::<rusqlite::Result<Vec<_>>>()?
    } else {
        stmt.query_map([], map)?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    // A block that cannot be parsed is an error, never a silently shorter chain.
    raw.into_iter()
        .map(|(height, s)| {
            serde_json::from_str(&s).map_err(|e| {
                anyhow::Error::new(UnreadableRow {
                    table: "bft_blocks",
                    key: format!("at height {height}"),
                    reason: e.to_string(),
                })
            })
        })
        .collect()
}

pub fn list_slashes(conn: &Connection, limit: usize) -> Result<Vec<SlashEvent>> {
    let mut stmt =
        conn.prepare("SELECT id, slash_json FROM bft_slashes ORDER BY created_at DESC LIMIT ?1")?;
    let raw: Vec<(String, String)> = stmt
        .query_map(params![limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    raw.into_iter()
        .map(|(id, s)| {
            serde_json::from_str(&s).map_err(|e| {
                anyhow::Error::new(UnreadableRow {
                    table: "bft_slashes",
                    key: id,
                    reason: e.to_string(),
                })
            })
        })
        .collect()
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
    if let Err(e) = conn.execute(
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
    ) {
        // The audited action has already happened; make the missing record loud in the node log.
        tracing::error!(
            actor, action, target, outcome, error = %e,
            "audit log entry could not be written"
        );
    }
}

// ---------------------------------------------------------------------------
// Escrow resolution, mandate reservation, and crash recovery
// ---------------------------------------------------------------------------

/// How a pending escrow hold is resolved.
pub enum EscrowOutcome<'a> {
    /// Pay the held amount to `payee`.
    Release { payee: &'a str, memo: &'a str },
    /// Return the held amount to the payer and give the reservation back to its mandate.
    Void { memo: &'a str },
}

/// Reserve `amount_ukex` against a mandate inside an open transaction. Uses overflow-free
/// subtraction (`max_total_ukex - spent_ukex >= ?1`) and checks per-transaction bounds so the
/// limit holds even if a caller skipped `check_mandate`.
pub fn reserve_mandate_in_tx(
    tx: &Connection,
    mandate_id: &str,
    workspace_id: &str,
    amount_ukex: i64,
) -> Result<bool> {
    if amount_ukex <= 0 {
        return Ok(false);
    }
    let changed = tx.execute(
        "UPDATE mandates SET spent_ukex = spent_ukex + ?1
         WHERE id = ?2 AND workspace_id = ?3 AND status = 'active'
           AND ?1 > 0 AND ?1 <= max_per_tx_ukex
           AND max_total_ukex - spent_ukex >= ?1",
        params![amount_ukex, mandate_id, workspace_id],
    )?;
    Ok(changed == 1)
}

/// Move an arm's trust score by `delta`, keeping it between the configured bounds.
pub fn adjust_arm_trust_in_tx(
    tx: &Connection,
    arm_id: &str,
    delta: f64,
    trust: &crate::config::TrustConfig,
) -> rusqlite::Result<usize> {
    tx.execute(
        "UPDATE arms SET trust_score = MAX(?1, MIN(?2, trust_score + ?3)) WHERE id = ?4",
        params![trust.min, trust.max, delta, arm_id],
    )
}

/// Clamp any existing arm trust scores that fall outside `[trust.min, trust.max]` (for example
/// after seeding with a lowered `trust.max` or changing bounds in configuration).
pub fn clamp_arm_trust_scores(
    conn: &Connection,
    trust: &crate::config::TrustConfig,
) -> rusqlite::Result<usize> {
    if !trust.min.is_finite() || !trust.max.is_finite() || trust.min >= trust.max {
        return Ok(0);
    }
    let changed = conn.execute(
        "UPDATE arms SET trust_score = MAX(?1, MIN(?2, trust_score))
         WHERE trust_score < ?1 OR trust_score > ?2",
        params![trust.min, trust.max],
    )?;
    if changed > 0 {
        tracing::warn!(
            arms = changed,
            min = trust.min,
            max = trust.max,
            "stored arm trust scores were outside the configured bounds and have been changed to fit; the old values are not kept"
        );
    }
    Ok(changed)
}

/// Whether one more refunded rejection by this user may lower this arm's trust.
///
/// In any 24 hours, up to `trust.free_rejections_per_day` plus one for each task the user completed
/// (and so paid for) on the arm may count. Only rejections that did count use up the allowance;
/// they carry `trust_allowance_used` in their task record. Tasks started with an API key belong to
/// the key's owner, so extra keys do not raise the limit.
pub fn refunded_rejection_counts_in_tx(
    tx: &Connection,
    workspace_id: &str,
    user_id: &str,
    arm_id: &str,
    trust: &crate::config::TrustConfig,
) -> rusqlite::Result<bool> {
    let since = (Utc::now() - chrono::Duration::hours(24)).to_rfc3339();
    let (completed, used): (i64, i64) = tx.query_row(
        "SELECT COALESCE(SUM(status = 'completed'), 0),
                COALESCE(SUM(COALESCE(json_extract(record_json, '$.trust_allowance_used'), 0)), 0)
         FROM tasks
         WHERE workspace_id = ?1 AND user_id = ?2 AND created_at >= ?3
           AND status IN ('completed', 'rejected')
           AND json_extract(record_json, '$.selected_arm_id') = ?4",
        params![workspace_id, user_id, since, arm_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(used < i64::from(trust.free_rejections_per_day).saturating_add(completed))
}

/// Close any model calls for `task_id` that are still `started` (used when aborting a task after
/// an unexpected post-reservation failure).
pub fn close_started_model_calls_in_tx(
    tx: &Connection,
    task_id: &str,
    error: &str,
) -> Result<usize> {
    Ok(tx.execute(
        "UPDATE model_calls SET status = 'failed', error = ?1, completed_at = ?2
         WHERE task_id = ?3 AND status = 'started'",
        params![error, Utc::now().to_rfc3339(), task_id],
    )?)
}

/// Resolve a `pending` escrow exactly once, inside an open transaction. Errors if the escrow is
/// missing or already resolved, so a hold can never be paid out or refunded twice.
pub fn resolve_escrow_in_tx(
    tx: &Connection,
    signer: &Ed25519Identity,
    escrow_id: &str,
    outcome: EscrowOutcome<'_>,
) -> Result<LedgerEntry> {
    let (task_id, payer, amount, status, mandate_id): (String, String, i64, String, Option<String>) =
        tx.query_row(
            "SELECT task_id, payer_account, amount_ukex, status, mandate_id FROM escrows WHERE id = ?1",
            params![escrow_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .with_context(|| format!("escrow {escrow_id} not found"))?;
    if status != "pending" {
        anyhow::bail!("escrow {escrow_id} is already {status}");
    }
    let now = Utc::now().to_rfc3339();
    let (entry, new_status) = match outcome {
        EscrowOutcome::Release { payee, memo } => (
            post_ledger_entry_in_tx(
                tx,
                signer,
                ACCT_ESCROW,
                payee,
                amount,
                "escrow_release",
                memo,
                Some(&task_id),
                mandate_id.as_deref(),
            )?,
            "committed",
        ),
        EscrowOutcome::Void { memo } => {
            let e = post_ledger_entry_in_tx(
                tx,
                signer,
                ACCT_ESCROW,
                &payer,
                amount,
                "escrow_void",
                memo,
                Some(&task_id),
                mandate_id.as_deref(),
            )?;
            if let Some(mid) = mandate_id.as_deref() {
                tx.execute(
                    "UPDATE mandates SET spent_ukex = MAX(0, spent_ukex - ?1) WHERE id = ?2",
                    params![amount, mid],
                )?;
            }
            (e, "voided")
        }
    };
    let changed = tx.execute(
        "UPDATE escrows SET status = ?1, resolved_at = ?2 WHERE id = ?3 AND status = 'pending'",
        params![new_status, now, escrow_id],
    )?;
    if changed != 1 {
        anyhow::bail!("escrow {escrow_id} changed state during resolution");
    }
    Ok(entry)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RecoveryReport {
    pub escrows_refunded: usize,
    pub tasks_interrupted: usize,
    pub model_calls_interrupted: usize,
}

/// Run at node start, before any request is served: refund every escrow hold still `pending`,
/// mark `running` tasks as `interrupted`, and close out model calls that never finished.
pub fn recover_interrupted_tasks(
    conn: &Connection,
    signer: &Ed25519Identity,
) -> Result<RecoveryReport> {
    let tx = conn.unchecked_transaction()?;
    let now = Utc::now().to_rfc3339();
    let pending: Vec<(String, String)> = tx
        .prepare(
            "SELECT id, task_id FROM escrows WHERE status = 'pending' ORDER BY created_at ASC",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut report = RecoveryReport::default();
    for (escrow_id, task_id) in &pending {
        let memo = format!("Escrow refunded: task {task_id} was interrupted before settlement");
        resolve_escrow_in_tx(&tx, signer, escrow_id, EscrowOutcome::Void { memo: &memo })?;
        report.escrows_refunded += 1;
    }
    let running: Vec<(String, String)> = tx
        .prepare("SELECT id, record_json FROM tasks WHERE status = 'running'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (task_id, rec) in &running {
        let mut v: Value = serde_json::from_str(rec).unwrap_or_else(|_| json!({ "id": task_id }));
        v["status"] = json!("interrupted");
        v["cost_ukex"] = json!(0);
        v["error"] =
            json!("The node stopped before this task finished. Any held fee was refunded.");
        v["interrupted_at"] = json!(now);
        tx.execute(
            "UPDATE tasks SET status = 'interrupted', record_json = ?1 WHERE id = ?2",
            params![v.to_string(), task_id],
        )?;
        report.tasks_interrupted += 1;
    }
    report.model_calls_interrupted = tx.execute(
        "UPDATE model_calls SET status = 'interrupted', completed_at = ?1,
                error = 'node stopped before the call completed; usage and cost unknown'
         WHERE status = 'started'",
        params![now],
    )?;
    tx.execute(
        "UPDATE a2a_tasks SET status = 'failed',
                task_json = json_set(task_json, '$.status.state', 'failed', '$.status.timestamp', ?1)
         WHERE status = 'working'",
        params![now],
    )?;
    tx.commit()?;
    Ok(report)
}

// ---------------------------------------------------------------------------
// Real model-call accounting and dated price list
// ---------------------------------------------------------------------------

/// A dated per-model price, in integer micro-USD per million tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelPrice {
    pub id: String,
    pub model: String,
    pub provider_kind: Option<String>,
    pub input_usd_micros_per_mtok: i64,
    pub output_usd_micros_per_mtok: i64,
    pub effective_from: String,
    pub note: String,
    pub created_by: String,
    pub created_at: String,
}

fn map_price(r: &rusqlite::Row<'_>) -> rusqlite::Result<ModelPrice> {
    Ok(ModelPrice {
        id: r.get(0)?,
        model: r.get(1)?,
        provider_kind: r.get(2)?,
        input_usd_micros_per_mtok: r.get(3)?,
        output_usd_micros_per_mtok: r.get(4)?,
        effective_from: r.get(5)?,
        note: r.get(6)?,
        created_by: r.get(7)?,
        created_at: r.get(8)?,
    })
}

const PRICE_COLS: &str = "id, model, provider_kind, input_usd_micros_per_mtok, output_usd_micros_per_mtok, effective_from, note, created_by, created_at";

#[allow(clippy::too_many_arguments)]
pub fn insert_model_price(
    conn: &Connection,
    model: &str,
    provider_kind: Option<&str>,
    input_usd_micros_per_mtok: i64,
    output_usd_micros_per_mtok: i64,
    effective_from: &str,
    note: &str,
    created_by: &str,
) -> Result<ModelPrice> {
    let id = format!("prc_{}", Uuid::new_v4().simple());
    let now = Utc::now().to_rfc3339();
    conn.execute(
        &format!(
            "INSERT INTO model_prices ({PRICE_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"
        ),
        params![
            id,
            model,
            provider_kind,
            input_usd_micros_per_mtok,
            output_usd_micros_per_mtok,
            effective_from,
            note,
            created_by,
            now
        ],
    )?;
    Ok(conn.query_row(
        &format!("SELECT {PRICE_COLS} FROM model_prices WHERE id = ?1"),
        params![id],
        map_price,
    )?)
}

pub fn list_model_prices(conn: &Connection) -> Result<Vec<ModelPrice>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {PRICE_COLS} FROM model_prices ORDER BY model ASC, effective_from DESC"
    ))?;
    let rows = stmt.query_map([], map_price)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// The price in force for `model` at instant `at` (RFC 3339, UTC). A kind-specific price wins
/// over a kind-agnostic one; later `effective_from` wins within each group.
pub fn price_at(
    conn: &Connection,
    provider_kind: &str,
    model: &str,
    at: &str,
) -> Result<Option<ModelPrice>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {PRICE_COLS} FROM model_prices
                 WHERE model = ?1 AND (provider_kind IS NULL OR provider_kind = ?2) AND effective_from <= ?3
                 ORDER BY (provider_kind IS NULL) ASC, effective_from DESC, created_at DESC, rowid DESC LIMIT 1"
            ),
            params![model, provider_kind, at],
            map_price,
        )
        .optional()?)
}

/// Exact integer cost in micro-USD, rounded half-up. `None` if either token count is unknown or negative.
pub fn compute_cost_usd_micros(
    price: &ModelPrice,
    input: Option<i64>,
    output: Option<i64>,
) -> Option<i64> {
    let (i, o) = (input?, output?);
    if i < 0 || o < 0 {
        return None;
    }
    let num = i as i128 * price.input_usd_micros_per_mtok as i128
        + o as i128 * price.output_usd_micros_per_mtok as i128;
    i64::try_from((num + 500_000) / 1_000_000).ok()
}

/// Identity of a model call target (provider row or arm default).
#[derive(Debug, Clone)]
pub struct CallTarget {
    pub provider_id: Option<String>,
    pub provider_name: String,
    pub provider_kind: String,
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
}

/// Check the node's daily spend limit before a model call and return the amount to reserve for it.
///
/// The inner `Err` is a refusal with a reason for the caller. Must run under the same database
/// lock as [`insert_model_call_started`], which stores the reservation. A call counts at its real
/// cost once that is known, and at its reservation until then or if it never becomes known.
/// `input_bytes` bounds the input tokens, since a token is at least one byte.
pub fn reserve_spend(
    conn: &Connection,
    limit_usd_micros: i64,
    target: &CallTarget,
    input_bytes: usize,
    max_output_tokens: u32,
) -> Result<std::result::Result<i64, String>> {
    if limit_usd_micros <= 0 {
        return Ok(Ok(0));
    }
    let now = Utc::now();
    let Some(price) = price_at(
        conn,
        &target.provider_kind,
        &target.model,
        &now.to_rfc3339(),
    )?
    else {
        return Ok(Err(format!(
            "A daily spend limit is set, but model '{}' has no price. Add its price first (0 for a free model).",
            target.model
        )));
    };
    let reserve = compute_cost_usd_micros(
        &price,
        Some(i64::try_from(input_bytes).unwrap_or(i64::MAX)),
        Some(i64::from(max_output_tokens)),
    )
    .unwrap_or(i64::MAX);
    let since = (now - chrono::Duration::hours(24)).to_rfc3339();
    let spent: i64 = conn.query_row(
        "SELECT COALESCE(SUM(COALESCE(cost_usd_micros, reserved_usd_micros, 0)), 0)
         FROM model_calls WHERE started_at >= ?1",
        params![since],
        |r| r.get(0),
    )?;
    if spent.saturating_add(reserve) > limit_usd_micros {
        return Ok(Err(
            "The node's daily spend limit for model calls would be exceeded. Try again later or ask an admin to raise it."
                .into(),
        ));
    }
    Ok(Ok(reserve))
}

/// Write the `started` record before an external call, so even a call that never returns leaves
/// a trace (it may still have cost money).
pub fn insert_model_call_started(
    conn: &Connection,
    task_id: &str,
    workspace_id: &str,
    purpose: &str,
    arm_id: &str,
    target: &CallTarget,
    reserved_usd_micros: i64,
) -> Result<(String, String)> {
    let id = format!("mc_{}", Uuid::new_v4().simple());
    let started_at = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO model_calls (id, task_id, workspace_id, purpose, arm_id, provider_id, provider_name,
                                  provider_kind, model, status, started_at, reserved_usd_micros)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'started', ?10, ?11)",
        params![
            id,
            task_id,
            workspace_id,
            purpose,
            arm_id,
            target.provider_id,
            target.provider_name,
            target.provider_kind,
            target.model,
            started_at,
            reserved_usd_micros
        ],
    )?;
    Ok((id, started_at))
}

/// Usage and cost recorded for one completed or failed call.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CallCost {
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub cost_usd_micros: Option<i64>,
    pub price_id: Option<String>,
}

/// Close out a `started` call. Cost uses the price in force when the call *started*, and is
/// stored on the row, so later price changes never rewrite history.
#[allow(clippy::too_many_arguments)]
pub fn complete_model_call(
    conn: &Connection,
    call_id: &str,
    ok: bool,
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    reported_model: Option<&str>,
    error: Option<&str>,
    latency_ms: f64,
) -> Result<CallCost> {
    let (kind, model, started_at): (String, String, String) = conn.query_row(
        "SELECT provider_kind, model, started_at FROM model_calls WHERE id = ?1",
        params![call_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let price = price_at(conn, &kind, &model, &started_at)?;
    let cost = price
        .as_ref()
        .and_then(|p| compute_cost_usd_micros(p, input_tokens, output_tokens));
    let changed = conn.execute(
        "UPDATE model_calls SET status = ?1, input_tokens = ?2, output_tokens = ?3, reported_model = ?4,
                price_id = ?5, cost_usd_micros = ?6, error = ?7, latency_ms = ?8, completed_at = ?9
         WHERE id = ?10 AND status = 'started'",
        params![
            if ok { "completed" } else { "failed" },
            input_tokens,
            output_tokens,
            reported_model,
            price.as_ref().filter(|_| cost.is_some()).map(|p| p.id.clone()),
            cost,
            error,
            latency_ms,
            Utc::now().to_rfc3339(),
            call_id
        ],
    )?;
    if changed != 1 {
        anyhow::bail!("model call {call_id} was already closed");
    }
    Ok(CallCost {
        input_tokens,
        output_tokens,
        cost_usd_micros: cost,
        price_id: price.filter(|_| cost.is_some()).map(|p| p.id),
    })
}

pub fn list_model_calls(
    conn: &Connection,
    workspace_id: &str,
    task_id: Option<&str>,
    limit: i64,
) -> Result<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT id, task_id, purpose, arm_id, provider_id, provider_name, provider_kind, model, reported_model,
                status, input_tokens, output_tokens, price_id, cost_usd_micros, error, latency_ms, started_at, completed_at
         FROM model_calls
         WHERE workspace_id = ?1 AND (?2 IS NULL OR task_id = ?2)
         ORDER BY started_at DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![workspace_id, task_id, limit], |r| {
        Ok(json!({
            "id": r.get::<_, String>(0)?,
            "task_id": r.get::<_, String>(1)?,
            "purpose": r.get::<_, String>(2)?,
            "arm_id": r.get::<_, String>(3)?,
            "provider_id": r.get::<_, Option<String>>(4)?,
            "provider_name": r.get::<_, String>(5)?,
            "provider_kind": r.get::<_, String>(6)?,
            "model": r.get::<_, String>(7)?,
            "reported_model": r.get::<_, Option<String>>(8)?,
            "status": r.get::<_, String>(9)?,
            "input_tokens": r.get::<_, Option<i64>>(10)?,
            "output_tokens": r.get::<_, Option<i64>>(11)?,
            "price_id": r.get::<_, Option<String>>(12)?,
            "cost_usd_micros": r.get::<_, Option<i64>>(13)?,
            "error": r.get::<_, Option<String>>(14)?,
            "latency_ms": r.get::<_, Option<f64>>(15)?,
            "started_at": r.get::<_, String>(16)?,
            "completed_at": r.get::<_, Option<String>>(17)?,
        }))
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Look up a provider row and decrypt its API key.
pub fn load_call_target(
    conn: &Connection,
    sb: &SecretBox,
    provider_id: &str,
) -> Result<Option<CallTarget>> {
    let row: Option<(String, String, String, String, Option<String>)> = conn
        .query_row(
            "SELECT name, kind, base_url, model, sealed_api_key FROM providers WHERE id = ?1",
            params![provider_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    Ok(row.map(|(name, kind, base_url, model, sealed)| CallTarget {
        provider_id: Some(provider_id.to_string()),
        provider_name: name,
        provider_kind: kind,
        base_url,
        model,
        api_key: sealed.and_then(|s| {
            sb.open(&s, format!("provider:{provider_id}").as_bytes())
                .ok()
                .and_then(|b| String::from_utf8(b.to_vec()).ok())
        }),
    }))
}

// ---------------------------------------------------------------------------
// Versioned arm briefs and per-arm default model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ArmBrief {
    pub id: String,
    pub arm_id: String,
    pub version: i64,
    pub purpose: String,
    pub refuse: String,
    pub good_result: String,
    pub brief_hash: String,
    pub created_by: String,
    pub created_at: String,
}

fn map_brief(r: &rusqlite::Row<'_>) -> rusqlite::Result<ArmBrief> {
    Ok(ArmBrief {
        id: r.get(0)?,
        arm_id: r.get(1)?,
        version: r.get(2)?,
        purpose: r.get(3)?,
        refuse: r.get(4)?,
        good_result: r.get(5)?,
        brief_hash: r.get(6)?,
        created_by: r.get(7)?,
        created_at: r.get(8)?,
    })
}

const BRIEF_COLS: &str =
    "id, arm_id, version, purpose, refuse, good_result, brief_hash, created_by, created_at";

pub fn current_arm_brief(conn: &Connection, arm_id: &str) -> Result<Option<ArmBrief>> {
    Ok(conn
        .query_row(
            &format!("SELECT {BRIEF_COLS} FROM arm_briefs WHERE arm_id = ?1 ORDER BY version DESC LIMIT 1"),
            params![arm_id],
            map_brief,
        )
        .optional()?)
}

pub fn list_arm_briefs(conn: &Connection, arm_id: &str) -> Result<Vec<ArmBrief>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {BRIEF_COLS} FROM arm_briefs WHERE arm_id = ?1 ORDER BY version DESC"
    ))?;
    let rows = stmt.query_map(params![arm_id], map_brief)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Append a new brief version (versions are never edited).
pub fn insert_arm_brief(
    conn: &Connection,
    arm_id: &str,
    purpose: &str,
    refuse: &str,
    good_result: &str,
    created_by: &str,
) -> Result<ArmBrief> {
    let next: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) + 1 FROM arm_briefs WHERE arm_id = ?1",
        params![arm_id],
        |r| r.get(0),
    )?;
    let hash = blake3_domain_hex(
        "octopai.arm.brief.v1",
        &[
            arm_id.as_bytes(),
            next.to_string().as_bytes(),
            purpose.as_bytes(),
            refuse.as_bytes(),
            good_result.as_bytes(),
        ],
    );
    let id = format!("brf_{}", Uuid::new_v4().simple());
    conn.execute(
        &format!(
            "INSERT INTO arm_briefs ({BRIEF_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"
        ),
        params![
            id,
            arm_id,
            next,
            purpose,
            refuse,
            good_result,
            hash,
            created_by,
            Utc::now().to_rfc3339()
        ],
    )?;
    Ok(conn.query_row(
        &format!("SELECT {BRIEF_COLS} FROM arm_briefs WHERE id = ?1"),
        params![id],
        map_brief,
    )?)
}

/// Default v1 brief text for an arm: hand-written for the eight canonical arms, generated from the
/// specialty for operator-created arms.
pub fn default_brief_text(arm_id: &str, specialty: &str) -> (String, String, String) {
    let (p, r, g) = match arm_id {
        "arm-coral" => (
            "Reason through problems step by step, plan multi-step work, summarize, and analyze trade-offs.",
            "Refuse to invent facts, citations, or numbers. Flag questions that need data you do not have instead of guessing.",
            "A direct answer first, then the key reasoning in a few short points, with assumptions and uncertainty stated plainly.",
        ),
        "arm-nori" => (
            "Answer from the reference material supplied with the task: recall, retrieve, and connect stored notes.",
            "Refuse to present guesses as recalled facts. If the reference material does not contain the answer, say so.",
            "An answer that names which reference items it relied on and clearly separates recalled facts from inference.",
        ),
        "arm-vega" => (
            "Classify requests, describe signal paths and network topology, and interpret telemetry.",
            "Refuse to fabricate measurements, latencies, or topology details that were not provided.",
            "A clear classification or topology description with the evidence it rests on and any gaps called out.",
        ),
        "arm-kuro" => (
            "Verify claims, audit outputs against policy, and check consistency and trustworthiness.",
            "Refuse to approve anything you could not actually check. Do not soften findings to be agreeable.",
            "A verdict with specific reasons: what was checked, what failed, and what could not be verified.",
        ),
        "arm-saffron" => (
            "Explain pricing, settlement, ledger entries, and spending mandates with exact arithmetic.",
            "Refuse to give investment, tax, or legal advice, and refuse to round or estimate where exact figures are required.",
            "Exact integer amounts with units, the calculation shown, and any assumptions listed.",
        ),
        "arm-pearl" => (
            "Compress, restructure, and convert data and text (TOON, Graphlink, deltas) without losing meaning.",
            "Refuse to drop information silently. Flag anything that cannot be represented losslessly.",
            "A compact result that preserves every fact in the input, with a note on what was transformed.",
        ),
        "arm-tide" => (
            "Bridge to tools and other agents (MCP, A2A): describe which tool or agent fits a job and how to call it.",
            "Refuse to claim a tool was called or returned a result when it was not. Never fabricate tool output.",
            "A concrete, correct description of the tool or agent call and its expected inputs and outputs.",
        ),
        "arm-ember" => (
            "Describe and reason about sandboxed compute and data transformations.",
            "Refuse to claim code was executed or to report results you did not compute.",
            "A precise description of the transformation and its expected output, with edge cases noted.",
        ),
        _ => ("", "", ""),
    };
    if !p.is_empty() {
        return (p.into(), r.into(), g.into());
    }
    let spec = if specialty.trim().is_empty() {
        "general tasks"
    } else {
        specialty.trim()
    };
    (
        format!("Handle tasks in this arm's specialty: {spec}."),
        "Refuse to invent facts, numbers, or tool results. Say when a request is outside this specialty.".into(),
        "A concise, accurate answer with assumptions and uncertainty stated plainly.".into(),
    )
}

/// Give every arm without a brief a v1 brief (runs at start; idempotent).
pub fn seed_arm_briefs(conn: &Connection) -> Result<()> {
    let missing: Vec<(String, String)> = conn
        .prepare(
            "SELECT a.id, a.specialty FROM arms a
             WHERE NOT EXISTS (SELECT 1 FROM arm_briefs b WHERE b.arm_id = a.id)",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (arm_id, specialty) in missing {
        let (p, r, g) = default_brief_text(&arm_id, &specialty);
        insert_arm_brief(conn, &arm_id, &p, &r, &g, "system")?;
    }
    Ok(())
}

/// Per-arm default provider and model override.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ArmModelConfig {
    pub default_provider_id: Option<String>,
    pub default_model: Option<String>,
}

pub fn arm_model_config(conn: &Connection, arm_id: &str) -> Result<ArmModelConfig> {
    Ok(conn
        .query_row(
            "SELECT default_provider_id, default_model FROM arms WHERE id = ?1",
            params![arm_id],
            |r| {
                Ok(ArmModelConfig {
                    default_provider_id: r.get(0)?,
                    default_model: r.get(1)?,
                })
            },
        )
        .optional()?
        .unwrap_or_default())
}

/// Stored metadata for an issued HTTP 402 (`x402`) purchase challenge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct X402ChallengeRecord {
    pub product_id: String,
    pub workspace_id: String,
    pub user_id: String,
    pub price_ukex: i64,
    pub expires_at_unix: i64,
    pub used_at_unix: Option<i64>,
}

/// Persist an issued x402 purchase challenge, pruning expired rows and bounding per-user and
/// global storage atomically. Returns `Ok(false)` when the global open-challenge table is full.
#[allow(clippy::too_many_arguments)]
pub fn store_x402_challenge(
    conn: &mut Connection,
    nonce_hash: &str,
    product_id: &str,
    workspace_id: &str,
    user_id: &str,
    price_ukex: i64,
    now_unix: i64,
    expires_at_unix: i64,
) -> Result<bool> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute(
        "DELETE FROM x402_challenges WHERE expires_at_unix <= ?1",
        params![now_unix],
    )?;
    tx.execute(
        "DELETE FROM x402_challenges
         WHERE nonce_hash IN (
             SELECT nonce_hash FROM x402_challenges
             WHERE user_id = ?1 AND used_at_unix IS NOT NULL
             ORDER BY used_at_unix DESC, rowid DESC
             LIMIT -1 OFFSET ?2
         )",
        params![user_id, MAX_USED_X402_CHALLENGES_PER_USER],
    )?;
    let keep_existing = (MAX_OPEN_X402_CHALLENGES_PER_USER - 1).max(0);
    tx.execute(
        "DELETE FROM x402_challenges
         WHERE nonce_hash IN (
             SELECT nonce_hash FROM x402_challenges
             WHERE user_id = ?1 AND used_at_unix IS NULL
             ORDER BY created_at_unix DESC, rowid DESC
             LIMIT -1 OFFSET ?2
         )",
        params![user_id, keep_existing],
    )?;

    let total: i64 = tx.query_row("SELECT COUNT(*) FROM x402_challenges", [], |r| r.get(0))?;
    if total >= MAX_X402_CHALLENGES_TOTAL {
        let excess = total - MAX_X402_CHALLENGES_TOTAL + 1;
        tx.execute(
            "DELETE FROM x402_challenges
             WHERE nonce_hash IN (
                 SELECT nonce_hash FROM x402_challenges
                 WHERE used_at_unix IS NOT NULL
                 ORDER BY used_at_unix ASC, rowid ASC
                 LIMIT ?1
             )",
            params![excess],
        )?;
        let total_after: i64 =
            tx.query_row("SELECT COUNT(*) FROM x402_challenges", [], |r| r.get(0))?;
        if total_after >= MAX_X402_CHALLENGES_TOTAL {
            tx.commit()?;
            return Ok(false);
        }
    }

    tx.execute(
        "INSERT INTO x402_challenges
         (nonce_hash, product_id, workspace_id, user_id, price_ukex, expires_at_unix, used_at_unix, created_at_unix)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7)",
        params![
            nonce_hash,
            product_id,
            workspace_id,
            user_id,
            price_ukex,
            expires_at_unix,
            now_unix,
        ],
    )?;
    tx.commit()?;
    Ok(true)
}

/// Look up an issued x402 purchase challenge by its BLAKE3 nonce digest inside an active transaction.
pub fn get_x402_challenge_in_tx(
    tx: &rusqlite::Transaction<'_>,
    nonce_hash: &str,
) -> Result<Option<X402ChallengeRecord>> {
    Ok(tx
        .query_row(
            "SELECT product_id, workspace_id, user_id, price_ukex, expires_at_unix, used_at_unix
             FROM x402_challenges WHERE nonce_hash = ?1",
            params![nonce_hash],
            |r| {
                Ok(X402ChallengeRecord {
                    product_id: r.get(0)?,
                    workspace_id: r.get(1)?,
                    user_id: r.get(2)?,
                    price_ukex: r.get(3)?,
                    expires_at_unix: r.get(4)?,
                    used_at_unix: r.get(5)?,
                })
            },
        )
        .optional()?)
}

/// Atomically mark an x402 challenge nonce as consumed inside the purchase transaction.
pub fn consume_x402_challenge_in_tx(
    tx: &rusqlite::Transaction<'_>,
    nonce_hash: &str,
    product_id: &str,
    workspace_id: &str,
    user_id: &str,
    now_unix: i64,
) -> Result<bool> {
    let n = tx.execute(
        "UPDATE x402_challenges
         SET used_at_unix = ?1
         WHERE nonce_hash = ?2
           AND product_id = ?3
           AND workspace_id = ?4
           AND user_id = ?5
           AND used_at_unix IS NULL
           AND expires_at_unix > ?1",
        params![now_unix, nonce_hash, product_id, workspace_id, user_id],
    )?;
    Ok(n == 1)
}
