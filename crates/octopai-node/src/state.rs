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
use octopai_bft::{
    compute_quorum, run_consensus_round, verify_chain, BftBlock, BftOutcome, ChainVerifyReport,
    FaultMode, GENESIS_HASH,
};
use octopai_crypto::{blake3_hex, ct_eq, HybridIdentity, SecretBox, PQ_ALGORITHM_LABEL};
use octopai_fabric::{
    compute_latency_stats, A2A_PROTOCOL_VERSION, MCP_PROTOCOL_VERSION, OCTOPAI_AUTHOR,
    OCTOPAI_VERSION,
};
use octopai_ledger::{verify_ledger, Account, LedgerEntry, LEDGER_GENESIS_HASH};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, watch, Semaphore};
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

/// Longest BFT block topic accepted for persistence, in bytes.
pub const MAX_BFT_TOPIC_BYTES: usize = 128;

/// Longest memory search query accepted by REST and MCP handlers, in bytes.
pub const MAX_MEMORY_QUERY_BYTES: usize = 8_192;
/// How long a memory search over REST or MCP waits for a free search slot before it gets `429`.
pub const MEMORY_SEARCH_WAIT: Duration = Duration::from_secs(5);

/// Validate a non-empty model identifier for `kind`. Gemini embeds the model name in the
/// request URL path, so it uses the strict path-safe identifier rule; other providers send the
/// model in JSON and allow tags or slashes (such as `llama3.2:latest`) up to 128 bytes with no
/// whitespace or control characters (matching model pricing limits).
pub fn check_model_name(kind: &str, model: &str) -> ApiResult<()> {
    if kind == "gemini" {
        octopai_fabric::validate_model_id(model)
            .map(|_| ())
            .map_err(|e| ApiError::bad_request(e.to_string()))
    } else if model.len() > 128 || model.chars().any(|c| c.is_whitespace() || c.is_control()) {
        Err(ApiError::bad_request(
            "Model identifier must be 1 to 128 bytes with no whitespace or control characters.",
        ))
    } else {
        Ok(())
    }
}

const MAX_RATE_LIMIT_BUCKETS: usize = 10_000;
const RATE_LIMIT_PRUNE_INTERVAL: Duration = Duration::from_secs(5);

struct Bucket {
    /// Times of the requests counted against the limit, oldest first.
    hits: VecDeque<Instant>,
    /// Time of the last request from this key, allowed or refused.
    last_seen: Instant,
    /// The per-minute limit this key was last checked against.
    limit: u32,
}

impl Bucket {
    /// Whether this key still has at least one hit inside the active window at `now`.
    fn has_live_hit(&self, now: Instant, window: Duration) -> bool {
        self.hits
            .back()
            .is_some_and(|&t| now.duration_since(t) < window)
    }

    /// Whether this key has used up its allowance inside the active window at `now`, in O(1).
    /// `hits` is stored oldest-first, so the `limit`-th most recent hit determines whether at
    /// least `limit` hits remain unexpired.
    fn is_limited_at(&self, now: Instant, window: Duration) -> bool {
        let limit = self.limit as usize;
        limit > 0
            && self.hits.len() >= limit
            && now.duration_since(self.hits[self.hits.len() - limit]) < window
    }
}

struct RateLimiterInner {
    buckets: HashMap<String, Bucket>,
    last_prune: Option<Instant>,
}

/// Bounded in-memory sliding-window rate limiter (per key, 60-second window).
///
/// The table holds at most [`MAX_RATE_LIMIT_BUCKETS`] keys. When it is full and a new key arrives,
/// keys with no request in the last minute are dropped first; if every key is still live, the
/// tenth that has been quiet the longest is dropped, taking keys that still have allowance left
/// before any key that has used its allowance up. A client at its limit therefore keeps its
/// record while any record of a client below its limit can be dropped instead, whether it keeps
/// sending or goes quiet. A new client is never refused just because the table is full.
///
/// The limit is not exact under that pressure: when the table is full, records of clients below
/// their limit can be dropped, so a client that spreads its requests while thousands of other
/// keys arrive can end up sending more than its limit in a minute.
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

    /// Number of client keys currently tracked.
    pub fn tracked_keys(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .buckets
            .len()
    }

    fn make_room(inner: &mut RateLimiterInner, now: Instant, window: Duration) {
        let should_prune = match inner.last_prune {
            None => true,
            Some(t) => now.duration_since(t) >= RATE_LIMIT_PRUNE_INTERVAL,
        };
        if should_prune {
            inner.buckets.retain(|_, b| {
                b.hits
                    .back()
                    .is_some_and(|&t| now.duration_since(t) < window)
            });
            inner.last_prune = Some(now);
        }
        if inner.buckets.len() < MAX_RATE_LIMIT_BUCKETS {
            return;
        }
        // Drop a tenth of the entries so the scan is amortized across the next batch of new keys.
        // Expired buckets go first (even inside `RATE_LIMIT_PRUNE_INTERVAL`), then live buckets
        // with allowance remaining, and live buckets at their limit last, quietest first within
        // each tier.
        let evict = (MAX_RATE_LIMIT_BUCKETS / 10).max(1);
        let mut by_priority: Vec<((bool, bool, Instant), String)> = inner
            .buckets
            .iter()
            .map(|(k, b)| {
                (
                    (
                        b.has_live_hit(now, window),
                        b.is_limited_at(now, window),
                        b.last_seen,
                    ),
                    k.clone(),
                )
            })
            .collect();
        by_priority.select_nth_unstable_by_key(evict - 1, |(t, _)| *t);
        for (_, k) in by_priority.into_iter().take(evict) {
            inner.buckets.remove(&k);
        }
    }

    pub fn allow(&self, key: &str, max_per_minute: u32) -> bool {
        self.allow_at(key, max_per_minute, Instant::now())
    }

    fn allow_at(&self, key: &str, max_per_minute: u32, now: Instant) -> bool {
        let window = Duration::from_secs(60);
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.buckets.len() >= MAX_RATE_LIMIT_BUCKETS && !guard.buckets.contains_key(key) {
            Self::make_room(&mut guard, now, window);
        }
        let b = guard
            .buckets
            .entry(key.to_string())
            .or_insert_with(|| Bucket {
                hits: VecDeque::new(),
                last_seen: now,
                limit: max_per_minute,
            });
        b.last_seen = now;
        b.limit = max_per_minute;
        let q = &mut b.hits;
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

/// Longest time `/readyz` and `/api/v1/status` may serve a cached ledger verification result
/// before the full hash-chain and signature replay runs again.
pub const LEDGER_HEALTH_MAX_AGE: Duration = Duration::from_secs(60);

/// Number of routed tasks that may run at once.
pub const TASK_SLOTS: u32 = 32;

#[derive(Debug, Clone)]
struct CachedLedgerCheck {
    entries_count: i64,
    max_seq: i64,
    head_hash: String,
    accounts_digest: String,
    chain_valid: bool,
    verified_at: Instant,
}

/// The cheap-to-read state of the ledger that a cached verification result is tied to.
struct LedgerFingerprint {
    sum_bal: i64,
    entries_count: i64,
    max_seq: i64,
    head_hash: String,
    accounts_digest: String,
}

impl LedgerFingerprint {
    fn read(conn: &Connection) -> ApiResult<Self> {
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
        let mut stmt = conn
            .prepare("SELECT id, balance_ukex FROM accounts ORDER BY id")
            .map_err(|e| ApiError::internal("ledger_acct_digest", e))?;
        let mut rows = stmt
            .query([])
            .map_err(|e| ApiError::internal("ledger_acct_digest", e))?;
        let mut buf = String::new();
        while let Some(r) = rows
            .next()
            .map_err(|e| ApiError::internal("ledger_acct_digest", e))?
        {
            let id: String = r
                .get(0)
                .map_err(|e| ApiError::internal("ledger_acct_digest", e))?;
            let bal: i64 = r
                .get(1)
                .map_err(|e| ApiError::internal("ledger_acct_digest", e))?;
            buf.push_str(&id);
            buf.push('=');
            buf.push_str(&bal.to_string());
            buf.push('\n');
        }
        Ok(Self {
            sum_bal,
            entries_count,
            max_seq,
            head_hash,
            accounts_digest: blake3_hex(buf.as_bytes()),
        })
    }

    fn health(&self, chain_valid: bool) -> (usize, bool, String) {
        (
            self.entries_count as usize,
            self.sum_bal == 0 && chain_valid,
            self.head_hash.clone(),
        )
    }
}

#[derive(Default)]
struct StreamRegistry {
    total: usize,
    per_user: HashMap<String, usize>,
}

/// One slot for a live event stream or voice socket. The slot is returned when this is dropped.
pub struct StreamPermit {
    state: SharedState,
    user_id: String,
}

impl Drop for StreamPermit {
    fn drop(&mut self) {
        let mut reg = self.state.streams.lock().unwrap_or_else(|e| e.into_inner());
        reg.total = reg.total.saturating_sub(1);
        if let Some(n) = reg.per_user.get_mut(&self.user_id) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                reg.per_user.remove(&self.user_id);
            }
        }
    }
}

/// The credential a long-lived stream was opened with, kept so it can be re-checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamCredential {
    /// BLAKE3 hash of the session cookie value.
    Session(String),
    /// BLAKE3 hash of the API key.
    ApiKey(String),
}

/// Why a running task was told to stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    Cancelled,
    Shutdown,
}

struct RunningTask {
    background: bool,
    stop: watch::Sender<Option<StopReason>>,
}

/// Listens for a request to stop one task. Dropping it ends the task's registration.
pub struct StopSignal {
    state: SharedState,
    task_id: String,
    rx: watch::Receiver<Option<StopReason>>,
}

impl StopSignal {
    /// The reason to stop, if the task was told to.
    pub fn requested(&self) -> Option<StopReason> {
        *self.rx.borrow()
    }

    /// Run `work`, or drop it and return the reason as soon as the task is told to stop. Work is
    /// never started for a task that was already told to stop.
    pub async fn unless_stopped<T>(
        &mut self,
        work: impl std::future::Future<Output = T>,
    ) -> Result<T, StopReason> {
        let told_to_stop = async {
            loop {
                if let Some(reason) = *self.rx.borrow_and_update() {
                    return reason;
                }
                if self.rx.changed().await.is_err() {
                    std::future::pending::<()>().await;
                }
            }
        };
        tokio::select! {
            biased;
            reason = told_to_stop => Err(reason),
            out = work => Ok(out),
        }
    }
}

impl Drop for StopSignal {
    fn drop(&mut self) {
        let mut running = self.state.running.lock().unwrap_or_else(|e| e.into_inner());
        running.remove(&self.task_id);
    }
}

pub struct AppState {
    pub config: AppConfig,
    pub db: Mutex<Connection>,
    pub secret_box: SecretBox,
    pub identity: HybridIdentity,
    pub started_at: String,
    pub started_instant: Instant,
    pub events_tx: broadcast::Sender<MeshEvent>,
    pub limiter: RateLimiter,
    pub auth_limiter: RateLimiter,
    pub task_semaphore: Arc<Semaphore>,
    /// Slots for tasks submitted with `POST /api/v1/tasks`.
    pub background_semaphore: Arc<Semaphore>,
    /// Slots for memory searches. Each search copies the workspace's memories, so this also limits
    /// how many copies are held at once.
    pub search_semaphore: Arc<Semaphore>,
    running: Mutex<HashMap<String, RunningTask>>,
    ledger_cache: Mutex<Option<CachedLedgerCheck>>,
    verify_gate: Mutex<()>,
    ledger_verifications: std::sync::atomic::AtomicU64,
    streams: Mutex<StreamRegistry>,
    shutdown_tx: watch::Sender<bool>,
    /// Direct links to other nodes, once [`crate::links::start`] has opened them.
    pub links: std::sync::OnceLock<crate::links::LinkService>,
}

pub type SharedState = Arc<AppState>;

impl AppState {
    pub fn new(
        config: AppConfig,
        conn: Connection,
        secret_box: SecretBox,
        identity: HybridIdentity,
    ) -> anyhow::Result<SharedState> {
        crate::db::clamp_arm_trust_scores(&conn, &config.trust)?;
        let (events_tx, _) = broadcast::channel(512);
        let (shutdown_tx, _) = watch::channel(false);
        let background_semaphore = Arc::new(Semaphore::new(config.background.slots as usize));
        let search_slots = std::thread::available_parallelism()
            .map_or(2, std::num::NonZeroUsize::get)
            .clamp(2, 8);
        Ok(Arc::new(Self {
            background_semaphore,
            search_semaphore: Arc::new(Semaphore::new(search_slots)),
            running: Mutex::new(HashMap::new()),
            config,
            db: Mutex::new(conn),
            secret_box,
            identity,
            started_at: Utc::now().to_rfc3339(),
            started_instant: Instant::now(),
            events_tx,
            limiter: RateLimiter::new(),
            auth_limiter: RateLimiter::new(),
            task_semaphore: Arc::new(Semaphore::new(TASK_SLOTS as usize)),
            ledger_cache: Mutex::new(None),
            verify_gate: Mutex::new(()),
            ledger_verifications: std::sync::atomic::AtomicU64::new(0),
            streams: Mutex::new(StreamRegistry::default()),
            shutdown_tx,
            links: std::sync::OnceLock::new(),
        }))
    }

    /// Reserve a slot for a live event stream or voice socket, or return `429` when the user or
    /// the node already has as many open as the configuration allows.
    pub fn open_stream(self: &Arc<Self>, user_id: &str) -> ApiResult<StreamPermit> {
        let sec = &self.config.security;
        let mut reg = self.streams.lock().unwrap_or_else(|e| e.into_inner());
        let mine = reg.per_user.get(user_id).copied().unwrap_or(0);
        if mine >= sec.max_streams_per_user as usize {
            return Err(ApiError::too_many_streams(
                "You have too many live connections open. Close one and try again.",
            ));
        }
        if reg.total >= sec.max_streams_total as usize {
            return Err(ApiError::too_many_streams(
                "This node has too many live connections open. Try again shortly.",
            ));
        }
        reg.total += 1;
        *reg.per_user.entry(user_id.to_string()).or_insert(0) += 1;
        Ok(StreamPermit {
            state: self.clone(),
            user_id: user_id.to_string(),
        })
    }

    /// Number of live event streams and voice sockets.
    pub fn open_stream_count(&self) -> usize {
        self.streams.lock().unwrap_or_else(|e| e.into_inner()).total
    }

    /// Tell every live stream and socket to close. Called once when the node starts to shut down.
    ///
    /// Background tasks may have minutes left to run, so they are stopped and refunded now.
    /// Ordinary tasks are short and get to finish; see [`Self::drain_tasks`].
    pub fn begin_shutdown(&self) {
        let running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        self.shutdown_tx.send_replace(true);
        for task in running.values().filter(|t| t.background) {
            task.stop.send_replace(Some(StopReason::Shutdown));
        }
    }

    /// Make a task stoppable. Call before its record becomes visible, so that no request to stop
    /// it can be missed.
    pub fn register_task(self: &Arc<Self>, task_id: &str, background: bool) -> StopSignal {
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        let shutting_down = background && *self.shutdown_tx.borrow();
        let (stop, rx) = watch::channel(shutting_down.then_some(StopReason::Shutdown));
        running.insert(task_id.to_string(), RunningTask { background, stop });
        StopSignal {
            state: self.clone(),
            task_id: task_id.to_string(),
            rx,
        }
    }

    /// Tell a running task to stop. The task itself refunds the fee and writes the final record,
    /// so there is only ever one writer. Does nothing if the task has already ended.
    pub fn stop_task(&self, task_id: &str, reason: StopReason) {
        let running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(task) = running.get(task_id) {
            task.stop.send_replace(Some(reason));
        }
    }

    /// Resolves once [`Self::begin_shutdown`] has been called.
    pub async fn shutdown_requested(&self) {
        let mut rx = self.shutdown_tx.subscribe();
        loop {
            if *rx.borrow_and_update() {
                return;
            }
            if rx.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }

    /// Run synchronous SQLite / blocking work on Tokio's blocking pool so `std::sync::Mutex`
    /// locks and disk I/O never stall async worker threads or span `.await` points.
    pub async fn run_blocking<R, F>(self: &Arc<Self>, f: F) -> ApiResult<R>
    where
        F: FnOnce(&AppState) -> ApiResult<R> + Send + 'static,
        R: Send + 'static,
    {
        let state = self.clone();
        tokio::task::spawn_blocking(move || f(&state))
            .await
            .map_err(|e| ApiError::internal("blocking_join", e))?
    }

    /// Run `PRAGMA wal_checkpoint(TRUNCATE)` on graceful shutdown to fold WAL frames back into
    /// the main database file and shrink the `-wal` file cleanly.
    pub fn checkpoint_wal(&self) -> Result<(i64, i64, i64), rusqlite::Error> {
        let conn = self.db.lock().unwrap_or_else(|e| e.into_inner());
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
    }

    /// Resolves when the stream opened with `cred` should end: the node is shutting down, or the
    /// session or API key is no longer valid (checked every `security.stream_recheck_seconds`).
    pub async fn stream_should_end(self: &Arc<Self>, cred: &StreamCredential) {
        let every = Duration::from_secs(self.config.security.stream_recheck_seconds);
        loop {
            tokio::select! {
                () = self.shutdown_requested() => return,
                () = tokio::time::sleep(every) => {
                    let st = self.clone();
                    let cred_owned = cred.clone();
                    let live = tokio::task::spawn_blocking(move || credential_is_live(&st, &cred_owned))
                        .await
                        .unwrap_or(false);
                    if !live {
                        return;
                    }
                }
            }
        }
    }

    /// Wait up to `max_wait` for routed tasks that are still running to settle. New tasks are
    /// refused while waiting. Returns how many were still running when the wait ended (`0` when
    /// everything settled).
    pub async fn drain_tasks(&self, max_wait: Duration) -> usize {
        let wait = |slots: &Arc<Semaphore>, n: u32| {
            let slots = slots.clone();
            async move {
                match tokio::time::timeout(max_wait, slots.acquire_many(n)).await {
                    Ok(_) => 0,
                    Err(_) => (n as usize).saturating_sub(slots.available_permits()),
                }
            }
        };
        let (ordinary, background) = tokio::join!(
            wait(&self.task_semaphore, TASK_SLOTS),
            wait(&self.background_semaphore, self.config.background.slots),
        );
        ordinary + background
    }

    /// Copy the accounts and the whole ledger journal under a short database lock, release the
    /// lock, then run `f` on the copy. Everything runs on the blocking thread pool, so signature
    /// replay never stalls async workers or holds the database lock.
    pub async fn with_ledger_snapshot<R, F>(self: &Arc<Self>, f: F) -> ApiResult<R>
    where
        F: FnOnce(&AppState, &[Account], &[LedgerEntry]) -> R + Send + 'static,
        R: Send + 'static,
    {
        let state = self.clone();
        tokio::task::spawn_blocking(move || {
            let (accounts, entries) = {
                let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                let accounts = db::list_accounts(&conn)
                    .map_err(|e| ApiError::internal("ledger_snapshot_accounts", e))?;
                let entries = db::list_ledger_entries(&conn, None)
                    .map_err(|e| ApiError::internal("ledger_snapshot_entries", e))?;
                (accounts, entries)
            };
            Ok(f(&state, &accounts, &entries))
        })
        .await
        .map_err(|e| ApiError::internal("ledger_snapshot_join", e))?
    }

    /// Copy the BFT chain and the validator keys under a short database lock, release the lock,
    /// then run `f` on the copy on the blocking thread pool. A stored block that cannot be read is
    /// reported through `Err(description)` so callers can show the chain as invalid.
    pub async fn with_bft_snapshot<R, F>(self: &Arc<Self>, f: F) -> ApiResult<R>
    where
        F: FnOnce(&AppState, Result<&[BftBlock], &str>, &BTreeMap<String, String>) -> R
            + Send
            + 'static,
        R: Send + 'static,
    {
        let state = self.clone();
        tokio::task::spawn_blocking(move || {
            let (blocks, known) = {
                let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                let blocks = match db::list_bft_blocks(&conn, None) {
                    Ok(b) => Ok(b),
                    Err(e) if e.downcast_ref::<db::UnreadableRow>().is_some() => Err(e.to_string()),
                    Err(e) => return Err(ApiError::internal("bft_snapshot_blocks", e)),
                };
                let arms =
                    db::list_arms(&conn).map_err(|e| ApiError::internal("bft_snapshot_arms", e))?;
                let known: BTreeMap<String, String> =
                    arms.into_iter().map(|a| (a.id, a.public_key_hex)).collect();
                (blocks, known)
            };
            Ok(f(&state, blocks.as_deref().map_err(String::as_str), &known))
        })
        .await
        .map_err(|e| ApiError::internal("bft_snapshot_join", e))?
    }

    /// Verify the ledger hash chain, signatures, and balances off the async workers.
    pub async fn verify_ledger_offloaded(
        self: &Arc<Self>,
    ) -> ApiResult<octopai_ledger::LedgerInvariant> {
        self.with_ledger_snapshot(|st, accounts, entries| {
            verify_ledger(accounts, entries, &st.identity.ed25519.public_key_hex())
        })
        .await
    }

    /// Verify the whole BFT chain off the async workers. A stored block that cannot be read makes
    /// the report invalid instead of being skipped.
    pub async fn verify_bft_offloaded(self: &Arc<Self>) -> ApiResult<ChainVerifyReport> {
        self.with_bft_snapshot(|st, blocks, known| match blocks {
            Ok(blocks) => verify_chain(
                blocks,
                known,
                &st.identity.ed25519.public_key_hex(),
                &st.identity.pq_public_key_b64(),
            ),
            Err(problem) => ChainVerifyReport {
                valid: false,
                blocks_checked: 0,
                signatures_verified: 0,
                head_hash: String::new(),
                issues: vec![problem.to_string()],
            },
        })
        .await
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
        // Block topics are stored for good and shown to every workspace, so keep them short.
        if topic.is_empty() || topic.len() > MAX_BFT_TOPIC_BYTES {
            return Err(ApiError::bad_request("BFT topic must be 1 to 128 bytes."));
        }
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

            // Move what the arm's wallet can actually cover, and reduce the recorded stake by
            // exactly that amount, so stake and ledger never drift apart.
            let wallet = format!("acct:{}", slash.validator_id);
            let moved = if slash.slashed_ukex > 0 {
                let bal: i64 = tx
                    .query_row(
                        "SELECT balance_ukex FROM accounts WHERE id = ?1",
                        params![wallet],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(|e| ApiError::internal("slash_balance", e))?
                    .unwrap_or(0);
                slash.slashed_ukex.min(bal).max(0)
            } else {
                0
            };
            tx.execute(
                "UPDATE arms SET status = 'quarantined',
                                 circuit_state = 'open',
                                 stake_ukex = MAX(0, stake_ukex - ?1),
                                 fault_mode = 'none'
                 WHERE id = ?2",
                params![moved, slash.validator_id],
            )
            .map_err(|e| ApiError::internal("quarantine_arm", e))?;
            let trust = &self.config.trust;
            db::adjust_arm_trust_in_tx(tx, &slash.validator_id, trust.slash_delta, trust)
                .map_err(|e| ApiError::internal("slash_trust", e))?;

            if moved > 0 {
                db::post_ledger_entry_in_tx(
                    tx,
                    &self.identity.ed25519,
                    &wallet,
                    db::ACCT_SLASH_POOL,
                    moved,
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
                    "moved_ukex": moved,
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
    ///
    /// Every call checks in SQL that balances sum to zero. The full replay (hash chain, Ed25519
    /// signatures, and every balance against the journal) is cached, keyed by the entry count,
    /// the head entry, and a digest of all account balances. The cached result is used for at
    /// most [`LEDGER_HEALTH_MAX_AGE`]; after that the next call replays everything again, so a
    /// change to any older row is noticed within that time even if no new entry is posted. A
    /// changed balance is noticed on the next call. The database lock is released before the
    /// replay runs.
    pub fn fast_ledger_health(&self) -> ApiResult<(usize, bool, String)> {
        self.ledger_health_with_max_age(LEDGER_HEALTH_MAX_AGE)
    }

    /// [`Self::fast_ledger_health`] with an explicit limit on how old a cached result may be.
    ///
    /// Only one full verification runs at a time. Callers that arrive while one is running wait
    /// for it and reuse its result if it still matches the ledger. Lock order is `verify_gate`,
    /// then `db`, then `ledger_cache`; the database lock is never held while waiting for the
    /// gate or while signatures are replayed. This function blocks, so async handlers call it
    /// from the blocking thread pool.
    pub fn ledger_health_with_max_age(
        &self,
        max_age: Duration,
    ) -> ApiResult<(usize, bool, String)> {
        if let Some(hit) = self.cached_ledger_health(max_age)? {
            return Ok(hit);
        }
        let _one_at_a_time = self.verify_gate.lock().unwrap_or_else(|e| e.into_inner());
        // Another caller may have finished the same verification while this one waited.
        let (fp, accounts, entries) = {
            let conn = self.db.lock().unwrap_or_else(|e| e.into_inner());
            let fp = LedgerFingerprint::read(&conn)?;
            if let Some(chain_valid) = self.cache_lookup(&fp, max_age) {
                return Ok(fp.health(chain_valid));
            }
            let accounts =
                db::list_accounts(&conn).map_err(|e| ApiError::internal("status_acct", e))?;
            let entries = db::list_ledger_entries(&conn, None)
                .map_err(|e| ApiError::internal("status_entries", e))?;
            (fp, accounts, entries)
        };

        let inv = verify_ledger(&accounts, &entries, &self.identity.ed25519.public_key_hex());
        self.ledger_verifications
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        {
            let mut guard = self.ledger_cache.lock().unwrap_or_else(|e| e.into_inner());
            *guard = Some(CachedLedgerCheck {
                entries_count: fp.entries_count,
                max_seq: fp.max_seq,
                head_hash: fp.head_hash.clone(),
                accounts_digest: fp.accounts_digest.clone(),
                chain_valid: inv.chain_valid,
                verified_at: Instant::now(),
            });
        }
        Ok((
            inv.entries_count,
            fp.sum_bal == 0 && inv.balanced && inv.chain_valid,
            inv.head_hash,
        ))
    }

    /// Number of full ledger verifications run for the health check since the node started.
    pub fn ledger_verification_count(&self) -> u64 {
        self.ledger_verifications
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    fn cache_lookup(&self, fp: &LedgerFingerprint, max_age: Duration) -> Option<bool> {
        let guard = self.ledger_cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().and_then(|c| {
            (c.entries_count == fp.entries_count
                && c.max_seq == fp.max_seq
                && c.head_hash == fp.head_hash
                && c.accounts_digest == fp.accounts_digest
                && c.verified_at.elapsed() < max_age)
                .then_some(c.chain_valid)
        })
    }

    fn cached_ledger_health(&self, max_age: Duration) -> ApiResult<Option<(usize, bool, String)>> {
        let conn = self.db.lock().unwrap_or_else(|e| e.into_inner());
        let fp = LedgerFingerprint::read(&conn)?;
        Ok(self
            .cache_lookup(&fp, max_age)
            .map(|chain_valid| fp.health(chain_valid)))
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
    let csrf_header = if require_csrf_for_cookie {
        verify_csrf(state, headers)?;
        headers
            .get("x-csrf-token")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    } else {
        None
    };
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
        String,
    );
    let row: Option<SessionRow> = conn
        .query_row(
            "SELECT u.id, u.username, u.display_name, u.role, u.workspace_id, u.wallet_id, u.created_at,
                    u.active, s.last_seen_unix, s.expires_at_unix, s.csrf_hash
             FROM sessions s
             JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ?1",
            params![token_hash],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                ))
            },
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
        csrf_hash,
    )) = row
    else {
        return Err(ApiError::unauthorized(
            "Session expired or invalid. Please sign in.",
        ));
    };
    let idle_expired = now - last_seen > state.config.security.session_idle_seconds;
    if active == 0 || now >= expires_at || idle_expired {
        if let Err(e) = conn.execute(
            "DELETE FROM sessions WHERE token_hash = ?1",
            params![token_hash],
        ) {
            tracing::warn!(error = %e, "failed to prune expired session during authentication");
        }
        return Err(ApiError::unauthorized(
            "Session expired. Please sign in again.",
        ));
    }
    if let Some(header_tok) = csrf_header {
        let presented_hash = blake3_hex(header_tok.as_bytes());
        if csrf_hash.is_empty() || !ct_eq(csrf_hash.as_bytes(), presented_hash.as_bytes()) {
            return Err(ApiError::csrf());
        }
    }
    if let Err(e) = conn.execute(
        "UPDATE sessions SET last_seen_unix = ?1 WHERE token_hash = ?2",
        params![now, token_hash],
    ) {
        tracing::warn!(error = %e, "failed to update session last_seen_unix");
    }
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

/// Defense-in-depth workspace guard for node-wide operator/admin configuration routes.
pub fn require_default_workspace(user: &AuthUser, action: &str) -> ApiResult<()> {
    if user.workspace_id != db::DEFAULT_WORKSPACE {
        return Err(ApiError::forbidden(format!(
            "{action} is restricted to the default workspace."
        )));
    }
    Ok(())
}

fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        IpAddr::V4(_) => ip,
    }
}

fn ip_matches_cidr(ip: IpAddr, entry: &str) -> bool {
    let Some((net, prefix)) = crate::config::parse_trusted_proxy(entry) else {
        return false;
    };
    let prefix = u32::from(prefix);
    let v6_match = |a: std::net::Ipv6Addr, b: std::net::Ipv6Addr| {
        let mask = if prefix == 0 {
            0u128
        } else {
            u128::MAX << (128 - prefix)
        };
        (u128::from(a) & mask) == (u128::from(b) & mask)
    };
    // `net` is already normalised by `parse_trusted_proxy` (including IPv4-mapped `::ffff:`
    // entries with prefix >= 96); non-mapped IPv6 ranges match IPv6 peers only.
    match (canonical_ip(ip), net) {
        (IpAddr::V4(a), IpAddr::V4(b)) if prefix <= 32 => {
            let mask = if prefix == 0 {
                0u32
            } else {
                u32::MAX << (32 - prefix)
            };
            (u32::from(a) & mask) == (u32::from(b) & mask)
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => v6_match(a, b),
        _ => false,
    }
}

fn ip_matches_trusted(ip: IpAddr, trusted_proxies: &[String]) -> bool {
    trusted_proxies.iter().any(|e| ip_matches_cidr(ip, e))
}

/// The rate-limit bucket for a client address. IPv4 clients are bucketed per address. IPv6
/// clients are bucketed per `/64`, the smallest block normally given to one customer, so a host
/// cannot get a fresh bucket by picking another address inside its own prefix.
pub fn rate_limit_key_for_ip(ip: IpAddr) -> String {
    match canonical_ip(ip) {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => {
            let prefix = Ipv6Addr::from(u128::from(v6) & (u128::MAX << 64));
            format!("{prefix}/64")
        }
    }
}

/// Derive the rate-limit client key. Only inspects `X-Forwarded-For` when `peer_ip` matches a
/// configured trusted reverse proxy (taking the rightmost untrusted hop); otherwise ignores
/// spoofable forwarding headers and buckets by peer address (or `"local"` in in-process tests).
/// See [`rate_limit_key_for_ip`] for how addresses map to buckets.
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
                            return rate_limit_key_for_ip(ip);
                        }
                    }
                }
            }
        }
        return rate_limit_key_for_ip(peer);
    }
    "local".to_string()
}

/// Hash of the credential on this request, using the same precedence as [`authenticate`]
/// (API key first, then session cookie). Used to re-check long-lived streams.
pub fn stream_credential(state: &AppState, headers: &HeaderMap) -> Option<StreamCredential> {
    if let Some(raw_key) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
    {
        return Some(StreamCredential::ApiKey(blake3_hex(raw_key.as_bytes())));
    }
    get_cookie(headers, state.session_cookie_name())
        .map(|token| StreamCredential::Session(blake3_hex(token.as_bytes())))
}

/// Whether a credential captured by [`stream_credential`] would still be accepted now: the user
/// is active and the session has not been ended or expired, or the API key has not been revoked.
/// A database error counts as "no", so a stream never outlives a check it could not make.
pub fn credential_is_live(state: &AppState, cred: &StreamCredential) -> bool {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    match cred {
        StreamCredential::Session(token_hash) => {
            let now = Utc::now().timestamp();
            conn.query_row(
                "SELECT u.active, s.last_seen_unix, s.expires_at_unix
                 FROM sessions s JOIN users u ON u.id = s.user_id
                 WHERE s.token_hash = ?1",
                params![token_hash],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                },
            )
            .optional()
            .ok()
            .flatten()
            .is_some_and(|(active, last_seen, expires_at)| {
                active != 0
                    && now < expires_at
                    && now - last_seen <= state.config.security.session_idle_seconds
            })
        }
        StreamCredential::ApiKey(key_hash) => conn
            .query_row(
                "SELECT u.active, k.revoked
                 FROM api_keys k JOIN users u ON u.id = k.user_id
                 WHERE k.key_hash = ?1",
                params![key_hash],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional()
            .ok()
            .flatten()
            .is_some_and(|(active, revoked)| active != 0 && revoked == 0),
    }
}

/// Global security middleware:
/// - Strict HTTP method allow-list (`GET`, `HEAD`, `POST`, `OPTIONS`) — blocks `TRACE`, `PUT`, `DELETE`, etc.
/// - Strict CORS origin allow-list (never `*`) with unconditional `Vary: Origin`
/// - Per-client sliding-window rate limiting on `/api/*`, `/mcp`, `/a2a` (exempting `/healthz`, `/readyz`, `/metrics`)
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

    let is_rate_limited_route = path.starts_with("/api/") || path == "/mcp" || path == "/a2a";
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
    h.insert(header::VARY, HeaderValue::from_static("Origin"));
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
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limiter_evicts_expired_buckets_before_live_ones_within_prune_interval() {
        let rl = RateLimiter::new();
        let t0 = Instant::now();
        // Fill 9,000 buckets that exhaust their limit of 1 at t0 (they expire at t0 + 60s).
        for i in 0..9_000 {
            assert!(rl.allow_at(&format!("old-{i}"), 1, t0));
        }
        // Add a fresh prune-triggering timestamp at t0 + 58s (within 5s of t0 + 61s) and 1,000
        // live buckets at t0 + 58s (still below or at their limit at t0 + 61s).
        let t1 = t0 + Duration::from_secs(58);
        assert!(rl.allow_at("live-under", 10, t1));
        assert!(rl.allow_at("live-limited", 1, t1));
        assert!(!rl.allow_at("live-limited", 1, t1));
        for i in 0..998 {
            assert!(rl.allow_at(&format!("live-{i}"), 10, t1));
        }
        // Force `last_prune` to t1 so t2 (t1 + 3s) sits inside RATE_LIMIT_PRUNE_INTERVAL (5s).
        rl.inner.lock().unwrap().last_prune = Some(t1);
        assert_eq!(rl.tracked_keys(), MAX_RATE_LIMIT_BUCKETS);

        let t2 = t1 + Duration::from_secs(3); // t0 + 61s: all `old-*` buckets are now expired.
        assert!(rl.allow_at("newcomer", 10, t2));
        // Both live buckets survived because expired `old-*` buckets (even though their VecDeque
        // still holds 1 hit == limit) were ranked ahead of live ones.
        assert!(!rl.allow_at("live-limited", 1, t2));
        let guard = rl.inner.lock().unwrap();
        assert!(guard.buckets.contains_key("live-under"));
        let remaining_old = guard
            .buckets
            .keys()
            .filter(|k| k.starts_with("old-"))
            .count();
        assert_eq!(remaining_old, 8_000);
    }

    #[test]
    fn bucket_is_limited_at_respects_sliding_window() {
        let t0 = Instant::now();
        let window = Duration::from_secs(60);
        let b = Bucket {
            hits: VecDeque::from([t0, t0 + Duration::from_secs(30)]),
            last_seen: t0 + Duration::from_secs(30),
            limit: 2,
        };
        assert!(b.is_limited_at(t0 + Duration::from_secs(59), window));
        // Once the older hit ages out at t0 + 60s, only 1 of 2 hits remains inside the window.
        assert!(!b.is_limited_at(t0 + Duration::from_secs(60), window));
        assert!(b.has_live_hit(t0 + Duration::from_secs(89), window));
        assert!(!b.has_live_hit(t0 + Duration::from_secs(90), window));
    }
}
