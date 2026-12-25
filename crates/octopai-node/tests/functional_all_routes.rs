//! Functional tests exercising every remaining API route, MCP tool/resource/prompt,
//! A2A method, config loader, static fallback, peer probe, and local-loopback LLM adapters.

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use http_body_util::BodyExt;
use octopai_fabric::{call_llm_provider, RoutingStrategy};
use octopai_node::build_router;
use octopai_node::config::AppConfig;
use octopai_node::db;
use octopai_node::state::AppState;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tower::ServiceExt;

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

/// A path for a quoted TOML string. Windows accepts forward slashes, and a backslash would start an
/// escape sequence.
fn toml_path(p: &std::path::Path) -> String {
    p.display().to_string().replace('\\', "/")
}

#[tokio::test]
async fn functional_all_routes_mcp_a2a_static_and_config() {
    let tmp = std::env::temp_dir().join(format!("octopai_fn_{}", uuid::Uuid::new_v4().simple()));
    let web_dir = tmp.join("web");
    let docs_dir = tmp.join("docs");
    let brand_dir = tmp.join("brand");
    let data_dir = tmp.join("data");
    std::fs::create_dir_all(web_dir.join("assets")).unwrap();
    std::fs::create_dir_all(&docs_dir).unwrap();
    std::fs::create_dir_all(&brand_dir).unwrap();
    std::fs::write(web_dir.join("index.html"), "<!doctype html><html>ok</html>").unwrap();
    std::fs::write(web_dir.join("assets/app.js"), "console.log('ok');").unwrap();
    std::fs::write(
        docs_dir.join("index.html"),
        "<!doctype html><html>docs</html>",
    )
    .unwrap();
    std::fs::write(docs_dir.join("styles.css"), "body{}").unwrap();
    std::fs::write(brand_dir.join("mark.svg"), "<svg></svg>").unwrap();

    // Test TOML config loading + dev master key creation & reload + on-disk SQLite reopen
    let cfg_path = tmp.join("node.toml");
    std::fs::write(
        &cfg_path,
        format!(
            "[node]\nid = \"fn-node\"\nfabric_name = \"fn-fab\"\ndata_dir = \"{}\"\nweb_dir = \"{}\"\ndocs_dir = \"{}\"\nbrand_dir = \"{}\"\n[security]\nallow_private_upstreams = true\nrate_limit_per_minute = 1000\n",
            toml_path(&data_dir),
            toml_path(&web_dir),
            toml_path(&docs_dir),
            toml_path(&brand_dir)
        ),
    )
    .unwrap();
    let cfg = AppConfig::load(Some(&cfg_path)).unwrap();
    assert_eq!(cfg.node.id, "fn-node");
    assert!(!cfg.is_production());
    assert!(!cfg.tls_enabled());
    let sb = cfg.resolve_master_key().unwrap();
    let _sb_reload = cfg.resolve_master_key().unwrap();
    let db_path = data_dir.join("octopai.db");
    let (conn1, id1) = db::open_and_init(&db_path, &sb).unwrap();
    let did1 = id1.ed25519.did_key();
    drop(conn1);
    let (conn2, id2) = db::open_and_init(&db_path, &sb).unwrap();
    assert_eq!(did1, id2.ed25519.did_key());

    let state = AppState::new(cfg, conn2, sb, id2).unwrap();
    let app = build_router(state);

    // Static serving & redirects & 404s
    let (st, _, _) = req(&app, Method::GET, "/docs", &[], None).await;
    assert_eq!(st, StatusCode::PERMANENT_REDIRECT);
    let (st, h, b) = req(&app, Method::GET, "/docs/", &[], None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(b.contains("docs"));
    assert!(h
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .contains("text/html"));
    let (st, _, _) = req(&app, Method::GET, "/docs/styles.css", &[], None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = req(&app, Method::GET, "/docs/missing.css", &[], None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, _, _) = req(&app, Method::GET, "/brand/mark.svg", &[], None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = req(&app, Method::GET, "/brand/missing.svg", &[], None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, h, _) = req(&app, Method::GET, "/assets/app.js", &[], None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(h
        .get(header::CACHE_CONTROL)
        .unwrap()
        .to_str()
        .unwrap()
        .contains("immutable"));
    let (st, _, _) = req(&app, Method::GET, "/router", &[], None).await; // SPA fallback
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = req(&app, Method::GET, "/missing.png", &[], None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, _, _) = req(&app, Method::GET, "/api/v1/does-not-exist", &[], None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // Allowed CORS preflight
    let (st, h, _) = req(
        &app,
        Method::OPTIONS,
        "/api/v1/status",
        &[("origin", "http://127.0.0.1:8080")],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    assert_eq!(
        h.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(),
        "http://127.0.0.1:8080"
    );

    // /me before setup
    let (st, _, b) = req(&app, Method::GET, "/api/v1/auth/me", &[], None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&b).unwrap()["setup_required"],
        true
    );

    // Setup admin + check /me + bad login
    let (_, ch, cb) = req(&app, Method::GET, "/api/v1/auth/csrf", &[], None).await;
    let c0 = serde_json::from_str::<Value>(&cb).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let ck0 = cookies_of(&ch);
    let (st, sh, sb_txt) = req(
        &app,
        Method::POST,
        "/api/v1/auth/setup",
        &[("cookie", &ck0), ("x-csrf-token", &c0)],
        Some(json!({"username": "ash", "display_name": "Ash Mozano", "password": "coral-harbor-beacon-2026!"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let csrf = serde_json::from_str::<Value>(&sb_txt).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let ck = cookies_of(&sh);
    let ah = [("cookie", ck.as_str()), ("x-csrf-token", csrf.as_str())];

    let (st, _, b) = req(&app, Method::GET, "/api/v1/auth/me", &ah, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&b).unwrap()["authenticated"],
        true
    );

    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        &ah,
        Some(json!({"username": "ash", "password": "wrong-password-123!"})),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // API keys list + create + revoke
    let (st, _, b) = req(
        &app,
        Method::POST,
        "/api/v1/auth/api-keys",
        &ah,
        Some(json!({"label": "ci", "role": "operator"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let kid = serde_json::from_str::<Value>(&b).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, _, b) = req(&app, Method::GET, "/api/v1/auth/api-keys", &ah, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&b).unwrap()["keys"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let (st, _, _) = req(
        &app,
        Method::POST,
        &format!("/api/v1/auth/api-keys/{kid}/revoke"),
        &ah,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Admin users list + self-deactivate guard + audit
    let (st, _, b) = req(&app, Method::GET, "/api/v1/admin/users", &ah, None).await;
    assert_eq!(st, StatusCode::OK);
    let my_id = serde_json::from_str::<Value>(&b).unwrap()["users"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, _, _) = req(
        &app,
        Method::POST,
        &format!("/api/v1/admin/users/{my_id}/deactivate"),
        &ah,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _, _) = req(&app, Method::GET, "/api/v1/audit", &ah, None).await;
    assert_eq!(st, StatusCode::OK);

    // Custom arm + preview-route + route + list + get + bft/status
    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/arms",
        &ah,
        Some(json!({
            "name": "Kelp",
            "emoji": "🐙",
            "role": "sensor",
            "specialty": "Edge Sensing",
            "accent": "#14B8A6",
            "tier": "edge",
            "capabilities": ["sense", "telemetry"],
            "base_cost_ukex": 450
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/tasks/preview-route",
        &ah,
        Some(json!({"prompt": "Read telemetry from edge", "strategy": "privacy_first"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _, b) = req(
        &app,
        Method::POST,
        "/api/v1/tasks/route",
        &ah,
        Some(json!({"prompt": "Plan storage layout", "strategy": "highest_trust", "require_bft": false, "compress_payload": false, "context_json": {"k": "v"}})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let tid = serde_json::from_str::<Value>(&b).unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, _, _) = req(&app, Method::GET, "/api/v1/tasks?limit=10", &ah, None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = req(
        &app,
        Method::GET,
        &format!("/api/v1/tasks/{tid}"),
        &ah,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = req(&app, Method::GET, "/api/v1/bft/status", &ah, None).await;
    assert_eq!(st, StatusCode::OK);

    // Codecs: decode, graphlink compress, context-delta, history
    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/codec/toon/decode",
        &ah,
        Some(json!({"toon": "a: 1\nb: two"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let base_v: Vec<f32> = (0..64).map(|i| i as f32 * 0.01).collect();
    let mut curr_v = base_v.clone();
    curr_v[3] += 0.5;
    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/codec/graphlink/compress",
        &ah,
        Some(json!({"baseline": base_v, "current": curr_v, "epsilon": 0.01, "mode": "bit1"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/codec/graphlink/context-delta",
        &ah,
        Some(
            json!({"previous_text": "One. Two.", "current_text": "One. Two. Three.", "mode": "i8"}),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, b) = req(&app, Method::GET, "/api/v1/codec/history", &ah, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        serde_json::from_str::<Value>(&b).unwrap()["runs"]
            .as_array()
            .unwrap()
            .len()
            >= 2
    );

    // Memory create + delete
    let (st, _, b) = req(
        &app,
        Method::POST,
        "/api/v1/memory",
        &ah,
        Some(json!({"title": "Temp", "content": "Note", "tier": "archival"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let mid = serde_json::from_str::<Value>(&b).unwrap()["item"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, _, _) = req(
        &app,
        Method::POST,
        &format!("/api/v1/memory/{mid}/delete"),
        &ah,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Sandbox modules + valid custom .wasm upload (minimal `add(i32, i32) -> i32`)
    let (st, _, _) = req(&app, Method::GET, "/api/v1/sandbox/modules", &ah, None).await;
    assert_eq!(st, StatusCode::OK);
    let add_wasm: &[u8] = &[
        0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // magic + v1
        0x01, 0x07, 0x01, 0x60, 0x02, 0x7f, 0x7f, 0x01, 0x7f, // type (i32,i32)->i32
        0x03, 0x02, 0x01, 0x00, // func 0
        0x07, 0x07, 0x01, 0x03, b'a', b'd', b'd', 0x00, 0x00, // export "add"
        0x0a, 0x09, 0x01, 0x07, 0x00, 0x20, 0x00, 0x20, 0x01, 0x6a,
        0x0b, // local.get 0, 1, i32.add
    ];
    let (st, _, b) = req(
        &app,
        Method::POST,
        "/api/v1/sandbox/upload",
        &ah,
        Some(json!({"name": "custom-add", "description": "Adds two ints", "wasm_b64": B64.encode(add_wasm)})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{b}");
    let mod_id = serde_json::from_str::<Value>(&b).unwrap()["module"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, _, b) = req(
        &app,
        Method::POST,
        "/api/v1/sandbox/execute",
        &ah,
        Some(json!({"module_id": mod_id, "function": "add", "args": [19, 23]})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&b).unwrap()["run"]["result"],
        json!([42])
    );

    // Ledger transfer + mandate create/revoke + marketplace list
    let (st, _, b) = req(
        &app,
        Method::POST,
        "/api/v1/ledger/mandates",
        &ah,
        Some(json!({"label": "Ops", "max_total_ukex": 10000, "max_per_tx_ukex": 5000, "allowed_categories": ["transfer"]})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let mnd = serde_json::from_str::<Value>(&b).unwrap()["mandate"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/ledger/transfer",
        &ah,
        Some(json!({"from_account": "acct:operator", "to_account": "acct:arm-coral", "amount_ukex": 500, "mandate_id": mnd})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, _, _) = req(
        &app,
        Method::POST,
        &format!("/api/v1/ledger/mandates/{mnd}/revoke"),
        &ah,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = req(&app, Method::GET, "/api/v1/marketplace/products", &ah, None).await;
    assert_eq!(st, StatusCode::OK);

    // MCP catalog, register server, and every MCP method & tool
    let (st, _, _) = req(&app, Method::GET, "/api/v1/mcp/catalog", &ah, None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = req(
        &app,
        Method::POST,
        "/api/v1/mcp/servers",
        &ah,
        Some(
            json!({"name": "ext", "url": "https://mcp.example.com/rpc", "description": "External"}),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let mcp_calls = vec![
        json!({"jsonrpc":"2.0","id":1,"method":"initialize"}),
        json!({"jsonrpc":"2.0","id":2,"method":"ping"}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":4,"method":"resources/list"}),
        json!({"jsonrpc":"2.0","id":5,"method":"prompts/list"}),
        json!({"jsonrpc":"2.0","id":6,"method":"prompts/get","params":{"name":"bft_decision_brief","arguments":{"topic":"v1"}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"prompts/get","params":{"name":"cost_aware_route","arguments":{"goal":"index"}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"prompts/get","params":{"name":"unknown"}}),
        json!({"jsonrpc":"2.0","id":9,"method":"resources/read","params":{"uri":"octopai://fabric/status"}}),
        json!({"jsonrpc":"2.0","id":10,"method":"resources/read","params":{"uri":"octopai://fabric/arms"}}),
        json!({"jsonrpc":"2.0","id":11,"method":"resources/read","params":{"uri":"octopai://ledger/invariant"}}),
        json!({"jsonrpc":"2.0","id":12,"method":"resources/read","params":{"uri":"octopai://missing"}}),
        json!({"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"octopai_memory_store","arguments":{"title":"MCP Note","content":"Stored via MCP","tier":"semantic","tags":["mcp"]}}}),
        json!({"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"octopai_memory_search","arguments":{"query":"MCP Note","top_k":3}}}),
        json!({"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"octopai_toon_encode","arguments":{"data":{"x":[1,2]}}}}),
        json!({"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"octopai_graphlink_delta","arguments":{"previous_text":"alpha","current_text":"alpha beta","mode":"f32"}}}),
        json!({"jsonrpc":"2.0","id":17,"method":"tools/call","params":{"name":"octopai_ledger_balance","arguments":{}}}),
        json!({"jsonrpc":"2.0","id":18,"method":"tools/call","params":{"name":"octopai_wasm_exec","arguments":{"module_id":"octo-math","function":"gcd","args":[24,18]}}}),
        json!({"jsonrpc":"2.0","id":19,"method":"tools/call","params":{"name":"octopai_route_task","arguments":{"prompt":"Hello MCP","require_bft":false}}}),
        json!({"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"no_such_tool","arguments":{}}}),
        json!({"jsonrpc":"2.0","id":21,"method":"no/such"}),
    ];
    for payload in mcp_calls {
        let (st, _, _) = req(&app, Method::POST, "/mcp", &ah, Some(payload)).await;
        assert_eq!(st, StatusCode::OK);
    }

    // A2A extended card, send, get, cancel, unknown
    let (st, _, _) = req(
        &app,
        Method::POST,
        "/a2a",
        &ah,
        Some(json!({"id":1,"method":"agent/authenticatedExtendedCard"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, b) = req(
        &app,
        Method::POST,
        "/a2a",
        &ah,
        Some(json!({"id":2,"method":"message/send","params":{"text":"Ping peer"}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let a2a_id = serde_json::from_str::<Value>(&b).unwrap()["result"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, _, _) = req(
        &app,
        Method::POST,
        "/a2a",
        &ah,
        Some(json!({"id":3,"method":"tasks/get","params":{"id":a2a_id}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, b) = req(
        &app,
        Method::POST,
        "/a2a",
        &ah,
        Some(json!({"id":4,"method":"tasks/cancel","params":{"id":a2a_id}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(b.contains("cannot be canceled"));
    let (st, _, _) = req(
        &app,
        Method::POST,
        "/a2a",
        &ah,
        Some(json!({"id":5,"method":"tasks/get","params":{"id":"nope"}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = req(
        &app,
        Method::POST,
        "/a2a",
        &ah,
        Some(json!({"id":6,"method":"unknown"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Loopback 127.0.0.1 peer + provider server for real HTTP adapter tests
    let stub = Router::new()
        .route(
            "/api/v1/status",
            get(|| async {
                Json(json!({"node_id":"peer-remote","node_did":"did:key:zPeer","bft_height":7}))
            }),
        )
        .route(
            "/chat/completions",
            post(|| async { Json(json!({"choices":[{"message":{"content":"openai-ok"}}]})) }),
        )
        .route(
            "/v1/messages",
            post(|| async { Json(json!({"content":[{"text":"anthropic-ok"}]})) }),
        )
        .route(
            "/v1beta/models/gemini-test:generateContent",
            post(|| async {
                Json(json!({"candidates":[{"content":{"parts":[{"text":"gemini-ok"}]}}]}))
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    tokio::spawn(async move {
        let _ = axum::serve(listener, stub).await;
    });

    let (st, _, b) = req(
        &app,
        Method::POST,
        "/api/v1/peers",
        &ah,
        Some(json!({"name":"remote","url":base})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = serde_json::from_str::<Value>(&b).unwrap()["peer"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, _, b) = req(
        &app,
        Method::POST,
        &format!("/api/v1/peers/{pid}/probe"),
        &ah,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&b).unwrap()["status"],
        "online"
    );
    let (st, _, _) = req(&app, Method::GET, "/api/v1/peers", &ah, None).await;
    assert_eq!(st, StatusCode::OK);

    // Provider create -> route via provider -> list -> delete
    let (st, _, b) = req(
        &app,
        Method::POST,
        "/api/v1/providers",
        &ah,
        Some(json!({"name":"local-llm","kind":"openai_compat","base_url":base,"model":"qwen","api_key":"k-1234"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let prvid = serde_json::from_str::<Value>(&b).unwrap()["provider"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, _, b) = req(
        &app,
        Method::POST,
        "/api/v1/tasks/route",
        &ah,
        Some(json!({"prompt":"Say hi","preferred_provider_id":prvid,"require_bft":false})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{b}");
    assert_eq!(
        serde_json::from_str::<Value>(&b).unwrap()["task"]["output_text"],
        "openai-ok"
    );
    let (st, _, _) = req(&app, Method::GET, "/api/v1/providers", &ah, None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = req(
        &app,
        Method::POST,
        &format!("/api/v1/providers/{prvid}/delete"),
        &ah,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Direct adapter tests for anthropic & gemini + invalid kind
    let client = reqwest::Client::new();
    assert_eq!(
        call_llm_provider(
            &client,
            "anthropic",
            &base,
            "m",
            Some("k"),
            "sys",
            "hi",
            true
        )
        .await
        .unwrap(),
        "anthropic-ok"
    );
    assert_eq!(
        call_llm_provider(
            &client,
            "gemini",
            &base,
            "gemini-test",
            Some("k"),
            "sys",
            "hi",
            true
        )
        .await
        .unwrap(),
        "gemini-ok"
    );
    assert!(
        call_llm_provider(&client, "qdrant", &base, "m", None, "s", "u", true)
            .await
            .is_err()
    );
    assert_eq!(RoutingStrategy::LowestLatency.as_str(), "lowest_latency");
    assert_eq!(RoutingStrategy::PrivacyFirst.as_str(), "privacy_first");

    // Clean up temp dir
    let _ = std::fs::remove_dir_all(&tmp);
}
