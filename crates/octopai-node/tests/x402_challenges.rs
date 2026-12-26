//! Integration tests for server-enforced HTTP 402 (`x402`) purchase challenges:
//! - Valid challenge issuance and single-use consumption
//! - Rejections: missing, malformed, unknown, expired, already used, wrong product, wrong caller
//! - Concurrent reuse race protection (atomic consumption inside ledger transaction)
//! - Rollback safety on failed purchase (nonce not burned on mandate or balance failure)
//! - Dynamic price changes (rise rejected with 409; drop charged at lower current price)
//! - Storage bounds (per-user open challenge cap, expiry pruning, global cap)
//! - In-place migration upgrade from an existing 1.1.1 SQLite database

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use octopai_crypto::{blake3_hex, SecretBox};
use octopai_node::config::AppConfig;
use octopai_node::db;
use octopai_node::state::AppState;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;
use uuid::Uuid;

fn make_state(allow_public_registration: bool) -> (Arc<AppState>, axum::Router) {
    let mut cfg = AppConfig::default();
    cfg.security.rate_limit_per_minute = 5_000;
    cfg.security.auth_rate_limit_per_minute = 500;
    cfg.security.allow_public_registration = allow_public_registration;
    let sb = SecretBox::generate();
    let (conn, id) = db::open_memory(&sb).expect("in-memory db");
    let state = AppState::new(cfg, conn, sb, id).expect("init state");
    let app = octopai_node::build_router(state.clone());
    (state, app)
}

async fn send(
    app: &axum::Router,
    method: Method,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, axum::http::HeaderMap, String) {
    let mut b = Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let req = match body {
        Some(v) => b
            .header("content-type", "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let hdrs = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, hdrs, String::from_utf8_lossy(&bytes).to_string())
}

fn cookies_of(hdrs: &axum::http::HeaderMap) -> String {
    hdrs.get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|s| s.split(';').next())
        .collect::<Vec<_>>()
        .join("; ")
}

async fn setup_admin(app: &axum::Router) -> (String, String) {
    let (_, ch, cb) = send(app, Method::GET, "/api/v1/auth/csrf", &[], None).await;
    let csrf0 = serde_json::from_str::<Value>(&cb).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let ck0 = cookies_of(&ch);
    let (st, sh, sb) = send(
        app,
        Method::POST,
        "/api/v1/auth/setup",
        &[("cookie", &ck0), ("x-csrf-token", &csrf0)],
        Some(json!({
            "username": "admin",
            "display_name": "Admin",
            "password": "x402-strong-admin-passphrase-2026!"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sb}");
    let csrf = serde_json::from_str::<Value>(&sb).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    (cookies_of(&sh), csrf)
}

async fn register_user(app: &axum::Router, username: &str) -> (String, String, String) {
    let (_, ch, cb) = send(app, Method::GET, "/api/v1/auth/csrf", &[], None).await;
    let csrf0 = serde_json::from_str::<Value>(&cb).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let ck0 = cookies_of(&ch);
    let (st, sh, sb) = send(
        app,
        Method::POST,
        "/api/v1/auth/register",
        &[("cookie", &ck0), ("x-csrf-token", &csrf0)],
        Some(json!({
            "username": username,
            "display_name": username,
            "password": "x402-strong-user-passphrase-2026!"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sb}");
    let v: Value = serde_json::from_str(&sb).unwrap();
    let csrf = v["csrf_token"].as_str().unwrap().to_string();
    let wallet = v["user"]["wallet_id"].as_str().unwrap().to_string();
    (cookies_of(&sh), csrf, wallet)
}

async fn publish_product(
    app: &axum::Router,
    hdrs: &[(&str, &str)],
    title: &str,
    base_price_ukex: i64,
) -> String {
    let (st, _, body) = send(
        app,
        Method::POST,
        "/api/v1/marketplace/products",
        hdrs,
        Some(json!({
            "title": title,
            "summary": "Signed x402 test artifact",
            "category": "research",
            "producer_arm_id": "arm-coral",
            "content": format!("Secret content for {title}"),
            "base_price_ukex": base_price_ukex,
            "compute_tokens": 0
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    serde_json::from_str::<Value>(&body).unwrap()["product"]["id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn get_challenge_nonce(
    app: &axum::Router,
    hdrs: &[(&str, &str)],
    product_id: &str,
) -> (String, i64) {
    let (st, resp_hdrs, body) = send(
        app,
        Method::GET,
        &format!("/api/v1/marketplace/products/{product_id}/access"),
        hdrs,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::PAYMENT_REQUIRED, "{body}");
    assert!(resp_hdrs.get("payment-required").is_some());
    let v: Value = serde_json::from_str(&body).unwrap();
    let accept = &v["accepts"][0];
    (
        accept["nonce"].as_str().unwrap().to_string(),
        accept["max_amount_required_ukex"].as_i64().unwrap(),
    )
}

#[tokio::test]
async fn x402_enforces_missing_unknown_expired_wrong_product_wrong_caller_and_replay() {
    let (state, app) = make_state(true);
    let (admin_ck, admin_csrf) = setup_admin(&app).await;
    let ah = [
        ("cookie", admin_ck.as_str()),
        ("x-csrf-token", admin_csrf.as_str()),
    ];

    let prod_a = publish_product(&app, &ah, "Artifact A", 10_000).await;
    let prod_b = publish_product(&app, &ah, "Artifact B", 10_000).await;

    // 1. Missing x402_nonce -> 400 invalid_input
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod_a}/purchase"),
        &ah,
        Some(json!({"buyer_account_id": "acct:operator"})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"]["code"],
        "invalid_input"
    );

    // 2. Malformed (non-hex) nonce -> 400 invalid_input
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod_a}/purchase"),
        &ah,
        Some(json!({"buyer_account_id": "acct:operator", "x402_nonce": "not-valid-hex!"})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");

    // 3. Unknown nonce -> 400 invalid_input
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod_a}/purchase"),
        &ah,
        Some(json!({
            "buyer_account_id": "acct:operator",
            "x402_nonce": "0123456789abcdef0123456789abcdef"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("Unknown x402 challenge nonce"));

    // Issue challenge for prod_a as admin
    let (nonce_a, price_a) = get_challenge_nonce(&app, &ah, &prod_a).await;
    assert_eq!(price_a, 10_000);

    // 4. Nonce issued for prod_a used against prod_b -> 400 invalid_input
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod_b}/purchase"),
        &ah,
        Some(json!({"buyer_account_id": "acct:operator", "x402_nonce": nonce_a})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("different product"));

    // 5. Nonce issued to admin used by a different user (separate workspace) -> 403 forbidden
    let (bob_ck, bob_csrf, bob_wallet) = register_user(&app, "bob_buyer").await;
    let bh = [
        ("cookie", bob_ck.as_str()),
        ("x-csrf-token", bob_csrf.as_str()),
    ];
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod_a}/purchase"),
        &bh,
        Some(json!({"buyer_account_id": bob_wallet, "x402_nonce": nonce_a})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"]["code"],
        "forbidden"
    );

    // 6. Nonce issued to admin used by another user in the SAME workspace -> 403 forbidden
    let (st, _, body) = send(
        &app,
        Method::POST,
        "/api/v1/admin/users",
        &ah,
        Some(json!({
            "username": "ws_peer_agent",
            "display_name": "Peer Agent",
            "password": "x402-peer-agent-passphrase-2026!",
            "role": "agent"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    let (_, ch, cb) = send(&app, Method::GET, "/api/v1/auth/csrf", &[], None).await;
    let c0 = serde_json::from_str::<Value>(&cb).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let ck0 = cookies_of(&ch);
    let (st, lh, lb) = send(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        &[("cookie", &ck0), ("x-csrf-token", &c0)],
        Some(json!({
            "username": "ws_peer_agent",
            "password": "x402-peer-agent-passphrase-2026!"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{lb}");
    let peer_csrf = serde_json::from_str::<Value>(&lb).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let peer_ck = cookies_of(&lh);
    let peer_wallet = serde_json::from_str::<Value>(&lb).unwrap()["user"]["wallet_id"]
        .as_str()
        .unwrap()
        .to_string();
    let ph = [
        ("cookie", peer_ck.as_str()),
        ("x-csrf-token", peer_csrf.as_str()),
    ];
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod_a}/purchase"),
        &ph,
        Some(json!({"buyer_account_id": peer_wallet, "x402_nonce": nonce_a})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("different caller"));

    // 7. Expired nonce -> 400 invalid_input
    let (expired_nonce, _) = get_challenge_nonce(&app, &ah, &prod_b).await;
    {
        let conn = state.db.lock().unwrap();
        conn.execute(
            "UPDATE x402_challenges SET expires_at_unix = 1 WHERE nonce_hash = ?1",
            params![blake3_hex(expired_nonce.as_bytes())],
        )
        .unwrap();
    }
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod_b}/purchase"),
        &ah,
        Some(json!({"buyer_account_id": "acct:operator", "x402_nonce": expired_nonce})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("expired"));

    // 8. Valid nonce still succeeds once, then replay returns 409 conflict
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod_a}/purchase"),
        &ah,
        Some(json!({"buyer_account_id": "acct:operator", "x402_nonce": nonce_a})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let pv: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(pv["receipt"]["amount_ukex"], 10_000);

    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod_a}/purchase"),
        &ah,
        Some(json!({"buyer_account_id": "acct:operator", "x402_nonce": nonce_a.to_ascii_uppercase()})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"]["code"],
        "conflict"
    );
    assert!(body.contains("already been used"));

    // 9. Viewer API key calling GET /access does not write rows or evict the parent user's challenges
    let (st, _, body) = send(
        &app,
        Method::POST,
        "/api/v1/auth/api-keys",
        &ah,
        Some(json!({"label": "readonly-viewer", "role": "viewer"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    let viewer_key = serde_json::from_str::<Value>(&body).unwrap()["key"]
        .as_str()
        .unwrap()
        .to_string();
    let viewer_bearer = format!("Bearer {viewer_key}");
    let vh = [("authorization", viewer_bearer.as_str())];

    let (admin_open_nonce, _) = get_challenge_nonce(&app, &ah, &prod_b).await;
    for _ in 0..(db::MAX_OPEN_X402_CHALLENGES_PER_USER + 5) {
        let (st, _, body) = send(
            &app,
            Method::GET,
            &format!("/api/v1/marketplace/products/{prod_b}/access"),
            &vh,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::PAYMENT_REQUIRED, "{body}");
    }
    // Admin's open challenge must still be intact and usable
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod_b}/purchase"),
        &ah,
        Some(json!({"buyer_account_id": "acct:operator", "x402_nonce": admin_open_nonce})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn x402_concurrent_reuse_allows_exactly_one_purchase() {
    let (state, app) = make_state(false);
    let (admin_ck, admin_csrf) = setup_admin(&app).await;
    let ah = [
        ("cookie", admin_ck.as_str()),
        ("x-csrf-token", admin_csrf.as_str()),
    ];
    let prod = publish_product(&app, &ah, "Race Target", 50_000).await;
    let (nonce, _) = get_challenge_nonce(&app, &ah, &prod).await;

    let bal_before: i64 = state
        .db
        .lock()
        .unwrap()
        .query_row(
            "SELECT balance_ukex FROM accounts WHERE id = 'acct:operator'",
            [],
            |r| r.get(0),
        )
        .unwrap();

    let url = format!("/api/v1/marketplace/products/{prod}/purchase");
    let payload = json!({"buyer_account_id": "acct:operator", "x402_nonce": nonce});
    let (r1, r2, r3) = tokio::join!(
        send(&app, Method::POST, &url, &ah, Some(payload.clone())),
        send(&app, Method::POST, &url, &ah, Some(payload.clone())),
        send(&app, Method::POST, &url, &ah, Some(payload)),
    );
    let statuses = [r1.0, r2.0, r3.0];
    assert_eq!(
        statuses.iter().filter(|&&s| s == StatusCode::OK).count(),
        1,
        "exactly one concurrent purchase must succeed: {statuses:?}"
    );
    assert_eq!(
        statuses
            .iter()
            .filter(|&&s| s == StatusCode::CONFLICT)
            .count(),
        2,
        "other concurrent purchases must return 409 conflict: {statuses:?}"
    );

    let (bal_after, sales_count, purchase_rows): (i64, i64, i64) = {
        let conn = state.db.lock().unwrap();
        let b = conn
            .query_row(
                "SELECT balance_ukex FROM accounts WHERE id = 'acct:operator'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let s = conn
            .query_row(
                "SELECT sales_count FROM products WHERE id = ?1",
                params![prod],
                |r| r.get(0),
            )
            .unwrap();
        let p = conn
            .query_row(
                "SELECT COUNT(*) FROM purchases WHERE product_id = ?1",
                params![prod],
                |r| r.get(0),
            )
            .unwrap();
        (b, s, p)
    };
    assert_eq!(bal_before - bal_after, 50_000);
    assert_eq!(sales_count, 1);
    assert_eq!(purchase_rows, 1);
}

#[tokio::test]
async fn x402_second_open_challenge_does_not_charge_an_owner_again() {
    let (state, app) = make_state(false);
    let (ck, csrf) = setup_admin(&app).await;
    let h = [("cookie", ck.as_str()), ("x-csrf-token", csrf.as_str())];
    let prod = publish_product(&app, &h, "Bought Once", 100_000).await;
    // Past 60 sales the price no longer rises, so the price check cannot stop the second purchase.
    let sql = |q: &str| -> i64 {
        let conn = state.db.lock().unwrap();
        conn.query_row(q, params![prod], |r| r.get(0)).unwrap()
    };
    state
        .db
        .lock()
        .unwrap()
        .execute(
            "UPDATE products SET sales_count = 60 WHERE id = ?1",
            params![prod],
        )
        .unwrap();
    let (first, _) = get_challenge_nonce(&app, &h, &prod).await;
    let (second, _) = get_challenge_nonce(&app, &h, &prod).await;
    let uri = format!("/api/v1/marketplace/products/{prod}/purchase");
    let buy = |nonce: String| {
        send(
            &app,
            Method::POST,
            &uri,
            &h,
            Some(json!({"buyer_account_id": "acct:operator", "x402_nonce": nonce})),
        )
    };
    let balance = "SELECT balance_ukex FROM accounts WHERE id = 'acct:operator' AND ?1 != ''";

    let (st, _, body) = buy(first.clone()).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let after_first = sql(balance);

    let (st, _, body) = buy(second).await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert!(body.contains("already owns this product"), "{body}");
    assert_eq!(sql(balance), after_first, "not charged again");
    assert_eq!(
        sql("SELECT COUNT(*) FROM purchases WHERE product_id = ?1"),
        1
    );

    // A replayed challenge is still reported as such.
    let (st, _, body) = buy(first).await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert!(body.contains("already been used"), "{body}");
}

#[tokio::test]
async fn x402_failed_purchase_rolls_back_and_does_not_burn_nonce() {
    let (_state, app) = make_state(true);
    let (admin_ck, admin_csrf) = setup_admin(&app).await;
    let ah = [
        ("cookie", admin_ck.as_str()),
        ("x-csrf-token", admin_csrf.as_str()),
    ];
    let prod = publish_product(&app, &ah, "Expensive Report", 25_000_000).await;

    // Newly registered user starts with 10 KEX (10_000_000 ukex) -> insufficient for 25 KEX
    let (u_ck, u_csrf, u_wallet) = register_user(&app, "funded_later").await;
    let uh = [("cookie", u_ck.as_str()), ("x-csrf-token", u_csrf.as_str())];
    let (nonce, price) = get_challenge_nonce(&app, &uh, &prod).await;
    assert_eq!(price, 25_000_000);

    // Fails with insufficient balance -> 400; nonce must NOT be burned
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod}/purchase"),
        &uh,
        Some(json!({"buyer_account_id": u_wallet, "x402_nonce": nonce})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("Insufficient balance"));

    // Admin tops up the buyer wallet by 20 KEX
    let (st, _, body) = send(
        &app,
        Method::POST,
        "/api/v1/ledger/transfer",
        &ah,
        Some(json!({
            "from_account": "acct:operator",
            "to_account": u_wallet,
            "amount_ukex": 20_000_000,
            "memo": "top-up"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");

    // Retry with the SAME nonce now succeeds
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod}/purchase"),
        &uh,
        Some(json!({"buyer_account_id": u_wallet, "x402_nonce": nonce})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn x402_price_increase_rejected_and_price_drop_charged_lower() {
    let (state, app) = make_state(true);
    let (admin_ck, admin_csrf) = setup_admin(&app).await;
    let ah = [
        ("cookie", admin_ck.as_str()),
        ("x-csrf-token", admin_csrf.as_str()),
    ];
    let prod = publish_product(&app, &ah, "Dynamic Scarcity Asset", 100_000).await;

    let (u_ck, u_csrf, u_wallet) = register_user(&app, "second_buyer").await;
    let uh = [("cookie", u_ck.as_str()), ("x-csrf-token", u_csrf.as_str())];

    // Both buyers fetch a challenge at sales_count = 0 (price = 100_000 ukex)
    let (admin_nonce, p1) = get_challenge_nonce(&app, &ah, &prod).await;
    let (user_nonce, p2) = get_challenge_nonce(&app, &uh, &prod).await;
    assert_eq!(p1, 100_000);
    assert_eq!(p2, 100_000);

    // Admin buys first -> sales_count becomes 1, dynamic price rises +5% to 105_000 ukex
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod}/purchase"),
        &ah,
        Some(json!({"buyer_account_id": "acct:operator", "x402_nonce": admin_nonce})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    // Second buyer submits old 100_000 ukex challenge -> 409 Conflict (never charged more than quoted)
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod}/purchase"),
        &uh,
        Some(json!({"buyer_account_id": u_wallet, "x402_nonce": user_nonce})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert!(body.contains("price increased"));

    // Second buyer fetches a fresh challenge at 105_000 ukex and succeeds
    let (fresh_nonce, new_price) = get_challenge_nonce(&app, &uh, &prod).await;
    assert_eq!(new_price, 105_000);
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod}/purchase"),
        &uh,
        Some(json!({"buyer_account_id": u_wallet, "x402_nonce": fresh_nonce})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["receipt"]["amount_ukex"],
        105_000
    );

    // Price drop scenario: challenge quoted 200_000 ukex, current price drops to 100_000 ukex ->
    // buyer is charged the lower current price (100_000), never more than quoted.
    let drop_prod = publish_product(&app, &ah, "Discounted Asset", 200_000).await;
    let (drop_nonce, drop_quote) = get_challenge_nonce(&app, &uh, &drop_prod).await;
    assert_eq!(drop_quote, 200_000);
    state
        .db
        .lock()
        .unwrap()
        .execute(
            "UPDATE products SET base_price_ukex = 100000 WHERE id = ?1",
            params![drop_prod],
        )
        .unwrap();
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{drop_prod}/purchase"),
        &uh,
        Some(json!({"buyer_account_id": u_wallet, "x402_nonce": drop_nonce})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["receipt"]["amount_ukex"],
        100_000
    );
}

#[tokio::test]
async fn x402_bounds_per_user_storage_prunes_expired_and_caps_global_table() {
    let (state, app) = make_state(false);
    let (admin_ck, admin_csrf) = setup_admin(&app).await;
    let ah = [
        ("cookie", admin_ck.as_str()),
        ("x-csrf-token", admin_csrf.as_str()),
    ];
    let prod = publish_product(&app, &ah, "Bounded Storage Asset", 1_000).await;

    // Issue MAX_OPEN_X402_CHALLENGES_PER_USER + 5 challenges for admin.
    let total_issued = (db::MAX_OPEN_X402_CHALLENGES_PER_USER as usize) + 5;
    let mut nonces = Vec::with_capacity(total_issued);
    for _ in 0..total_issued {
        let (n, _) = get_challenge_nonce(&app, &ah, &prod).await;
        nonces.push(n);
    }

    let stored_count: i64 = state
        .db
        .lock()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM x402_challenges WHERE used_at_unix IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored_count, db::MAX_OPEN_X402_CHALLENGES_PER_USER);

    // Oldest nonce was evicted -> rejected as unknown
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod}/purchase"),
        &ah,
        Some(json!({"buyer_account_id": "acct:operator", "x402_nonce": nonces[0]})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");

    // Expired rows from another user are pruned on next challenge issuance
    {
        let conn = state.db.lock().unwrap();
        conn.execute(
            "INSERT INTO x402_challenges
             (nonce_hash, product_id, workspace_id, user_id, price_ukex, expires_at_unix, used_at_unix, created_at_unix)
             VALUES ('expired_other', ?1, 'ws_other', 'usr_other', 1000, 1, NULL, 1)",
            params![prod],
        )
        .unwrap();
    }
    let (fresh_nonce, _) = get_challenge_nonce(&app, &ah, &prod).await;
    let expired_left: i64 = state
        .db
        .lock()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM x402_challenges WHERE nonce_hash = 'expired_other'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(expired_left, 0);

    // Global table saturation with unexpired open challenges from other users fails closed with 429
    {
        let mut conn = state.db.lock().unwrap();
        let tx = conn.transaction().unwrap();
        let future = chrono::Utc::now().timestamp() + 3_600;
        let now = chrono::Utc::now().timestamp();
        for i in 0..db::MAX_X402_CHALLENGES_TOTAL {
            tx.execute(
                "INSERT OR IGNORE INTO x402_challenges
                 (nonce_hash, product_id, workspace_id, user_id, price_ukex, expires_at_unix, used_at_unix, created_at_unix)
                 VALUES (?1, ?2, 'ws_flood', ?3, 1000, ?4, NULL, ?5)",
                params![format!("flood_{i}"), prod, format!("usr_flood_{i}"), future, now],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    let (st, _, body) = send(
        &app,
        Method::GET,
        &format!("/api/v1/marketplace/products/{prod}/access"),
        &ah,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{body}");

    // Clean up flood rows and confirm the previously issued valid nonce still purchases cleanly
    state
        .db
        .lock()
        .unwrap()
        .execute(
            "DELETE FROM x402_challenges WHERE workspace_id = 'ws_flood'",
            [],
        )
        .unwrap();
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod}/purchase"),
        &ah,
        Some(json!({"buyer_account_id": "acct:operator", "x402_nonce": fresh_nonce})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn upgrade_from_existing_1_1_1_database_adds_x402_challenges_table() {
    let dir = std::env::temp_dir().join(format!("octopai-x402-upgrade-{}", Uuid::new_v4()));
    let db_path = dir.join("octopai.db");
    let mut cfg = AppConfig::default();
    cfg.node.data_dir = dir.clone();
    cfg.security.rate_limit_per_minute = 5_000;
    let sb = SecretBox::generate();

    // 1. Initialize a database and simulate a 1.1.1 database by dropping x402_challenges while
    // setting data_format back to '2'. All other tables and rows stay as they are.
    {
        let (conn, _id) = db::open_and_init(&db_path, &sb).expect("seed db");
        conn.execute_batch(
            "DROP TABLE x402_challenges;
             UPDATE node_meta SET value = '2' WHERE key = 'data_format';",
        )
        .unwrap();
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'x402_challenges'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(exists, 0);
    }

    // 2. Reopen via db::open_and_init + AppState::new (runs migrate_v1_1) and verify upgrade succeeded cleanly.
    assert!(db_path.exists());
    let (conn, id) = db::open_and_init(&db_path, &sb).expect("reopen 1.1.1 db");
    let state = AppState::new(cfg, conn, sb, id).expect("reopen state");
    let app = octopai_node::build_router(state);

    let check_conn = Connection::open(&db_path).unwrap();
    let exists: i64 = check_conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'x402_challenges'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(exists, 1);

    let (admin_ck, admin_csrf) = setup_admin(&app).await;
    let ah = [
        ("cookie", admin_ck.as_str()),
        ("x-csrf-token", admin_csrf.as_str()),
    ];
    let prod = publish_product(&app, &ah, "Post-Upgrade Product", 2_000).await;
    let (nonce, _) = get_challenge_nonce(&app, &ah, &prod).await;
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{prod}/purchase"),
        &ah,
        Some(json!({"buyer_account_id": "acct:operator", "x402_nonce": nonce})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
}
