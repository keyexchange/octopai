//! Answer-quality and real-cost routes: versioned arm briefs, per-arm default models, the dated
//! model price list, model-call history, and reviewer statistics.

use crate::db;
use crate::error::{ApiError, ApiResult};
use crate::state::{authenticate, check_model_name, require_default_workspace, Role, SharedState};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::{DateTime, Utc};
use octopai_fabric::is_inference_provider_kind;
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};

/// Approve/reject verdicts needed before a reviewer that has never rejected is flagged.
/// Abstentions are not counted so an abstaining reviewer is not mistaken for one that rubber-stamps.
pub const NEVER_REJECTS_MIN_REVIEWS: i64 = 20;
/// Approve/reject verdicts needed before a reviewer that has never approved is flagged. Abstentions
/// are not counted: they do not lower an arm's trust.
pub const ALWAYS_REJECTS_MIN_VERDICTS: i64 = 20;

fn arm_exists(conn: &rusqlite::Connection, id: &str) -> ApiResult<()> {
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM arms WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .map_err(|e| ApiError::internal("arm_exists", e))?;
    if n == 0 {
        return Err(ApiError::not_found("Arm not found."));
    }
    Ok(())
}

fn clean_text(field: &str, v: &str, max: usize) -> ApiResult<String> {
    let t = v.trim();
    if t.is_empty() || t.chars().count() > max {
        return Err(ApiError::bad_request(format!(
            "{field} must be 1 to {max} characters."
        )));
    }
    Ok(t.to_string())
}

pub async fn get_arm_brief(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            arm_exists(&conn, &id)?;
            let history =
                db::list_arm_briefs(&conn, &id).map_err(|e| ApiError::internal("brief_list", e))?;
            // Which provider and model an arm uses is operator configuration; other workspaces cannot use
            // those providers and are not shown them.
            let model = if user.workspace_id == db::DEFAULT_WORKSPACE {
                db::arm_model_config(&conn, &id).map_err(|e| ApiError::internal("arm_model", e))?
            } else {
                db::ArmModelConfig::default()
            };
            Ok(Json(json!({
                "arm_id": id,
                "current": history.first(),
                "history": history,
                "model": model,
            })))
        })
        .await
}

#[derive(Deserialize)]
pub struct ArmBriefReq {
    pub purpose: String,
    pub refuse: String,
    pub good_result: String,
}

pub async fn set_arm_brief(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ArmBriefReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    state
        .run_blocking(move |state| {
            let admin = authenticate(state, &headers, Role::Admin, true)?;
            require_default_workspace(&admin, "Updating arm briefs")?;
            let purpose = clean_text("purpose", &req.purpose, 2_000)?;
            let refuse = clean_text("refuse", &req.refuse, 2_000)?;
            let good = clean_text("good_result", &req.good_result, 2_000)?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            arm_exists(&conn, &id)?;
            let brief = db::insert_arm_brief(&conn, &id, &purpose, &refuse, &good, &admin.username)
                .map_err(|e| ApiError::internal("brief_ins", e))?;
            db::record_audit(
                &conn,
                &admin.username,
                "admin",
                &admin.workspace_id,
                "arm.brief",
                &id,
                "ok",
                &format!("version={}", brief.version),
            );
            Ok((StatusCode::CREATED, Json(json!({ "brief": brief }))))
        })
        .await
}

#[derive(Deserialize)]
pub struct ArmModelReq {
    pub provider_id: Option<String>,
    pub model: Option<String>,
}

pub async fn set_arm_model(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ArmModelReq>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let admin = authenticate(state, &headers, Role::Admin, true)?;
            require_default_workspace(&admin, "Configuring arm models")?;
            let provider_id = req
                .provider_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let model = req
                .model
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            if model.is_some() && provider_id.is_none() {
                return Err(ApiError::bad_request(
                    "A model override needs a provider_id: the model name is sent to that provider.",
                ));
            }
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            arm_exists(&conn, &id)?;
            if let Some(pid) = provider_id.as_deref() {
                let row: Option<(String, String)> = conn
                    .query_row(
                        "SELECT kind, model FROM providers WHERE id = ?1",
                        params![pid],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(|e| ApiError::internal("arm_model_prov", e))?;
                let Some((kind, prov_model)) = row else {
                    return Err(ApiError::not_found("Provider not found."));
                };
                if !is_inference_provider_kind(&kind) {
                    return Err(ApiError::bad_request(format!(
                        "Provider kind '{kind}' is not an LLM inference provider; choose an openai_compat, anthropic, or gemini provider."
                    )));
                }
                let effective_model = model.as_deref().unwrap_or(prov_model.as_str()).trim();
                if effective_model.is_empty() {
                    return Err(ApiError::bad_request(
                        "Effective model is empty; pass a non-empty \"model\" override or update the provider's model.",
                    ));
                }
                check_model_name(&kind, effective_model)?;
            }
            conn.execute(
                "UPDATE arms SET default_provider_id = ?1, default_model = ?2 WHERE id = ?3",
                params![provider_id, model, id],
            )
            .map_err(|e| ApiError::internal("arm_model_upd", e))?;
            db::record_audit(
                &conn,
                &admin.username,
                "admin",
                &admin.workspace_id,
                "arm.model",
                &id,
                "ok",
                &format!(
                    "provider={} model={}",
                    provider_id.as_deref().unwrap_or("-"),
                    model.as_deref().unwrap_or("-")
                ),
            );
            let cfg =
                db::arm_model_config(&conn, &id).map_err(|e| ApiError::internal("arm_model", e))?;
            Ok(Json(json!({ "arm_id": id, "model": cfg })))
        })
        .await
}

pub async fn list_model_prices(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let _user = authenticate(state, &headers, Role::Viewer, false)?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let prices =
                db::list_model_prices(&conn).map_err(|e| ApiError::internal("prices", e))?;
            Ok(Json(json!({
                "prices": prices,
                "unit": "integer micro-USD per million tokens",
                "note": "Prices are entered by the operator. With no matching price, call cost is recorded as unknown, never guessed.",
            })))
        })
        .await
}

#[derive(Deserialize)]
pub struct ModelPriceReq {
    pub model: String,
    pub provider_kind: Option<String>,
    /// USD per million input tokens (e.g. 3.0).
    pub input_usd_per_mtok: f64,
    /// USD per million output tokens (e.g. 15.0).
    pub output_usd_per_mtok: f64,
    /// RFC 3339; defaults to now.
    pub effective_from: Option<String>,
    pub note: Option<String>,
}

fn usd_to_micros(field: &str, v: f64) -> ApiResult<i64> {
    if !v.is_finite() || !(0.0..=10_000.0).contains(&v) {
        return Err(ApiError::bad_request(format!(
            "{field} must be between 0 and 10000 USD per million tokens."
        )));
    }
    Ok((v * 1_000_000.0).round() as i64)
}

pub async fn add_model_price(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<ModelPriceReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    state
        .run_blocking(move |state| {
            let admin = authenticate(state, &headers, Role::Admin, true)?;
            require_default_workspace(&admin, "Updating model prices")?;
            let model = clean_text("model", &req.model, 128)?;
            let kind = req
                .provider_kind
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            if let Some(k) = kind.as_deref() {
                if !matches!(k, "openai_compat" | "anthropic" | "gemini") {
                    return Err(ApiError::bad_request(
                        "provider_kind must be openai_compat, anthropic, or gemini (or omitted for any).",
                    ));
                }
            }
            let input = usd_to_micros("input_usd_per_mtok", req.input_usd_per_mtok)?;
            let output = usd_to_micros("output_usd_per_mtok", req.output_usd_per_mtok)?;
            let effective = match req
                .effective_from
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(s) => DateTime::parse_from_rfc3339(s)
                    .map_err(|_| ApiError::bad_request("effective_from must be an RFC 3339 timestamp."))?
                    .with_timezone(&Utc)
                    .to_rfc3339(),
                None => Utc::now().to_rfc3339(),
            };
            let note: String = req
                .note
                .unwrap_or_default()
                .trim()
                .chars()
                .take(200)
                .collect();
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let price = db::insert_model_price(
                &conn,
                &model,
                kind.as_deref(),
                input,
                output,
                &effective,
                &note,
                &admin.username,
            )
            .map_err(|e| ApiError::internal("price_ins", e))?;
            db::record_audit(
                &conn,
                &admin.username,
                "admin",
                &admin.workspace_id,
                "model_price.add",
                &model,
                "ok",
                &format!("in={input} out={output} from={effective}"),
            );
            Ok((StatusCode::CREATED, Json(json!({ "price": price }))))
        })
        .await
}

#[derive(Deserialize)]
pub struct ModelCallsQuery {
    pub task_id: Option<String>,
    pub limit: Option<usize>,
}

pub async fn list_model_calls(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(q): Query<ModelCallsQuery>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            let lim = q.limit.unwrap_or(100).clamp(1, 500) as i64;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let calls = db::list_model_calls(
                &conn,
                &user.workspace_id,
                q.task_id.as_deref().filter(|s| !s.is_empty()),
                lim,
            )
            .map_err(|e| ApiError::internal("model_calls", e))?;
            Ok(Json(json!({ "model_calls": calls })))
        })
        .await
}

pub async fn review_stats(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let mut stmt = conn
                .prepare(
                    "SELECT r.reviewer_arm_id, COALESCE(a.name, r.reviewer_arm_id),
                            COUNT(*),
                            SUM(CASE WHEN r.verdict = 'approve' THEN 1 ELSE 0 END),
                            SUM(CASE WHEN r.verdict = 'reject' THEN 1 ELSE 0 END),
                            SUM(CASE WHEN r.verdict = 'abstain' THEN 1 ELSE 0 END),
                            SUM(r.same_model_as_executor)
                     FROM task_reviews r LEFT JOIN arms a ON a.id = r.reviewer_arm_id
                     WHERE r.workspace_id = ?1
                     GROUP BY r.reviewer_arm_id ORDER BY COUNT(*) DESC",
                )
                .map_err(|e| ApiError::internal("rv_stats", e))?;
            let rows: Vec<Value> = stmt
                .query_map(params![user.workspace_id], |r| {
                    let total: i64 = r.get(2)?;
                    let approve: i64 = r.get(3)?;
                    let reject: i64 = r.get(4)?;
                    let abstain: i64 = r.get(5)?;
                    let same: i64 = r.get(6)?;
                    let decided = approve + reject;
                    Ok(json!({
                        "reviewer_arm_id": r.get::<_, String>(0)?,
                        "reviewer_arm_name": r.get::<_, String>(1)?,
                        "reviews": total,
                        "approve": approve,
                        "reject": reject,
                        "abstain": abstain,
                        "reject_rate": if decided > 0 { Some(((reject as f64 / decided as f64) * 1000.0).round() / 1000.0) } else { None },
                        "same_model_as_executor": same,
                        "never_rejects": decided >= NEVER_REJECTS_MIN_REVIEWS && reject == 0,
                        "always_rejects": decided >= ALWAYS_REJECTS_MIN_VERDICTS && approve == 0,
                    }))
                })
                .map_err(|e| ApiError::internal("rv_stats_q", e))?
                .collect::<rusqlite::Result<_>>()
                .map_err(|e| ApiError::internal("rv_stats_rows", e))?;
            Ok(Json(json!({
                "reviewers": rows,
                "never_rejects_threshold": NEVER_REJECTS_MIN_REVIEWS,
                "always_rejects_threshold": ALWAYS_REJECTS_MIN_VERDICTS,
                "note": "A reviewer that never rejects after many reviews is probably not checking. One that rejects everything lowers the trust of arms that may be doing good work.",
            })))
        })
        .await
}
