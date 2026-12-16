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

#[tokio::test]
async fn regression_rbac_codec_voice_gemini_model_injection_and_cswsh() {
    let app = make_app(200, true, false);
    let (ck, csrf) = bootstrap(&app).await;
    let ah = [("cookie", ck.as_str()), ("x-csrf-token", csrf.as_str())];

    // Create a viewer user and sign in
    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/admin/users",
        &ah,
        Some(json!({
            "username": "viewer_rbac",
            "password": "viewer-rbac-strong-pass-42!",
            "role": "viewer"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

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
        Some(json!({"username": "viewer_rbac", "password": "viewer-rbac-strong-pass-42!"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let vcsrf = serde_json::from_str::<Value>(&lb).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let vck = cookies_of(&lh);
    let vh = [("cookie", vck.as_str()), ("x-csrf-token", vcsrf.as_str())];

    // 1. Viewer cannot call operator-only codec or voice/probe mutation endpoints
    for (uri, payload) in [
        ("/api/v1/codec/toon/encode", json!({"data": {"a": 1}})),
        ("/api/v1/codec/toon/decode", json!({"toon": "a: 1"})),
        (
            "/api/v1/codec/graphlink/compress",
            json!({"baseline": [0.1, 0.2], "current": [0.1, 0.5]}),
        ),
        (
            "/api/v1/codec/graphlink/context-delta",
            json!({"previous_text": "a.", "current_text": "a. b."}),
        ),
        ("/api/v1/voice/probe", json!({"transcript": "check status"})),
    ] {
        let (st, _, _) = req(&app, Method::POST, uri, &vh, Some(payload)).await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "viewer must be forbidden on {uri}"
        );
    }

    // 2. Gemini provider rejects path/query-injection model names
    let (st, _, body) = req(
        &app,
        Method::POST,
        "/api/v1/providers",
        &ah,
        Some(json!({
            "name": "Bad Gemini",
            "kind": "gemini",
            "base_url": "https://generativelanguage.googleapis.com",
            "model": "../../v1/evil?key=leak"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");

    // Valid Gemini model name succeeds, then delete works and second delete returns 404
    let (st, _, body) = req(
        &app,
        Method::POST,
        "/api/v1/providers",
        &ah,
        Some(json!({
            "name": "Good Gemini",
            "kind": "gemini",
            "base_url": "https://generativelanguage.googleapis.com",
            "model": "gemini-2.5-flash",
            "api_key": "test-placeholder-not-a-real-key"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    let pid = serde_json::from_str::<Value>(&body).unwrap()["provider"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, _, _) = req(
        &app,
        Method::POST,
        &format!("/api/v1/providers/{pid}/delete"),
        &ah,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = req(
        &app,
        Method::POST,
        &format!("/api/v1/providers/{pid}/delete"),
        &ah,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // 3. Cross-origin WebSocket upgrade to /api/v1/voice/ws is rejected (CSWSH guard)
    let (st, _, _) = req(
        &app,
        Method::GET,
        "/api/v1/voice/ws",
        &[
            ("cookie", vck.as_str()),
            ("origin", "https://evil.example"),
            ("connection", "upgrade"),
            ("upgrade", "websocket"),
            ("sec-websocket-version", "13"),
            ("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ=="),
        ],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // 4. Positive WebSocket upgrade checks (N2): same-origin cookie AND bearer API key both upgrade (101)
    let (st, _, body) = req(
        &app,
        Method::POST,
        "/api/v1/auth/api-keys",
        &[("cookie", vck.as_str()), ("x-csrf-token", vcsrf.as_str())],
        Some(json!({"label": "ws-test", "role": "viewer"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let v_bearer = serde_json::from_str::<Value>(&body).unwrap()["key"]
        .as_str()
        .unwrap()
        .to_string();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv_app = app.clone();
    let srv_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, srv_app).await;
    });

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    // 4a. Same-origin cookie upgrade (matches default allowed origin http://127.0.0.1:8080)
    {
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        let raw = format!(
            "GET /api/v1/voice/ws HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://127.0.0.1:8080\r\nCookie: {vck}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        );
        s.write_all(raw.as_bytes()).await.unwrap();
        let mut buf = [0u8; 512];
        let n = s.read(&mut buf).await.unwrap();
        let resp = String::from_utf8_lossy(&buf[..n]);
        assert!(
            resp.starts_with("HTTP/1.1 101"),
            "expected 101 for same-origin cookie WS upgrade, got: {resp}"
        );
    }
    // 4b. Bearer-token upgrade (works regardless of Origin)
    {
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        let raw = format!(
            "GET /api/v1/voice/ws HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {v_bearer}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        );
        s.write_all(raw.as_bytes()).await.unwrap();
        let mut buf = [0u8; 512];
        let n = s.read(&mut buf).await.unwrap();
        let resp = String::from_utf8_lossy(&buf[..n]);
        assert!(
            resp.starts_with("HTTP/1.1 101"),
            "expected 101 for bearer-token WS upgrade, got: {resp}"
        );
    }
    srv_handle.abort();

    // 5. BFT chain verification remains valid after adding a 9th arm at runtime (B1)
    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/bft/propose",
        &ah,
        Some(json!({"topic": "b1/test", "payload": "commit-with-8-arms"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/arms",
        &ah,
        Some(json!({
            "name": "Kelp",
            "emoji": "🪸",
            "role": "bio",
            "specialty": "Sensor Triage",
            "accent": "#14B8A6",
            "tier": "edge",
            "capabilities": ["classify"],
            "base_cost_ukex": 450
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, _, body) = req(&app, Method::GET, "/api/v1/bft/verify", &ah, None).await;
    assert_eq!(st, StatusCode::OK);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        v["valid"], true,
        "BFT verify must remain valid after adding 9th arm: {v}"
    );
}

#[tokio::test]
async fn regression_error_paths_and_edge_validation_coverage() {
    let app = make_app(200, true, false);
    let (ck, csrf) = bootstrap(&app).await;
    let ah = [("cookie", ck.as_str()), ("x-csrf-token", csrf.as_str())];

    // Ledger error paths: bad mandate limits, unknown mandate revoke, self-transfer, bad product
    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/ledger/mandates",
        &ah,
        Some(json!({"label": "bad", "max_total_ukex": 100, "max_per_tx_ukex": 200})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/ledger/mandates/mnd_missing/revoke",
        &ah,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/ledger/transfer",
        &ah,
        Some(json!({"from_account": "acct:operator", "to_account": "acct:operator", "amount_ukex": 100})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, _, _) = req(
        &app,
        Method::GET,
        "/api/v1/marketplace/products/prd_missing/access",
        &ah,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/marketplace/products/prd_missing/purchase",
        &ah,
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/marketplace/products",
        &ah,
        Some(json!({
            "title": "Bad",
            "summary": "s",
            "category": "c",
            "producer_arm_id": "arm-does-not-exist",
            "content": "hello",
            "base_price_ukex": 500
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Protocol error paths: MCP unknown method/prompt/resource/tool, A2A unknown method/task,
    // unknown peer probe, static 404 & /docs redirect
    let (st, _, body) = req(
        &app,
        Method::POST,
        "/mcp",
        &ah,
        Some(json!({"jsonrpc": "2.0", "id": 1, "method": "unknown/method", "params": {}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(body.contains("-32601"));

    let (st, _, body) = req(
        &app,
        Method::POST,
        "/mcp",
        &ah,
        Some(
            json!({"jsonrpc": "2.0", "id": 2, "method": "prompts/get", "params": {"name": "nope"}}),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(body.contains("-32602"));

    let (st, _, body) = req(
        &app,
        Method::POST,
        "/mcp",
        &ah,
        Some(json!({"jsonrpc": "2.0", "id": 3, "method": "resources/read", "params": {"uri": "octopai://missing"}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(body.contains("-32002"));

    let (st, _, body) = req(
        &app,
        Method::POST,
        "/a2a",
        &ah,
        Some(json!({"jsonrpc": "2.0", "id": 4, "method": "tasks/get", "params": {"id": "a2a_missing"}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(body.contains("-32001"));

    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/peers/peer_missing/probe",
        &ah,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _, _) = req(&app, Method::GET, "/api/v1/does-not-exist", &ah, None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _, _) = req(&app, Method::GET, "/docs", &[], None).await;
    assert_eq!(st, StatusCode::PERMANENT_REDIRECT);

    let (st, _, _) = req(&app, Method::GET, "/../etc/passwd", &[], None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // Fabric error paths: unknown task, unknown arm fault, empty memory search, bad wasm b64
    let (st, _, _) = req(&app, Method::GET, "/api/v1/tasks/tsk_missing", &ah, None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/arms/arm-missing/fault",
        &ah,
        Some(json!({"fault_mode": "silent"})),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/memory/search",
        &ah,
        Some(json!({"query": "   "})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/sandbox/upload",
        &ah,
        Some(json!({"name": "bad", "wasm_b64": "!!!not-base64!!!"})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}
