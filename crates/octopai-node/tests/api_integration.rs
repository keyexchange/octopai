//! End-to-end functional, security, multi-tenant, protocol, and regression tests for `octopai-node`.

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use http_body_util::BodyExt;
use octopai_crypto::SecretBox;
use octopai_node::build_router;
use octopai_node::config::AppConfig;
use octopai_node::db;
use octopai_node::routes_protocols::safe_resolve;
use octopai_node::state::AppState;
use serde_json::{json, Value};
use tower::ServiceExt;

fn test_app() -> Router {
    let mut cfg = AppConfig::default();
    cfg.node.id = "test-node-1".into();
    cfg.security.rate_limit_per_minute = 500;
    cfg.security.auth_rate_limit_per_minute = 100;
    cfg.security.allow_public_registration = true;
    let sb = SecretBox::generate();
    let (conn, id) = db::open_memory(&sb).expect("in-memory db");
    let state = AppState::new(cfg, conn, sb, id).expect("state");
    build_router(state)
}

async fn send(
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
    let req_body = match body {
        Some(v) => {
            b = b.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let resp = app
        .clone()
        .oneshot(b.body(req_body).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let hdrs = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, hdrs, String::from_utf8_lossy(&bytes).to_string())
}

fn extract_cookies(hdrs: &axum::http::HeaderMap) -> Vec<(String, String)> {
    hdrs.get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|s| s.split(';').next())
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

async fn setup_admin(app: &Router) -> (String, String) {
    let (st, hdrs, body) = send(app, Method::GET, "/api/v1/auth/csrf", &[], None).await;
    assert_eq!(st, StatusCode::OK);
    let v: Value = serde_json::from_str(&body).unwrap();
    let csrf = v["csrf_token"].as_str().unwrap().to_string();
    let c = extract_cookies(&hdrs);
    let csrf_cookie = format!("{}={}", c[0].0, c[0].1);

    let (st, hdrs, body) = send(
        app,
        Method::POST,
        "/api/v1/auth/setup",
        &[("cookie", &csrf_cookie), ("x-csrf-token", &csrf)],
        Some(json!({
            "username": "profash",
            "display_name": "Ash Mozano",
            "password": "pelagic-coral-lantern-2026!"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "body={body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    let new_csrf = v["csrf_token"].as_str().unwrap().to_string();
    let cookies: Vec<String> = extract_cookies(&hdrs)
        .into_iter()
        .map(|(k, val)| format!("{k}={val}"))
        .collect();
    (cookies.join("; "), new_csrf)
}

#[tokio::test]
async fn security_headers_methods_csrf_and_setup_lock() {
    let app = test_app();

    // Public status starts with 0 tasks, null latencies, 8 healthy arms, 9 genesis entries
    let (st, hdrs, body) = send(&app, Method::GET, "/api/v1/status", &[], None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hdrs.get("x-frame-options").unwrap(), "DENY");
    assert_eq!(hdrs.get("x-content-type-options").unwrap(), "nosniff");
    assert_eq!(hdrs.get("cache-control").unwrap(), "no-store");
    let csp = hdrs
        .get("content-security-policy")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(csp.contains("script-src 'self'"));
    assert!(!csp.contains("unsafe-eval"));
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["arms_total"], 8);
    assert_eq!(v["bft_quorum_size"], 6);
    assert_eq!(v["ledger_entries"], 9);
    assert_eq!(v["ledger_balanced"], true);
    assert_eq!(v["tasks_total"], 0);
    assert!(v["latency_ms"]["p50"].is_null());

    // Disallowed HTTP methods blocked
    for m in [Method::TRACE, Method::PUT, Method::DELETE] {
        let (st, _, _) = send(&app, m, "/api/v1/status", &[], None).await;
        assert_eq!(st, StatusCode::METHOD_NOT_ALLOWED);
    }

    // Untrusted CORS preflight rejected
    let (st, _, _) = send(
        &app,
        Method::OPTIONS,
        "/api/v1/status",
        &[("origin", "https://evil.example")],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Unauthenticated access blocked
    let (st, _, _) = send(&app, Method::GET, "/api/v1/arms", &[], None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // Setup without CSRF blocked
    let (st, _, _) = send(
        &app,
        Method::POST,
        "/api/v1/auth/setup",
        &[],
        Some(json!({"username": "admin", "password": "strong-passphrase-value-99"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Valid setup succeeds; second setup returns 409
    let (cookie, csrf) = setup_admin(&app).await;
    let (st, _, _) = send(
        &app,
        Method::POST,
        "/api/v1/auth/setup",
        &[("cookie", &cookie), ("x-csrf-token", &csrf)],
        Some(json!({"username": "second", "password": "strong-passphrase-value-99"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // Cookie POST without CSRF rejected
    let (st, _, _) = send(
        &app,
        Method::POST,
        "/api/v1/tasks/route",
        &[("cookie", &cookie)],
        Some(json!({"prompt": "hello"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Logout revokes session
    let (st, _, _) = send(
        &app,
        Method::POST,
        "/api/v1/auth/logout",
        &[("cookie", &cookie), ("x-csrf-token", &csrf)],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = send(
        &app,
        Method::GET,
        "/api/v1/arms",
        &[("cookie", &cookie)],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn full_fabric_routing_bft_slash_memory_codec_wasm_flow() {
    let app = test_app();
    let (cookie, csrf) = setup_admin(&app).await;
    let ah = [("cookie", cookie.as_str()), ("x-csrf-token", csrf.as_str())];

    // 1. Store & search & page memory
    let (st, _, body) = send(
        &app,
        Method::POST,
        "/api/v1/memory",
        &ah,
        Some(json!({
            "title": "OctopAI BFT invariant",
            "content": "Eight arms tolerate two Byzantine faults using a strict quorum of six signed precommits. ".repeat(6),
            "tier": "working",
            "tags": ["bft", "quorum"],
            "salience": 0.9
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    let mem_id = serde_json::from_str::<Value>(&body).unwrap()["item"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (st, _, body) = send(
        &app,
        Method::POST,
        "/api/v1/memory/search",
        &ah,
        Some(json!({"query": "Byzantine quorum precommits", "top_k": 5})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["results"][0]["item"]["id"],
        mem_id
    );

    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/memory/{mem_id}/page"),
        &ah,
        Some(json!({"target_tier": "archival"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let pv: Value = serde_json::from_str(&body).unwrap();
    assert!(pv["stored_bytes"].as_i64().unwrap() < pv["raw_bytes"].as_i64().unwrap());

    // 2. Route task with BFT + escrow settlement + memory grounding
    let (st, _, body) = send(
        &app,
        Method::POST,
        "/api/v1/tasks/route",
        &ah,
        Some(json!({
            "prompt": "Verify Byzantine quorum rules and summarize precommits",
            "strategy": "balanced",
            "require_bft": true,
            "compress_payload": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    let tv: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(tv["task"]["status"], "completed");
    assert_eq!(tv["task"]["selected_arm_id"], "arm-kuro");
    assert_eq!(tv["task"]["bft_height"], 1);
    assert!(tv["task"]["output_text"]
        .as_str()
        .unwrap()
        .contains("OctopAI BFT invariant"));

    // 3. BFT fault-injection drill: 1 equivocator + 1 silent -> still commits, slashes equivocator!
    let (st, _, body) = send(
        &app,
        Method::POST,
        "/api/v1/bft/propose",
        &ah,
        Some(json!({
            "topic": "drill.equivocation",
            "payload": "state-root-42",
            "inject_faults": { "arm-vega": "equivocate", "arm-tide": "silent" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let bv: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(bv["committed"], true);
    assert_eq!(bv["new_slashes"].as_array().unwrap().len(), 1);
    assert_eq!(bv["new_slashes"][0]["validator_id"], "arm-vega");

    // Verify full BFT chain (Ed25519 + ML-DSA-65)
    let (st, _, body) = send(&app, Method::GET, "/api/v1/bft/verify", &ah, None).await;
    assert_eq!(st, StatusCode::OK);
    let vv: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(vv["valid"], true, "{body}");
    assert_eq!(vv["blocks_checked"], 2);

    // Rehabilitate quarantined arm
    let (st, _, body) = send(
        &app,
        Method::POST,
        "/api/v1/arms/arm-vega/fault",
        &ah,
        Some(json!({"rehabilitate": true})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["arm"]["status"],
        "healthy"
    );

    // 4. TOON & Graphlink
    let (st, _, body) = send(
        &app,
        Method::POST,
        "/api/v1/codec/toon/encode",
        &ah,
        Some(json!({"data": {"rows": [{"a": 1, "b": "x"}, {"a": 2, "b": "y"}]}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["roundtrip_lossless"],
        true
    );

    // 5. Wasm sandbox: normal + infinite loop containment + bad upload rejected
    let (st, _, body) = send(
        &app,
        Method::POST,
        "/api/v1/sandbox/execute",
        &ah,
        Some(json!({"module_id": "octo-math", "function": "fibonacci", "args": [15], "fuel_limit": 20000})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["run"]["result"],
        json!([610])
    );

    let (st, _, body) = send(
        &app,
        Method::POST,
        "/api/v1/sandbox/execute",
        &ah,
        Some(json!({"module_id": "octo-spin-guard", "function": "infinite_loop", "args": [0], "fuel_limit": 2000})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["run"]["status"],
        "out_of_fuel"
    );

    let (st, _, _) = send(
        &app,
        Method::POST,
        "/api/v1/sandbox/upload",
        &ah,
        Some(json!({"name": "bad", "wasm_b64": B64.encode(b"not-a-wasm-binary")})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn x402_ap2_royalties_mcp_a2a_ssrf_and_tenant_isolation() {
    let app = test_app();
    let (cookie, csrf) = setup_admin(&app).await;
    let ah = [("cookie", cookie.as_str()), ("x-csrf-token", csrf.as_str())];

    // Publish parent + child Value-Add Product
    let (st, _, body) = send(
        &app,
        Method::POST,
        "/api/v1/marketplace/products",
        &ah,
        Some(json!({
            "title": "Base Reef Dataset",
            "summary": "Clean signal summary",
            "category": "research",
            "producer_arm_id": "arm-nori",
            "content": "parent-secret-payload",
            "base_price_ukex": 10000,
            "compute_tokens": 0
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let parent_id = serde_json::from_str::<Value>(&body).unwrap()["product"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (st, _, body) = send(
        &app,
        Method::POST,
        "/api/v1/marketplace/products",
        &ah,
        Some(json!({
            "title": "Derived Forecast",
            "summary": "Built on Base Reef",
            "category": "research",
            "producer_arm_id": "arm-coral",
            "content": "derived-secret-payload",
            "base_price_ukex": 20000,
            "compute_tokens": 0,
            "parent_product_ids": [parent_id]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let child_id = serde_json::from_str::<Value>(&body).unwrap()["product"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Unpaid access -> HTTP 402 with PAYMENT-REQUIRED header!
    let (st, hdrs, body) = send(
        &app,
        Method::GET,
        &format!("/api/v1/marketplace/products/{child_id}/access"),
        &ah,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::PAYMENT_REQUIRED, "{body}");
    assert!(hdrs.get("payment-required").is_some());
    let x402_nonce = serde_json::from_str::<Value>(&body).unwrap()["accepts"][0]["nonce"]
        .as_str()
        .unwrap()
        .to_string();

    // AP2 mandate too small -> 403 mandate_exceeded (must not burn the challenge nonce)
    let (st, _, body) = send(
        &app,
        Method::POST,
        "/api/v1/ledger/mandates",
        &ah,
        Some(json!({
            "label": "Tiny cap",
            "account_id": "acct:operator",
            "max_total_ukex": 5000,
            "max_per_tx_ukex": 5000,
            "allowed_categories": ["research"],
            "ttl_seconds": 3600
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let tiny_mid = serde_json::from_str::<Value>(&body).unwrap()["mandate"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{child_id}/purchase"),
        &ah,
        Some(json!({"buyer_account_id": "acct:operator", "mandate_id": tiny_mid, "x402_nonce": x402_nonce})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert!(body.contains("mandate_exceeded"));

    // Purchase succeeds with 5% royalty (1000 ukex) to arm-nori and 19000 to arm-coral
    let (st, _, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/marketplace/products/{child_id}/purchase"),
        &ah,
        Some(json!({"buyer_account_id": "acct:operator", "x402_nonce": x402_nonce})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let pv: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(pv["receipt"]["producer_net_ukex"], 19_000);
    assert_eq!(pv["receipt"]["royalties"][0]["amount_ukex"], 1_000);
    let pay_tok = pv["payment_token"].as_str().unwrap().to_string();

    // Ledger remains strictly balanced + anchor signs with ML-DSA-65
    let (st, _, body) = send(&app, Method::GET, "/api/v1/ledger/verify", &ah, None).await;
    assert_eq!(st, StatusCode::OK);
    let lv: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(lv["balanced"], true);
    assert_eq!(lv["chain_valid"], true);

    let (st, _, body) = send(&app, Method::GET, "/api/v1/ledger/anchor", &ah, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        serde_json::from_str::<Value>(&body).unwrap()["signature"]["ml_dsa_65_sig_b64"]
            .as_str()
            .unwrap()
            .len()
            > 100
    );

    // Create Bearer API key and test MCP 2026-07-28 + A2A 1.0 + x402 header
    let (st, _, body) = send(
        &app,
        Method::POST,
        "/api/v1/auth/api-keys",
        &ah,
        Some(json!({"label": "agent-bot", "role": "agent"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let api_key = serde_json::from_str::<Value>(&body).unwrap()["key"]
        .as_str()
        .unwrap()
        .to_string();
    let bearer = format!("Bearer {api_key}");

    let (st, hdrs, body) = send(
        &app,
        Method::POST,
        "/mcp",
        &[("authorization", &bearer), ("mcp-thread-id", "thr_test_1")],
        Some(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "octopai_bft_verify", "arguments": {}}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(hdrs.get("mcp-protocol-version").unwrap(), "2026-07-28");
    assert_eq!(hdrs.get("mcp-thread-id").unwrap(), "thr_test_1");

    let (st, _, body) = send(
        &app,
        Method::POST,
        "/a2a",
        &[("authorization", &bearer)],
        Some(json!({"jsonrpc": "2.0", "id": 2, "method": "message/send", "params": {"message": {"parts": [{"text": "Route a quick topology probe"}]}}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["result"]["status"]["state"],
        "completed"
    );

    // Agent API key cannot access admin endpoints (RBAC)
    let (st, _, _) = send(
        &app,
        Method::GET,
        "/api/v1/admin/users",
        &[("authorization", &bearer)],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // SSRF guard blocks metadata IP on provider/peer registration; encrypted key never echoed
    let (st, _, _) = send(
        &app,
        Method::POST,
        "/api/v1/providers",
        &ah,
        Some(json!({"name": "bad", "kind": "openai_compat", "base_url": "http://169.254.169.254/latest"})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, _, body) = send(
        &app,
        Method::POST,
        "/api/v1/providers",
        &ah,
        Some(json!({"name": "Cloud", "kind": "openai_compat", "base_url": "https://api.openai.com/v1", "model": "gpt-4o-mini", "api_key": "secret-token-9876"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert!(!body.contains("secret-token-9876"));
    assert!(body.contains("9876"));

    // Multi-tenant isolation: register second user in separate workspace
    let (st, _, body) = send(
        &app,
        Method::POST,
        "/api/v1/memory",
        &ah,
        Some(json!({"title": "AdminPrivate", "content": "classified"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let admin_mem_id = serde_json::from_str::<Value>(&body).unwrap()["item"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (_, ch, cb) = send(&app, Method::GET, "/api/v1/auth/csrf", &[], None).await;
    let c2_tok = serde_json::from_str::<Value>(&cb).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let c2_ck = extract_cookies(&ch);
    let c2_hdr = format!("{}={}", c2_ck[0].0, c2_ck[0].1);
    let (st, rh, rb) = send(
        &app,
        Method::POST,
        "/api/v1/auth/register",
        &[("cookie", &c2_hdr), ("x-csrf-token", &c2_tok)],
        Some(json!({"username": "tenant2", "password": "other-strong-passphrase-42!"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{rb}");
    let t2_csrf = serde_json::from_str::<Value>(&rb).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let t2_cookie: String = extract_cookies(&rh)
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    let t2h = [
        ("cookie", t2_cookie.as_str()),
        ("x-csrf-token", t2_csrf.as_str()),
    ];

    // Tenant 2 cannot see or delete admin's memory, nor debit acct:operator
    let (st, _, body) = send(&app, Method::GET, "/api/v1/memory", &t2h, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(!body.contains("AdminPrivate"));
    let (st, _, _) = send(
        &app,
        Method::POST,
        &format!("/api/v1/memory/{admin_mem_id}/delete"),
        &t2h,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, _, _) = send(&app, Method::POST, "/api/v1/ledger/transfer", &t2h, Some(json!({"from_account": "acct:operator", "to_account": "acct:arm-coral", "amount_ukex": 100}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Tenant 2 gets 402 on child product, then 200 when presenting valid x402 PAYMENT-SIGNATURE token
    let (st, _, _) = send(
        &app,
        Method::GET,
        &format!("/api/v1/marketplace/products/{child_id}/access"),
        &t2h,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::PAYMENT_REQUIRED);
    let (st, _, body) = send(
        &app,
        Method::GET,
        &format!("/api/v1/marketplace/products/{child_id}/access"),
        &[
            ("cookie", t2_cookie.as_str()),
            ("payment-signature", pay_tok.as_str()),
        ],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(body.contains("derived-secret-payload"));

    // Path traversal regression check
    let tmp = std::env::temp_dir();
    assert!(safe_resolve(&tmp, "../etc/passwd").is_none());
    assert!(safe_resolve(&tmp, "..\\etc\\passwd").is_none());
    assert!(safe_resolve(&tmp, ".env").is_none());
    assert!(safe_resolve(&tmp, "a\0b").is_none());
}
