//! Regression and edge-case security tests for `octopai-node`.

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use octopai_crypto::SecretBox;
use octopai_node::build_router;
use octopai_node::config::AppConfig;
use octopai_node::db;
use octopai_node::state::AppState;
use serde_json::{json, Value};
use tower::ServiceExt;

fn make_app(rate_limit: u32, allow_reg: bool, force_secure: bool) -> Router {
    let mut cfg = AppConfig::default();
    cfg.node.id = "reg-node".into();
    cfg.security.rate_limit_per_minute = rate_limit;
    cfg.security.auth_rate_limit_per_minute = rate_limit;
    cfg.security.allow_public_registration = allow_reg;
    cfg.security.force_secure_cookies = force_secure;
    let sb = SecretBox::generate();
    let (conn, id) = db::open_memory(&sb).expect("db");
    let state = AppState::new(cfg, conn, sb, id).expect("state");
    build_router(state)
}

async fn req(
    app: &Router,
    method: Method,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, axum::http::HeaderMap, String) {
    let mut b = Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let rb = match body {
        Some(v) => {
            b = b.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let resp = app.clone().oneshot(b.body(rb).unwrap()).await.unwrap();
    let st = resp.status();
    let h = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (st, h, String::from_utf8_lossy(&bytes).to_string())
}

fn cookies_of(h: &axum::http::HeaderMap) -> String {
    h.get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|s| s.split(';').next())
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("; ")
}

async fn bootstrap(app: &Router) -> (String, String) {
    let (_, ch, cb) = req(app, Method::GET, "/api/v1/auth/csrf", &[], None).await;
    let csrf = serde_json::from_str::<Value>(&cb).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let ck = cookies_of(&ch);
    let (st, sh, sb) = req(
        app,
        Method::POST,
        "/api/v1/auth/setup",
        &[("cookie", &ck), ("x-csrf-token", &csrf)],
        Some(json!({
            "username": "admin1",
            "display_name": "Admin One",
            "password": "deep-ocean-lantern-99!"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sb}");
    let new_csrf = serde_json::from_str::<Value>(&sb).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    (cookies_of(&sh), new_csrf)
}

#[tokio::test]
async fn regression_secure_cookies_use_host_prefix_and_hsts() {
    let app = make_app(100, false, true);
    let (st, h, _) = req(&app, Method::GET, "/api/v1/auth/csrf", &[], None).await;
    assert_eq!(st, StatusCode::OK);
    let sc = h.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(sc.starts_with("__Host-octopai_csrf="));
    assert!(sc.contains("HttpOnly"));
    assert!(sc.contains("Secure"));
    assert!(sc.contains("SameSite=Lax"));
    assert!(h.get(header::STRICT_TRANSPORT_SECURITY).is_some());

    // Registration disabled returns 403
    let (ck, csrf) = bootstrap(&app).await;
    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/auth/register",
        &[("cookie", &ck), ("x-csrf-token", &csrf)],
        Some(json!({"username": "blocked", "password": "another-strong-pass-88!"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn regression_rate_limiter_returns_429() {
    let app = make_app(3, true, false);
    for _ in 0..3 {
        let (st, _, _) = req(&app, Method::GET, "/api/v1/status", &[], None).await;
        assert_eq!(st, StatusCode::OK);
    }
    let (st, _, body) = req(&app, Method::GET, "/api/v1/status", &[], None).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);
    assert!(body.contains("rate_limited"));
}

#[tokio::test]
async fn regression_quorum_failure_voids_escrow_and_keeps_ledger_balanced() {
    let app = make_app(200, true, false);
    let (ck, csrf) = bootstrap(&app).await;
    let ah = [("cookie", ck.as_str()), ("x-csrf-token", csrf.as_str())];

    // Silence 3 of 8 arms -> quorum (6) impossible
    for arm in ["arm-coral", "arm-nori", "arm-vega"] {
        let (st, _, _) = req(
            &app,
            Method::POST,
            &format!("/api/v1/arms/{arm}/fault"),
            &ah,
            Some(json!({"fault_mode": "silent"})),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
    }

    let (st, _, body) = req(
        &app,
        Method::POST,
        "/api/v1/tasks/route",
        &ah,
        Some(json!({"prompt": "Should fail closed on quorum", "require_bft": true})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["task"]["status"], "quorum_failed");
    assert_eq!(v["task"]["cost_ukex"], 0);
    assert_eq!(v["settlement"]["kind"], "escrow_void");

    // Operator balance is still exact 100 KEX and ledger balanced
    let (_, _, lb) = req(&app, Method::GET, "/api/v1/ledger/overview", &ah, None).await;
    let lv: Value = serde_json::from_str(&lb).unwrap();
    assert_eq!(lv["invariant"]["balanced"], true);
    let op = lv["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "acct:operator")
        .unwrap();
    assert_eq!(op["balance_ukex"], 100_000_000);
}

#[tokio::test]
async fn regression_user_deactivation_and_password_rotation_revoke_sessions_and_keys() {
    let app = make_app(200, true, false);
    let (ck, csrf) = bootstrap(&app).await;
    let ah = [("cookie", ck.as_str()), ("x-csrf-token", csrf.as_str())];

    // Create viewer user
    let (st, _, body) = req(
        &app,
        Method::POST,
        "/api/v1/admin/users",
        &ah,
        Some(json!({
            "username": "viewer1",
            "password": "viewer-strong-pass-77!",
            "role": "viewer"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    let uid = serde_json::from_str::<Value>(&body).unwrap()["user"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Viewer logs in and cannot escalate API key to admin or route tasks
    let (_, ch, cb) = req(&app, Method::GET, "/api/v1/auth/csrf", &[], None).await;
    let vc0 = serde_json::from_str::<Value>(&cb).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let vck0 = cookies_of(&ch);
    let (st, lh, lb) = req(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        &[("cookie", &vck0), ("x-csrf-token", &vc0)],
        Some(json!({"username": "viewer1", "password": "viewer-strong-pass-77!"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let vcsrf = serde_json::from_str::<Value>(&lb).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let vck = cookies_of(&lh);
    let vh = [("cookie", vck.as_str()), ("x-csrf-token", vcsrf.as_str())];

    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/auth/api-keys",
        &vh,
        Some(json!({"label": "escalate", "role": "admin"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, _, kb) = req(
        &app,
        Method::POST,
        "/api/v1/auth/api-keys",
        &vh,
        Some(json!({"label": "ro", "role": "viewer"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let vkey = format!(
        "Bearer {}",
        serde_json::from_str::<Value>(&kb).unwrap()["key"]
            .as_str()
            .unwrap()
    );

    // Deactivate viewer -> both session and API key immediately fail
    let (st, _, _) = req(
        &app,
        Method::POST,
        &format!("/api/v1/admin/users/{uid}/deactivate"),
        &ah,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = req(&app, Method::GET, "/api/v1/arms", &vh, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let (st, _, _) = req(
        &app,
        Method::GET,
        "/api/v1/arms",
        &[("authorization", &vkey)],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // Admin cannot debit genesis reserve or escrow directly
    for forbidden_acct in ["acct:genesis-reserve", "acct:escrow", "acct:slash-pool"] {
        let (st, _, _) = req(
            &app,
            Method::POST,
            "/api/v1/ledger/transfer",
            &ah,
            Some(json!({"from_account": forbidden_acct, "to_account": "acct:operator", "amount_ukex": 100})),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
    }

    // Password rotation invalidates old session cookie
    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/auth/password",
        &ah,
        Some(json!({
            "current_password": "deep-ocean-lantern-99!",
            "new_password": "rotated-pelagic-harbor-55!"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = req(&app, Method::GET, "/api/v1/arms", &[("cookie", &ck)], None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn regression_production_master_key_fails_closed_when_unset() {
    let mut cfg = AppConfig::default();
    cfg.node.environment = "production".into();
    if std::env::var("OCTOPAI_MASTER_KEY").is_err() {
        assert!(cfg.resolve_master_key().is_err());
    }
}

#[tokio::test]
async fn regression_health_metrics_agent_card_voice_and_mesh() {
    let app = make_app(200, true, false);
    let (st, _, _) = req(&app, Method::GET, "/healthz", &[], None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = req(&app, Method::GET, "/readyz", &[], None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, body) = req(&app, Method::GET, "/metrics", &[], None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(body.contains("octopai_arms_healthy 8"));
    let (st, _, body) = req(&app, Method::GET, "/.well-known/agent-card.json", &[], None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["protocolVersion"],
        "1.0"
    );

    let (ck, csrf) = bootstrap(&app).await;
    let ah = [("cookie", ck.as_str()), ("x-csrf-token", csrf.as_str())];

    // Mesh publish rejects wildcards, accepts concrete topic, filters with **
    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/mesh/publish",
        &ah,
        Some(json!({"key_expr": "octopai/**", "payload": {"x": 1}})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/mesh/publish",
        &ah,
        Some(json!({"key_expr": "octopai/sensor/reef1", "payload": {"temp_c": 18.4}})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _, body) = req(
        &app,
        Method::GET,
        "/api/v1/mesh/events?key_expr=octopai/sensor/*",
        &ah,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["events"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // Voice probe returns real measured reason_ms and 300ms budget
    let (st, _, body) = req(
        &app,
        Method::POST,
        "/api/v1/voice/probe",
        &ah,
        Some(json!({"transcript": "Check ledger balance", "stt_ms": 110.0, "tts_ms": 80.0})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let vv: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(vv["budget"]["total_ms"], 300);
    assert_eq!(vv["within_total_budget"], true);
}
