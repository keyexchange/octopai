//! Health, metrics, status, A2A Agent Card, authentication, API keys, admin users, and audit routes.
//!
//! TODO(security): Add optional OAuth 2.0 / OpenID Connect SSO provider and WebAuthn/TOTP MFA.

use crate::db;
use crate::error::{ApiError, ApiResult};
use crate::state::{authenticate, get_cookie, verify_csrf, AuthUser, Role, SharedState};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use octopai_bft::compute_quorum;
use octopai_crypto::{
    blake3_hex, ct_eq, hash_password, random_hex, random_token, validate_password_strength,
    verify_password,
};
use octopai_fabric::{build_agent_card, OCTOPAI_VERSION};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::OnceLock;
use uuid::Uuid;

const MAX_PASSWORD_BYTES: usize = 1024;
const MAX_ACTIVE_API_KEYS_PER_USER: i64 = 50;

static DUMMY_PASSWORD_HASH: OnceLock<String> = OnceLock::new();

fn dummy_password_hash() -> &'static str {
    DUMMY_PASSWORD_HASH
        .get_or_init(|| {
            hash_password("octopai-dummy-timing-equalizer-passphrase").unwrap_or_default()
        })
        .as_str()
}

pub async fn healthz(State(state): State<SharedState>) -> Json<Value> {
    Json(json!({
        "status": "ok",
        "version": OCTOPAI_VERSION,
        "node_id": state.config.node.id,
        "uptime_ms": state.started_instant.elapsed().as_millis() as u64,
    }))
}

pub async fn readyz(State(state): State<SharedState>) -> Response {
    let st = state.clone();
    let (db_ok, quorum, ledger_ok) = tokio::task::spawn_blocking(move || {
        let (db_ok, quorum) = {
            let conn = st.db.lock().unwrap_or_else(|e| e.into_inner());
            let db_ok = conn
                .query_row("SELECT 1", [], |r| r.get::<_, i64>(0))
                .is_ok();
            let arms = db::list_arms(&conn).unwrap_or_default();
            let healthy = arms.iter().filter(|a| a.status != "quarantined").count();
            let quarantined = arms.len().saturating_sub(healthy);
            (db_ok, compute_quorum(arms.len(), healthy, quarantined))
        };
        let ledger_ok = st
            .fast_ledger_health()
            .map(|(_, ok, _)| ok)
            .unwrap_or(false);
        (db_ok, quorum, ledger_ok)
    })
    .await
    .unwrap_or_else(|_| (false, compute_quorum(0, 0, 0), false));
    let ready = db_ok && ledger_ok && quorum.can_finalize;
    let code = if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        code,
        Json(json!({
            "ready": ready,
            "db": if db_ok { "ok" } else { "error" },
            "ledger_balanced": ledger_ok,
            "bft_quorum_ready": quorum.can_finalize,
            "node_id": state.config.node.id,
        })),
    )
        .into_response()
}

pub async fn metrics(State(state): State<SharedState>) -> Response {
    let st = state.clone();
    let (tasks, bft_h, slashes, ledger, mem, wasm, prods, arms_healthy) =
        tokio::task::spawn_blocking(move || {
            let conn = st.db.lock().unwrap_or_else(|e| e.into_inner());
            let tasks: i64 = conn
                .query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0))
                .unwrap_or(0);
            let bft_h: i64 = conn
                .query_row("SELECT COALESCE(MAX(height),0) FROM bft_blocks", [], |r| {
                    r.get(0)
                })
                .unwrap_or(0);
            let slashes: i64 = conn
                .query_row("SELECT COUNT(*) FROM bft_slashes", [], |r| r.get(0))
                .unwrap_or(0);
            let ledger: i64 = conn
                .query_row("SELECT COUNT(*) FROM ledger_entries", [], |r| r.get(0))
                .unwrap_or(0);
            let mem: i64 = conn
                .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
                .unwrap_or(0);
            let wasm: i64 = conn
                .query_row("SELECT COUNT(*) FROM wasm_runs", [], |r| r.get(0))
                .unwrap_or(0);
            let prods: i64 = conn
                .query_row("SELECT COUNT(*) FROM products", [], |r| r.get(0))
                .unwrap_or(0);
            let arms_healthy: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM arms WHERE status != 'quarantined'",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            (
                tasks,
                bft_h,
                slashes,
                ledger,
                mem,
                wasm,
                prods,
                arms_healthy,
            )
        })
        .await
        .unwrap_or((0, 0, 0, 0, 0, 0, 0, 0));
    let uptime = state.started_instant.elapsed().as_secs_f64();
    let body = format!(
        "# HELP octopai_uptime_seconds Node uptime in seconds.\n\
         # TYPE octopai_uptime_seconds gauge\n\
         octopai_uptime_seconds {uptime:.3}\n\
         # HELP octopai_arms_healthy Number of non-quarantined cognitive arms.\n\
         # TYPE octopai_arms_healthy gauge\n\
         octopai_arms_healthy {arms_healthy}\n\
         # HELP octopai_tasks_total Total routed cognitive tasks.\n\
         # TYPE octopai_tasks_total counter\n\
         octopai_tasks_total {tasks}\n\
         # HELP octopai_bft_height Finalized BFT consensus block height.\n\
         # TYPE octopai_bft_height gauge\n\
         octopai_bft_height {bft_h}\n\
         # HELP octopai_bft_slashes_total Total BFT equivocation slash events.\n\
         # TYPE octopai_bft_slashes_total counter\n\
         octopai_bft_slashes_total {slashes}\n\
         # HELP octopai_ledger_entries_total Total double-entry ledger journal entries.\n\
         # TYPE octopai_ledger_entries_total counter\n\
         octopai_ledger_entries_total {ledger}\n\
         # HELP octopai_memory_items_total Stored items across all three memory tiers.\n\
         # TYPE octopai_memory_items_total gauge\n\
         octopai_memory_items_total {mem}\n\
         # HELP octopai_wasm_runs_total Total WebAssembly sandbox executions.\n\
         # TYPE octopai_wasm_runs_total counter\n\
         octopai_wasm_runs_total {wasm}\n\
         # HELP octopai_marketplace_products_total Published Value-Add Products.\n\
         # TYPE octopai_marketplace_products_total gauge\n\
         octopai_marketplace_products_total {prods}\n"
    );
    (
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
        .into_response()
}

pub async fn status(State(state): State<SharedState>) -> ApiResult<Json<Value>> {
    let st = state.clone();
    let body = tokio::task::spawn_blocking(move || st.build_status_json())
        .await
        .map_err(|e| ApiError::internal("status_join", e))??;
    Ok(Json(body))
}

pub async fn agent_card(State(state): State<SharedState>) -> Json<Value> {
    Json(build_agent_card(
        &state.config.node.id,
        &state.identity.ed25519.did_key(),
        &state.config.node.fabric_name,
        &state.config.effective_public_url(),
        &state.identity.pq_public_key_fingerprint(),
    ))
}

pub async fn csrf_token(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    state
        .run_blocking(move |state| {
            let existing = get_cookie(&headers, state.csrf_cookie_name()).filter(|t| {
                t.len() == 64
                    && t.bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            });
            let session_bound = if let Some(raw_sess) =
                get_cookie(&headers, state.session_cookie_name())
            {
                let sess_hash = blake3_hex(raw_sess.as_bytes());
                let now = Utc::now().timestamp();
                let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                let row: Option<(i64, i64, i64, String)> = conn
                    .query_row(
                        "SELECT u.active, s.last_seen_unix, s.expires_at_unix, s.csrf_hash
                             FROM sessions s
                             JOIN users u ON u.id = s.user_id
                             WHERE s.token_hash = ?1",
                        params![sess_hash],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()
                    .map_err(|e| ApiError::internal("csrf_sess", e))?;
                match row {
                    Some((active, last_seen, expires_at, stored_hash))
                        if active != 0
                            && now < expires_at
                            && now - last_seen <= state.config.security.session_idle_seconds =>
                    {
                        let token = match existing.as_deref() {
                            Some(tok)
                                if !stored_hash.is_empty()
                                    && ct_eq(
                                        stored_hash.as_bytes(),
                                        blake3_hex(tok.as_bytes()).as_bytes(),
                                    ) =>
                            {
                                tok.to_string()
                            }
                            _ => {
                                let fresh = random_hex(32);
                                let fresh_hash = blake3_hex(fresh.as_bytes());
                                conn.execute(
                                    "UPDATE sessions SET csrf_hash = ?1 WHERE token_hash = ?2",
                                    params![fresh_hash, sess_hash],
                                )
                                .map_err(|e| ApiError::internal("csrf_update", e))?;
                                fresh
                            }
                        };
                        let max_age = (expires_at - now).max(1);
                        Some((token, max_age))
                    }
                    _ => None,
                }
            } else {
                None
            };
            let (token, max_age) = match session_bound {
                Some(pair) => pair,
                None => (existing.unwrap_or_else(|| random_hex(32)), 86_400),
            };
            let cookie = state.format_cookie(state.csrf_cookie_name(), &token, max_age);
            let mut resp = Json(json!({ "csrf_token": token })).into_response();
            if let Ok(hv) = HeaderValue::from_str(&cookie) {
                resp.headers_mut().append(header::SET_COOKIE, hv);
            }
            Ok(resp)
        })
        .await
}

pub async fn me(State(state): State<SharedState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let setup_required = {
                let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                let c: i64 = conn
                    .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
                    .map_err(|e| ApiError::internal("me_count", e))?;
                c == 0
            };
            match authenticate(state, &headers, Role::Viewer, false) {
                Ok(user) => Ok(Json(json!({
                    "authenticated": true,
                    "setup_required": setup_required,
                    "user": user,
                }))),
                Err(_) => Ok(Json(json!({
                    "authenticated": false,
                    "setup_required": setup_required,
                    "user": null,
                }))),
            }
        })
        .await
}

fn validate_username(raw: &str) -> ApiResult<String> {
    let u = raw.trim().to_lowercase();
    if u.len() < 3 || u.len() > 48 {
        return Err(ApiError::bad_request(
            "Username must be 3 to 48 characters.",
        ));
    }
    if !u
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err(ApiError::bad_request(
            "Username may only contain letters, numbers, '.', '_' or '-'.",
        ));
    }
    Ok(u)
}

fn issue_session_response(
    state: &crate::state::AppState,
    user: &AuthUser,
    status: StatusCode,
) -> ApiResult<Response> {
    let raw_session = random_token(32);
    let sess_hash = blake3_hex(raw_session.as_bytes());
    let new_csrf = random_hex(32);
    let csrf_hash = blake3_hex(new_csrf.as_bytes());
    let now = Utc::now().timestamp();
    let exp = now + state.config.security.session_ttl_seconds;
    {
        let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(e) = conn.execute(
            "DELETE FROM sessions WHERE expires_at_unix <= ?1",
            params![now],
        ) {
            tracing::warn!(error = %e, "failed to prune expired sessions before issuing new session");
        }
        conn.execute(
            "INSERT INTO sessions (token_hash, user_id, created_at_unix, last_seen_unix, expires_at_unix, csrf_hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![sess_hash, user.id, now, now, exp, csrf_hash],
        )
        .map_err(|e| ApiError::internal("insert_session", e))?;
    }
    let sess_cookie = state.format_cookie(
        state.session_cookie_name(),
        &raw_session,
        state.config.security.session_ttl_seconds,
    );
    let csrf_cookie = state.format_cookie(
        state.csrf_cookie_name(),
        &new_csrf,
        state.config.security.session_ttl_seconds,
    );
    let mut resp = (
        status,
        Json(json!({ "user": user, "csrf_token": new_csrf })),
    )
        .into_response();
    if let Ok(hv) = HeaderValue::from_str(&sess_cookie) {
        resp.headers_mut().append(header::SET_COOKIE, hv);
    }
    if let Ok(hv) = HeaderValue::from_str(&csrf_cookie) {
        resp.headers_mut().append(header::SET_COOKIE, hv);
    }
    Ok(resp)
}

#[derive(Deserialize)]
pub struct SetupReq {
    pub username: String,
    pub display_name: Option<String>,
    pub password: String,
}

pub async fn setup(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<SetupReq>,
) -> ApiResult<Response> {
    verify_csrf(&state, &headers)?;
    let username = validate_username(&req.username)?;
    if req.password.len() > MAX_PASSWORD_BYTES {
        return Err(ApiError::bad_request(
            "Password must be at most 1,024 bytes.",
        ));
    }
    validate_password_strength(&req.password, &username)
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let display = req
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&username)
        .chars()
        .take(80)
        .collect::<String>();
    let raw_pw = req.password;
    let pw_hash = tokio::task::spawn_blocking(move || hash_password(&raw_pw))
        .await
        .map_err(|e| ApiError::internal("hash_join", e))?
        .map_err(|e| ApiError::internal("hash_pw", e))?;
    let now = Utc::now().to_rfc3339();
    let user_id = format!("usr_{}", Uuid::new_v4().simple());

    state
        .run_blocking(move |state| {
            {
                let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                let count: i64 = conn
                    .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
                    .map_err(|e| ApiError::internal("setup_cnt", e))?;
                if count > 0 {
                    return Err(ApiError::conflict(
                        "Initial admin setup has already been completed.",
                    ));
                }
                conn.execute(
                    "INSERT INTO users (id, username, display_name, password_hash, role, workspace_id, wallet_id, active, created_at)
                     VALUES (?1, ?2, ?3, ?4, 'admin', ?5, ?6, 1, ?7)",
                    params![user_id, username, display, pw_hash, db::DEFAULT_WORKSPACE, db::ACCT_OPERATOR, now],
                )
                .map_err(|e| ApiError::internal("setup_insert", e))?;
                db::record_audit(
                    &conn,
                    &username,
                    "admin",
                    db::DEFAULT_WORKSPACE,
                    "auth.setup",
                    &user_id,
                    "ok",
                    "Initial admin created",
                );
            }

            let user = AuthUser {
                id: user_id,
                username,
                display_name: display,
                role: Role::Admin,
                workspace_id: db::DEFAULT_WORKSPACE.into(),
                wallet_id: db::ACCT_OPERATOR.into(),
                created_at: now,
                via_bearer: false,
            };
            issue_session_response(state, &user, StatusCode::CREATED)
        })
        .await
}

#[derive(Deserialize)]
pub struct LoginReq {
    pub username: String,
    pub password: String,
}

pub async fn login(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<LoginReq>,
) -> ApiResult<Response> {
    verify_csrf(&state, &headers)?;
    if req.password.len() > MAX_PASSWORD_BYTES {
        return Err(ApiError::bad_request(
            "Password must be at most 1,024 bytes.",
        ));
    }
    let username = req.username.trim().to_lowercase();
    let row = state
        .run_blocking(move |state| {
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let now = Utc::now().timestamp();
            if let Err(e) = conn.execute(
                "DELETE FROM sessions WHERE expires_at_unix <= ?1",
                params![now],
            ) {
                tracing::warn!(error = %e, "failed to prune expired sessions during login");
            }
            conn.query_row(
                "SELECT id, username, display_name, password_hash, role, workspace_id, wallet_id, active, created_at
                 FROM users WHERE username = ?1",
                params![username],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, i64>(7)?,
                        r.get::<_, String>(8)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| ApiError::internal("login_q", e))
        })
        .await?;

    let Some((id, uname, display, pw_hash, role_s, ws, wallet, active, created_at)) = row else {
        let raw_pw = req.password;
        let _ =
            tokio::task::spawn_blocking(move || verify_password(&raw_pw, dummy_password_hash()))
                .await;
        return Err(ApiError::unauthorized("Invalid username or password."));
    };
    let raw_pw = req.password;
    let hash_for_check = pw_hash.clone();
    let pw_ok = tokio::task::spawn_blocking(move || verify_password(&raw_pw, &hash_for_check))
        .await
        .map_err(|e| ApiError::internal("verify_join", e))?;
    if active == 0 || !pw_ok {
        let _ = state
            .run_blocking(move |state| {
                let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                db::record_audit(
                    &conn,
                    &uname,
                    &role_s,
                    &ws,
                    "auth.login",
                    &id,
                    "denied",
                    "Failed sign-in attempt",
                );
                Ok(())
            })
            .await;
        return Err(ApiError::unauthorized("Invalid username or password."));
    }
    state
        .run_blocking(move |state| {
            let user = AuthUser {
                id: id.clone(),
                username: uname.clone(),
                display_name: display,
                role: Role::parse(&role_s).unwrap_or(Role::Viewer),
                workspace_id: ws.clone(),
                wallet_id: wallet,
                created_at,
                via_bearer: false,
            };
            {
                let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                db::record_audit(
                    &conn,
                    &uname,
                    &role_s,
                    &ws,
                    "auth.login",
                    &id,
                    "ok",
                    "Signed in",
                );
            }
            issue_session_response(state, &user, StatusCode::OK)
        })
        .await
}

/// Number of workspaces created through public registration (each has one `workspace` wallet).
fn registered_workspace_count(conn: &rusqlite::Connection) -> ApiResult<i64> {
    conn.query_row(
        "SELECT COUNT(*) FROM accounts WHERE kind = 'workspace'",
        [],
        |r| r.get(0),
    )
    .map_err(|e| ApiError::internal("reg_ws_count", e))
}

fn registration_full() -> ApiError {
    ApiError::forbidden(
        "This node has reached its limit of self-registered workspaces. Ask the operator for an account.",
    )
}

pub async fn register(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<SetupReq>,
) -> ApiResult<Response> {
    verify_csrf(&state, &headers)?;
    if !state.config.security.allow_public_registration {
        return Err(ApiError::forbidden(
            "Public registration is disabled on this node.",
        ));
    }
    state
        .run_blocking(move |state| {
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let user_count: i64 = conn
                .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
                .map_err(|e| ApiError::internal("reg_cnt", e))?;
            if user_count == 0 {
                return Err(ApiError::forbidden(
                    "Initial admin setup must be completed before registration.",
                ));
            }
            // Cheap early check so a full node does not spend an Argon2 hash per refused sign-up.
            // The same check runs again inside the registration transaction.
            if registered_workspace_count(&conn)?
                >= i64::from(state.config.security.max_registered_workspaces)
            {
                return Err(registration_full());
            }
            Ok(())
        })
        .await?;
    let username = validate_username(&req.username)?;
    if req.password.len() > MAX_PASSWORD_BYTES {
        return Err(ApiError::bad_request(
            "Password must be at most 1,024 bytes.",
        ));
    }
    validate_password_strength(&req.password, &username)
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let display = req
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&username)
        .chars()
        .take(80)
        .collect::<String>();
    let raw_pw = req.password;
    let pw_hash = tokio::task::spawn_blocking(move || hash_password(&raw_pw))
        .await
        .map_err(|e| ApiError::internal("hash_join", e))?
        .map_err(|e| ApiError::internal("hash_pw", e))?;
    let now = Utc::now().to_rfc3339();
    let short = &Uuid::new_v4().simple().to_string()[..12];
    let user_id = format!("usr_{short}");
    let ws_id = format!("ws_{short}");
    let wallet_id = format!("acct:ws-{short}");

    state
        .run_blocking(move |state| {
            {
                let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                let tx = conn
                    .unchecked_transaction()
                    .map_err(|e| ApiError::internal("reg_tx", e))?;
                let user_count: i64 = tx
                    .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
                    .map_err(|e| ApiError::internal("reg_cnt", e))?;
                if user_count == 0 {
                    return Err(ApiError::forbidden(
                        "Initial admin setup must be completed before registration.",
                    ));
                }
                let exists: i64 = tx
                    .query_row(
                        "SELECT COUNT(*) FROM users WHERE username = ?1",
                        params![username],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                if exists > 0 {
                    return Err(ApiError::conflict("That username is already taken."));
                }
                if registered_workspace_count(&tx)?
                    >= i64::from(state.config.security.max_registered_workspaces)
                {
                    return Err(registration_full());
                }
                tx.execute(
                    "INSERT INTO accounts (id, label, kind, workspace_id, balance_ukex, allow_negative, updated_at)
                     VALUES (?1, ?2, 'workspace', ?3, 0, 0, ?4)",
                    params![wallet_id, format!("{display} Wallet"), ws_id, now],
                )
                .map_err(|e| ApiError::internal("reg_wallet", e))?;
                db::post_ledger_entry_in_tx(
                    &tx,
                    &state.identity.ed25519,
                    db::ACCT_RESERVE,
                    &wallet_id,
                    10_000_000,
                    "genesis",
                    &format!("Starter workspace allocation: {username} (10 KEX)"),
                    Some(&ws_id),
                    None,
                )
                .map_err(|e| ApiError::internal("reg_alloc", e))?;
                tx.execute(
                    "INSERT INTO users (id, username, display_name, password_hash, role, workspace_id, wallet_id, active, created_at)
                     VALUES (?1, ?2, ?3, ?4, 'operator', ?5, ?6, 1, ?7)",
                    params![user_id, username, display, pw_hash, ws_id, wallet_id, now],
                )
                .map_err(|e| ApiError::internal("reg_user", e))?;
                db::record_audit(
                    &tx,
                    &username,
                    "operator",
                    &ws_id,
                    "auth.register",
                    &user_id,
                    "ok",
                    "Registered isolated workspace",
                );
                tx.commit()
                    .map_err(|e| ApiError::internal("reg_commit", e))?;
            }

            let user = AuthUser {
                id: user_id,
                username,
                display_name: display,
                role: Role::Operator,
                workspace_id: ws_id,
                wallet_id,
                created_at: now,
                via_bearer: false,
            };
            issue_session_response(state, &user, StatusCode::CREATED)
        })
        .await
}

pub async fn logout(State(state): State<SharedState>, headers: HeaderMap) -> ApiResult<Response> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, true)?;
            {
                let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                // Invalidate ALL active sessions for the user on logout.
                conn.execute("DELETE FROM sessions WHERE user_id = ?1", params![user.id])
                    .map_err(|e| ApiError::internal("logout", e))?;
                db::record_audit(
                    &conn,
                    &user.username,
                    user.role.as_str(),
                    &user.workspace_id,
                    "auth.logout",
                    &user.id,
                    "ok",
                    "All sessions revoked",
                );
            }
            let clear_sess = state.format_cookie(state.session_cookie_name(), "", 0);
            let clear_csrf = state.format_cookie(state.csrf_cookie_name(), "", 0);
            let mut resp = Json(json!({ "ok": true })).into_response();
            if let Ok(hv) = HeaderValue::from_str(&clear_sess) {
                resp.headers_mut().append(header::SET_COOKIE, hv);
            }
            if let Ok(hv) = HeaderValue::from_str(&clear_csrf) {
                resp.headers_mut().append(header::SET_COOKIE, hv);
            }
            Ok(resp)
        })
        .await
}

#[derive(Deserialize)]
pub struct PasswordReq {
    pub current_password: String,
    pub new_password: String,
}

pub async fn change_password(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<PasswordReq>,
) -> ApiResult<Response> {
    if req.current_password.len() > MAX_PASSWORD_BYTES
        || req.new_password.len() > MAX_PASSWORD_BYTES
    {
        return Err(ApiError::bad_request(
            "Password must be at most 1,024 bytes.",
        ));
    }
    let (user, current_hash) = state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, true)?;
            refuse_api_key_auth(&user)?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let current_hash: String = conn
                .query_row(
                    "SELECT password_hash FROM users WHERE id = ?1",
                    params![user.id],
                    |r| r.get(0),
                )
                .map_err(|e| ApiError::internal("pw_get", e))?;
            Ok((user, current_hash))
        })
        .await?;
    validate_password_strength(&req.new_password, &user.username)
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let cur_pw = req.current_password;
    let pw_ok = tokio::task::spawn_blocking(move || verify_password(&cur_pw, &current_hash))
        .await
        .map_err(|e| ApiError::internal("pw_verify_join", e))?;
    if !pw_ok {
        return Err(ApiError::unauthorized("Current password is incorrect."));
    }
    let new_pw = req.new_password;
    let new_hash = tokio::task::spawn_blocking(move || hash_password(&new_pw))
        .await
        .map_err(|e| ApiError::internal("pw_hash_join", e))?
        .map_err(|e| ApiError::internal("pw_hash", e))?;
    state
        .run_blocking(move |state| {
            {
                // One transaction: the new password, the end of every session, and the end of every API
                // key take effect together, so a credential issued under the old password cannot outlive it.
                let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                let tx = conn
                    .unchecked_transaction()
                    .map_err(|e| ApiError::internal("pw_tx", e))?;
                tx.execute(
                    "UPDATE users SET password_hash = ?1 WHERE id = ?2",
                    params![new_hash, user.id],
                )
                .map_err(|e| ApiError::internal("pw_upd", e))?;
                tx.execute("DELETE FROM sessions WHERE user_id = ?1", params![user.id])
                    .map_err(|e| ApiError::internal("pw_sess", e))?;
                let keys_revoked = tx
                    .execute(
                        "UPDATE api_keys SET revoked = 1 WHERE user_id = ?1 AND revoked = 0",
                        params![user.id],
                    )
                    .map_err(|e| ApiError::internal("pw_keys", e))?;
                tx.commit()
                    .map_err(|e| ApiError::internal("pw_commit", e))?;
                db::record_audit(
                    &conn,
                    &user.username,
                    user.role.as_str(),
                    &user.workspace_id,
                    "auth.password_change",
                    &user.id,
                    "ok",
                    &format!("Password rotated; sessions ended; {keys_revoked} API key(s) revoked"),
                );
            }
            issue_session_response(state, &user, StatusCode::OK)
        })
        .await
}

#[derive(Deserialize)]
pub struct CreateApiKeyReq {
    pub label: String,
    pub role: Option<String>,
}

pub async fn list_api_keys(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let mut stmt = conn
                .prepare(
                    "SELECT id, label, role, prefix, revoked, created_at
                     FROM api_keys WHERE user_id = ?1 ORDER BY created_at DESC",
                )
                .map_err(|e| ApiError::internal("keys_q", e))?;
            let keys: Vec<Value> = stmt
                .query_map(params![user.id], |r| {
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "label": r.get::<_, String>(1)?,
                        "role": r.get::<_, String>(2)?,
                        "prefix": r.get::<_, String>(3)?,
                        "revoked": r.get::<_, i64>(4)? != 0,
                        "created_at": r.get::<_, String>(5)?,
                    }))
                })
                .map_err(|e| ApiError::internal("keys_m", e))?
                .filter_map(Result::ok)
                .collect();
            Ok(Json(json!({ "keys": keys })))
        })
        .await
}

/// API keys and passwords are managed from a signed-in browser session only, so a leaked key
/// cannot mint replacements for itself, revoke the owner's other keys, or rotate the password.
fn refuse_api_key_auth(user: &AuthUser) -> ApiResult<()> {
    if user.via_bearer {
        return Err(ApiError::forbidden(
            "API keys cannot manage API keys or rotate passwords. Sign in with a browser session to continue.",
        ));
    }
    Ok(())
}

pub async fn create_api_key(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<CreateApiKeyReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, true)?;
            refuse_api_key_auth(&user)?;
            let label = req.label.trim();
            if label.is_empty() || label.len() > 80 {
                return Err(ApiError::bad_request("Label must be 1 to 80 characters."));
            }
            let requested = match req.role.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(raw) => Role::parse(raw).ok_or_else(|| {
                    ApiError::bad_request("Role must be admin, operator, agent, or viewer.")
                })?,
                None => Role::Agent.min(user.role),
            };
            if requested > user.role {
                return Err(ApiError::forbidden(
                    "API key role cannot exceed your own role.",
                ));
            }
            let raw_key = format!("oct_{}", random_token(32));
            let prefix = raw_key[..12].to_string();
            let key_hash = blake3_hex(raw_key.as_bytes());
            let id = format!("key_{}", Uuid::new_v4().simple());
            let now = Utc::now().to_rfc3339();
            {
                let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                let active_count: i64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM api_keys WHERE user_id = ?1 AND revoked = 0",
                        params![user.id],
                        |r| r.get(0),
                    )
                    .map_err(|e| ApiError::internal("key_cnt", e))?;
                if active_count >= MAX_ACTIVE_API_KEYS_PER_USER {
                    return Err(ApiError::bad_request(
                        "Maximum of 50 active API keys per user reached. Revoke an unused key first.",
                    ));
                }
                conn.execute(
                    "INSERT INTO api_keys (id, user_id, workspace_id, label, role, prefix, key_hash, revoked, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8)",
                    params![id, user.id, user.workspace_id, label, requested.as_str(), prefix, key_hash, now],
                )
                .map_err(|e| ApiError::internal("key_ins", e))?;
                db::record_audit(
                    &conn,
                    &user.username,
                    user.role.as_str(),
                    &user.workspace_id,
                    "auth.api_key_create",
                    &id,
                    "ok",
                    label,
                );
            }
            Ok((
                StatusCode::CREATED,
                Json(json!({
                    "id": id,
                    "label": label,
                    "role": requested.as_str(),
                    "prefix": prefix,
                    "key": raw_key,
                    "created_at": now,
                })),
            ))
        })
        .await
}

pub async fn revoke_api_key(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, true)?;
            refuse_api_key_auth(&user)?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let changed = if user.role == Role::Admin {
                conn.execute("UPDATE api_keys SET revoked = 1 WHERE id = ?1", params![id])
            } else {
                conn.execute(
                    "UPDATE api_keys SET revoked = 1 WHERE id = ?1 AND user_id = ?2",
                    params![id, user.id],
                )
            }
            .map_err(|e| ApiError::internal("key_rev", e))?;
            if changed == 0 {
                return Err(ApiError::not_found("API key not found."));
            }
            db::record_audit(
                &conn,
                &user.username,
                user.role.as_str(),
                &user.workspace_id,
                "auth.api_key_revoke",
                &id,
                "ok",
                "Revoked",
            );
            Ok(Json(json!({ "ok": true, "id": id })))
        })
        .await
}

pub async fn admin_list_users(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let _admin = authenticate(state, &headers, Role::Admin, false)?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let mut stmt = conn
                .prepare("SELECT id, username, display_name, role, workspace_id, wallet_id, active, created_at FROM users ORDER BY created_at ASC")
                .map_err(|e| ApiError::internal("users_q", e))?;
            let users: Vec<Value> = stmt
                .query_map([], |r| {
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "username": r.get::<_, String>(1)?,
                        "display_name": r.get::<_, String>(2)?,
                        "role": r.get::<_, String>(3)?,
                        "workspace_id": r.get::<_, String>(4)?,
                        "wallet_id": r.get::<_, String>(5)?,
                        "active": r.get::<_, i64>(6)? != 0,
                        "created_at": r.get::<_, String>(7)?,
                    }))
                })
                .map_err(|e| ApiError::internal("users_m", e))?
                .filter_map(Result::ok)
                .collect();
            Ok(Json(json!({ "users": users })))
        })
        .await
}

#[derive(Deserialize)]
pub struct AdminCreateUserReq {
    pub username: String,
    pub display_name: Option<String>,
    pub password: String,
    pub role: String,
}

pub async fn admin_create_user(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<AdminCreateUserReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let admin = state
        .run_blocking(move |state| authenticate(state, &headers, Role::Admin, true))
        .await?;
    let username = validate_username(&req.username)?;
    let role = Role::parse(&req.role)
        .ok_or_else(|| ApiError::bad_request("Role must be admin, operator, agent, or viewer."))?;
    if req.password.len() > MAX_PASSWORD_BYTES {
        return Err(ApiError::bad_request(
            "Password must be at most 1,024 bytes.",
        ));
    }
    validate_password_strength(&req.password, &username)
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let display = req
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&username)
        .chars()
        .take(80)
        .collect::<String>();
    let raw_pw = req.password;
    let pw_hash = tokio::task::spawn_blocking(move || hash_password(&raw_pw))
        .await
        .map_err(|e| ApiError::internal("pw_hash_join", e))?
        .map_err(|e| ApiError::internal("pw_hash", e))?;
    let id = format!("usr_{}", Uuid::new_v4().simple());
    let now = Utc::now().to_rfc3339();
    let needs_own_wallet = matches!(role, Role::Agent | Role::Viewer);
    let wallet_id = if needs_own_wallet {
        format!("acct:user-{id}")
    } else {
        admin.wallet_id.clone()
    };

    state
        .run_blocking(move |state| {
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let tx = conn
                .unchecked_transaction()
                .map_err(|e| ApiError::internal("admin_usr_tx", e))?;
            let exists: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM users WHERE username = ?1",
                    params![username],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if exists > 0 {
                return Err(ApiError::conflict("Username already exists."));
            }
            if needs_own_wallet {
                tx.execute(
                    "INSERT INTO accounts (id, label, kind, workspace_id, balance_ukex, allow_negative, updated_at)
                     VALUES (?1, ?2, 'user', ?3, 0, 0, ?4)",
                    params![wallet_id, format!("{display} Wallet"), admin.workspace_id, now],
                )
                .map_err(|e| ApiError::internal("admin_usr_acct", e))?;
            }
            tx.execute(
                "INSERT INTO users (id, username, display_name, password_hash, role, workspace_id, wallet_id, active, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8)",
                params![id, username, display, pw_hash, role.as_str(), admin.workspace_id, wallet_id, now],
            )
            .map_err(|e| ApiError::internal("admin_usr_ins", e))?;
            db::record_audit(
                &tx,
                &admin.username,
                "admin",
                &admin.workspace_id,
                "admin.user_create",
                &id,
                "ok",
                role.as_str(),
            );
            tx.commit()
                .map_err(|e| ApiError::internal("admin_usr_commit", e))?;
            Ok((
                StatusCode::CREATED,
                Json(json!({
                    "user": {
                        "id": id, "username": username, "display_name": display,
                        "role": role.as_str(), "workspace_id": admin.workspace_id,
                        "wallet_id": wallet_id, "active": true, "created_at": now
                    }
                })),
            ))
        })
        .await
}

pub async fn admin_deactivate_user(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let admin = authenticate(state, &headers, Role::Admin, true)?;
            if admin.id == id {
                return Err(ApiError::bad_request(
                    "You cannot deactivate your own active admin account.",
                ));
            }
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let changed = conn
                .execute("UPDATE users SET active = 0 WHERE id = ?1", params![id])
                .map_err(|e| ApiError::internal("deact", e))?;
            if changed == 0 {
                return Err(ApiError::not_found("User not found."));
            }
            // Immediately invalidate all sessions and API keys for deactivated user.
            if let Err(e) = conn.execute("DELETE FROM sessions WHERE user_id = ?1", params![id]) {
                tracing::warn!(error = %e, user_id = %id, "failed to delete sessions for deactivated user");
            }
            if let Err(e) = conn.execute(
                "UPDATE api_keys SET revoked = 1 WHERE user_id = ?1",
                params![id],
            ) {
                tracing::warn!(error = %e, user_id = %id, "failed to revoke API keys for deactivated user");
            }
            db::record_audit(
                &conn,
                &admin.username,
                "admin",
                &admin.workspace_id,
                "admin.user_deactivate",
                &id,
                "ok",
                "Deactivated and revoked all sessions/keys",
            );
            Ok(Json(json!({ "ok": true, "id": id })))
        })
        .await
}

pub async fn audit_log(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let _admin = authenticate(state, &headers, Role::Admin, false)?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let mut stmt = conn
                .prepare(
                    "SELECT seq, id, actor, role, workspace_id, action, target, outcome, detail, created_at
                     FROM audit_log ORDER BY seq DESC LIMIT 100",
                )
                .map_err(|e| ApiError::internal("audit_q", e))?;
            let entries: Vec<Value> = stmt
                .query_map([], |r| {
                    Ok(json!({
                        "seq": r.get::<_, i64>(0)?,
                        "id": r.get::<_, String>(1)?,
                        "actor": r.get::<_, String>(2)?,
                        "role": r.get::<_, String>(3)?,
                        "workspace_id": r.get::<_, String>(4)?,
                        "action": r.get::<_, String>(5)?,
                        "target": r.get::<_, String>(6)?,
                        "outcome": r.get::<_, String>(7)?,
                        "detail": r.get::<_, String>(8)?,
                        "created_at": r.get::<_, String>(9)?,
                    }))
                })
                .map_err(|e| ApiError::internal("audit_m", e))?
                .filter_map(Result::ok)
                .collect();
            Ok(Json(json!({ "entries": entries })))
        })
        .await
}
