//! Shared application state, authentication/RBAC/CSRF, rate limiting, and security middleware.

use crate::config::AppConfig;
use crate::db;
use crate::error::{ApiError, ApiResult};
use axum::body::Body;
use axum::extract::{ConnectInfo, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use octopai_bft::{compute_quorum, run_consensus_round, BftOutcome, FaultMode, GENESIS_HASH};
use octopai_crypto::{blake3_hex, ct_eq, HybridIdentity, SecretBox, PQ_ALGORITHM_LABEL};
use octopai_fabric::{
    compute_latency_stats, A2A_PROTOCOL_VERSION, MCP_PROTOCOL_VERSION, OCTOPAI_AUTHOR,
    OCTOPAI_VERSION,
};
use octopai_ledger::{verify_ledger, LEDGER_GENESIS_HASH};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, Semaphore};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Viewer = 1,
    Agent = 2,
    Operator = 3,
    Admin = 4,
}

impl Role {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "viewer" => Some(Self::Viewer),
            "agent" => Some(Self::Agent),
            "operator" => Some(Self::Operator),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Agent => "agent",
            Self::Operator => "operator",
            Self::Admin => "admin",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthUser {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub role: Role,
    pub workspace_id: String,
    pub wallet_id: String,
    pub created_at: String,
    #[serde(skip)]
    pub via_bearer: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshEvent {
    pub seq: i64,
    pub id: String,
    #[serde(default)]
    pub workspace_id: String,
    pub key_expr: String,
    pub event_type: String,
    pub payload: Value,
    pub created_at: String,
}

/// Whether a user in `user_workspace_id` may observe a mesh event tagged with `ev_workspace_id`.
/// Empty `ev_workspace_id` denotes a global node-wide event (visible to default workspace, or to
/// all workspaces for public `bft` block/slash events).
pub fn can_see_mesh_event(
    user_workspace_id: &str,
    ev_workspace_id: &str,
    event_type: &str,
) -> bool {
    ev_workspace_id == user_workspace_id
        || (ev_workspace_id.is_empty()
            && (user_workspace_id == db::DEFAULT_WORKSPACE || event_type == "bft"))
}

const MAX_RATE_LIMIT_BUCKETS: usize = 10_000;
const RATE_LIMIT_PRUNE_INTERVAL: Duration = Duration::from_secs(5);

struct RateLimiterInner {
    buckets: HashMap<String, VecDeque<Instant>>,
    last_prune: Option<Instant>,
}

/// Bounded in-memory sliding-window rate limiter (per key, 60-second window).
pub struct RateLimiter {
    inner: Mutex<RateLimiterInner>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(RateLimiterInner {
                buckets: HashMap::new(),
                last_prune: None,
            }),
        }
    }

    pub fn allow(&self, key: &str, max_per_minute: u32) -> bool {
        let now = Instant::now();
        let window = Duration::from_secs(60);
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.buckets.len() >= MAX_RATE_LIMIT_BUCKETS && !guard.buckets.contains_key(key) {
            let should_prune = match guard.last_prune {
                None => true,
                Some(t) => now.duration_since(t) >= RATE_LIMIT_PRUNE_INTERVAL,
            };
            if should_prune {
                guard
                    .buckets
                    .retain(|_, q| q.back().is_some_and(|&t| now.duration_since(t) < window));
                guard.last_prune = Some(now);
            }
            if guard.buckets.len() >= MAX_RATE_LIMIT_BUCKETS {
                return false;
            }
        }
        let q = guard.buckets.entry(key.to_string()).or_default();
        while let Some(&front) = q.front() {
            if now.duration_since(front) >= window {
                q.pop_front();
            } else {
                break;
            }
        }
        if q.len() >= max_per_minute as usize {
            return false;
        }
        q.push_back(now);
        true
    }
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone)]
struct CachedLedgerCheck {
    entries_count: i64,
    max_seq: i64,
    head_hash: String,
    chain_valid: bool,
}

pub struct AppState {
    pub config: AppConfig,
    pub db: Mutex<Connection>,
    pub secret_box: SecretBox,
    pub identity: HybridIdentity,
    pub started_at: String,
    pub started_instant: Instant,
    pub events_tx: broadcast::Sender<MeshEvent>,
    pub http_client: reqwest::Client,
    pub limiter: RateLimiter,
    pub auth_limiter: RateLimiter,
    pub task_semaphore: Arc<Semaphore>,
    ledger_cache: Mutex<Option<CachedLedgerCheck>>,
}

pub type SharedState = Arc<AppState>;

impl AppState {
    pub fn new(
        config: AppConfig,
        conn: Connection,
        secret_box: SecretBox,
        identity: HybridIdentity,
    ) -> anyhow::Result<SharedState> {
        let (events_tx, _) = broadcast::channel(512);
        let http_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none()) // prevent SSRF redirect bypass
            .user_agent(format!("OctopAI/{OCTOPAI_VERSION}"))
            .build()?;
        Ok(Arc::new(Self {
            config,
            db: Mutex::new(conn),
            secret_box,
            identity,
            started_at: Utc::now().to_rfc3339(),
            started_instant: Instant::now(),
            events_tx,
            http_client,
            limiter: RateLimiter::new(),
            auth_limiter: RateLimiter::new(),
            task_semaphore: Arc::new(Semaphore::new(32)),
            ledger_cache: Mutex::new(None),
        }))
    }

    pub fn session_cookie_name(&self) -> &'static str {
        if self.config.secure_cookies() {
            "__Host-octopai_session"
        } else {
            "octopai_session"
        }
    }

    pub fn csrf_cookie_name(&self) -> &'static str {
        if self.config.secure_cookies() {
            "__Host-octopai_csrf"
        } else {
            "octopai_csrf"
        }
    }

    pub fn format_cookie(&self, name: &str, value: &str, max_age_secs: i64) -> String {
        let secure = if self.config.secure_cookies() {
            "; Secure"
        } else {
            ""
        };
        format!("{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age_secs}{secure}")
    }

    /// Persist a mesh event inside an open SQLite transaction WITHOUT broadcasting it yet.
    /// Call [`Self::broadcast_events`] only after the transaction commits.
    pub fn record_event_in_tx(
        &self,
        tx: &Connection,
        workspace_id: &str,
        key_expr: &str,
        event_type: &str,
        payload: Value,
    ) -> Option<MeshEvent> {
        let id = format!("evt_{}", Uuid::new_v4().simple());
        let now = Utc::now().to_rfc3339();
        let payload_s = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into());
        if tx
            .execute(
                "INSERT INTO mesh_events (id, workspace_id, key_expr, event_type, payload_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id, workspace_id, key_expr, event_type, payload_s, now],
            )
            .is_err()
        {
            return None;
        }
        let seq = tx.last_insert_rowid();
        Some(MeshEvent {
            seq,
            id,
            workspace_id: workspace_id.into(),
            key_expr: key_expr.into(),
            event_type: event_type.into(),
            payload,
            created_at: now,
        })
    }

    /// Fan out previously committed events to live SSE subscribers.
    pub fn broadcast_events(&self, events: &[MeshEvent]) {
        for ev in events {
            let _ = self.events_tx.send(ev.clone());
        }
    }

    /// Persist and broadcast a workspace-scoped mesh event.
    pub fn emit_workspace_event(
        &self,
        conn: &Connection,
        workspace_id: &str,
        key_expr: &str,
        event_type: &str,
        payload: Value,
    ) -> Option<MeshEvent> {
        let ev = self.record_event_in_tx(conn, workspace_id, key_expr, event_type, payload)?;
        let _ = self.events_tx.send(ev.clone());
        Some(ev)
    }

    /// Persist and broadcast a global node-wide mesh event (`workspace_id = ""`).
    pub fn emit_event(
        &self,
        conn: &Connection,
        key_expr: &str,
        event_type: &str,
        payload: Value,
    ) -> Option<MeshEvent> {
        self.emit_workspace_event(conn, "", key_expr, event_type, payload)
    }

    /// Execute a BFT consensus round inside an already-open SQLite transaction, persist any
    /// finalized block & slashing evidence, quarantine equivocators, and post double-entry stake
    /// slashes to `acct:slash-pool`. Returns collected mesh events so callers broadcast them via
    /// [`Self::broadcast_events`] ONLY after the transaction commits.
    pub fn execute_bft_and_persist_in_tx(
        &self,
        tx: &Connection,
        topic: &str,
        payload: &str,
        overrides: Option<&BTreeMap<String, FaultMode>>,
    ) -> ApiResult<(BftOutcome, Vec<MeshEvent>)> {
        let mut validators = db::load_validators(tx, &self.secret_box)
            .map_err(|e| ApiError::internal("load_validators", e))?;
        if let Some(map) = overrides {
            for v in &mut validators {
                if let Some(&fm) = map.get(&v.id) {
                    v.fault_mode = fm;
                }
            }
        }
        let (last_h, prev_hash): (u64, String) = tx
            .query_row(
                "SELECT height, block_hash FROM bft_blocks ORDER BY height DESC LIMIT 1",
                [],
                |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)),
            )
            .optional()
            .map_err(|e| ApiError::internal("bft_head", e))?
            .unwrap_or((0, GENESIS_HASH.to_string()));

        let outcome = run_consensus_round(
            last_h + 1,
            &prev_hash,
            topic,
            payload,
            &validators,
            &self.identity,
        )
        .map_err(|e| ApiError::bad_request(e.to_string()))?;

        let mut pending_events = Vec::new();

        // Persist slashing evidence & quarantine equivocating arms
        for slash in &outcome.new_slashes {
            let sjson =
                serde_json::to_string(slash).map_err(|e| ApiError::internal("slash_json", e))?;
            tx.execute(
                "INSERT INTO bft_slashes (id, validator_id, height, slash_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    slash.id,
                    slash.validator_id,
                    slash.height as i64,
                    sjson,
                    slash.created_at
                ],
            )
            .map_err(|e| ApiError::internal("insert_slash", e))?;
            tx.execute(
                "UPDATE arms SET status = 'quarantined',
                                 circuit_state = 'open',
                                 trust_score = MAX(0.10, trust_score - 0.35),
                                 stake_ukex = MAX(0, stake_ukex - ?1),
                                 fault_mode = 'none'
                 WHERE id = ?2",
                params![slash.slashed_ukex, slash.validator_id],
            )
            .map_err(|e| ApiError::internal("quarantine_arm", e))?;

            if slash.slashed_ukex > 0 {
                let wallet = format!("acct:{}", slash.validator_id);
                let bal: i64 = tx
                    .query_row(
                        "SELECT balance_ukex FROM accounts WHERE id = ?1",
                        params![wallet],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                let actual = slash.slashed_ukex.min(bal);
                if actual > 0 {
                    db::post_ledger_entry_in_tx(
                        tx,
                        &self.identity.ed25519,
                        &wallet,
                        db::ACCT_SLASH_POOL,
                        actual,
                        "slash",
                        &format!(
                            "BFT equivocation slash at height {} ({})",
                            slash.height, slash.validator_name
                        ),
                        Some(&slash.id),
                        None,
                    )
                    .map_err(|e| ApiError::internal("slash_ledger", e))?;
                }
            }
            if let Some(ev) = self.record_event_in_tx(
                tx,
                "",
                &format!(
                    "octopai/{}/bft/slash/{}",
                    self.config.node.fabric_name, slash.validator_id
                ),
                "bft",
                json!({
                    "kind": "slash",
                    "validator_id": slash.validator_id,
                    "validator_name": slash.validator_name,
                    "height": slash.height,
                    "slashed_ukex": slash.slashed_ukex,
                    "reason": slash.reason,
                }),
            ) {
                pending_events.push(ev);
            }
        }

        if let Some(blk) = &outcome.block {
            let bjson =
                serde_json::to_string(blk).map_err(|e| ApiError::internal("block_json", e))?;
            tx.execute(
                "INSERT INTO bft_blocks (height, block_hash, prev_hash, block_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    blk.height as i64,
                    blk.block_hash,
                    blk.prev_hash,
                    bjson,
                    blk.timestamp
                ],
            )
            .map_err(|e| ApiError::internal("insert_block", e))?;
            if let Some(ev) = self.record_event_in_tx(
                tx,
                "",
                &format!("octopai/{}/bft/block", self.config.node.fabric_name),
                "bft",
                json!({
                    "kind": "committed",
                    "height": blk.height,
                    "view": blk.view,
                    "block_hash": blk.block_hash,
                    "proposer_id": blk.proposer_id,
                    "topic": blk.topic,
                    "precommits": blk.precommits.len(),
                    "fast_path": outcome.round.fast_path,
                }),
            ) {
                pending_events.push(ev);
            }
        }
        Ok((outcome, pending_events))
    }

    /// Lightweight ledger health check for `/readyz` and `/api/v1/status`.
    /// Checks `SUM(balance_ukex) == 0` in SQL and caches full Ed25519 chain verification keyed by
    /// `(entries_count, max_seq, head_hash)`. On cache miss, releases `self.db` before running
    /// cryptographic verification so the SQLite lock is never held during signature replay.
    pub fn fast_ledger_health(&self) -> ApiResult<(usize, bool, String)> {
        let (sum_bal, entries_count, max_seq, head_hash, refresh_data) = {
            let conn = self.db.lock().unwrap_or_else(|e| e.into_inner());
            let sum_bal: i64 = conn
                .query_row(
                    "SELECT COALESCE(SUM(balance_ukex), 0) FROM accounts",
                    [],
                    |r| r.get(0),
                )
                .map_err(|e| ApiError::internal("ledger_sum", e))?;
            let entries_count: i64 = conn
                .query_row("SELECT COUNT(*) FROM ledger_entries", [], |r| r.get(0))
                .map_err(|e| ApiError::internal("ledger_cnt", e))?;
            let (max_seq, head_hash): (i64, String) = conn
                .query_row(
                    "SELECT seq, entry_hash FROM ledger_entries ORDER BY seq DESC LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(|e| ApiError::internal("ledger_head", e))?
                .unwrap_or((0, LEDGER_GENESIS_HASH.to_string()));

            let cache_hit = {
                let guard = self.ledger_cache.lock().unwrap_or_else(|e| e.into_inner());
                guard.as_ref().and_then(|c| {
                    if c.entries_count == entries_count
                        && c.max_seq == max_seq
                        && c.head_hash == head_hash
                    {
                        Some(c.chain_valid)
                    } else {
                        None
                    }
                })
            };
            if let Some(chain_valid) = cache_hit {
                return Ok((
                    entries_count as usize,
                    sum_bal == 0 && chain_valid,
                    head_hash,
                ));
            }
            let accounts =
                db::list_accounts(&conn).map_err(|e| ApiError::internal("status_acct", e))?;
            let entries = db::list_ledger_entries(&conn, None)
                .map_err(|e| ApiError::internal("status_entries", e))?;
            (
                sum_bal,
                entries_count,
                max_seq,
                head_hash,
                (accounts, entries),
            )
        };

        let (accounts, entries) = refresh_data;
        let inv = verify_ledger(&accounts, &entries, &self.identity.ed25519.public_key_hex());
        {
            let mut guard = self.ledger_cache.lock().unwrap_or_else(|e| e.into_inner());
            *guard = Some(CachedLedgerCheck {
                entries_count,
                max_seq,
                head_hash: head_hash.clone(),
                chain_valid: inv.chain_valid,
            });
        }
        Ok((
            inv.entries_count,
            sum_bal == 0 && inv.balanced && inv.chain_valid,
            inv.head_hash,
        ))
    }

    pub fn build_status_json(&self) -> ApiResult<Value> {
        let (
            user_count,
            arms_total,
            healthy,
            quarantined,
            quorum,
            bft_height,
            tasks_total,
            memory_total,
            wasm_runs_total,
            products_total,
            samples,
        ) = {
            let conn = self.db.lock().unwrap_or_else(|e| e.into_inner());
            let user_count: i64 = conn
                .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
                .map_err(|e| ApiError::internal("status_users", e))?;
            let arms = db::list_arms(&conn).map_err(|e| ApiError::internal("status_arms", e))?;
            let healthy = arms.iter().filter(|a| a.status != "quarantined").count();
            let quarantined = arms.iter().filter(|a| a.status == "quarantined").count();
            let quorum = compute_quorum(arms.len(), healthy, quarantined);

            let bft_height: i64 = conn
                .query_row("SELECT COALESCE(MAX(height), 0) FROM bft_blocks", [], |r| {
                    r.get(0)
                })
                .unwrap_or(0);
            let tasks_total: i64 = conn
                .query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0))
                .unwrap_or(0);
            let memory_total: i64 = conn
                .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
                .unwrap_or(0);
            let wasm_runs_total: i64 = conn
                .query_row("SELECT COUNT(*) FROM wasm_runs", [], |r| r.get(0))
                .unwrap_or(0);
            let products_total: i64 = conn
                .query_row("SELECT COUNT(*) FROM products", [], |r| r.get(0))
                .unwrap_or(0);

            let mut stmt = conn
                .prepare(
                    "SELECT latency_ms FROM (
                         SELECT latency_ms, created_at, rowid FROM tasks
                         WHERE COALESCE(status, 'completed') IN ('completed', 'rejected', 'quorum_failed')
                           AND latency_ms > 0
                         ORDER BY created_at DESC, rowid DESC LIMIT 500
                     ) ORDER BY created_at ASC, rowid ASC",
                )
                .map_err(|e| ApiError::internal("status_lat", e))?;
            let samples: Vec<f64> = stmt
                .query_map([], |r| r.get(0))
                .map_err(|e| ApiError::internal("status_lat_q", e))?
                .filter_map(Result::ok)
                .collect();
            (
                user_count,
                arms.len(),
                healthy,
                quarantined,
                quorum,
                bft_height,
                tasks_total,
                memory_total,
                wasm_runs_total,
                products_total,
                samples,
            )
        };

        let (ledger_entries, ledger_balanced, ledger_head_hash) = self.fast_ledger_health()?;
        let latency = compute_latency_stats(&samples, self.config.voice.budget_ms);

        Ok(json!({
            "name": "OctopAI",
            "version": OCTOPAI_VERSION,
            "author": OCTOPAI_AUTHOR,
            "node_id": self.config.node.id,
            "node_did": self.identity.ed25519.did_key(),
            "fabric_name": self.config.node.fabric_name,
            "pq_algorithm": PQ_ALGORITHM_LABEL,
            "pq_public_key_fingerprint": self.identity.pq_public_key_fingerprint(),
            "tls_enabled": self.config.tls_enabled(),
            "setup_required": user_count == 0,
            "allow_public_registration": self.config.security.allow_public_registration,
            "uptime_ms": self.started_instant.elapsed().as_millis() as u64,
            "started_at": self.started_at,
            "arms_total": arms_total,
            "arms_healthy": healthy,
            "arms_quarantined": quarantined,
            "bft_height": bft_height,
            "bft_fault_tolerance_f": quorum.f,
            "bft_quorum_size": quorum.required,
            "tasks_total": tasks_total,
            "ledger_entries": ledger_entries,
            "ledger_balanced": ledger_balanced,
            "ledger_head_hash": ledger_head_hash,
            "memory_total": memory_total,
            "wasm_runs_total": wasm_runs_total,
            "products_total": products_total,
            "protocols": {
                "mcp": MCP_PROTOCOL_VERSION,
                "a2a": A2A_PROTOCOL_VERSION,
                "x402": "1.0",
                "ap2": "1.0",
                "toon": "1.0",
                "graphlink": "2.0"
            },
            "latency_ms": latency
        }))
    }
}

pub fn get_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    for val in headers.get_all(header::COOKIE) {
        let Ok(s) = val.to_str() else { continue };
        for part in s.split(';') {
            let trimmed = part.trim();
            if let Some((k, v)) = trimmed.split_once('=') {
                if k.trim() == name {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
}

/// Verify double-submit CSRF token (cookie matches `X-CSRF-Token` header in constant time).
pub fn verify_csrf(state: &AppState, headers: &HeaderMap) -> ApiResult<()> {
    let cookie_tok = get_cookie(headers, state.csrf_cookie_name()).ok_or_else(ApiError::csrf)?;
    let header_tok = headers
        .get("x-csrf-token")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(ApiError::csrf)?;
    if cookie_tok.len() < 32 || !ct_eq(cookie_tok.as_bytes(), header_tok.as_bytes()) {
        return Err(ApiError::csrf());
    }
    Ok(())
}

/// Authenticate via either `Authorization: Bearer oct_...` API key or `HttpOnly` session cookie.
/// When `require_csrf_for_cookie` is true (all `POST` handlers), cookie-authenticated requests MUST
/// pass CSRF validation.
pub fn authenticate(
    state: &AppState,
    headers: &HeaderMap,
    min_role: Role,
    require_csrf_for_cookie: bool,
) -> ApiResult<AuthUser> {
    // 1. Bearer API key (stateless M2M)
    if let Some(auth_val) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        if let Some(raw_key) = auth_val.strip_prefix("Bearer ").map(str::trim) {
            if !raw_key.starts_with("oct_") || raw_key.len() < 20 {
                return Err(ApiError::unauthorized("Invalid API key."));
            }
            let key_hash = blake3_hex(raw_key.as_bytes());
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            type ApiKeyRow = (
                String,
                String,
                String,
                String,
                String,
                String,
                String,
                i64,
                i64,
                String,
            );
            let row: Option<ApiKeyRow> = conn
                .query_row(
                    "SELECT u.id, u.username, u.display_name, k.role, k.workspace_id, u.wallet_id, u.created_at,
                            u.active, k.revoked, k.key_hash
                     FROM api_keys k
                     JOIN users u ON u.id = k.user_id
                     WHERE k.key_hash = ?1",
                    params![key_hash],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?)),
                )
                .optional()
                .map_err(|e| ApiError::internal("auth_key", e))?;
            let Some((
                id,
                username,
                display_name,
                role_s,
                ws,
                wallet,
                created_at,
                active,
                revoked,
                stored_hash,
            )) = row
            else {
                return Err(ApiError::unauthorized("Invalid or revoked API key."));
            };
            if active == 0 || revoked != 0 || !ct_eq(stored_hash.as_bytes(), key_hash.as_bytes()) {
                return Err(ApiError::unauthorized("Invalid or revoked API key."));
            }
            let role = Role::parse(&role_s).unwrap_or(Role::Viewer);
            if role < min_role {
                return Err(ApiError::forbidden(
                    "Your role does not permit this action.",
                ));
            }
            return Ok(AuthUser {
                id,
                username,
                display_name,
                role,
                workspace_id: ws,
                wallet_id: wallet,
                created_at,
                via_bearer: true,
            });
        }
    }

    // 2. Session cookie
    let token = get_cookie(headers, state.session_cookie_name())
        .ok_or_else(|| ApiError::unauthorized("Please sign in to continue."))?;
    if require_csrf_for_cookie {
        verify_csrf(state, headers)?;
    }
    let token_hash = blake3_hex(token.as_bytes());
    let now = Utc::now().timestamp();
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    type SessionRow = (
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        i64,
        i64,
        i64,
    );
    let row: Option<SessionRow> = conn
        .query_row(
            "SELECT u.id, u.username, u.display_name, u.role, u.workspace_id, u.wallet_id, u.created_at,
                    u.active, s.last_seen_unix, s.expires_at_unix
             FROM sessions s
             JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ?1",
            params![token_hash],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?)),
        )
        .optional()
        .map_err(|e| ApiError::internal("auth_sess", e))?;
    let Some((
        id,
        username,
        display_name,
        role_s,
        ws,
        wallet,
        created_at,
        active,
        last_seen,
        expires_at,
    )) = row
    else {
        return Err(ApiError::unauthorized(
            "Session expired or invalid. Please sign in.",
        ));
    };
    let idle_expired = now - last_seen > state.config.security.session_idle_seconds;
    if active == 0 || now >= expires_at || idle_expired {
        let _ = conn.execute(
            "DELETE FROM sessions WHERE token_hash = ?1",
            params![token_hash],
        );
        return Err(ApiError::unauthorized(
            "Session expired. Please sign in again.",
        ));
    }
    let _ = conn.execute(
        "UPDATE sessions SET last_seen_unix = ?1 WHERE token_hash = ?2",
        params![now, token_hash],
    );
    let role = Role::parse(&role_s).unwrap_or(Role::Viewer);
    if role < min_role {
        return Err(ApiError::forbidden(
            "Your role does not permit this action.",
        ));
    }
    Ok(AuthUser {
        id,
        username,
        display_name,
        role,
        workspace_id: ws,
        wallet_id: wallet,
        created_at,
        via_bearer: false,
    })
}

fn ip_matches_cidr(ip: IpAddr, entry: &str) -> bool {
    let entry = entry.trim();
    if let Some((net_str, prefix_str)) = entry.split_once('/') {
        let Ok(net) = net_str.trim().parse::<IpAddr>() else {
            return false;
        };
        let Ok(prefix) = prefix_str.trim().parse::<u32>() else {
            return false;
        };
        match (ip, net) {
            (IpAddr::V4(a), IpAddr::V4(b)) if prefix <= 32 => {
                let mask = if prefix == 0 {
                    0u32
                } else {
                    u32::MAX << (32 - prefix)
                };
                (u32::from(a) & mask) == (u32::from(b) & mask)
            }
            (IpAddr::V6(a), IpAddr::V6(b)) if prefix <= 128 => {
                let mask = if prefix == 0 {
                    0u128
                } else {
                    u128::MAX << (128 - prefix)
                };
                (u128::from(a) & mask) == (u128::from(b) & mask)
            }
            _ => false,
        }
    } else {
        entry.parse::<IpAddr>().is_ok_and(|t| t == ip)
    }
}

fn ip_matches_trusted(ip: IpAddr, trusted_proxies: &[String]) -> bool {
    trusted_proxies.iter().any(|e| ip_matches_cidr(ip, e))
}

/// Derive the rate-limit client key. Only inspects `X-Forwarded-For` when `peer_ip` matches a
/// configured trusted reverse proxy (taking the rightmost untrusted hop); otherwise ignores
/// spoofable forwarding headers and buckets by peer IP (or `"local"` in in-process tests).
pub fn client_key(
    peer_ip: Option<IpAddr>,
    headers: &HeaderMap,
    trusted_proxies: &[String],
) -> String {
    if let Some(peer) = peer_ip {
        if !trusted_proxies.is_empty() && ip_matches_trusted(peer, trusted_proxies) {
            if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
                for hop in xff.split(',').rev() {
                    if let Ok(ip) = hop.trim().parse::<IpAddr>() {
                        if !ip_matches_trusted(ip, trusted_proxies) {
                            return ip.to_string();
                        }
                    }
                }
            }
        }
        return peer.to_string();
    }
    "local".to_string()
}

/// Global security middleware:
/// - Strict HTTP method allow-list (`GET`, `HEAD`, `POST`, `OPTIONS`) — blocks `TRACE`, `PUT`, `DELETE`, etc.
/// - Strict CORS origin allow-list (never `*`)
/// - Per-client sliding-window rate limiting on `/api/*`, `/mcp`, `/a2a`, `/readyz`, `/metrics`
/// - Strict CSP (`script-src 'self'`, no `unsafe-inline`/`unsafe-eval` scripts), `X-Frame-Options: DENY`,
///   `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `Permissions-Policy`, HSTS on TLS,
///   and `Cache-Control: no-store` on API responses.
pub async fn security_middleware(
    State(state): State<SharedState>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let peer_ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip());
    let origin = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    if !matches!(
        method,
        Method::GET | Method::HEAD | Method::POST | Method::OPTIONS
    ) {
        let mut resp = (StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed").into_response();
        apply_security_headers(&state, &path, origin.as_deref(), &mut resp);
        return resp;
    }

    if let Some(ref orig) = origin {
        let allowed = state
            .config
            .security
            .allowed_origins
            .iter()
            .any(|a| a == orig)
            || orig == &state.config.effective_public_url();
        if !allowed && method == Method::OPTIONS {
            let mut resp = StatusCode::FORBIDDEN.into_response();
            apply_security_headers(&state, &path, None, &mut resp);
            return resp;
        }
    }

    if method == Method::OPTIONS {
        let mut resp = StatusCode::NO_CONTENT.into_response();
        apply_security_headers(&state, &path, origin.as_deref(), &mut resp);
        return resp;
    }

    let is_rate_limited_route = path.starts_with("/api/")
        || path == "/mcp"
        || path == "/a2a"
        || path == "/readyz"
        || path == "/metrics";
    if is_rate_limited_route {
        let key = client_key(
            peer_ip,
            req.headers(),
            &state.config.security.trusted_proxies,
        );
        let is_auth_mut = path.starts_with("/api/v1/auth/")
            && method == Method::POST
            && path != "/api/v1/auth/logout";
        if is_auth_mut
            && !state
                .auth_limiter
                .allow(&key, state.config.security.auth_rate_limit_per_minute)
        {
            let mut resp = ApiError::rate_limited().into_response();
            apply_security_headers(&state, &path, origin.as_deref(), &mut resp);
            return resp;
        }
        if !state
            .limiter
            .allow(&key, state.config.security.rate_limit_per_minute)
        {
            let mut resp = ApiError::rate_limited().into_response();
            apply_security_headers(&state, &path, origin.as_deref(), &mut resp);
            return resp;
        }
    }

    let mut resp = next.run(req).await;
    apply_security_headers(&state, &path, origin.as_deref(), &mut resp);
    resp
}

fn apply_security_headers(state: &AppState, path: &str, origin: Option<&str>, resp: &mut Response) {
    let h = resp.headers_mut();
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(
        "permissions-policy",
        HeaderValue::from_static(
            "camera=(), geolocation=(), payment=(), usb=(), microphone=(self)",
        ),
    );
    h.insert(
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    // Strict CSP: zero unsafe-inline/unsafe-eval for scripts; styles allow self + inline for SVG/React dynamic layout vars.
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
             img-src 'self' data:; font-src 'self'; connect-src 'self'; \
             object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'",
        ),
    );
    if state.config.secure_cookies() {
        h.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        );
    }
    if (path.starts_with("/api/") || path == "/mcp" || path == "/a2a") && path != "/api/v1/events" {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    if let Some(orig) = origin {
        let allowed = state
            .config
            .security
            .allowed_origins
            .iter()
            .any(|a| a == orig)
            || orig == state.config.effective_public_url();
        if allowed {
            if let Ok(hv) = HeaderValue::from_str(orig) {
                h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, hv);
                h.insert(
                    header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
                    HeaderValue::from_static("true"),
                );
                h.insert(
                    header::ACCESS_CONTROL_ALLOW_METHODS,
                    HeaderValue::from_static("GET, HEAD, POST, OPTIONS"),
                );
                h.insert(
                    header::ACCESS_CONTROL_ALLOW_HEADERS,
                    HeaderValue::from_static("content-type, authorization, x-csrf-token, x-payment, payment-signature, mcp-protocol-version, mcp-thread-id"),
                );
                h.insert(
                    header::ACCESS_CONTROL_EXPOSE_HEADERS,
                    HeaderValue::from_static(
                        "payment-required, mcp-protocol-version, mcp-thread-id",
                    ),
                );
                h.insert(header::VARY, HeaderValue::from_static("Origin"));
            }
        }
    }
}
