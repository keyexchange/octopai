//! Arms, cognitive task routing, BFT consensus, TOON/Graphlink codecs, 3-tier memory, and Wasm sandbox routes.

use crate::db;
use crate::error::{ApiError, ApiResult};
use crate::state::{authenticate, AuthUser, Role, SharedState};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chrono::Utc;
use octopai_bft::{compute_quorum, verify_chain, FaultMode, GENESIS_HASH, PROTOCOL_NAME};
use octopai_codec::{
    context_delta, decode_toon, embed_text_local, encode_toon, encode_toon_report,
    graphlink_compress, QuantMode,
};
use octopai_crypto::{blake3_domain_hex, blake3_hex, Ed25519Identity};
use octopai_fabric::{
    call_llm_provider, execute_local_kernel, infer_capability, score_arms, validate_upstream_url,
    RoutingStrategy,
};
use octopai_ledger::{check_mandate, LedgerError};
use octopai_memory::{
    binary_quantize, decode_f32_blob, encode_f32_blob, item_tokens, pack_archival, search_memories,
    select_evictions, MemoryItem, MemoryStats, MemoryTier,
};
use octopai_sandbox::{execute_wasm, inspect_wasm, WasmModuleInfo, WasmRunRecord, MAX_WASM_BYTES};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Instant;
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Arms
// ---------------------------------------------------------------------------

pub async fn list_arms(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let _user = authenticate(&state, &headers, Role::Viewer, false)?;
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let arms = db::list_arms(&conn).map_err(|e| ApiError::internal("list_arms", e))?;
    let healthy = arms.iter().filter(|a| a.status != "quarantined").count();
    let quarantined = arms.len().saturating_sub(healthy);
    let quorum = compute_quorum(arms.len(), healthy, quarantined);
    Ok(Json(json!({ "arms": arms, "quorum": quorum })))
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
    let rehab = req.rehabilitate.unwrap_or(false);
    let min_role = if rehab { Role::Admin } else { Role::Operator };
    let user = authenticate(&state, &headers, min_role, true)?;
    let fm = match req.fault_mode.as_deref() {
        Some(s) => FaultMode::parse(s).ok_or_else(|| {
            ApiError::bad_request("fault_mode must be none, equivocate, silent, or corrupt.")
        })?,
        None => FaultMode::None,
    };
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let changed = if rehab {
        conn.execute(
            "UPDATE arms SET status = 'healthy', circuit_state = 'closed', fault_mode = 'none',
                             trust_score = MAX(trust_score, 0.80)
             WHERE id = ?1",
            params![id],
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
    let admin = authenticate(&state, &headers, Role::Admin, true)?;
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
    conn.execute(
        "INSERT INTO accounts (id, label, kind, workspace_id, balance_ukex, allow_negative, updated_at)
         VALUES (?1, ?2, 'arm', ?3, 0, 0, ?4)",
        params![wallet_id, format!("{name} Arm Wallet"), db::DEFAULT_WORKSPACE, now],
    )
    .map_err(|e| ApiError::internal("arm_acct", e))?;
    let _ = db::post_ledger_entry(
        &conn,
        &state.identity.ed25519,
        db::ACCT_RESERVE,
        &wallet_id,
        10_000_000,
        "genesis",
        &format!("Initial stake allocation: {name} (10 KEX)"),
        Some(&id),
        None,
    );
    conn.execute(
        "INSERT INTO arms (id, name, emoji, role, specialty, accent, tier, did, public_key_hex, sealed_seed,
                           capabilities_json, status, trust_score, base_cost_ukex, stake_ukex, wallet_id, endpoint_url, sort_order)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'healthy', 0.90, ?12, 10000000, ?13, ?14, 200)",
        params![
            id, name, emoji, req.role.trim().to_lowercase(), req.specialty.trim(),
            accent, tier, arm_key.did_key(), arm_key.public_key_hex(), sealed,
            serde_json::to_string(&caps).unwrap_or_else(|_| "[]".into()),
            req.base_cost_ukex, wallet_id, endpoint
        ],
    )
    .map_err(|e| ApiError::internal("arm_ins", e))?;
    db::record_audit(
        &conn,
        &admin.username,
        "admin",
        &admin.workspace_id,
        "arm.create",
        &id,
        "ok",
        name,
    );
    let arm = db::list_arms(&conn)
        .map_err(|e| ApiError::internal("list_arms", e))?
        .into_iter()
        .find(|a| a.id == id);
    Ok((StatusCode::CREATED, Json(json!({ "arm": arm }))))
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
    let _user = authenticate(&state, &headers, Role::Viewer, true)?;
    let cap = req
        .capability
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "auto")
        .map(str::to_string)
        .unwrap_or_else(|| infer_capability(&req.prompt));
    let strategy = req.strategy.unwrap_or_default();
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let arms = db::list_arms(&conn).map_err(|e| ApiError::internal("prev_arms", e))?;
    let candidates = score_arms(&arms, &cap, strategy, req.max_budget_ukex);
    Ok(Json(json!({
        "inferred_capability": cap,
        "strategy": strategy.as_str(),
        "candidates": candidates,
    })))
}

#[derive(Debug, Clone, Deserialize)]
pub struct RouteTaskReq {
    pub prompt: String,
    pub capability: Option<String>,
    pub strategy: Option<RoutingStrategy>,
    pub require_bft: Option<bool>,
    pub compress_payload: Option<bool>,
    pub max_budget_ukex: Option<i64>,
    pub mandate_id: Option<String>,
    pub preferred_provider_id: Option<String>,
    pub context_json: Option<Value>,
}

pub async fn route_task(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<RouteTaskReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let user = authenticate(&state, &headers, Role::Agent, true)?;
    let res = execute_routed_task(&state, &user, req).await?;
    Ok((StatusCode::CREATED, Json(res)))
}

/// Shared execution pipeline used by `/api/v1/tasks/route`, `/mcp`, and `/a2a`.
pub async fn execute_routed_task(
    state: &SharedState,
    user: &AuthUser,
    req: RouteTaskReq,
) -> ApiResult<Value> {
    let prompt = req.prompt.trim().to_string();
    if prompt.is_empty() || prompt.len() > 32_000 {
        return Err(ApiError::bad_request(
            "Prompt must be 1 to 32,000 characters.",
        ));
    }
    let total_start = Instant::now();
    let strategy = req.strategy.unwrap_or_default();
    let require_bft = req.require_bft.unwrap_or(true);
    let compress_payload = req.compress_payload.unwrap_or(true);
    let capability = req
        .capability
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "auto")
        .map(str::to_string)
        .unwrap_or_else(|| infer_capability(&prompt));
    let task_id = format!("tsk_{}", Uuid::new_v4().simple());
    let escrow_id = format!("esc_{}", Uuid::new_v4().simple());

    // 1. Score arms, verify mandate, reserve 2-phase escrow, recall memories, load optional provider.
    let t_route = Instant::now();
    let (chosen_arm, candidates, cost_ukex, route_ms, memory_ms, recalled, provider_cfg) = {
        let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
        let arms = db::list_arms(&conn).map_err(|e| ApiError::internal("rt_arms", e))?;
        let candidates = score_arms(&arms, &capability, strategy, req.max_budget_ukex);
        let top = candidates.iter().find(|c| c.eligible).ok_or_else(|| {
            ApiError::bad_request(
                "No eligible arm available within the requested budget and health constraints.",
            )
        })?;
        let arm = arms
            .into_iter()
            .find(|a| a.id == top.arm_id)
            .ok_or_else(|| ApiError::internal("rt_arm_missing", "arm disappeared"))?;
        let cost = arm.base_cost_ukex;

        if let Some(mid) = req.mandate_id.as_deref().filter(|s| !s.is_empty()) {
            let m = db::get_mandate(&conn, mid, &user.workspace_id)
                .map_err(|e| ApiError::internal("rt_mandate", e))?
                .ok_or_else(|| ApiError::not_found("Spending mandate not found."))?;
            check_mandate(
                &m,
                &user.wallet_id,
                cost,
                &capability,
                &state.identity.ed25519.public_key_hex(),
                Utc::now(),
            )
            .map_err(|e| ApiError::mandate_exceeded(e.to_string()))?;
        }

        // Hold escrow (payer -> acct:escrow)
        db::post_ledger_entry(
            &conn,
            &state.identity.ed25519,
            &user.wallet_id,
            db::ACCT_ESCROW,
            cost,
            "escrow_hold",
            &format!("Escrow hold for task {task_id} ({})", arm.name),
            Some(&task_id),
            req.mandate_id.as_deref(),
        )
        .map_err(|e| {
            if let Some(LedgerError::InsufficientBalance { .. }) = e.downcast_ref::<LedgerError>() {
                ApiError::bad_request(e.to_string())
            } else {
                ApiError::internal("escrow_hold", e)
            }
        })?;
        let now = Utc::now().to_rfc3339();
        let _ = conn.execute(
            "INSERT INTO escrows (id, task_id, payer_account, payee_account, amount_ukex, status, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'pending', ?6)",
            params![escrow_id, task_id, user.wallet_id, arm.wallet_id, cost, now],
        );
        let route_ms = t_route.elapsed().as_secs_f64() * 1000.0;

        let t_mem = Instant::now();
        let indexed = load_workspace_memories(&conn, &user.workspace_id, None).unwrap_or_default();
        let recalled = if indexed.is_empty() {
            Vec::new()
        } else {
            search_memories(&indexed, &prompt, 3, true).results
        };
        let memory_ms = t_mem.elapsed().as_secs_f64() * 1000.0;

        let provider_cfg = if let Some(pid) = req
            .preferred_provider_id
            .as_deref()
            .filter(|s| !s.is_empty())
        {
            let row: Option<(String, String, String, String, Option<String>)> = conn
                .query_row(
                    "SELECT name, kind, base_url, model, sealed_api_key FROM providers WHERE id = ?1",
                    params![pid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()
                .map_err(|e| ApiError::internal("rt_prov", e))?;
            row.map(|(name, kind, base_url, model, sealed)| {
                let api_key = sealed.and_then(|s| {
                    state
                        .secret_box
                        .open(&s, format!("provider:{pid}").as_bytes())
                        .ok()
                        .and_then(|b| String::from_utf8(b.to_vec()).ok())
                });
                (name, kind, base_url, model, api_key)
            })
        } else {
            None
        };

        (
            arm,
            candidates,
            cost,
            route_ms,
            memory_ms,
            recalled,
            provider_cfg,
        )
    };

    // 2. Optional TOON compression of context/envelope
    let compression = if compress_payload {
        let env = req.context_json.clone().unwrap_or_else(|| {
            json!({
                "task_id": task_id,
                "capability": capability,
                "strategy": strategy.as_str(),
                "arm": chosen_arm.id,
                "prompt": prompt,
                "memories": recalled.iter().map(|h| json!({"id": h.item.id, "tier": h.item.tier, "score": h.score})).collect::<Vec<_>>(),
            })
        });
        Some(encode_toon_report(&env))
    } else {
        None
    };

    // 3. Execute on selected provider (if chosen) or honest local deterministic kernel
    let t_exec = Instant::now();
    let exec_result: Result<(String, String, String), String> = if let Some((
        pname,
        kind,
        base_url,
        model,
        api_key,
    )) = provider_cfg
    {
        let sys = format!(
            "You are {}, the {} arm of OctopAI (capability: {}). Be concise, accurate, and plain-spoken.",
            chosen_arm.name, chosen_arm.specialty, capability
        );
        match call_llm_provider(
            &state.http_client,
            &kind,
            &base_url,
            &model,
            api_key.as_deref(),
            &sys,
            &prompt,
            state.config.security.allow_private_upstreams,
        )
        .await
        {
            Ok(text) => {
                let toon = encode_toon(&json!({
                    "arm": chosen_arm.id,
                    "engine": format!("provider:{pname}"),
                    "model": model,
                    "response": text,
                }));
                Ok((format!("provider:{pname} ({model})"), text, toon))
            }
            Err(e) => Err(e.to_string()),
        }
    } else {
        Ok(execute_local_kernel(
            &chosen_arm,
            &prompt,
            &capability,
            strategy,
            &recalled,
            req.context_json.as_ref(),
        ))
    };
    let execute_ms = t_exec.elapsed().as_secs_f64() * 1000.0;

    // 4. Optional BFT consensus + 5. Commit or void escrow + 6. Persist & emit SSE
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let (execution_engine, output_text, output_toon, mut status) = match exec_result {
        Ok((eng, txt, toon)) => (eng, txt, toon, "completed".to_string()),
        Err(err) => {
            let now = Utc::now().to_rfc3339();
            let _ = db::post_ledger_entry(
                &conn,
                &state.identity.ed25519,
                db::ACCT_ESCROW,
                &user.wallet_id,
                cost_ukex,
                "escrow_void",
                &format!("Escrow refund for failed task {task_id}"),
                Some(&task_id),
                None,
            );
            let _ = conn.execute(
                "UPDATE escrows SET status = 'voided', resolved_at = ?1 WHERE id = ?2",
                params![now, escrow_id],
            );
            return Err(ApiError::upstream(err));
        }
    };

    let provenance_hash = blake3_domain_hex(
        "octopai.task.provenance.v1",
        &[
            task_id.as_bytes(),
            chosen_arm.id.as_bytes(),
            prompt.as_bytes(),
            output_text.as_bytes(),
        ],
    );
    let hybrid = state
        .identity
        .sign(provenance_hash.as_bytes())
        .map_err(|e| ApiError::internal("task_sign", e))?;

    let t_bft = Instant::now();
    let (bft_round, bft_height, bft_commit_hash) = if require_bft {
        let out = state.execute_bft_and_persist(
            &conn,
            &format!("task.{}", capability),
            &format!("{task_id}:{provenance_hash}"),
            None,
        )?;
        if !out.committed {
            status = "quorum_failed".into();
        }
        let h = out.block.as_ref().map(|b| b.height);
        let bh = out.block.as_ref().map(|b| b.block_hash.clone());
        (Some(out.round), h, bh)
    } else {
        (None, None, None)
    };
    let bft_ms = t_bft.elapsed().as_secs_f64() * 1000.0;

    let t_settle = Instant::now();
    let now = Utc::now().to_rfc3339();
    let settlement = if status == "completed" {
        let entry = db::post_ledger_entry(
            &conn,
            &state.identity.ed25519,
            db::ACCT_ESCROW,
            &chosen_arm.wallet_id,
            cost_ukex,
            "escrow_release",
            &format!("Settled task {task_id} to {}", chosen_arm.name),
            Some(&task_id),
            req.mandate_id.as_deref(),
        )
        .map_err(|e| ApiError::internal("escrow_release", e))?;
        let _ = conn.execute(
            "UPDATE escrows SET status = 'committed', resolved_at = ?1 WHERE id = ?2",
            params![now, escrow_id],
        );
        if let Some(mid) = req.mandate_id.as_deref().filter(|s| !s.is_empty()) {
            let _ = conn.execute(
                "UPDATE mandates SET spent_ukex = spent_ukex + ?1 WHERE id = ?2 AND workspace_id = ?3",
                params![cost_ukex, mid, user.workspace_id],
            );
        }
        Some(entry)
    } else {
        let entry = db::post_ledger_entry(
            &conn,
            &state.identity.ed25519,
            db::ACCT_ESCROW,
            &user.wallet_id,
            cost_ukex,
            "escrow_void",
            &format!("Escrow refunded (quorum failed) for {task_id}"),
            Some(&task_id),
            None,
        )
        .ok();
        let _ = conn.execute(
            "UPDATE escrows SET status = 'voided', resolved_at = ?1 WHERE id = ?2",
            params![now, escrow_id],
        );
        entry
    };
    let settle_ms = t_settle.elapsed().as_secs_f64() * 1000.0;
    let total_ms = ((total_start.elapsed().as_secs_f64() * 1000.0) * 100.0).round() / 100.0;
    let r2 = |x: f64| (x * 100.0).round() / 100.0;

    if status == "completed" {
        let _ = conn.execute(
            "UPDATE arms SET tasks_completed = tasks_completed + 1,
                             total_latency_ms = total_latency_ms + ?1,
                             trust_score = MIN(0.999, trust_score + 0.002),
                             last_active_at = ?2
             WHERE id = ?3",
            params![total_ms, now, chosen_arm.id],
        );
    } else {
        let _ = conn.execute(
            "UPDATE arms SET tasks_failed = tasks_failed + 1, last_active_at = ?1 WHERE id = ?2",
            params![now, chosen_arm.id],
        );
    }

    let task = json!({
        "id": task_id,
        "workspace_id": user.workspace_id,
        "prompt": prompt,
        "capability": capability,
        "strategy": strategy.as_str(),
        "selected_arm_id": chosen_arm.id,
        "selected_arm_name": chosen_arm.name,
        "status": status,
        "execution_engine": execution_engine,
        "output_text": output_text,
        "output_toon": output_toon,
        "latency_ms": total_ms,
        "stage_timings_ms": {
            "route_ms": r2(route_ms),
            "memory_ms": r2(memory_ms),
            "execute_ms": r2(execute_ms),
            "bft_ms": r2(bft_ms),
            "settle_ms": r2(settle_ms),
        },
        "cost_ukex": if status == "completed" { cost_ukex } else { 0 },
        "bft_height": bft_height,
        "bft_commit_hash": bft_commit_hash,
        "provenance_hash": provenance_hash,
        "ed25519_sig": hybrid.ed25519_sig_hex,
        "pq_sig_fingerprint": hybrid.pq_sig_fingerprint,
        "compression_saved_pct": compression.as_ref().map(|c| c.bytes_saved_pct),
        "created_at": now,
    });

    conn.execute(
        "INSERT INTO tasks (id, workspace_id, user_id, record_json, candidates_json, bft_round_json, latency_ms, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            task_id,
            user.workspace_id,
            user.id,
            task.to_string(),
            serde_json::to_string(&candidates).unwrap_or_else(|_| "[]".into()),
            bft_round.as_ref().and_then(|r| serde_json::to_string(r).ok()),
            total_ms,
            now,
        ],
    )
    .map_err(|e| ApiError::internal("task_ins", e))?;

    state.emit_event(
        &conn,
        &format!(
            "octopai/{}/arm/{}/task",
            state.config.node.fabric_name, chosen_arm.id
        ),
        "task",
        json!({
            "task_id": task_id,
            "arm_id": chosen_arm.id,
            "arm_name": chosen_arm.name,
            "capability": capability,
            "status": status,
            "latency_ms": total_ms,
            "bft_height": bft_height,
        }),
    );

    Ok(json!({
        "task": task,
        "candidates": candidates,
        "bft_round": bft_round,
        "compression": compression,
        "settlement": settlement,
    }))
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
    let user = authenticate(&state, &headers, Role::Viewer, false)?;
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
}

pub async fn get_task(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers, Role::Viewer, false)?;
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
}

// ---------------------------------------------------------------------------
// BFT Consensus
// ---------------------------------------------------------------------------

pub async fn bft_status(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let _user = authenticate(&state, &headers, Role::Viewer, false)?;
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let arms = db::list_arms(&conn).map_err(|e| ApiError::internal("bft_arms", e))?;
    let healthy = arms.iter().filter(|a| a.status != "quarantined").count();
    let quarantined = arms.len().saturating_sub(healthy);
    let quorum = compute_quorum(arms.len(), healthy, quarantined);
    let recent_blocks =
        db::list_bft_blocks(&conn, Some(25)).map_err(|e| ApiError::internal("bft_blocks", e))?;
    let (height, head_hash) = recent_blocks
        .first()
        .map(|b| (b.height, b.block_hash.clone()))
        .unwrap_or((0, GENESIS_HASH.to_string()));
    let slashes = db::list_slashes(&conn, 50).map_err(|e| ApiError::internal("bft_sl", e))?;
    Ok(Json(json!({
        "height": height,
        "head_hash": head_hash,
        "protocol": PROTOCOL_NAME,
        "validators": arms,
        "quorum": quorum,
        "recent_blocks": recent_blocks,
        "slashing_evidence": slashes,
    })))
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
    let user = authenticate(&state, &headers, Role::Operator, true)?;
    let topic = req.topic.trim();
    if topic.is_empty() || topic.len() > 120 {
        return Err(ApiError::bad_request("Topic must be 1 to 120 characters."));
    }
    if req.payload.is_empty() || req.payload.len() > 64_000 {
        return Err(ApiError::bad_request("Payload must be 1 to 64,000 bytes."));
    }
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let outcome =
        state.execute_bft_and_persist(&conn, topic, &req.payload, req.inject_faults.as_ref())?;
    db::record_audit(
        &conn,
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
    Ok(Json(serde_json::to_value(outcome).unwrap_or(Value::Null)))
}

pub async fn bft_verify(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let _user = authenticate(&state, &headers, Role::Viewer, false)?;
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let blocks = db::list_bft_blocks(&conn, None).map_err(|e| ApiError::internal("bft_v", e))?;
    let arms = db::list_arms(&conn).map_err(|e| ApiError::internal("bft_va", e))?;
    let known: BTreeMap<String, String> =
        arms.into_iter().map(|a| (a.id, a.public_key_hex)).collect();
    let rep = verify_chain(
        &blocks,
        &known,
        &state.identity.ed25519.public_key_hex(),
        &state.identity.pq_public_key_b64(),
    );
    Ok(Json(serde_json::to_value(rep).unwrap_or(Value::Null)))
}

// ---------------------------------------------------------------------------
// Codecs: TOON & Graphlink v2
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn record_codec(
    state: &SharedState,
    ws: &str,
    kind: &str,
    mode: &str,
    raw_bytes: usize,
    compressed_bytes: usize,
    saved_pct: f64,
    elapsed_us: u64,
) {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let _ = conn.execute(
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
    );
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
    let user = authenticate(&state, &headers, Role::Operator, true)?;
    let rep = encode_toon_report(&req.data);
    record_codec(
        &state,
        &user.workspace_id,
        "toon",
        "lossless",
        rep.json_bytes,
        rep.toon_bytes,
        rep.bytes_saved_pct,
        rep.elapsed_us,
    );
    Ok(Json(serde_json::to_value(rep).unwrap_or(Value::Null)))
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
    let _user = authenticate(&state, &headers, Role::Operator, true)?;
    let start = Instant::now();
    let data = decode_toon(&req.toon).map_err(|e| ApiError::bad_request(e.to_string()))?;
    Ok(Json(
        json!({ "data": data, "elapsed_us": start.elapsed().as_micros() as u64 }),
    ))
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
    let user = authenticate(&state, &headers, Role::Operator, true)?;
    let mode = req.mode.unwrap_or(QuantMode::I8);
    let eps = req.epsilon.unwrap_or(0.01);
    let (_, rep) = graphlink_compress(&req.baseline, &req.current, eps, mode, req.max_keep_ratio)
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    record_codec(
        &state,
        &user.workspace_id,
        "graphlink",
        mode.as_str(),
        rep.raw_bytes,
        rep.compressed_bytes,
        rep.saved_pct,
        rep.encode_us,
    );
    Ok(Json(serde_json::to_value(rep).unwrap_or(Value::Null)))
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
    let user = authenticate(&state, &headers, Role::Operator, true)?;
    if req.previous_text.len() > 100_000 || req.current_text.len() > 100_000 {
        return Err(ApiError::bad_request("Text exceeds 100 KB limit."));
    }
    let mode = req.mode.unwrap_or(QuantMode::I8);
    let eps = req.epsilon.unwrap_or(0.02);
    let rep = context_delta(&req.previous_text, &req.current_text, eps, mode)
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    record_codec(
        &state,
        &user.workspace_id,
        "context-delta",
        mode.as_str(),
        rep.vector_stats.raw_bytes,
        rep.vector_stats.compressed_bytes,
        rep.vector_stats.saved_pct,
        rep.vector_stats.encode_us,
    );
    Ok(Json(serde_json::to_value(rep).unwrap_or(Value::Null)))
}

pub async fn codec_history(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers, Role::Viewer, false)?;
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
         FROM memories WHERE workspace_id = ?1 ORDER BY updated_at DESC",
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

pub async fn list_memory(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers, Role::Viewer, false)?;
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let all = load_workspace_memories(&conn, &user.workspace_id, None)
        .map_err(|e| ApiError::internal("mem_list", e))?;
    let items: Vec<MemoryItem> = all.into_iter().map(|(i, _, _)| i).collect();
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
    let has_qdrant: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM providers WHERE kind = 'qdrant'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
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
    state: &SharedState,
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
        let (packed, raw_len) = pack_archival(&title, &content, &tags);
        let plen = packed.len();
        (Some(packed), raw_len, plen)
    } else {
        let (_, raw_len) = pack_archival(&title, &content, &tags);
        (None, raw_len, raw_len)
    };
    let id = format!("mem_{}", Uuid::new_v4().simple());
    let now = Utc::now().to_rfc3339();
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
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
            let _ = conn.execute(
                "UPDATE memories SET tier = 'semantic', updated_at = ?1 WHERE id = ?2 AND workspace_id = ?3",
                params![now, eid, workspace_id],
            );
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
    let user = authenticate(&state, &headers, Role::Agent, true)?;
    let (item, evicted) = insert_memory_inner(&state, &user.workspace_id, req)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "item": item, "evicted_to_semantic": evicted })),
    ))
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
    let user = authenticate(&state, &headers, Role::Viewer, true)?;
    let q = req.query.trim();
    if q.is_empty() {
        return Err(ApiError::bad_request("Query cannot be empty."));
    }
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let items = load_workspace_memories(&conn, &user.workspace_id, req.tiers.as_deref())
        .map_err(|e| ApiError::internal("mem_search", e))?;
    let resp = search_memories(
        &items,
        q,
        req.top_k.unwrap_or(8),
        req.use_binary_prefilter.unwrap_or(true),
    );
    for hit in &resp.results {
        let _ = conn.execute(
            "UPDATE memories SET access_count = access_count + 1 WHERE id = ?1",
            params![hit.item.id],
        );
    }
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
    let user = authenticate(&state, &headers, Role::Agent, true)?;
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
    let (packed, raw_len) = pack_archival(&title, &content, &tags);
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
    Ok(Json(json!({
        "ok": true,
        "id": id,
        "tier": req.target_tier.as_str(),
        "raw_bytes": raw_len,
        "stored_bytes": stored_len,
    })))
}

pub async fn delete_memory(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers, Role::Operator, true)?;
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
}

// ---------------------------------------------------------------------------
// Fuel-Metered WebAssembly Sandbox
// ---------------------------------------------------------------------------

pub async fn sandbox_modules(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers, Role::Viewer, false)?;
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
}

#[derive(Deserialize)]
pub struct WasmExecReq {
    pub module_id: String,
    pub function: String,
    pub args: Option<Vec<i64>>,
    pub fuel_limit: Option<u64>,
    pub max_memory_pages: Option<u32>,
}

pub fn exec_wasm_inner(
    state: &SharedState,
    workspace_id: &str,
    req: WasmExecReq,
) -> ApiResult<WasmRunRecord> {
    let bytes: Vec<u8> = {
        let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
        conn.query_row(
            "SELECT wasm_bytes FROM wasm_modules WHERE id = ?1 AND (workspace_id = 'global' OR workspace_id = ?2)",
            params![req.module_id, workspace_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| ApiError::internal("wasm_get", e))?
        .ok_or_else(|| ApiError::not_found("WebAssembly module not found."))?
    };
    let args = req.args.unwrap_or_default();
    if args.len() > 16 {
        return Err(ApiError::bad_request("At most 16 arguments are supported."));
    }
    let run = execute_wasm(
        &req.module_id,
        &bytes,
        &req.function,
        &args,
        req.fuel_limit.unwrap_or(50_000),
        req.max_memory_pages.unwrap_or(4),
    );
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let _ = conn.execute(
        "INSERT INTO wasm_runs (id, workspace_id, record_json, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![
            run.id,
            workspace_id,
            serde_json::to_string(&run).unwrap_or_default(),
            run.created_at
        ],
    );
    state.emit_event(
        &conn,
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
}

pub async fn sandbox_execute(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<WasmExecReq>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers, Role::Operator, true)?;
    let run = exec_wasm_inner(&state, &user.workspace_id, req)?;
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
    let user = authenticate(&state, &headers, Role::Operator, true)?;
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
}
