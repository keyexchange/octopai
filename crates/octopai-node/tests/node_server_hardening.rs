//! Regression tests for octopai-node server hardening:
//! - Bearer API key rejection on password rotation (IVV-C-02)
//! - Unconditional `Vary: Origin` header (IVV-C-03)
//! - Explicit `DEFAULT_WORKSPACE` guard on admin config routes (IVV-C-04)
//! - `/readyz` and `/metrics` rate-limit exemption and blocking-pool offloading (IVV-B-01, IVV-H-03)
//! - `OCTOPAI_STREAM_RECHECK_SECONDS` override (IVV-H-07)
//! - `PRAGMA wal_checkpoint(TRUNCATE)` shutdown helper (IVV-H-09)

#![forbid(unsafe_code)]

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use octopai_crypto::{blake3_hex, SecretBox};
use octopai_node::build_router;
use octopai_node::config::AppConfig;
use octopai_node::db;
use octopai_node::state::{AppState, SharedState};
use rusqlite::params;
use serde_json::{json, Value};
use tower::ServiceExt;

fn test_app(mut cfg: AppConfig) -> (axum::Router, SharedState) {
    cfg.security.allow_public_registration = true;
    let sb = SecretBox::from_hex(&octopai_crypto::random_hex(32)).unwrap();
    let (conn, id) = db::open_memory(&sb).unwrap();
    let state = AppState::new(cfg, conn, sb, id).unwrap();
    (build_router(state.clone()), state)
}

async fn req(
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
    let body = match body {
        Some(v) => {
            b = b.header("content-type", "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let resp = app.clone().oneshot(b.body(body).unwrap()).await.unwrap();
    let status = resp.status();
    let hdrs = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, hdrs, String::from_utf8_lossy(&bytes).into_owned())
}

fn cookies_from(headers: &axum::http::HeaderMap) -> String {
    headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|s| s.split(';').next())
        .collect::<Vec<_>>()
        .join("; ")
}

async fn setup_admin(app: &axum::Router) -> (String, String) {
    let (_, h0, b0) = req(app, Method::GET, "/api/v1/auth/csrf", &[], None).await;
    let ck0 = cookies_from(&h0);
    let csrf0 = serde_json::from_str::<Value>(&b0).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, h1, b1) = req(
        app,
        Method::POST,
        "/api/v1/auth/setup",
        &[("cookie", &ck0), ("x-csrf-token", &csrf0)],
        Some(json!({
            "username": "admin_user",
            "display_name": "Admin",
            "password": "coral-reef-anchor-2026!"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{b1}");
    let ck1 = cookies_from(&h1);
    let csrf1 = serde_json::from_str::<Value>(&b1).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    (ck1, csrf1)
}

#[tokio::test]
async fn bearer_api_key_cannot_rotate_password() {
    let (app, _state) = test_app(AppConfig::default());
    let (cookie, csrf) = setup_admin(&app).await;

    let (st, _, body) = req(
        &app,
        Method::POST,
        "/api/v1/auth/api-keys",
        &[("cookie", &cookie), ("x-csrf-token", &csrf)],
        Some(json!({ "label": "admin-key", "role": "admin" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    let key = serde_json::from_str::<Value>(&body).unwrap()["key"]
        .as_str()
        .unwrap()
        .to_string();
    let auth = format!("Bearer {key}");

    let (st, hdrs, body) = req(
        &app,
        Method::POST,
        "/api/v1/auth/password",
        &[("authorization", &auth)],
        Some(json!({
            "current_password": "coral-reef-anchor-2026!",
            "new_password": "harbor-lantern-wave-2026!"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    assert!(
        hdrs.get(header::SET_COOKIE).is_none(),
        "rejected password change must not set session cookies"
    );

    // Original Bearer key and session must still work because password was NOT changed.
    let (st, _, _) = req(
        &app,
        Method::GET,
        "/api/v1/arms",
        &[("authorization", &auth)],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
}

#[tokio::test]
async fn vary_origin_is_emitted_unconditionally() {
    let (app, _state) = test_app(AppConfig::default());

    // 1. No Origin header
    let (st, hdrs, _) = req(&app, Method::GET, "/api/v1/status", &[], None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hdrs.get(header::VARY).unwrap(), "Origin");
    assert!(hdrs.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none());

    // 2. Disallowed Origin header
    let (st, hdrs, _) = req(
        &app,
        Method::GET,
        "/api/v1/status",
        &[("origin", "https://evil.example")],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hdrs.get(header::VARY).unwrap(), "Origin");
    assert!(hdrs.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none());

    // 3. Allowed Origin header
    let (st, hdrs, _) = req(
        &app,
        Method::GET,
        "/api/v1/status",
        &[("origin", "http://127.0.0.1:8080")],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hdrs.get(header::VARY).unwrap(), "Origin");
    assert_eq!(
        hdrs.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(),
        "http://127.0.0.1:8080"
    );
}

#[tokio::test]
async fn non_default_workspace_admin_is_blocked_from_global_admin_config_routes() {
    let (app, state) = test_app(AppConfig::default());
    let _ = setup_admin(&app).await;

    // Directly insert a hypothetical non-default-workspace admin + API key to prove defense-in-depth.
    let raw_key = format!("oct_{}", octopai_crypto::random_token(32));
    let key_hash = blake3_hex(raw_key.as_bytes());
    let now = chrono::Utc::now().to_rfc3339();
    {
        let conn = state.db.lock().unwrap();
        conn.execute(
            "INSERT INTO accounts (id, label, kind, workspace_id, balance_ukex, allow_negative, updated_at)
             VALUES ('acct:ws-foreign', 'Foreign', 'workspace', 'ws_foreign', 0, 0, ?1)",
            params![now],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, username, display_name, password_hash, role, workspace_id, wallet_id, active, created_at)
             VALUES ('usr_foreign_admin', 'fadmin', 'Foreign Admin', 'x', 'admin', 'ws_foreign', 'acct:ws-foreign', 1, ?1)",
            params![now],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO api_keys (id, user_id, workspace_id, label, role, prefix, key_hash, revoked, created_at)
             VALUES ('key_foreign', 'usr_foreign_admin', 'ws_foreign', 'f', 'admin', 'oct_foreign_', ?1, 0, ?2)",
            params![key_hash, now],
        )
        .unwrap();
    }
    let auth = format!("Bearer {raw_key}");

    let cases: [(&str, Value); 8] = [
        (
            "/api/v1/arms",
            json!({
                "name": "Rogue",
                "role": "reason",
                "specialty": "Test",
                "capabilities": ["reason"],
                "base_cost_ukex": 500
            }),
        ),
        (
            "/api/v1/mcp/servers",
            json!({ "name": "ext", "url": "https://mcp.example.com/mcp" }),
        ),
        (
            "/api/v1/peers",
            json!({ "name": "peer1", "url": "https://peer.example.com" }),
        ),
        (
            "/api/v1/providers",
            json!({
                "name": "prov1",
                "kind": "openai_compat",
                "base_url": "https://api.example.com/v1",
                "model": "gpt-test"
            }),
        ),
        ("/api/v1/providers/prv_nonexistent/delete", json!({})),
        (
            "/api/v1/arms/arm-coral/brief",
            json!({ "purpose": "p", "refuse": "r", "good_result": "g" }),
        ),
        (
            "/api/v1/arms/arm-coral/model",
            json!({ "provider_id": null }),
        ),
        (
            "/api/v1/model-prices",
            json!({ "model": "m", "input_usd_per_mtok": 1.0, "output_usd_per_mtok": 2.0 }),
        ),
    ];

    for (path, payload) in cases {
        let (st, _, body) = req(
            &app,
            Method::POST,
            path,
            &[("authorization", &auth)],
            Some(payload),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "non-default admin must be blocked on {path}: {body}"
        );
    }
}

#[tokio::test]
async fn readyz_and_metrics_are_exempt_from_api_rate_limit() {
    let mut cfg = AppConfig::default();
    cfg.security.rate_limit_per_minute = 2;
    let (app, _state) = test_app(cfg);

    // Exhaust the general API rate limit bucket (2 requests/min).
    for _ in 0..2 {
        let (st, _, _) = req(&app, Method::GET, "/api/v1/status", &[], None).await;
        assert_eq!(st, StatusCode::OK);
    }
    let (st, _, _) = req(&app, Method::GET, "/api/v1/status", &[], None).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);

    // Probes and Prometheus scrapes must continue succeeding even while API limit is saturated.
    for _ in 0..5 {
        let (st, _, _) = req(&app, Method::GET, "/healthz", &[], None).await;
        assert_eq!(st, StatusCode::OK);
        let (st, _, body) = req(&app, Method::GET, "/readyz", &[], None).await;
        assert_eq!(st, StatusCode::OK, "{body}");
        let (st, _, body) = req(&app, Method::GET, "/metrics", &[], None).await;
        assert_eq!(st, StatusCode::OK, "{body}");
        assert!(body.contains("octopai_tasks_total"));
        assert!(body.contains("octopai_arms_healthy"));
    }
}

#[test]
fn wal_checkpoint_truncates_file_backed_database_cleanly() {
    let dir = std::env::temp_dir().join(format!("octopai_wal_{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("octopai.db");
    let sb = SecretBox::from_hex(&octopai_crypto::random_hex(32)).unwrap();
    let (conn, id) = db::open_and_init(&db_path, &sb).unwrap();
    let mut cfg = AppConfig::default();
    cfg.node.data_dir = dir.clone();
    let state = AppState::new(cfg, conn, sb, id).unwrap();

    // Generate WAL frames by writing an audit entry.
    {
        let conn = state.db.lock().unwrap();
        db::record_audit(
            &conn,
            "tester",
            "admin",
            db::DEFAULT_WORKSPACE,
            "test.wal",
            "wal",
            "ok",
            "generate wal frame",
        );
    }
    let (busy, _log, _ckpt) = state.checkpoint_wal().expect("wal_checkpoint must succeed");
    assert_eq!(busy, 0, "checkpoint must not report busy writers");
    let wal_path = dir.join("octopai.db-wal");
    if wal_path.exists() {
        assert_eq!(
            std::fs::metadata(&wal_path).unwrap().len(),
            0,
            "TRUNCATE checkpoint should shrink -wal file to 0 bytes"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
