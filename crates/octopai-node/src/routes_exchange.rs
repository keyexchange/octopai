//! KeyExchange double-entry ledger, AP2 mandates, x402 HTTP 402 flow, and cognitive marketplace routes.

use crate::db;
use crate::error::{ApiError, ApiResult};
use crate::state::{authenticate, AuthUser, Role, SharedState};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{Duration, Utc};
use octopai_crypto::{blake3_hex, random_hex};
use octopai_ledger::{
    build_anchor, check_mandate, compute_dynamic_price_ukex, format_kex, mandate_sign_bytes,
    sign_payment_token, split_royalties, verify_ledger, verify_payment_token, LedgerError,
    X402Challenge, X402Requirement, MAX_SAFE_AMOUNT_UKEX,
};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use uuid::Uuid;

fn can_debit_account(user: &AuthUser, account_id: &str) -> bool {
    if account_id == db::ACCT_RESERVE
        || account_id == db::ACCT_ESCROW
        || account_id == db::ACCT_SLASH_POOL
    {
        return false;
    }
    if user.wallet_id == account_id {
        return true;
    }
    // Admin / default-workspace operators may move from operator or arm wallets in their workspace.
    user.workspace_id == db::DEFAULT_WORKSPACE
        && (user.role == Role::Admin || user.role == Role::Operator)
        && (account_id == db::ACCT_OPERATOR || account_id.starts_with("acct:arm-"))
}

pub async fn ledger_overview(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (user, mandates, escrows) = state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let mandates = db::list_mandates(&conn, &user.workspace_id)
                .map_err(|e| ApiError::internal("ldg_m", e))?;
            let escrows = if user.workspace_id == db::DEFAULT_WORKSPACE {
                db::list_escrows(&conn, 50).map_err(|e| ApiError::internal("ldg_esc", e))?
            } else {
                db::list_escrows_for_workspace(&conn, &user.workspace_id, 50)
                    .map_err(|e| ApiError::internal("ldg_esc", e))?
            };
            Ok((user, mandates, escrows))
        })
        .await?;

    // The global invariant is verified over the whole journal, off the async workers and without
    // holding the database lock; accounts and entries are then scoped to the caller's workspace.
    let ws = user.workspace_id.clone();
    let wallet = user.wallet_id.clone();
    let (visible_accounts, recent_entries, invariant) = state
        .with_ledger_snapshot(move |st, accounts, entries| {
            let invariant = verify_ledger(accounts, entries, &st.identity.ed25519.public_key_hex());
            let is_default = ws == db::DEFAULT_WORKSPACE;
            let visible: Vec<_> = accounts
                .iter()
                .filter(|a| is_default || a.workspace_id == ws || a.kind == "arm")
                .cloned()
                .collect();
            let recent: Vec<_> = entries
                .iter()
                .rev()
                .filter(|e| is_default || e.debit_account == wallet || e.credit_account == wallet)
                .take(100)
                .cloned()
                .collect();
            (visible, recent, invariant)
        })
        .await?;

    Ok(Json(json!({
        "accounts": visible_accounts,
        "entries": recent_entries,
        "mandates": mandates,
        "invariant": invariant,
        "escrows": escrows,
    })))
}

#[derive(Deserialize)]
pub struct TransferReq {
    pub from_account: String,
    pub to_account: String,
    pub amount_ukex: i64,
    pub memo: Option<String>,
    pub mandate_id: Option<String>,
}

pub async fn ledger_transfer(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<TransferReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Operator, true)?;
            let from_account = req.from_account.trim();
            let to_account = req.to_account.trim();
            if !can_debit_account(&user, from_account) {
                return Err(ApiError::forbidden(
                    "You are not authorized to debit that account.",
                ));
            }
            if matches!(
                to_account,
                db::ACCT_RESERVE | db::ACCT_ESCROW | db::ACCT_SLASH_POOL
            ) {
                return Err(ApiError::bad_request(
                    "Direct transfers to system reserve, escrow, or slash pool accounts are not permitted.",
                ));
            }
            let memo = req
                .memo
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Direct transfer")
                .chars()
                .take(200)
                .collect::<String>();
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(mid) = req.mandate_id.as_deref().filter(|s| !s.is_empty()) {
                let m = db::get_mandate(&conn, mid, &user.workspace_id)
                    .map_err(|e| ApiError::internal("tx_m", e))?
                    .ok_or_else(|| ApiError::not_found("Mandate not found."))?;
                check_mandate(
                    &m,
                    from_account,
                    req.amount_ukex,
                    "transfer",
                    &state.identity.ed25519.public_key_hex(),
                    Utc::now(),
                )
                .map_err(|e| ApiError::mandate_exceeded(e.to_string()))?;
            }
            let tx = conn
                .unchecked_transaction()
                .map_err(|e| ApiError::internal("tx_begin", e))?;
            if from_account.starts_with("acct:arm-") && user.role != Role::Admin {
                let arm_bal: Option<(i64, i64)> = tx
                    .query_row(
                        "SELECT ac.balance_ukex, a.stake_ukex
                         FROM accounts ac JOIN arms a ON a.wallet_id = ac.id
                         WHERE ac.id = ?1",
                        params![from_account],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(|e| ApiError::internal("tx_arm_stake", e))?;
                if let Some((bal, stake)) = arm_bal {
                    if bal.saturating_sub(req.amount_ukex) < stake {
                        return Err(ApiError::forbidden(
                            "Debiting an arm wallet below its BFT stake requires admin role.",
                        ));
                    }
                }
            }
            let entry = db::post_ledger_entry_in_tx(
                &tx,
                &state.identity.ed25519,
                from_account,
                to_account,
                req.amount_ukex,
                "transfer",
                &memo,
                None,
                req.mandate_id.as_deref(),
            )
            .map_err(|e| {
                if e.downcast_ref::<LedgerError>().is_some() || e.to_string().contains("unknown") {
                    ApiError::bad_request(e.to_string())
                } else {
                    ApiError::internal("tx_post", e)
                }
            })?;
            if let Some(mid) = req.mandate_id.as_deref().filter(|s| !s.is_empty()) {
                let ok = db::reserve_mandate_in_tx(&tx, mid, &user.workspace_id, req.amount_ukex)
                    .map_err(|e| ApiError::internal("tx_mandate", e))?;
                if !ok {
                    return Err(ApiError::mandate_exceeded(
                        "Spending mandate limit reached for this transfer.",
                    ));
                }
            }
            tx.commit()
                .map_err(|e| ApiError::internal("tx_commit", e))?;
            state.emit_workspace_event(
                &conn,
                &user.workspace_id,
                &format!("octopai/{}/ledger/transfer", state.config.node.fabric_name),
                "ledger",
                json!({ "entry_id": entry.id, "from": entry.debit_account, "to": entry.credit_account, "amount_ukex": entry.amount_ukex }),
            );
            Ok((StatusCode::CREATED, Json(json!({ "entry": entry }))))
        })
        .await
}

pub async fn ledger_verify(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| authenticate(state, &headers, Role::Viewer, false))
        .await?;
    let inv = state.verify_ledger_offloaded().await?;
    Ok(Json(serde_json::to_value(inv).unwrap_or(Value::Null)))
}

pub async fn ledger_anchor(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| authenticate(state, &headers, Role::Viewer, false))
        .await?;
    let anchor = state
        .with_ledger_snapshot(|st, accounts, entries| {
            let inv = verify_ledger(accounts, entries, &st.identity.ed25519.public_key_hex());
            build_anchor(
                &st.config.node.id,
                &st.config.node.fabric_name,
                entries,
                inv.balanced && inv.chain_valid,
                &st.identity,
            )
            .map_err(|e| e.to_string())
        })
        .await?
        .map_err(|e| ApiError::internal("la_build", e))?;
    Ok(Json(serde_json::to_value(anchor).unwrap_or(Value::Null)))
}

#[derive(Deserialize)]
pub struct CreateMandateReq {
    pub label: String,
    pub account_id: Option<String>,
    pub max_total_ukex: i64,
    pub max_per_tx_ukex: i64,
    pub allowed_categories: Option<Vec<String>>,
    pub ttl_seconds: Option<i64>,
}

pub async fn create_mandate(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<CreateMandateReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Operator, true)?;
            let label = req.label.trim();
            if label.is_empty() || label.len() > 100 {
                return Err(ApiError::bad_request("Label must be 1 to 100 characters."));
            }
            let account_id = req.account_id.unwrap_or_else(|| user.wallet_id.clone());
            if !can_debit_account(&user, &account_id) {
                return Err(ApiError::forbidden(
                    "Cannot create a mandate for that account.",
                ));
            }
            if !(1..=MAX_SAFE_AMOUNT_UKEX).contains(&req.max_total_ukex)
                || !(1..=MAX_SAFE_AMOUNT_UKEX).contains(&req.max_per_tx_ukex)
                || req.max_per_tx_ukex > req.max_total_ukex
            {
                return Err(ApiError::bad_request(
                    "Mandate limits must be positive and max_per_tx_ukex cannot exceed max_total_ukex.",
                ));
            }
            let ttl = req.ttl_seconds.unwrap_or(86_400).clamp(60, 31_536_000);
            let cats: Vec<String> = req
                .allowed_categories
                .unwrap_or_else(|| vec!["*".into()])
                .into_iter()
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty())
                .collect();
            if cats.is_empty() {
                return Err(ApiError::bad_request(
                    "allowed_categories cannot be empty; pass [\"*\"] for all categories.",
                ));
            }
            if cats.len() > MAX_MANDATE_CATEGORIES || cats.iter().any(|c| c.chars().count() > 40) {
                return Err(ApiError::bad_request(
                    "allowed_categories may hold at most 16 entries of at most 40 characters each.",
                ));
            }
            let id = format!("mnd_{}", Uuid::new_v4().simple());
            let now = Utc::now();
            let expires_at = (now + Duration::seconds(ttl)).to_rfc3339();
            let created_at = now.to_rfc3339();
            let sig = state.identity.ed25519.sign_hex(&mandate_sign_bytes(
                &id,
                &user.workspace_id,
                &account_id,
                req.max_total_ukex,
                req.max_per_tx_ukex,
                &cats,
                &expires_at,
            ));
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let active: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM mandates WHERE workspace_id = ?1 AND status = 'active'",
                    params![user.workspace_id],
                    |r| r.get(0),
                )
                .map_err(|e| ApiError::internal("mnd_cnt", e))?;
            if active >= db::MAX_ACTIVE_MANDATES_PER_WORKSPACE {
                return Err(ApiError::bad_request(
                    "This workspace already has 100 active spending mandates. Revoke one first.",
                ));
            }
            conn.execute(
                "INSERT INTO mandates (id, workspace_id, label, account_id, max_total_ukex, max_per_tx_ukex, spent_ukex,
                                       allowed_categories_json, status, expires_at, signature_hex, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, 'active', ?8, ?9, ?10)",
                params![
                    id,
                    user.workspace_id,
                    label,
                    account_id,
                    req.max_total_ukex,
                    req.max_per_tx_ukex,
                    serde_json::to_string(&cats).unwrap_or_else(|_| "[]".into()),
                    expires_at,
                    sig,
                    created_at,
                ],
            )
            .map_err(|e| ApiError::internal("mnd_ins", e))?;
            let mandate = db::get_mandate(&conn, &id, &user.workspace_id)
                .map_err(|e| ApiError::internal("mnd_get", e))?;
            Ok((StatusCode::CREATED, Json(json!({ "mandate": mandate }))))
        })
        .await
}

pub async fn revoke_mandate(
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
                    "UPDATE mandates SET status = 'revoked' WHERE id = ?1 AND workspace_id = ?2",
                    params![id, user.workspace_id],
                )
                .map_err(|e| ApiError::internal("mnd_rev", e))?;
            if changed == 0 {
                return Err(ApiError::not_found("Mandate not found."));
            }
            Ok(Json(json!({ "ok": true, "id": id })))
        })
        .await
}

// ---------------------------------------------------------------------------
// Cognitive Marketplace + x402 (HTTP 402 Payment Required)
// ---------------------------------------------------------------------------

fn row_to_product(r: &rusqlite::Row<'_>, owned: bool) -> rusqlite::Result<Value> {
    let base: i64 = r.get(7)?;
    let tokens: i64 = r.get(8)?;
    let sales: i64 = r.get(9)?;
    let price = compute_dynamic_price_ukex(base, tokens, sales);
    let parents_s: String = r.get(10)?;
    let parents: Vec<String> = serde_json::from_str(&parents_s).unwrap_or_default();
    Ok(json!({
        "id": r.get::<_, String>(0)?,
        "title": r.get::<_, String>(1)?,
        "summary": r.get::<_, String>(2)?,
        "category": r.get::<_, String>(3)?,
        "producer_arm_id": r.get::<_, String>(4)?,
        "producer_account_id": r.get::<_, String>(5)?,
        "content_hash": r.get::<_, String>(6)?,
        "base_price_ukex": base,
        "current_price_ukex": price,
        "current_price_kex": format_kex(price),
        "compute_tokens": tokens,
        "sales_count": sales,
        "parent_product_ids": parents,
        "ed25519_sig": r.get::<_, String>(11)?,
        "pq_sig_fingerprint": r.get::<_, String>(12)?,
        "created_at": r.get::<_, String>(13)?,
        "purchased": owned,
    }))
}

#[derive(Deserialize)]
pub struct ProductListQuery {
    /// Number of products to return, newest first (default 100, at most 200).
    pub limit: Option<usize>,
}

/// Most products one call to the product list returns.
pub const MAX_PRODUCT_LIST: usize = 200;
const MAX_PRODUCT_SUMMARY_CHARS: usize = 500;
const MAX_CATEGORY_CHARS: usize = 40;
const MAX_MANDATE_CATEGORIES: usize = 16;

pub async fn list_products(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(q): Query<ProductListQuery>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            let limit = q.limit.unwrap_or(100).clamp(1, MAX_PRODUCT_LIST) as i64;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let mut pstmt = conn
                .prepare("SELECT DISTINCT product_id FROM purchases WHERE workspace_id = ?1")
                .map_err(|e| ApiError::internal("pur_q", e))?;
            let owned: BTreeSet<String> = pstmt
                .query_map(params![user.workspace_id], |r| r.get(0))
                .map_err(|e| ApiError::internal("pur_m", e))?
                .filter_map(Result::ok)
                .collect();
            let mut stmt = conn
                .prepare(
                    "SELECT id, title, summary, category, producer_arm_id, producer_account_id, content_hash,
                            base_price_ukex, compute_tokens, sales_count, parent_ids_json, ed25519_sig,
                            pq_sig_fingerprint, created_at
                     FROM products ORDER BY created_at DESC, rowid DESC LIMIT ?1",
                )
                .map_err(|e| ApiError::internal("prod_q", e))?;
            let products: Vec<Value> = stmt
                .query_map(params![limit], |r| {
                    let pid: String = r.get(0)?;
                    row_to_product(r, owned.contains(&pid))
                })
                .map_err(|e| ApiError::internal("prod_m", e))?
                .filter_map(Result::ok)
                .collect();
            Ok(Json(json!({ "products": products })))
        })
        .await
}

#[derive(Deserialize)]
pub struct CreateProductReq {
    pub title: String,
    pub summary: String,
    pub category: String,
    pub producer_arm_id: String,
    pub content: String,
    pub base_price_ukex: i64,
    pub compute_tokens: Option<i64>,
    pub parent_product_ids: Option<Vec<String>>,
}

pub async fn create_product(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<CreateProductReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Agent, true)?;
            let title = req.title.trim();
            if title.is_empty() || title.len() > 140 {
                return Err(ApiError::bad_request("Title must be 1 to 140 characters."));
            }
            if req.content.trim().is_empty() || req.content.len() > 100_000 {
                return Err(ApiError::bad_request("Content must be 1 to 100,000 bytes."));
            }
            if !(100..=MAX_SAFE_AMOUNT_UKEX).contains(&req.base_price_ukex) {
                return Err(ApiError::bad_request(
                    "base_price_ukex must be at least 100.",
                ));
            }
            let summary = req.summary.trim();
            if summary.chars().count() > MAX_PRODUCT_SUMMARY_CHARS {
                return Err(ApiError::bad_request(
                    "Summary must be at most 500 characters.",
                ));
            }
            let category = req.category.trim().to_lowercase();
            if category.chars().count() > MAX_CATEGORY_CHARS
                || !category
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
            {
                return Err(ApiError::bad_request(
                    "Category must be at most 40 characters: letters, digits, '_' or '-'.",
                ));
            }
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let published: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM products WHERE workspace_id = ?1",
                    params![user.workspace_id],
                    |r| r.get(0),
                )
                .map_err(|e| ApiError::internal("prod_cnt", e))?;
            if published >= db::MAX_PRODUCTS_PER_WORKSPACE {
                return Err(ApiError::bad_request(
                    "This workspace has reached its limit of 200 published products.",
                ));
            }
            let producer_wallet: String = conn
                .query_row(
                    "SELECT wallet_id FROM arms WHERE id = ?1",
                    params![req.producer_arm_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| ApiError::internal("prod_arm", e))?
                .ok_or_else(|| ApiError::bad_request("Unknown producer_arm_id."))?;

            let raw_parents = req.parent_product_ids.unwrap_or_default();
            if raw_parents.len() > 16 {
                return Err(ApiError::bad_request(
                    "At most 16 parent_product_ids are allowed.",
                ));
            }
            let mut parents: Vec<String> = raw_parents
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            parents.sort();
            parents.dedup();
            for pid in &parents {
                let exists: i64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM products WHERE id = ?1",
                        params![pid],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                if exists == 0 {
                    return Err(ApiError::bad_request(format!(
                        "Parent product '{pid}' not found."
                    )));
                }
            }

            let id = format!("prd_{}", Uuid::new_v4().simple());
            let content_hash = blake3_hex(req.content.as_bytes());
            let hybrid = state
                .identity
                .sign(format!("octopai-product:v1:{id}:{content_hash}").as_bytes())
                .map_err(|e| ApiError::internal("prod_sign", e))?;
            let tokens = req.compute_tokens.unwrap_or(0).clamp(0, 10_000_000);
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO products (id, workspace_id, title, summary, category, producer_arm_id, producer_account_id,
                                       content, content_hash, base_price_ukex, compute_tokens, sales_count,
                                       parent_ids_json, ed25519_sig, pq_sig_fingerprint, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, ?12, ?13, ?14, ?15)",
                params![
                    id,
                    user.workspace_id,
                    title,
                    summary,
                    if category.is_empty() { "synthesis" } else { &category },
                    req.producer_arm_id,
                    producer_wallet,
                    req.content,
                    content_hash,
                    req.base_price_ukex,
                    tokens,
                    serde_json::to_string(&parents).unwrap_or_else(|_| "[]".into()),
                    hybrid.ed25519_sig_hex,
                    hybrid.pq_sig_fingerprint,
                    now,
                ],
            )
            .map_err(|e| ApiError::internal("prod_ins", e))?;
            let prod = conn
                .query_row(
                    "SELECT id, title, summary, category, producer_arm_id, producer_account_id, content_hash,
                            base_price_ukex, compute_tokens, sales_count, parent_ids_json, ed25519_sig,
                            pq_sig_fingerprint, created_at
                     FROM products WHERE id = ?1",
                    params![id],
                    |r| row_to_product(r, false),
                )
                .map_err(|e| ApiError::internal("prod_get", e))?;
            Ok((StatusCode::CREATED, Json(json!({ "product": prod }))))
        })
        .await
}

/// Real HTTP `402 Payment Required` (`x402`) gated product access.
pub async fn access_product(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            let mut conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let row = conn
                .query_row(
                    "SELECT id, title, summary, category, producer_arm_id, producer_account_id, content_hash,
                            base_price_ukex, compute_tokens, sales_count, parent_ids_json, ed25519_sig,
                            pq_sig_fingerprint, created_at, content
                     FROM products WHERE id = ?1",
                    params![id],
                    |r| Ok((row_to_product(r, false)?, r.get::<_, String>(14)?)),
                )
                .optional()
                .map_err(|e| ApiError::internal("acc_p", e))?;
            let Some((mut product, content)) = row else {
                return Err(ApiError::not_found("Product not found."));
            };

            // 1. Check x402 payment receipt header (`PAYMENT-SIGNATURE` or `X-Payment`)
            let header_tok = headers
                .get("payment-signature")
                .or_else(|| headers.get("x-payment"))
                .and_then(|v| v.to_str().ok());
            if let Some(tok) = header_tok {
                if let Some((buyer, entry_hash)) =
                    verify_payment_token(&state.identity.ed25519.public_key_hex(), tok, &id)
                {
                    let recorded: i64 = conn
                        .query_row(
                            "SELECT COUNT(*) FROM purchases WHERE product_id = ?1 AND entry_hash = ?2",
                            params![id, entry_hash],
                            |r| r.get(0),
                        )
                        .unwrap_or(0);
                    if recorded > 0 {
                        product["purchased"] = json!(true);
                        return Ok(Json(json!({
                            "product": product,
                            "content": content,
                            "receipt": { "verified_via": "x402-header", "buyer_account_id": buyer, "entry_hash": entry_hash }
                        }))
                        .into_response());
                    }
                }
            }

            // 2. Check existing workspace purchase
            let existing: Option<(String, String, i64, String, String)> = conn
                .query_row(
                    "SELECT id, buyer_account_id, amount_ukex, entry_hash, created_at
                     FROM purchases WHERE product_id = ?1 AND workspace_id = ?2 ORDER BY created_at DESC LIMIT 1",
                    params![id, user.workspace_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()
                .map_err(|e| ApiError::internal("acc_pur", e))?;
            if let Some((rid, buyer, amt, eh, ts)) = existing {
                product["purchased"] = json!(true);
                return Ok(Json(json!({
                    "product": product,
                    "content": content,
                    "receipt": {
                        "id": rid, "verified_via": "ledger-purchase",
                        "buyer_account_id": buyer, "amount_ukex": amt,
                        "entry_hash": eh, "created_at": ts
                    }
                }))
                .into_response());
            }

            // 3. Return HTTP 402 Payment Required with x402 `PAYMENT-REQUIRED` header and persist the
            // challenge bound to (nonce_hash, product_id, workspace_id, user_id, price_ukex, expires_at).
            let price = product["current_price_ukex"].as_i64().unwrap_or(0);
            let pay_to = product["producer_account_id"]
                .as_str()
                .unwrap_or(db::ACCT_OPERATOR)
                .to_string();
            let title = product["title"].as_str().unwrap_or("Product").to_string();
            let nonce = random_hex(16);
            let now = Utc::now();
            let now_unix = now.timestamp();
            let expires_at = now + Duration::seconds(db::X402_CHALLENGE_TTL_SECS);
            let expires_at_unix = expires_at.timestamp();
            // Only persist redeemable challenges for roles permitted to call POST /purchase (Agent+).
            // Read-only Viewer callers still receive the 402 price quote without mutating SQLite or
            // occupying/evicting challenge slots.
            if user.role >= Role::Agent {
                let nonce_hash = blake3_hex(nonce.as_bytes());
                let stored = db::store_x402_challenge(
                    &mut conn,
                    &nonce_hash,
                    &id,
                    &user.workspace_id,
                    &user.id,
                    price,
                    now_unix,
                    expires_at_unix,
                )
                .map_err(|e| ApiError::internal("x402_store", e))?;
                if !stored {
                    return Err(ApiError::rate_limited());
                }
            }
            let challenge = X402Challenge {
                x402_version: 1,
                accepts: vec![X402Requirement {
                    scheme: "kex-exact".into(),
                    network: state.config.node.fabric_name.clone(),
                    max_amount_required_ukex: price,
                    max_amount_required_kex: format_kex(price),
                    pay_to,
                    resource: format!("/api/v1/marketplace/products/{id}/access"),
                    description: format!("Unlock signed Value-Add Product: {title}"),
                    nonce,
                    expires_at: expires_at.to_rfc3339(),
                }],
            };
            let encoded = challenge.encode_header();
            let mut resp = (
                StatusCode::PAYMENT_REQUIRED,
                Json(json!({
                    "x402_version": 1,
                    "error": {
                        "code": "payment_required",
                        "message": format!("Payment of {} KEX ({price} ukex) is required to access this product.", format_kex(price)),
                    },
                    "accepts": challenge.accepts,
                })),
            )
                .into_response();
            if let Ok(hv) = HeaderValue::from_str(&encoded) {
                resp.headers_mut().insert("payment-required", hv);
            }
            Ok(resp)
        })
        .await
}

#[derive(Deserialize)]
pub struct PurchaseReq {
    pub buyer_account_id: Option<String>,
    pub mandate_id: Option<String>,
    pub x402_nonce: Option<String>,
}

pub async fn purchase_product(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<PurchaseReq>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Agent, true)?;
            let buyer = req
                .buyer_account_id
                .unwrap_or_else(|| user.wallet_id.clone());
            if !can_debit_account(&user, &buyer) {
                return Err(ApiError::forbidden(
                    "You are not authorized to spend from that account.",
                ));
            }
            let mut conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| ApiError::internal("buy_tx_begin", e))?;

            type ProductRow = (String, String, String, String, i64, i64, i64, String);
            let row: Option<ProductRow> = tx
                .query_row(
                    "SELECT title, category, producer_account_id, content, base_price_ukex, compute_tokens, sales_count, parent_ids_json
                     FROM products WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
                )
                .optional()
                .map_err(|e| ApiError::internal("buy_q", e))?;
            let Some((title, category, producer_acct, content, base, tokens, sales, parents_s)) =
                row
            else {
                return Err(ApiError::not_found("Product not found."));
            };

            let nonce = req
                .x402_nonce
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    ApiError::bad_request(
                        "Missing x402_nonce: request a 402 challenge from GET /api/v1/marketplace/products/{id}/access first.",
                    )
                })?;
            if nonce.len() > 128 || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(ApiError::bad_request("Invalid x402_nonce format."));
            }
            let nonce_norm = nonce.to_ascii_lowercase();
            let nonce_hash = blake3_hex(nonce_norm.as_bytes());
            let now_dt = Utc::now();
            let now_unix = now_dt.timestamp();

            let challenge = db::get_x402_challenge_in_tx(&tx, &nonce_hash)
                .map_err(|e| ApiError::internal("buy_x402_q", e))?
                .ok_or_else(|| ApiError::bad_request("Unknown x402 challenge nonce."))?;
            if challenge.workspace_id != user.workspace_id || challenge.user_id != user.id {
                return Err(ApiError::forbidden(
                    "Challenge nonce was issued to a different caller.",
                ));
            }
            if challenge.product_id != id {
                return Err(ApiError::bad_request(
                    "Challenge nonce was issued for a different product.",
                ));
            }
            if challenge.used_at_unix.is_some() {
                return Err(ApiError::conflict("Challenge nonce has already been used."));
            }
            if challenge.expires_at_unix <= now_unix {
                return Err(ApiError::bad_request(
                    "Challenge nonce has expired; request a new challenge from GET /api/v1/marketplace/products/{id}/access.",
                ));
            }

            if buyer == producer_acct {
                return Err(ApiError::bad_request(
                    "Buyer and producer accounts must differ.",
                ));
            }
            // A caller can hold several open challenges, so a new one does not prove that the
            // product is still unpaid.
            let owned: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM purchases WHERE product_id = ?1 AND workspace_id = ?2)",
                    params![id, user.workspace_id],
                    |r| r.get(0),
                )
                .map_err(|e| ApiError::internal("buy_owned", e))?;
            if owned {
                return Err(ApiError::conflict(
                    "This workspace already owns this product; read it from GET /api/v1/marketplace/products/{id}/access.",
                ));
            }
            let current_price = compute_dynamic_price_ukex(base, tokens, sales);
            if current_price > challenge.price_ukex {
                return Err(ApiError::conflict(format!(
                    "Product price increased from {} KEX ({} ukex) to {} KEX ({} ukex) since this challenge was issued; request a fresh 402 challenge from /access.",
                    format_kex(challenge.price_ukex),
                    challenge.price_ukex,
                    format_kex(current_price),
                    current_price,
                )));
            }
            // Never charge more than the challenge quoted; if the price dropped, charge the lower price.
            let price = current_price;

            if let Some(mid) = req.mandate_id.as_deref().filter(|s| !s.is_empty()) {
                let m = db::get_mandate(&tx, mid, &user.workspace_id)
                    .map_err(|e| ApiError::internal("buy_m", e))?
                    .ok_or_else(|| ApiError::not_found("Mandate not found."))?;
                check_mandate(
                    &m,
                    &buyer,
                    price,
                    &category,
                    &state.identity.ed25519.public_key_hex(),
                    now_dt,
                )
                .map_err(|e| ApiError::mandate_exceeded(e.to_string()))?;
            }

            // Check full balance up front before royalty splits
            let bal: i64 = tx
                .query_row(
                    "SELECT balance_ukex FROM accounts WHERE id = ?1",
                    params![buyer],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| ApiError::internal("buy_bal", e))?
                .ok_or_else(|| ApiError::bad_request("Unknown buyer account."))?;
            if bal < price {
                return Err(ApiError::bad_request(format!(
                    "Insufficient balance: have {bal} ukex, need {price} ukex."
                )));
            }

            let parent_ids: Vec<String> = serde_json::from_str(&parents_s).unwrap_or_default();
            let mut parent_wallets = Vec::new();
            for pid in &parent_ids {
                if let Ok(pw) = tx.query_row::<String, _, _>(
                    "SELECT producer_account_id FROM products WHERE id = ?1",
                    params![pid],
                    |r| r.get(0),
                ) {
                    if pw != buyer {
                        parent_wallets.push((pid.clone(), pw));
                    }
                }
            }

            // Consume the challenge nonce inside the same transaction as the ledger entries so concurrent
            // reuses cannot both succeed and any rollback preserves the nonce for a corrected retry.
            let consumed = db::consume_x402_challenge_in_tx(
                &tx,
                &nonce_hash,
                &id,
                &user.workspace_id,
                &user.id,
                now_unix,
            )
            .map_err(|e| ApiError::internal("buy_x402_use", e))?;
            if !consumed {
                return Err(ApiError::conflict(
                    "Challenge nonce has already been used or expired.",
                ));
            }

            let (producer_net, shares) = split_royalties(price, parent_wallets.len());
            let entry = db::post_ledger_entry_in_tx(
                &tx,
                &state.identity.ed25519,
                &buyer,
                &producer_acct,
                producer_net,
                "purchase",
                &format!("x402 purchase: {title}"),
                Some(&id),
                req.mandate_id.as_deref(),
            )
            .map_err(|e| ApiError::internal("buy_post", e))?;

            let mut royalties_paid = Vec::new();
            for ((pid, pw), share) in parent_wallets.iter().zip(shares.iter()) {
                if *share > 0 {
                    let re = db::post_ledger_entry_in_tx(
                        &tx,
                        &state.identity.ed25519,
                        &buyer,
                        pw,
                        *share,
                        "royalty",
                        &format!("5% provenance royalty for {pid} (via {title})"),
                        Some(&id),
                        req.mandate_id.as_deref(),
                    )
                    .map_err(|e| ApiError::internal("buy_royalty", e))?;
                    royalties_paid.push(json!({ "parent_id": pid, "account_id": pw, "amount_ukex": share, "entry_id": re.id }));
                }
            }

            if let Some(mid) = req.mandate_id.as_deref().filter(|s| !s.is_empty()) {
                let ok = db::reserve_mandate_in_tx(&tx, mid, &user.workspace_id, price)
                    .map_err(|e| ApiError::internal("buy_mandate_upd", e))?;
                if !ok {
                    return Err(ApiError::mandate_exceeded(
                        "Spending mandate limit reached for this purchase.",
                    ));
                }
            }
            tx.execute(
                "UPDATE products SET sales_count = sales_count + 1 WHERE id = ?1",
                params![id],
            )
            .map_err(|e| ApiError::internal("buy_sales_upd", e))?;

            let payment_token =
                sign_payment_token(&state.identity.ed25519, &id, &buyer, &entry.entry_hash)
                    .map_err(|e| ApiError::internal("buy_token", e))?;
            let receipt_id = format!("rcp_{}", Uuid::new_v4().simple());
            let now = Utc::now().to_rfc3339();
            tx.execute(
                "INSERT INTO purchases (id, product_id, workspace_id, buyer_account_id, amount_ukex, entry_id, entry_hash, payment_token, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![receipt_id, id, user.workspace_id, buyer, price, entry.id, entry.entry_hash, payment_token, now],
            )
            .map_err(|e| ApiError::internal("buy_rcp", e))?;
            tx.commit()
                .map_err(|e| ApiError::internal("buy_tx_commit", e))?;

            state.emit_workspace_event(
                &conn,
                &user.workspace_id,
                &format!("octopai/{}/ledger/purchase", state.config.node.fabric_name),
                "ledger",
                json!({ "product_id": id, "title": title, "buyer": buyer, "amount_ukex": price, "royalties": royalties_paid.len() }),
            );

            Ok(Json(json!({
                "receipt": {
                    "id": receipt_id,
                    "product_id": id,
                    "buyer_account_id": buyer,
                    "amount_ukex": price,
                    "amount_kex": format_kex(price),
                    "producer_net_ukex": producer_net,
                    "royalties": royalties_paid,
                    "entry_id": entry.id,
                    "entry_hash": entry.entry_hash,
                    "created_at": now,
                },
                "payment_token": payment_token,
                "content": content,
                "entry": entry,
            })))
        })
        .await
}
