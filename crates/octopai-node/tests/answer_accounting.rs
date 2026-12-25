//! Regression tests for how answers are judged finished, accounted for, and kept private, and for
//! the MCP and A2A endpoints: cut-off answers, billed replies without text, cloud models behind a
//! local address, the daily spend limit, protocol versions, and repeated A2A messages.

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use http_body_util::BodyExt;
use octopai_crypto::SecretBox;
use octopai_node::build_router;
use octopai_node::config::AppConfig;
use octopai_node::db;
use octopai_node::state::{AppState, SharedState};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tower::ServiceExt;

type Headers = Vec<(String, String)>;
type Behavior = Arc<dyn Fn(&Value) -> (Value, u64) + Send + Sync>;

/// OpenAI-compatible fake. `behavior(body) -> (json, delay_ms)`.
async fn fake_provider(behavior: Behavior) -> (String, Arc<Mutex<Vec<Value>>>) {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    let app = Router::new().route(
        "/chat/completions",
        post(move |Json(body): Json<Value>| {
            let (behavior, seen) = (behavior.clone(), seen.clone());
            async move {
                seen.lock().unwrap().push(body.clone());
                let (v, delay) = behavior(&body);
                tokio::time::sleep(Duration::from_millis(delay)).await;
                Json(v)
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), calls)
}

fn reply(text: Value, finish: &str, usage: (i64, i64)) -> Value {
    json!({
        "model": "fake",
        "choices": [{"message": {"content": text}, "finish_reason": finish}],
        "usage": {"prompt_tokens": usage.0, "completion_tokens": usage.1},
    })
}

fn is_review(body: &Value) -> bool {
    body["messages"][0]["content"]
        .as_str()
        .unwrap_or("")
        .contains("reviewing another arm's answer")
}

fn base_cfg() -> AppConfig {
    let mut cfg = AppConfig::default();
    cfg.node.id = "accounting-test".into();
    cfg.security.rate_limit_per_minute = 10_000;
    cfg.security.auth_rate_limit_per_minute = 1_000;
    cfg.security.allow_private_upstreams = true;
    cfg
}

fn app_with(cfg: AppConfig) -> (Router, SharedState) {
    let sb = SecretBox::generate();
    let (conn, id) = db::open_memory(&sb).expect("db");
    let state = AppState::new(cfg, conn, sb, id).expect("state");
    (build_router(state.clone()), state)
}

async fn send(
    app: &Router,
    method: Method,
    uri: &str,
    h: &[(String, String)],
    body: Option<Value>,
) -> (StatusCode, axum::http::HeaderMap, Value) {
    let mut b = Request::builder().method(method).uri(uri);
    for (k, v) in h {
        b = b.header(k.as_str(), v.as_str());
    }
    let rb = match body {
        Some(v) => {
            b = b.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let resp = app.clone().oneshot(b.body(rb).unwrap()).await.unwrap();
    let (st, hs) = (resp.status(), resp.headers().clone());
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        st,
        hs,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn call(app: &Router, uri: &str, h: &[(String, String)], body: Value) -> (StatusCode, Value) {
    let (st, _, v) = send(app, Method::POST, uri, h, Some(body)).await;
    (st, v)
}

fn cookies_of(h: &axum::http::HeaderMap) -> String {
    h.get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok()?.split(';').next())
        .collect::<Vec<_>>()
        .join("; ")
}

async fn admin(app: &Router) -> Headers {
    let (_, hs, v) = send(app, Method::GET, "/api/v1/auth/csrf", &[], None).await;
    let pre = vec![
        ("cookie".to_string(), cookies_of(&hs)),
        (
            "x-csrf-token".to_string(),
            v["csrf_token"].as_str().unwrap().to_string(),
        ),
    ];
    let (st, hs, v) = send(
        app,
        Method::POST,
        "/api/v1/auth/setup",
        &pre,
        Some(json!({"username":"opsadmin","display_name":"Ops","password":"pelagic-coral-lantern-2026!"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    vec![
        ("cookie".into(), cookies_of(&hs)),
        (
            "x-csrf-token".into(),
            v["csrf_token"].as_str().unwrap().to_string(),
        ),
    ]
}

async fn add_provider(app: &Router, h: &[(String, String)], base: &str, model: &str) -> String {
    let (st, v) = call(
        app,
        "/api/v1/providers",
        h,
        json!({"name": format!("fake-{model}"), "kind": "openai_compat", "base_url": base, "model": model}),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{v}");
    v["provider"]["id"].as_str().unwrap().to_string()
}

fn count(state: &SharedState, sql: &str) -> i64 {
    let conn = state.db.lock().unwrap();
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn set_price(state: &SharedState, model: &str, input: i64, output: i64) {
    let conn = state.db.lock().unwrap();
    db::insert_model_price(
        &conn,
        model,
        None,
        input,
        output,
        "2020-01-01T00:00:00+00:00",
        "",
        "t",
    )
    .unwrap();
}

fn task_body(provider: &str) -> Value {
    json!({"prompt": "Plan a rollout", "capability": "reason",
           "preferred_provider_id": provider, "require_bft": false})
}

// ---------------------------------------------------------------------------
// Cut-off answers
// ---------------------------------------------------------------------------

#[tokio::test]
async fn an_answer_cut_off_at_the_output_limit_is_refunded_and_not_reviewed() {
    let (base, calls) = fake_provider(Arc::new(|_| {
        (reply(json!("Step one is"), "length", (10, 1024)), 0)
    }))
    .await;
    let (app, state) = app_with(base_cfg());
    let h = admin(&app).await;
    let pid = add_provider(&app, &h, &base, "m").await;
    let trust = "SELECT CAST(trust_score * 1000000 AS INTEGER) FROM arms WHERE id = 'arm-coral'";
    let before = count(&state, trust);

    let mut body = task_body(&pid);
    body["review"] = json!(true);
    let (st, v) = call(&app, "/api/v1/tasks/route", &h, body).await;
    assert_eq!(st, StatusCode::CREATED, "{v}");
    let t = &v["task"];
    assert_eq!(t["status"], "truncated");
    assert_eq!(t["stop_reason"], "length");
    assert_eq!(
        t["output_text"], "Step one is",
        "the partial answer is kept"
    );
    assert_eq!(t["cost_ukex"], 0);
    assert_eq!(t["review"]["status"], "not_reviewed");
    assert_eq!(
        calls.lock().unwrap().len(),
        1,
        "no reviewer is paid for a partial answer"
    );
    assert_eq!(count(&state, trust), before, "says nothing about the arm");
    assert_eq!(
        count(
            &state,
            "SELECT tasks_failed FROM arms WHERE id = 'arm-coral'"
        ),
        0
    );
    assert_eq!(
        count(
            &state,
            "SELECT COUNT(*) FROM escrows WHERE status = 'voided'"
        ),
        1
    );
}

#[tokio::test]
async fn an_answer_that_ended_normally_is_completed() {
    let (base, _) = fake_provider(Arc::new(|_| (reply(json!("Done."), "stop", (10, 5)), 0))).await;
    let (app, _state) = app_with(base_cfg());
    let h = admin(&app).await;
    let pid = add_provider(&app, &h, &base, "m").await;
    let (_, v) = call(&app, "/api/v1/tasks/route", &h, task_body(&pid)).await;
    assert_eq!(v["task"]["status"], "completed", "{v}");
    assert_eq!(v["task"]["stop_reason"], "stop");
}

// ---------------------------------------------------------------------------
// Billed replies without text
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_reply_without_text_still_records_its_tokens_and_cost() {
    let (base, _) = fake_provider(Arc::new(|_| {
        (reply(Value::Null, "tool_calls", (1_000, 500)), 0)
    }))
    .await;
    let (app, state) = app_with(base_cfg());
    let h = admin(&app).await;
    let pid = add_provider(&app, &h, &base, "m").await;
    set_price(&state, "m", 1_000_000, 2_000_000);
    let (st, _) = call(&app, "/api/v1/tasks/route", &h, task_body(&pid)).await;
    assert_eq!(st, StatusCode::BAD_GATEWAY);
    assert_eq!(
        count(
            &state,
            "SELECT input_tokens + output_tokens FROM model_calls WHERE status = 'failed'"
        ),
        1_500
    );
    assert_eq!(
        count(&state, "SELECT cost_usd_micros FROM model_calls"),
        2_000
    );
}

// ---------------------------------------------------------------------------
// Cloud models behind a local address
// ---------------------------------------------------------------------------

#[tokio::test]
async fn memories_are_withheld_from_a_cloud_model_served_on_localhost() {
    let (base, calls) = fake_provider(Arc::new(|_| (reply(json!("ok"), "stop", (1, 1)), 0))).await;
    let (app, state) = app_with(base_cfg());
    let h = admin(&app).await;
    let pid = add_provider(&app, &h, &base, "m").await;
    let (st, v) = call(
        &app,
        "/api/v1/memory",
        &h,
        json!({"title": "Rollout code word", "content": "The rollout code word is PELICAN", "tier": "semantic"}),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{v}");

    for (model, shared) in [
        ("llama3", true),
        ("gpt-oss:120b-cloud", false),
        ("glm-5:cloud", false),
    ] {
        {
            let conn = state.db.lock().unwrap();
            conn.execute(
                "UPDATE arms SET default_provider_id = ?1, default_model = ?2",
                [pid.as_str(), model],
            )
            .unwrap();
        }
        let body = json!({"prompt": "What is the rollout code word?", "capability": "reason",
                          "require_bft": false});
        let (_, v) = call(&app, "/api/v1/tasks/route", &h, body).await;
        let sent = calls.lock().unwrap().last().unwrap().to_string();
        assert_eq!(sent.contains("PELICAN"), shared, "{model}: {v}");
        assert_eq!(
            v["task"]["grounding"]["memories_withheld"] == json!(0),
            shared,
            "{model}"
        );
    }
}

// ---------------------------------------------------------------------------
// Daily spend limit
// ---------------------------------------------------------------------------

#[tokio::test]
async fn rejected_tasks_still_count_toward_the_daily_spend_limit() {
    let (base, calls) = fake_provider(Arc::new(|b| {
        let text = if is_review(b) {
            r#"{"verdict":"reject","reason":"wrong"}"#
        } else {
            "answer"
        };
        (reply(json!(text), "stop", (100_000, 0)), 0)
    }))
    .await;
    let mut cfg = base_cfg();
    // Each call really costs 100,000 micro-USD; after two calls the next one does not fit.
    cfg.providers.daily_spend_limit_usd_micros = 230_000;
    let (app, state) = app_with(cfg);
    let h = admin(&app).await;
    let pid = add_provider(&app, &h, &base, "m").await;
    set_price(&state, "m", 1_000_000, 0);

    let mut body = task_body(&pid);
    body["review"] = json!(true);
    body["reviewers"] = json!(1);
    let (st, v) = call(&app, "/api/v1/tasks/route", &h, body.clone()).await;
    assert_eq!(st, StatusCode::CREATED, "{v}");
    assert_eq!(v["task"]["status"], "rejected");
    assert_eq!(v["task"]["cost_ukex"], 0, "the KEX fee is refunded");

    let (st, v) = call(&app, "/api/v1/tasks/route", &h, body).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{v}");
    assert_eq!(v["error"]["code"], "spend_limit_reached");
    assert_eq!(
        calls.lock().unwrap().len(),
        2,
        "refused before the model was called"
    );
    assert_eq!(
        count(
            &state,
            "SELECT COUNT(*) FROM escrows WHERE status = 'pending'"
        ),
        0
    );
}

#[tokio::test]
async fn parallel_tasks_cannot_pass_the_spend_limit_together() {
    let (base, calls) =
        fake_provider(Arc::new(|_| (reply(json!("ok"), "stop", (60_000, 0)), 200))).await;
    let mut cfg = base_cfg();
    // One call reserves its worst case (about 36,000 input tokens), so two never fit at once.
    cfg.providers.daily_spend_limit_usd_micros = 60_000;
    let (app, state) = app_with(cfg);
    let h = admin(&app).await;
    let pid = add_provider(&app, &h, &base, "m").await;
    set_price(&state, "m", 1_000_000, 0);
    let futs = (0..4).map(|_| call(&app, "/api/v1/tasks/route", &h, task_body(&pid)));
    let done = futures_util::future::join_all(futs).await;
    let ok = done
        .iter()
        .filter(|(s, _)| *s == StatusCode::CREATED)
        .count();
    assert_eq!(ok, 1, "{done:?}");
    assert_eq!(calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_spend_limit_refuses_models_without_a_price() {
    let (base, calls) = fake_provider(Arc::new(|_| (reply(json!("ok"), "stop", (1, 1)), 0))).await;
    let mut cfg = base_cfg();
    cfg.providers.daily_spend_limit_usd_micros = 1_000_000;
    let (app, state) = app_with(cfg);
    let h = admin(&app).await;
    let pid = add_provider(&app, &h, &base, "free").await;
    let (st, v) = call(&app, "/api/v1/tasks/route", &h, task_body(&pid)).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{v}");
    assert!(
        v["error"]["message"].as_str().unwrap().contains("price"),
        "{v}"
    );
    assert!(calls.lock().unwrap().is_empty());
    set_price(&state, "free", 0, 0);
    let (st, v) = call(&app, "/api/v1/tasks/route", &h, task_body(&pid)).await;
    assert_eq!(st, StatusCode::CREATED, "a price of zero is a price: {v}");
}

#[tokio::test]
async fn reviews_that_do_not_fit_the_spend_limit_are_skipped_and_say_so() {
    let (base, calls) =
        fake_provider(Arc::new(|_| (reply(json!("ok"), "stop", (100_000, 0)), 0))).await;
    let mut cfg = base_cfg();
    cfg.providers.daily_spend_limit_usd_micros = 100_000;
    let (app, state) = app_with(cfg);
    let h = admin(&app).await;
    let pid = add_provider(&app, &h, &base, "m").await;
    set_price(&state, "m", 1_000_000, 0);
    let mut body = task_body(&pid);
    body["review"] = json!(true);
    let (st, v) = call(&app, "/api/v1/tasks/route", &h, body).await;
    assert_eq!(st, StatusCode::CREATED, "{v}");
    assert_eq!(v["task"]["review"]["status"], "not_reviewed");
    assert!(
        v["task"]["review"]["reason"]
            .as_str()
            .unwrap()
            .contains("spend limit"),
        "{v}"
    );
    assert_eq!(calls.lock().unwrap().len(), 1);
    assert_eq!(count(&state, "SELECT COUNT(*) FROM model_calls"), 1);
}

// ---------------------------------------------------------------------------
// Partial reviews
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_review_of_a_shortened_answer_is_marked() {
    for (len, cut) in [(100usize, false), (13_000, true)] {
        let (base, _) = fake_provider(Arc::new(move |b| {
            let text = if is_review(b) {
                r#"{"verdict":"approve","reason":"fine"}"#.to_string()
            } else {
                "a".repeat(len)
            };
            (reply(json!(text), "stop", (1, 1)), 0)
        }))
        .await;
        let (app, _state) = app_with(base_cfg());
        let h = admin(&app).await;
        let pid = add_provider(&app, &h, &base, "m").await;
        let mut body = task_body(&pid);
        body["review"] = json!(true);
        let (_, v) = call(&app, "/api/v1/tasks/route", &h, body).await;
        assert_eq!(v["task"]["review"]["status"], "approved", "{v}");
        assert_eq!(v["task"]["review"]["answer_truncated"], json!(cut));
    }
}

// ---------------------------------------------------------------------------
// MCP 2026-07-28
// ---------------------------------------------------------------------------

#[tokio::test]
async fn mcp_results_carry_the_fields_the_2026_07_28_version_requires() {
    let (app, _state) = app_with(base_cfg());
    let h = admin(&app).await;
    let rpc = |m: &str, p: Value| json!({"jsonrpc":"2.0","id":1,"method":m,"params":p});

    let (st, v) = call(&app, "/mcp", &h, rpc("server/discover", json!({}))).await;
    assert_eq!(st, StatusCode::OK);
    let r = &v["result"];
    assert!(
        r["supportedVersions"]
            .as_array()
            .unwrap()
            .contains(&json!("2026-07-28")),
        "{v}"
    );
    assert!(r["capabilities"]["tools"].is_object());
    assert_eq!(
        r["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "octopai"
    );

    for (m, p) in [
        ("server/discover", json!({})),
        ("tools/list", json!({})),
        ("resources/list", json!({})),
        ("prompts/list", json!({})),
        ("resources/read", json!({"uri": "octopai://fabric/arms"})),
    ] {
        let (_, v) = call(&app, "/mcp", &h, rpc(m, p)).await;
        assert_eq!(v["result"]["resultType"], "complete", "{m}: {v}");
        assert!(v["result"]["ttlMs"].is_u64(), "{m}");
        assert!(["public", "private"].contains(&v["result"]["cacheScope"].as_str().unwrap()));
    }
    let (_, v) = call(
        &app,
        "/mcp",
        &h,
        rpc(
            "tools/call",
            json!({"name": "octopai_toon_encode", "arguments": {"data": {"a": 1}}}),
        ),
    )
    .await;
    assert_eq!(v["result"]["resultType"], "complete");

    let (_, v) = call(
        &app,
        "/mcp",
        &h,
        rpc("resources/read", json!({"uri": "octopai://no"})),
    )
    .await;
    assert_eq!(v["error"]["code"], -32602);
}

#[tokio::test]
async fn mcp_negotiates_versions_and_accepts_notifications() {
    let (app, _state) = app_with(base_cfg());
    let h = admin(&app).await;

    // `initialize` belongs to the older, handshake-based versions.
    let (_, v) = call(
        &app,
        "/mcp",
        &h,
        json!({"jsonrpc":"2.0","id":1,"method":"initialize"}),
    )
    .await;
    assert_eq!(v["result"]["protocolVersion"], "2025-11-25");
    let (st, _) = call(
        &app,
        "/mcp",
        &h,
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED);

    let mut old = h.clone();
    old.push(("mcp-protocol-version".into(), "1900-01-01".into()));
    let ping = json!({"jsonrpc":"2.0","id":7,"method":"ping"});
    let (st, v) = call(&app, "/mcp", &old, ping).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(v["error"]["code"], -32022);
    assert_eq!(v["id"], 7);
    assert!(v["error"]["data"]["supported"]
        .as_array()
        .unwrap()
        .contains(&json!("2026-07-28")));

    let in_meta = json!({"jsonrpc":"2.0","id":8,"method":"ping",
        "params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"1900-01-01"}}});
    let (st, _) = call(&app, "/mcp", &h, in_meta).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}

// ---------------------------------------------------------------------------
// Repeated A2A messages
// ---------------------------------------------------------------------------

fn a2a_send(message_id: &str, text: &str) -> Value {
    json!({"jsonrpc":"2.0","id":1,"method":"message/send",
           "params":{"message":{"messageId":message_id,"parts":[{"kind":"text","text":text}]}}})
}

/// Make every task the default arms run use a slow fake model.
async fn slow_default_model(app: &Router, state: &SharedState, h: &[(String, String)], ms: u64) {
    let (base, _) =
        fake_provider(Arc::new(move |_| (reply(json!("ok"), "stop", (1, 1)), ms))).await;
    let pid = add_provider(app, h, &base, "slow").await;
    let conn = state.db.lock().unwrap();
    conn.execute("UPDATE arms SET default_provider_id = ?1", [pid])
        .unwrap();
}

#[tokio::test]
async fn a_repeated_a2a_message_returns_the_first_task() {
    let (app, state) = app_with(base_cfg());
    let h = admin(&app).await;
    let (_, a) = call(&app, "/a2a", &h, a2a_send("m-1", "Plan it")).await;
    let (_, b) = call(&app, "/a2a", &h, a2a_send("m-1", "Plan it")).await;
    assert_eq!(a["result"]["status"]["state"], "completed", "{a}");
    assert_eq!(a["result"], b["result"]);
    assert_eq!(count(&state, "SELECT COUNT(*) FROM tasks"), 1);

    let (_, c) = call(&app, "/a2a", &h, a2a_send("m-1", "Something else")).await;
    assert_eq!(
        c["error"]["code"], -32602,
        "one ID cannot name two messages: {c}"
    );
    let (_, d) = call(&app, "/a2a", &h, a2a_send("m-2", "Plan it")).await;
    assert_ne!(a["result"]["id"], d["result"]["id"]);
    assert_eq!(count(&state, "SELECT COUNT(*) FROM tasks"), 2);
}

#[tokio::test]
async fn an_a2a_task_survives_a_lost_caller_and_can_be_found_by_its_message_id() {
    let (app, state) = app_with(base_cfg());
    let h = admin(&app).await;
    slow_default_model(&app, &state, &h, 400).await;
    let first = call(&app, "/a2a", &h, a2a_send("m-1", "Plan it"));
    assert!(tokio::time::timeout(Duration::from_millis(150), first)
        .await
        .is_err());

    // A retry while the first is running does not start another one.
    let (_, v) = call(&app, "/a2a", &h, a2a_send("m-1", "Plan it")).await;
    assert_eq!(v["result"]["status"]["state"], "working", "{v}");
    let id = v["result"]["id"].clone();
    let cancel = json!({"jsonrpc":"2.0","id":2,"method":"tasks/cancel","params":{"id":id}});
    let (_, c) = call(&app, "/a2a", &h, cancel).await;
    assert_eq!(
        c["error"]["code"], -32002,
        "running work is not reported as canceled: {c}"
    );

    tokio::time::sleep(Duration::from_millis(700)).await;
    let get = json!({"jsonrpc":"2.0","id":3,"method":"tasks/get","params":{"id":id}});
    let (_, v) = call(&app, "/a2a", &h, get).await;
    assert_eq!(v["result"]["status"]["state"], "completed", "{v}");
    assert_eq!(count(&state, "SELECT COUNT(*) FROM tasks"), 1);
}

#[tokio::test]
async fn an_a2a_task_left_running_by_a_crash_is_failed_at_the_next_start() {
    let (_app, state) = app_with(base_cfg());
    let conn = state.db.lock().unwrap();
    conn.execute(
        "INSERT INTO a2a_tasks (id, workspace_id, status, task_json, created_at)
         VALUES ('a2a_x', 'ws', 'working', ?1, '')",
        [json!({"id":"a2a_x","status":{"state":"working"}}).to_string()],
    )
    .unwrap();
    db::recover_interrupted_tasks(&conn, &state.identity.ed25519).unwrap();
    let (status, state_json): (String, String) = conn
        .query_row(
            "SELECT status, json_extract(task_json, '$.status.state') FROM a2a_tasks",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((status.as_str(), state_json.as_str()), ("failed", "failed"));
}
