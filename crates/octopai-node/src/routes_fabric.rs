//! Arms, cognitive task routing, BFT consensus, TOON/Graphlink codecs, 3-tier memory, and Wasm sandbox routes.

use crate::db;
use crate::error::{ApiError, ApiResult};
use crate::state::{
    authenticate, require_default_workspace, AppState, Role, SharedState, MAX_MEMORY_QUERY_BYTES,
    MEMORY_SEARCH_WAIT,
};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chrono::Utc;
use octopai_bft::{compute_quorum, FaultMode, GENESIS_HASH, PROTOCOL_NAME};
use octopai_codec::{
    context_delta, decode_toon, embed_text_local, encode_toon_report, graphlink_compress, QuantMode,
};
use octopai_crypto::{blake3_hex, Ed25519Identity};
use octopai_fabric::{score_arms, validate_upstream_url, RoutingStrategy};
use octopai_memory::{
    binary_quantize, decode_f32_blob, encode_f32_blob, item_tokens, search_memories,
    select_evictions, try_pack_archival, MemoryItem, MemorySearchResponse, MemoryStats, MemoryTier,
};
use octopai_sandbox::{
    execute_wasm, inspect_wasm, validate_wasm_limits, WasmModuleInfo, WasmRunRecord, MAX_WASM_BYTES,
};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Arms
// ---------------------------------------------------------------------------

pub async fn list_arms(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let _user = authenticate(state, &headers, Role::Viewer, false)?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let arms = db::list_arms(&conn).map_err(|e| ApiError::internal("list_arms", e))?;
            let healthy = arms.iter().filter(|a| a.status != "quarantined").count();
            let quarantined = arms.len().saturating_sub(healthy);
            let quorum = compute_quorum(arms.len(), healthy, quarantined);
            Ok(Json(json!({ "arms": arms, "quorum": quorum })))
        })
        .await
}

#[derive(Deserialize)]
pub struct ArmFaultReq {
    pub fault_mode: Option<String>,
    pub rehabilitate: Option<bool>,
}

pub async fn set_arm_fault(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ArmFaultReq>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let rehab = req.rehabilitate.unwrap_or(false);
            let min_role = if rehab { Role::Admin } else { Role::Operator };
            let user = authenticate(state, &headers, min_role, true)?;
            if user.workspace_id != db::DEFAULT_WORKSPACE {
                return Err(ApiError::forbidden(
                    "Only default-workspace operators may modify global arm fault state.",
                ));
            }
            let fm = match req.fault_mode.as_deref() {
                Some(s) => FaultMode::parse(s).ok_or_else(|| {
                    ApiError::bad_request(
                        "fault_mode must be none, equivocate, silent, or corrupt.",
                    )
                })?,
                None => FaultMode::None,
            };
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let changed = if rehab {
                conn.execute(
                    "UPDATE arms SET status = 'healthy', circuit_state = 'closed', fault_mode = 'none',
                                     trust_score = MIN(?3, MAX(trust_score, ?2))
                     WHERE id = ?1",
                    params![
                        id,
                        state.config.trust.rehabilitate_floor,
                        state.config.trust.max
                    ],
                )
            } else {
                conn.execute(
                    "UPDATE arms SET fault_mode = ?1 WHERE id = ?2",
                    params![fm.as_str(), id],
                )
            }
            .map_err(|e| ApiError::internal("arm_fault", e))?;
            if changed == 0 {
                return Err(ApiError::not_found("Arm not found."));
            }
            let detail = if rehab {
                "rehabilitated".to_string()
            } else {
                format!("fault_mode={}", fm.as_str())
            };
            db::record_audit(
                &conn,
                &user.username,
                user.role.as_str(),
                &user.workspace_id,
                "arm.update",
                &id,
                "ok",
                &detail,
            );
            state.emit_event(
                &conn,
                &format!("octopai/{}/arm/{id}/state", state.config.node.fabric_name),
                "mesh",
                json!({ "arm_id": id, "fault_mode": fm.as_str(), "rehabilitated": rehab }),
            );
            let arms = db::list_arms(&conn).map_err(|e| ApiError::internal("list_arms", e))?;
            let arm = arms.into_iter().find(|a| a.id == id);
            Ok(Json(json!({ "arm": arm })))
        })
        .await
}

#[derive(Deserialize)]
pub struct CreateArmReq {
    pub name: String,
    pub emoji: Option<String>,
    pub role: String,
    pub specialty: String,
    pub accent: Option<String>,
    pub tier: Option<String>,
    pub capabilities: Vec<String>,
    pub base_cost_ukex: i64,
    pub endpoint_url: Option<String>,
}

pub async fn create_arm(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<CreateArmReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    state
        .run_blocking(move |state| {
            let admin = authenticate(state, &headers, Role::Admin, true)?;
            require_default_workspace(&admin, "Registering arms")?;
            let name = req.name.trim();
            if name.is_empty() || name.len() > 40 {
                return Err(ApiError::bad_request(
                    "Arm name must be 1 to 40 characters.",
                ));
            }
            if !(1..=100_000_000).contains(&req.base_cost_ukex) {
                return Err(ApiError::bad_request(
                    "base_cost_ukex must be between 1 and 100,000,000.",
                ));
            }
            let tier = req.tier.as_deref().unwrap_or("edge");
            if !matches!(tier, "edge" | "core" | "enclave" | "cloud") {
                return Err(ApiError::bad_request(
                    "tier must be edge, core, enclave, or cloud.",
                ));
            }
            // Persisted-only metadata in v2.0.0; any future outbound dialer MUST use
            // `octopai_fabric::resolve_and_pin_client` to prevent DNS rebinding SSRF.
            let endpoint = match req
                .endpoint_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(u) => {
                    validate_upstream_url(u, state.config.security.allow_private_upstreams)
                        .map_err(|e| ApiError::bad_request(e.to_string()))?;
                    Some(u.to_string())
                }
                None => None,
            };
            let slug: String = name
                .to_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect::<String>()
                .trim_matches('-')
                .to_string();
            let id = format!(
                "arm-{}-{}",
                if slug.is_empty() { "node" } else { &slug },
                &Uuid::new_v4().simple().to_string()[..4]
            );
            let wallet_id = format!("acct:{id}");
            let emoji = req.emoji.unwrap_or_else(|| "🐙".into());
            let accent = req
                .accent
                .filter(|s| s.starts_with('#') && s.len() == 7)
                .unwrap_or_else(|| "#0D9488".into());
            let caps: Vec<String> = req
                .capabilities
                .into_iter()
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty())
                .take(12)
                .collect();
            if caps.is_empty() {
                return Err(ApiError::bad_request("Provide at least one capability."));
            }
            let arm_key = Ed25519Identity::generate();
            let sealed = state
                .secret_box
                .seal(
                    arm_key.seed_bytes().as_ref(),
                    format!("arm:{id}").as_bytes(),
                )
                .map_err(|e| ApiError::internal("seal_arm", e))?;
            let now = Utc::now().to_rfc3339();
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let tx = conn
                .unchecked_transaction()
                .map_err(|e| ApiError::internal("arm_tx", e))?;
            tx.execute(
                "INSERT INTO accounts (id, label, kind, workspace_id, balance_ukex, allow_negative, updated_at)
                 VALUES (?1, ?2, 'arm', ?3, 0, 0, ?4)",
                params![wallet_id, format!("{name} Arm Wallet"), db::DEFAULT_WORKSPACE, now],
            )
            .map_err(|e| ApiError::internal("arm_acct", e))?;
            db::post_ledger_entry_in_tx(
                &tx,
                &state.identity.ed25519,
                db::ACCT_RESERVE,
                &wallet_id,
                10_000_000,
                "genesis",
                &format!("Initial stake allocation: {name} (10 KEX)"),
                Some(&id),
                None,
            )
            .map_err(|e| ApiError::internal("arm_stake_alloc", e))?;
            let initial_trust = 0.90_f64.clamp(state.config.trust.min, state.config.trust.max);
            tx.execute(
                "INSERT INTO arms (id, name, emoji, role, specialty, accent, tier, did, public_key_hex, sealed_seed,
                                   capabilities_json, status, trust_score, base_cost_ukex, stake_ukex, wallet_id, endpoint_url, sort_order)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'healthy', ?15, ?12, 10000000, ?13, ?14, 200)",
                params![
                    id, name, emoji, req.role.trim().to_lowercase(), req.specialty.trim(),
                    accent, tier, arm_key.did_key(), arm_key.public_key_hex(), sealed,
                    serde_json::to_string(&caps).unwrap_or_else(|_| "[]".into()),
                    req.base_cost_ukex, wallet_id, endpoint, initial_trust
                ],
            )
            .map_err(|e| ApiError::internal("arm_ins", e))?;
            db::seed_arm_briefs(&tx).map_err(|e| ApiError::internal("arm_brief_seed", e))?;
            db::record_audit(
                &tx,
                &admin.username,
                "admin",
                &admin.workspace_id,
                "arm.create",
                &id,
                "ok",
                name,
            );
            tx.commit()
                .map_err(|e| ApiError::internal("arm_commit", e))?;
            let arm = db::list_arms(&conn)
                .map_err(|e| ApiError::internal("list_arms", e))?
                .into_iter()
                .find(|a| a.id == id);
            Ok((StatusCode::CREATED, Json(json!({ "arm": arm }))))
        })
        .await
}

// ---------------------------------------------------------------------------
// Cognitive Router & Tasks
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct PreviewRouteReq {
    pub prompt: String,
    pub capability: Option<String>,
    pub strategy: Option<RoutingStrategy>,
    pub max_budget_ukex: Option<i64>,
}

pub async fn preview_route(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<PreviewRouteReq>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let _user = authenticate(state, &headers, Role::Viewer, true)?;
            let cap = crate::pipeline::resolve_capability(req.capability.as_deref(), &req.prompt)?;
            let strategy = req.strategy.unwrap_or_default();
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let arms = db::list_arms(&conn).map_err(|e| ApiError::internal("prev_arms", e))?;
            let candidates = score_arms(&arms, &cap, strategy, req.max_budget_ukex);
            Ok(Json(json!({
                "inferred_capability": cap,
                "strategy": strategy.as_str(),
                "candidates": candidates,
            })))
        })
        .await
}

pub use crate::pipeline::{execute_routed_task, RouteTaskReq};

pub async fn route_task(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<RouteTaskReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let user = state
        .run_blocking(move |state| authenticate(state, &headers, Role::Agent, true))
        .await?;
    let res = execute_routed_task(&state, &user, req).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

/// Start a task and answer at once with its record. `202` for a new task, `200` when the
/// `Idempotency-Key` was used before.
pub async fn submit_task(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<RouteTaskReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let key = match headers.get("idempotency-key") {
        Some(v) => Some(
            v.to_str()
                .map_err(|_| {
                    ApiError::bad_request(
                        "Idempotency-Key must contain only visible ASCII characters.",
                    )
                })?
                .to_string(),
        ),
        None => None,
    };
    let user = state
        .run_blocking(move |state| authenticate(state, &headers, Role::Agent, true))
        .await?;
    let (task, is_new) = crate::pipeline::submit_task(&state, &user, req, key.as_deref()).await?;
    let status = if is_new {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(json!({ "task": task }))))
}

pub async fn cancel_task(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let user = state
        .run_blocking(move |state| authenticate(state, &headers, Role::Agent, true))
        .await?;
    let task = crate::pipeline::cancel_task(&state, &user, &id).await?;
    Ok(Json(json!({ "task": task })))
}

#[derive(Deserialize)]
pub struct ListQuery {
    pub limit: Option<usize>,
}

pub async fn list_tasks(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            let lim = q.limit.unwrap_or(50).clamp(1, 200) as i64;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let total: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM tasks WHERE workspace_id = ?1",
                    params![user.workspace_id],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            let mut stmt = conn
                .prepare("SELECT record_json FROM tasks WHERE workspace_id = ?1 ORDER BY created_at DESC LIMIT ?2")
                .map_err(|e| ApiError::internal("tasks_q", e))?;
            let tasks: Vec<Value> = stmt
                .query_map(params![user.workspace_id, lim], |r| r.get::<_, String>(0))
                .map_err(|e| ApiError::internal("tasks_m", e))?
                .filter_map(Result::ok)
                .filter_map(|s| serde_json::from_str(&s).ok())
                .collect();
            Ok(Json(json!({ "tasks": tasks, "total": total })))
        })
        .await
}

pub async fn get_task(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let row: Option<(String, String, Option<String>)> = conn
                .query_row(
                    "SELECT record_json, candidates_json, bft_round_json FROM tasks WHERE id = ?1 AND workspace_id = ?2",
                    params![id, user.workspace_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(|e| ApiError::internal("task_get", e))?;
            let Some((rec, cands, rnd)) = row else {
                return Err(ApiError::not_found("Task not found."));
            };
            Ok(Json(json!({
                "task": serde_json::from_str::<Value>(&rec).unwrap_or(Value::Null),
                "candidates": serde_json::from_str::<Value>(&cands).unwrap_or_else(|_| json!([])),
                "bft_round": rnd.and_then(|s| serde_json::from_str::<Value>(&s).ok()),
            })))
        })
        .await
}

// ---------------------------------------------------------------------------
// BFT Consensus
// ---------------------------------------------------------------------------

pub async fn bft_status(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let _user = authenticate(state, &headers, Role::Viewer, false)?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let arms = db::list_arms(&conn).map_err(|e| ApiError::internal("bft_arms", e))?;
            let healthy = arms.iter().filter(|a| a.status != "quarantined").count();
            let quarantined = arms.len().saturating_sub(healthy);
            let quorum = compute_quorum(arms.len(), healthy, quarantined);
            let recent_blocks = db::list_bft_blocks(&conn, Some(25))
                .map_err(|e| ApiError::internal("bft_blocks", e))?;
            let (height, head_hash) = recent_blocks
                .first()
                .map(|b| (b.height, b.block_hash.clone()))
                .unwrap_or((0, GENESIS_HASH.to_string()));
            let slashes =
                db::list_slashes(&conn, 50).map_err(|e| ApiError::internal("bft_sl", e))?;
            Ok(Json(json!({
                "height": height,
                "head_hash": head_hash,
                "protocol": PROTOCOL_NAME,
                "validators": arms,
                "quorum": quorum,
                "recent_blocks": recent_blocks,
                "slashing_evidence": slashes,
            })))
        })
        .await
}

#[derive(Deserialize)]
pub struct BftProposeReq {
    pub topic: String,
    pub payload: String,
    pub inject_faults: Option<BTreeMap<String, FaultMode>>,
}

pub async fn bft_propose(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<BftProposeReq>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Operator, true)?;
            if user.workspace_id != db::DEFAULT_WORKSPACE {
                return Err(ApiError::forbidden(
                    "Only default-workspace operators may propose global BFT rounds.",
                ));
            }
            let topic = req.topic.trim();
            if topic.is_empty() || topic.len() > 120 || topic.chars().any(char::is_control) {
                return Err(ApiError::bad_request(
                    "Topic must be 1 to 120 characters with no control characters.",
                ));
            }
            if req.payload.is_empty() || req.payload.len() > 64_000 {
                return Err(ApiError::bad_request("Payload must be 1 to 64,000 bytes."));
            }
            let (outcome, events) = {
                let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                let tx = conn
                    .unchecked_transaction()
                    .map_err(|e| ApiError::internal("bft_tx", e))?;
                let (outcome, events) = state.execute_bft_and_persist_in_tx(
                    &tx,
                    topic,
                    &req.payload,
                    req.inject_faults.as_ref(),
                )?;
                db::record_audit(
                    &tx,
                    &user.username,
                    user.role.as_str(),
                    &user.workspace_id,
                    "bft.propose",
                    topic,
                    if outcome.committed {
                        "committed"
                    } else {
                        "quorum_failed"
                    },
                    &format!("slashes={}", outcome.new_slashes.len()),
                );
                tx.commit()
                    .map_err(|e| ApiError::internal("bft_commit", e))?;
                (outcome, events)
            };
            state.broadcast_events(&events);
            Ok(Json(serde_json::to_value(outcome).unwrap_or(Value::Null)))
        })
        .await
}

pub async fn bft_verify(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| authenticate(state, &headers, Role::Viewer, false))
        .await?;
    let rep = state.verify_bft_offloaded().await?;
    Ok(Json(serde_json::to_value(rep).unwrap_or(Value::Null)))
}

// ---------------------------------------------------------------------------
// Codecs: TOON & Graphlink v2
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn record_codec(
    state: &AppState,
    ws: &str,
    kind: &str,
    mode: &str,
    raw_bytes: usize,
    compressed_bytes: usize,
    saved_pct: f64,
    elapsed_us: u64,
) {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    if let Err(e) = conn.execute(
        "INSERT INTO codec_history (id, workspace_id, kind, mode, raw_bytes, compressed_bytes, saved_pct, elapsed_us, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            format!("cdc_{}", Uuid::new_v4().simple()),
            ws,
            kind,
            mode,
            raw_bytes as i64,
            compressed_bytes as i64,
            saved_pct,
            elapsed_us as i64,
            Utc::now().to_rfc3339(),
        ],
    ) {
        tracing::warn!(error = %e, kind, "failed to record codec_history entry");
    }
}

#[derive(Deserialize)]
pub struct ToonEncodeReq {
    pub data: Value,
}

pub async fn toon_encode(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<ToonEncodeReq>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Operator, true)?;
            let rep = encode_toon_report(&req.data);
            record_codec(
                state,
                &user.workspace_id,
                "toon",
                "lossless",
                rep.json_bytes,
                rep.toon_bytes,
                rep.bytes_saved_pct,
                rep.elapsed_us,
            );
            Ok(Json(serde_json::to_value(rep).unwrap_or(Value::Null)))
        })
        .await
}

#[derive(Deserialize)]
pub struct ToonDecodeReq {
    pub toon: String,
}

pub async fn toon_decode(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<ToonDecodeReq>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let _user = authenticate(state, &headers, Role::Operator, true)?;
            if req.toon.len() > 262_144 {
                return Err(ApiError::bad_request("TOON input exceeds 256 KiB limit."));
            }
            let start = Instant::now();
            let data = decode_toon(&req.toon).map_err(|e| ApiError::bad_request(e.to_string()))?;
            Ok(Json(
                json!({ "data": data, "elapsed_us": start.elapsed().as_micros() as u64 }),
            ))
        })
        .await
}

#[derive(Deserialize)]
pub struct GraphlinkReq {
    pub baseline: Vec<f32>,
    pub current: Vec<f32>,
    pub epsilon: Option<f32>,
    pub mode: Option<QuantMode>,
    pub max_keep_ratio: Option<f32>,
}

pub async fn graphlink_compress_route(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<GraphlinkReq>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Operator, true)?;
            let mode = req.mode.unwrap_or(QuantMode::I8);
            let eps = req.epsilon.unwrap_or(0.01);
            let (_, rep) =
                graphlink_compress(&req.baseline, &req.current, eps, mode, req.max_keep_ratio)
                    .map_err(|e| ApiError::bad_request(e.to_string()))?;
            record_codec(
                state,
                &user.workspace_id,
                "graphlink",
                mode.as_str(),
                rep.raw_bytes,
                rep.compressed_bytes,
                rep.saved_pct,
                rep.encode_us,
            );
            Ok(Json(serde_json::to_value(rep).unwrap_or(Value::Null)))
        })
        .await
}

#[derive(Deserialize)]
pub struct ContextDeltaReq {
    pub previous_text: String,
    pub current_text: String,
    pub epsilon: Option<f32>,
    pub mode: Option<QuantMode>,
}

pub async fn graphlink_context_delta(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<ContextDeltaReq>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Operator, true)?;
            if req.previous_text.len() > 100_000 || req.current_text.len() > 100_000 {
                return Err(ApiError::bad_request("Text exceeds 100 KB limit."));
            }
            let mode = req.mode.unwrap_or(QuantMode::I8);
            let eps = req.epsilon.unwrap_or(0.02);
            let rep = context_delta(&req.previous_text, &req.current_text, eps, mode)
                .map_err(|e| ApiError::bad_request(e.to_string()))?;
            record_codec(
                state,
                &user.workspace_id,
                "context-delta",
                mode.as_str(),
                rep.vector_stats.raw_bytes,
                rep.vector_stats.compressed_bytes,
                rep.vector_stats.saved_pct,
                rep.vector_stats.encode_us,
            );
            Ok(Json(serde_json::to_value(rep).unwrap_or(Value::Null)))
        })
        .await
}

pub async fn codec_history(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let mut stmt = conn
                .prepare(
                    "SELECT id, kind, mode, raw_bytes, compressed_bytes, saved_pct, elapsed_us, created_at
                     FROM codec_history WHERE workspace_id = ?1 ORDER BY created_at DESC LIMIT 30",
                )
                .map_err(|e| ApiError::internal("cdc_q", e))?;
            let runs: Vec<Value> = stmt
                .query_map(params![user.workspace_id], |r| {
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "kind": r.get::<_, String>(1)?,
                        "mode": r.get::<_, String>(2)?,
                        "raw_bytes": r.get::<_, i64>(3)?,
                        "compressed_bytes": r.get::<_, i64>(4)?,
                        "saved_pct": r.get::<_, f64>(5)?,
                        "elapsed_us": r.get::<_, i64>(6)?,
                        "created_at": r.get::<_, String>(7)?,
                    }))
                })
                .map_err(|e| ApiError::internal("cdc_m", e))?
                .filter_map(Result::ok)
                .collect();
            Ok(Json(json!({ "runs": runs })))
        })
        .await
}

// ---------------------------------------------------------------------------
// 3-Tier OS-Paged Cognitive Memory
// ---------------------------------------------------------------------------

pub type IndexedMemory = (MemoryItem, Vec<f32>, Vec<u8>);

pub fn load_workspace_memories(
    conn: &rusqlite::Connection,
    workspace_id: &str,
    tier_filter: Option<&[String]>,
) -> anyhow::Result<Vec<IndexedMemory>> {
    let mut stmt = conn.prepare(
        "SELECT id, workspace_id, title, content, tier, tags_json, salience, token_count,
                raw_bytes, stored_bytes, embedding_blob, binary_code, access_count, created_at, updated_at
         FROM memories WHERE workspace_id = ?1 ORDER BY updated_at DESC LIMIT 2000",
    )?;
    let rows = stmt.query_map(params![workspace_id], |r| {
        let tier_s: String = r.get(4)?;
        let tags_s: String = r.get(5)?;
        let emb: Vec<u8> = r.get(10)?;
        let bin: Vec<u8> = r.get(11)?;
        let item = MemoryItem {
            id: r.get(0)?,
            workspace_id: r.get(1)?,
            title: r.get(2)?,
            content: r.get(3)?,
            tier: MemoryTier::parse(&tier_s).unwrap_or(MemoryTier::Semantic),
            tags: serde_json::from_str(&tags_s).unwrap_or_default(),
            salience: r.get(6)?,
            token_count: r.get::<_, i64>(7)? as usize,
            raw_bytes: r.get::<_, i64>(8)? as usize,
            stored_bytes: r.get::<_, i64>(9)? as usize,
            access_count: r.get(12)?,
            created_at: r.get(13)?,
            updated_at: r.get(14)?,
        };
        Ok((item, decode_f32_blob(&emb), bin))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let triple = row?;
        if let Some(tf) = tier_filter {
            if !tf.is_empty() && !tf.iter().any(|t| t == triple.0.tier.as_str()) {
                continue;
            }
        }
        out.push(triple);
    }
    Ok(out)
}

/// A workspace's memory items without their embeddings, newest first.
pub fn load_workspace_memory_items(
    conn: &rusqlite::Connection,
    workspace_id: &str,
) -> anyhow::Result<Vec<MemoryItem>> {
    let mut stmt = conn.prepare(
        "SELECT id, workspace_id, title, content, tier, tags_json, salience, token_count,
                raw_bytes, stored_bytes, access_count, created_at, updated_at
         FROM memories WHERE workspace_id = ?1 ORDER BY updated_at DESC LIMIT 2000",
    )?;
    let rows = stmt.query_map(params![workspace_id], |r| {
        let tier_s: String = r.get(4)?;
        let tags_s: String = r.get(5)?;
        Ok(MemoryItem {
            id: r.get(0)?,
            workspace_id: r.get(1)?,
            title: r.get(2)?,
            content: r.get(3)?,
            tier: MemoryTier::parse(&tier_s).unwrap_or(MemoryTier::Semantic),
            tags: serde_json::from_str(&tags_s).unwrap_or_default(),
            salience: r.get(6)?,
            token_count: r.get::<_, i64>(7)? as usize,
            raw_bytes: r.get::<_, i64>(8)? as usize,
            stored_bytes: r.get::<_, i64>(9)? as usize,
            access_count: r.get(10)?,
            created_at: r.get(11)?,
            updated_at: r.get(12)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub async fn list_memory(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            // Copy the rows (no embeddings) under the lock, then count and serialise after releasing it.
            let (items, has_qdrant) = {
                let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                let items = load_workspace_memory_items(&conn, &user.workspace_id)
                    .map_err(|e| ApiError::internal("mem_list", e))?;
                let has_qdrant: i64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM providers WHERE kind = 'qdrant'",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                (items, has_qdrant)
            };
            let working_count = items
                .iter()
                .filter(|i| i.tier == MemoryTier::Working)
                .count();
            let working_tokens: usize = items
                .iter()
                .filter(|i| i.tier == MemoryTier::Working)
                .map(|i| i.token_count)
                .sum();
            let semantic_count = items
                .iter()
                .filter(|i| i.tier == MemoryTier::Semantic)
                .count();
            let archival_count = items
                .iter()
                .filter(|i| i.tier == MemoryTier::Archival)
                .count();
            let archival_saved_bytes: i64 = items
                .iter()
                .filter(|i| i.tier == MemoryTier::Archival)
                .map(|i| (i.raw_bytes as i64) - (i.stored_bytes as i64))
                .sum();
            let stats = MemoryStats {
                working_count,
                working_tokens,
                working_budget_tokens: state.config.memory.working_budget_tokens,
                semantic_count,
                archival_count,
                total_count: items.len(),
                archival_saved_bytes,
                qdrant_bridge: if has_qdrant > 0 {
                    "configured"
                } else {
                    "not_configured"
                }
                .into(),
            };
            Ok(Json(json!({ "items": items, "stats": stats })))
        })
        .await
}

#[derive(Deserialize)]
pub struct CreateMemoryReq {
    pub title: String,
    pub content: String,
    pub tier: Option<MemoryTier>,
    pub tags: Option<Vec<String>>,
    pub salience: Option<f64>,
}

pub fn insert_memory_inner(
    state: &AppState,
    workspace_id: &str,
    req: CreateMemoryReq,
) -> ApiResult<(MemoryItem, Vec<String>)> {
    let title = req.title.trim().to_string();
    let content = req.content.trim().to_string();
    if title.is_empty() || title.len() > 200 {
        return Err(ApiError::bad_request("Title must be 1 to 200 characters."));
    }
    if content.is_empty() || content.len() > 64_000 {
        return Err(ApiError::bad_request(
            "Content must be 1 to 64,000 characters.",
        ));
    }
    let tier = req.tier.unwrap_or(MemoryTier::Working);
    let tags: Vec<String> = req
        .tags
        .unwrap_or_default()
        .into_iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .take(12)
        .collect();
    let salience = req.salience.unwrap_or(0.7).clamp(0.0, 1.0);
    let tokens = item_tokens(&title, &content);
    let emb = embed_text_local(&format!("{title} {content} {}", tags.join(" ")));
    let bin = binary_quantize(&emb);
    let (archival_blob, raw_bytes, stored_bytes) = if tier == MemoryTier::Archival {
        let (packed, raw_len) = try_pack_archival(&title, &content, &tags)
            .map_err(|e| ApiError::bad_request(e.to_string()))?;
        let plen = packed.len();
        (Some(packed), raw_len, plen)
    } else {
        let (_, raw_len) = try_pack_archival(&title, &content, &tags)
            .map_err(|e| ApiError::bad_request(e.to_string()))?;
        (None, raw_len, raw_len)
    };
    let id = format!("mem_{}", Uuid::new_v4().simple());
    let now = Utc::now().to_rfc3339();
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let (stored_items, stored_bytes_total): (i64, i64) = conn
        .query_row(
            "SELECT COUNT(*), COALESCE(SUM(raw_bytes), 0) FROM memories WHERE workspace_id = ?1",
            params![workspace_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| ApiError::internal("mem_quota", e))?;
    if stored_items >= db::MAX_MEMORIES_PER_WORKSPACE {
        return Err(ApiError::bad_request(
            "This workspace has reached its limit of 2,000 memory items. Delete some first.",
        ));
    }
    if stored_bytes_total.saturating_add(raw_bytes as i64) > db::MAX_MEMORY_BYTES_PER_WORKSPACE {
        return Err(ApiError::bad_request(
            "This workspace has reached its 16 MiB memory storage limit. Delete some items first.",
        ));
    }
    conn.execute(
        "INSERT INTO memories (id, workspace_id, title, content, tier, tags_json, salience, token_count,
                               raw_bytes, stored_bytes, embedding_blob, binary_code, archival_blob, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?14)",
        params![
            id,
            workspace_id,
            title,
            content,
            tier.as_str(),
            serde_json::to_string(&tags).unwrap_or_else(|_| "[]".into()),
            salience,
            tokens as i64,
            raw_bytes as i64,
            stored_bytes as i64,
            encode_f32_blob(&emb),
            bin.to_vec(),
            archival_blob,
            now,
        ],
    )
    .map_err(|e| ApiError::internal("mem_ins", e))?;

    let mut evicted = Vec::new();
    if tier == MemoryTier::Working {
        let working: Vec<MemoryItem> =
            load_workspace_memories(&conn, workspace_id, Some(&["working".into()]))
                .unwrap_or_default()
                .into_iter()
                .map(|(i, _, _)| i)
                .collect();
        evicted = select_evictions(&working, state.config.memory.working_budget_tokens, &id);
        for eid in &evicted {
            if let Err(e) = conn.execute(
                "UPDATE memories SET tier = 'semantic', updated_at = ?1 WHERE id = ?2 AND workspace_id = ?3",
                params![now, eid, workspace_id],
            ) {
                tracing::warn!(error = %e, memory_id = %eid, "failed to evict working memory item to semantic tier");
            }
        }
    }

    let item = MemoryItem {
        id,
        workspace_id: workspace_id.into(),
        title,
        content,
        tier,
        tags,
        salience,
        token_count: tokens,
        raw_bytes,
        stored_bytes,
        access_count: 0,
        created_at: now.clone(),
        updated_at: now,
    };
    Ok((item, evicted))
}

pub async fn create_memory(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<CreateMemoryReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Agent, true)?;
            let (item, evicted) = insert_memory_inner(state, &user.workspace_id, req)?;
            Ok((
                StatusCode::CREATED,
                Json(json!({ "item": item, "evicted_to_semantic": evicted })),
            ))
        })
        .await
}

/// Search a workspace's memories. The database lock is held only while the rows are copied, and
/// scoring runs on a blocking thread.
///
/// A search takes a slot before it copies anything and gives it back when scoring ends and the
/// copy is freed, even if the caller has gone away. With `max_wait`, a search that gets no slot in
/// that time is refused with `429`; without it, the search waits as long as it takes.
pub async fn search_workspace_memories(
    state: &SharedState,
    workspace_id: &str,
    tiers: Option<&[String]>,
    query: &str,
    top_k: usize,
    prefilter: bool,
    max_wait: Option<Duration>,
) -> ApiResult<MemorySearchResponse> {
    let slot = state.search_semaphore.clone().acquire_owned();
    let permit = match max_wait {
        Some(limit) => tokio::time::timeout(limit, slot)
            .await
            .map_err(|_| ApiError::memory_search_busy())?,
        None => slot.await,
    }
    .map_err(|e| ApiError::internal("mem_search_slot", e))?;
    let ws = workspace_id.to_string();
    let tiers_owned = tiers.map(<[String]>::to_vec);
    let query = query.to_string();
    state
        .run_blocking(move |state| {
            let items = {
                let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                load_workspace_memories(&conn, &ws, tiers_owned.as_deref())
                    .map_err(|e| ApiError::internal("mem_search", e))?
            };
            let resp = search_memories(&items, &query, top_k, prefilter);
            drop(items);
            drop(permit);
            Ok(resp)
        })
        .await
}

#[derive(Deserialize)]
pub struct SearchMemoryReq {
    pub query: String,
    pub top_k: Option<usize>,
    pub tiers: Option<Vec<String>>,
    pub use_binary_prefilter: Option<bool>,
}

pub async fn search_memory(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<SearchMemoryReq>,
) -> ApiResult<Json<Value>> {
    let user = state
        .run_blocking(move |state| authenticate(state, &headers, Role::Viewer, true))
        .await?;
    let q = req.query.trim();
    if q.is_empty() {
        return Err(ApiError::bad_request("Query cannot be empty."));
    }
    if q.len() > MAX_MEMORY_QUERY_BYTES {
        return Err(ApiError::bad_request(format!(
            "Query must be at most {MAX_MEMORY_QUERY_BYTES} bytes."
        )));
    }
    let resp = search_workspace_memories(
        &state,
        &user.workspace_id,
        req.tiers.as_deref(),
        q,
        req.top_k.unwrap_or(8),
        req.use_binary_prefilter.unwrap_or(true),
        Some(MEMORY_SEARCH_WAIT),
    )
    .await?;
    let hit_ids: Vec<String> = resp.results.iter().map(|h| h.item.id.clone()).collect();
    let ws = user.workspace_id;
    let _ = state
        .run_blocking(move |state| {
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            for hit_id in &hit_ids {
                if let Err(e) = conn.execute(
                    "UPDATE memories SET access_count = access_count + 1 WHERE id = ?1 AND workspace_id = ?2",
                    params![hit_id, ws],
                ) {
                    tracing::warn!(error = %e, memory_id = %hit_id, "failed to increment memory access_count");
                }
            }
            Ok(())
        })
        .await;
    Ok(Json(serde_json::to_value(resp).unwrap_or(Value::Null)))
}

#[derive(Deserialize)]
pub struct PageMemoryReq {
    pub target_tier: MemoryTier,
}

pub async fn page_memory(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<PageMemoryReq>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Agent, true)?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let row: Option<(String, String, String)> = conn
                .query_row(
                    "SELECT title, content, tags_json FROM memories WHERE id = ?1 AND workspace_id = ?2",
                    params![id, user.workspace_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(|e| ApiError::internal("mem_pg_get", e))?;
            let Some((title, content, tags_s)) = row else {
                return Err(ApiError::not_found("Memory item not found."));
            };
            let tags: Vec<String> = serde_json::from_str(&tags_s).unwrap_or_default();
            let (packed, raw_len) = try_pack_archival(&title, &content, &tags)
                .map_err(|e| ApiError::bad_request(e.to_string()))?;
            let (blob, stored_len) = if req.target_tier == MemoryTier::Archival {
                let l = packed.len();
                (Some(packed), l)
            } else {
                (None, raw_len)
            };
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "UPDATE memories SET tier = ?1, raw_bytes = ?2, stored_bytes = ?3, archival_blob = ?4, updated_at = ?5
                 WHERE id = ?6 AND workspace_id = ?7",
                params![req.target_tier.as_str(), raw_len as i64, stored_len as i64, blob, now, id, user.workspace_id],
            )
            .map_err(|e| ApiError::internal("mem_pg_upd", e))?;
            let mut evicted = Vec::new();
            if req.target_tier == MemoryTier::Working {
                let working: Vec<MemoryItem> =
                    load_workspace_memories(&conn, &user.workspace_id, Some(&["working".into()]))
                        .unwrap_or_default()
                        .into_iter()
                        .map(|(i, _, _)| i)
                        .collect();
                evicted = select_evictions(&working, state.config.memory.working_budget_tokens, &id);
                for eid in &evicted {
                    if let Err(e) = conn.execute(
                        "UPDATE memories SET tier = 'semantic', updated_at = ?1 WHERE id = ?2 AND workspace_id = ?3",
                        params![now, eid, user.workspace_id],
                    ) {
                        tracing::warn!(error = %e, memory_id = %eid, "failed to evict working memory item during paging");
                    }
                }
            }
            Ok(Json(json!({
                "ok": true,
                "id": id,
                "tier": req.target_tier.as_str(),
                "raw_bytes": raw_len,
                "stored_bytes": stored_len,
                "evicted_to_semantic": evicted,
            })))
        })
        .await
}

pub async fn delete_memory(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Operator, true)?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let changed = conn
                .execute(
                    "DELETE FROM memories WHERE id = ?1 AND workspace_id = ?2",
                    params![id, user.workspace_id],
                )
                .map_err(|e| ApiError::internal("mem_del", e))?;
            if changed == 0 {
                return Err(ApiError::not_found("Memory item not found."));
            }
            Ok(Json(json!({ "ok": true, "id": id })))
        })
        .await
}

// ---------------------------------------------------------------------------
// Fuel-Metered WebAssembly Sandbox
// ---------------------------------------------------------------------------

pub async fn sandbox_modules(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let mut stmt = conn
                .prepare(
                    "SELECT id, name, description, builtin, size_bytes, blake3, exports_json, created_at
                     FROM wasm_modules WHERE workspace_id = 'global' OR workspace_id = ?1
                     ORDER BY builtin DESC, created_at DESC",
                )
                .map_err(|e| ApiError::internal("wasm_q", e))?;
            let modules: Vec<WasmModuleInfo> = stmt
                .query_map(params![user.workspace_id], |r| {
                    let exp_s: String = r.get(6)?;
                    Ok(WasmModuleInfo {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        description: r.get(2)?,
                        builtin: r.get::<_, i64>(3)? != 0,
                        size_bytes: r.get::<_, i64>(4)? as usize,
                        blake3: r.get(5)?,
                        exports: serde_json::from_str(&exp_s).unwrap_or_default(),
                        created_at: r.get(7)?,
                    })
                })
                .map_err(|e| ApiError::internal("wasm_m", e))?
                .filter_map(Result::ok)
                .collect();

            let mut rstmt = conn
                .prepare("SELECT record_json FROM wasm_runs WHERE workspace_id = ?1 ORDER BY created_at DESC LIMIT 30")
                .map_err(|e| ApiError::internal("wasm_rq", e))?;
            let runs: Vec<WasmRunRecord> = rstmt
                .query_map(params![user.workspace_id], |r| r.get::<_, String>(0))
                .map_err(|e| ApiError::internal("wasm_rm", e))?
                .filter_map(Result::ok)
                .filter_map(|s| serde_json::from_str(&s).ok())
                .collect();
            Ok(Json(json!({ "modules": modules, "recent_runs": runs })))
        })
        .await
}

#[derive(Deserialize)]
pub struct WasmExecReq {
    pub module_id: String,
    pub function: String,
    pub args: Option<Vec<i64>>,
    pub fuel_limit: Option<u64>,
    pub max_memory_pages: Option<u32>,
}

pub async fn exec_wasm_inner(
    state: &SharedState,
    workspace_id: &str,
    req: WasmExecReq,
) -> ApiResult<WasmRunRecord> {
    let args = req.args.unwrap_or_default();
    if args.len() > 16 {
        return Err(ApiError::bad_request("At most 16 arguments are supported."));
    }
    let module_id = req.module_id;
    let function = req.function;
    let fuel_limit = req.fuel_limit.unwrap_or(50_000);
    let max_pages = req.max_memory_pages.unwrap_or(4);
    validate_wasm_limits(fuel_limit, max_pages)
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let ws = workspace_id.to_string();
    state
        .run_blocking(move |state| {
            let bytes: Vec<u8> = {
                let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                conn.query_row(
                    "SELECT wasm_bytes FROM wasm_modules WHERE id = ?1 AND (workspace_id = 'global' OR workspace_id = ?2)",
                    params![module_id, ws],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| ApiError::internal("wasm_get", e))?
                .ok_or_else(|| ApiError::not_found("WebAssembly module not found."))?
            };
            let run = execute_wasm(&module_id, &bytes, &function, &args, fuel_limit, max_pages);
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(e) = conn.execute(
                "INSERT INTO wasm_runs (id, workspace_id, record_json, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![
                    run.id,
                    ws,
                    serde_json::to_string(&run).unwrap_or_default(),
                    run.created_at
                ],
            ) {
                tracing::warn!(error = %e, run_id = %run.id, "failed to record wasm_runs entry");
            }
            state.emit_workspace_event(
                &conn,
                &ws,
                &format!(
                    "octopai/{}/arm/arm-ember/wasm",
                    state.config.node.fabric_name
                ),
                "mesh",
                json!({
                    "module_id": run.module_id,
                    "function": run.function,
                    "status": run.status,
                    "fuel_consumed": run.fuel_consumed,
                }),
            );
            Ok(run)
        })
        .await
}

pub async fn sandbox_execute(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<WasmExecReq>,
) -> ApiResult<Json<Value>> {
    let user = state
        .run_blocking(move |state| authenticate(state, &headers, Role::Operator, true))
        .await?;
    let run = exec_wasm_inner(&state, &user.workspace_id, req).await?;
    Ok(Json(json!({ "run": run })))
}

#[derive(Deserialize)]
pub struct WasmUploadReq {
    pub name: String,
    pub description: Option<String>,
    pub wasm_b64: String,
}

/// Upload a custom `.wasm` actor module (stored inside SQLite, never on the web root;
/// validated for magic bytes, size <= 256 KiB, zero host imports, and valid bytecode).
/// TODO(security): Optional external antivirus/YARA scan hook for multi-tenant public deployments.
pub async fn sandbox_upload(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<WasmUploadReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Operator, true)?;
            let name = req.name.trim();
            if name.is_empty() || name.len() > 64 {
                return Err(ApiError::bad_request(
                    "Module name must be 1 to 64 characters.",
                ));
            }
            if req.wasm_b64.len() > (MAX_WASM_BYTES * 4) / 3 + 64 {
                return Err(ApiError::bad_request(
                    "Uploaded module exceeds 256 KiB limit.",
                ));
            }
            let bytes = B64
                .decode(req.wasm_b64.trim())
                .map_err(|_| ApiError::bad_request("Invalid base64 encoding for wasm_b64."))?;
            let exports = inspect_wasm(&bytes).map_err(|e| ApiError::bad_request(e.to_string()))?;
            let id = format!("mod_{}", &Uuid::new_v4().simple().to_string()[..12]);
            let desc = req
                .description
                .unwrap_or_else(|| "Custom isolated Wasm actor.".into());
            let digest = blake3_hex(&bytes);
            let now = Utc::now().to_rfc3339();
            let info = WasmModuleInfo {
                id: id.clone(),
                name: name.into(),
                description: desc.chars().take(240).collect(),
                builtin: false,
                size_bytes: bytes.len(),
                blake3: digest.clone(),
                exports: exports.clone(),
                created_at: now.clone(),
            };
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let uploaded: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM wasm_modules WHERE workspace_id = ?1 AND builtin = 0",
                    params![user.workspace_id],
                    |r| r.get(0),
                )
                .map_err(|e| ApiError::internal("wasm_cnt", e))?;
            if uploaded >= db::MAX_WASM_MODULES_PER_WORKSPACE {
                return Err(ApiError::bad_request(
                    "This workspace has reached its limit of 50 uploaded Wasm modules.",
                ));
            }
            conn.execute(
                "INSERT INTO wasm_modules (id, workspace_id, name, description, builtin, size_bytes, blake3, exports_json, wasm_bytes, created_at)
                 VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?7, ?8, ?9)",
                params![
                    id,
                    user.workspace_id,
                    info.name,
                    info.description,
                    info.size_bytes as i64,
                    digest,
                    serde_json::to_string(&exports).unwrap_or_else(|_| "[]".into()),
                    bytes,
                    now,
                ],
            )
            .map_err(|e| ApiError::internal("wasm_up", e))?;
            db::record_audit(
                &conn,
                &user.username,
                user.role.as_str(),
                &user.workspace_id,
                "sandbox.upload",
                &id,
                "ok",
                name,
            );
            Ok((StatusCode::CREATED, Json(json!({ "module": info }))))
        })
        .await
}
