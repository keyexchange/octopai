//! Background tasks: submit now and collect the result later, cancel, safe retries, separate slots,
//! and shutdown. Also `tasks/cancel` over A2A.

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

fn base_cfg() -> AppConfig {
    let mut cfg = AppConfig::default();
    cfg.node.id = "background-test".into();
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
        json!({"name": format!("fake-{}", model.replace(':', "-")), "kind": "openai_compat", "base_url": base, "model": model}),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{v}");
    v["provider"]["id"].as_str().unwrap().to_string()
}

fn count(state: &SharedState, sql: &str) -> i64 {
    let conn = state.db.lock().unwrap();
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn task_body(provider: &str) -> Value {
    json!({"prompt": "Plan a rollout", "capability": "reason",
           "preferred_provider_id": provider, "require_bft": false})
}

async fn submit(app: &Router, h: &[(String, String)], body: Value) -> String {
    let (st, v) = call(app, "/api/v1/tasks", h, body).await;
    assert_eq!(st, StatusCode::ACCEPTED, "{v}");
    assert_eq!(v["task"]["status"], "running");
    v["task"]["id"].as_str().unwrap().to_string()
}

async fn get_task(app: &Router, h: &[(String, String)], id: &str) -> Value {
    let (st, _, v) = send(app, Method::GET, &format!("/api/v1/tasks/{id}"), h, None).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    v["task"].clone()
}

async fn wait_done(app: &Router, h: &[(String, String)], id: &str) -> Value {
    for _ in 0..200 {
        let t = get_task(app, h, id).await;
        if t["status"] != "running" {
            return t;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("task {id} did not finish");
}

/// App, admin, and a provider that answers after `delay_ms`.
async fn setup(
    cfg: AppConfig,
    delay_ms: u64,
) -> (Router, SharedState, Headers, String, Arc<Mutex<Vec<Value>>>) {
    let (base, calls) = fake_provider(Arc::new(move |_| {
        (reply(json!("ok"), "stop", (1, 1)), delay_ms)
    }))
    .await;
    let (app, state) = app_with(cfg);
    let h = admin(&app).await;
    let pid = add_provider(&app, &h, &base, "m").await;
    (app, state, h, pid, calls)
}

fn assert_fully_refunded(state: &SharedState) {
    assert_eq!(
        count(
            state,
            "SELECT COUNT(*) FROM escrows WHERE status <> 'voided'"
        ),
        0
    );
    assert_eq!(
        count(
            state,
            "SELECT COUNT(*) FROM model_calls WHERE status = 'started'"
        ),
        0
    );
    assert_eq!(
        count(state, "SELECT SUM(tasks_failed) FROM arms"),
        0,
        "not the arm's failure"
    );
}

#[tokio::test]
async fn a_submitted_task_answers_at_once_and_finishes_later() {
    let mut cfg = base_cfg();
    // Longer than a synchronous call may take: only the background limit applies.
    cfg.providers.execute_timeout_secs = 1;
    let (app, state, h, pid, _) = setup(cfg, 1_300).await;
    let started = std::time::Instant::now();
    let id = submit(&app, &h, task_body(&pid)).await;
    assert!(
        started.elapsed() < Duration::from_millis(900),
        "submit must not wait for the model"
    );
    assert_eq!(
        count(
            &state,
            "SELECT COUNT(*) FROM escrows WHERE status = 'pending'"
        ),
        1
    );

    let t = wait_done(&app, &h, &id).await;
    assert_eq!(t["status"], "completed", "{t}");
    assert_eq!(t["output_text"], "ok");
    assert_eq!(t["background"], true);
    assert_eq!(
        count(
            &state,
            "SELECT COUNT(*) FROM escrows WHERE status = 'committed'"
        ),
        1
    );
}

#[tokio::test]
async fn a_task_that_cannot_start_is_refused_when_it_is_submitted() {
    let (app, state, h, pid, _) = setup(base_cfg(), 0).await;
    let mut body = task_body(&pid);
    body["prompt"] = json!("  ");
    let (st, _) = call(&app, "/api/v1/tasks", &h, body).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _) = call(&app, "/api/v1/tasks", &h, task_body("prov_missing")).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(count(&state, "SELECT COUNT(*) FROM tasks"), 0);
}

#[tokio::test]
async fn cancel_stops_the_model_call_and_refunds() {
    let (app, state, h, pid, _) = setup(base_cfg(), 20_000).await;
    let id = submit(&app, &h, task_body(&pid)).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let started = std::time::Instant::now();
    let uri = format!("/api/v1/tasks/{id}/cancel");
    let (st, v) = call(&app, &uri, &h, json!({})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["task"]["status"], "cancelled");
    assert_eq!(v["task"]["cost_ukex"], 0);
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_fully_refunded(&state);

    // Cancelling again changes nothing and reports the same result.
    let (st, again) = call(&app, &uri, &h, json!({})).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(again["task"], v["task"]);
    assert_eq!(count(&state, "SELECT COUNT(*) FROM escrows"), 1);
}

#[tokio::test]
async fn a_task_waiting_for_its_caller_can_be_cancelled_too() {
    let (app, state, h, pid, _) = setup(base_cfg(), 20_000).await;
    let waiting = call(&app, "/api/v1/tasks/route", &h, task_body(&pid));
    let cancel = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let id: String = {
            let conn = state.db.lock().unwrap();
            conn.query_row("SELECT id FROM tasks", [], |r| r.get(0))
                .unwrap()
        };
        call(&app, &format!("/api/v1/tasks/{id}/cancel"), &h, json!({})).await
    };
    let ((st, v), (cst, _)) = tokio::join!(waiting, cancel);
    assert_eq!(cst, StatusCode::OK);
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(v["error"]["code"], "task_cancelled");
    assert_fully_refunded(&state);
}

#[tokio::test]
async fn a_finished_task_cannot_be_cancelled() {
    let (app, state, h, pid, _) = setup(base_cfg(), 0).await;
    let id = submit(&app, &h, task_body(&pid)).await;
    wait_done(&app, &h, &id).await;
    let (st, v) = call(&app, &format!("/api/v1/tasks/{id}/cancel"), &h, json!({})).await;
    assert_eq!(st, StatusCode::CONFLICT, "{v}");
    assert_eq!(get_task(&app, &h, &id).await["status"], "completed");
    assert_eq!(
        count(
            &state,
            "SELECT COUNT(*) FROM escrows WHERE status = 'committed'"
        ),
        1
    );
    let (st, _) = call(&app, "/api/v1/tasks/tsk_missing/cancel", &h, json!({})).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

/// Cancel at many moments around completion: every task ends in exactly one final state, and its
/// fee is either paid or refunded to match.
#[tokio::test]
async fn cancel_racing_with_completion_leaves_one_consistent_result() {
    let (app, state, h, pid, _) = setup(base_cfg(), 30).await;
    for i in 0..24u64 {
        let id = submit(&app, &h, task_body(&pid)).await;
        tokio::time::sleep(Duration::from_millis(i * 3)).await;
        let _ = call(&app, &format!("/api/v1/tasks/{id}/cancel"), &h, json!({})).await;
        let t = wait_done(&app, &h, &id).await;
        let escrow: String = {
            let conn = state.db.lock().unwrap();
            conn.query_row(
                "SELECT status FROM escrows WHERE task_id = ?1",
                [&id],
                |r| r.get(0),
            )
            .unwrap()
        };
        match t["status"].as_str().unwrap() {
            "completed" => assert_eq!(escrow, "committed"),
            "cancelled" => assert_eq!(escrow, "voided"),
            other => panic!("unexpected status {other}"),
        }
    }
}

#[tokio::test]
async fn only_the_submitter_or_an_operator_can_cancel() {
    let (app, state, h, pid, _) = setup(base_cfg(), 20_000).await;
    let id = submit(&app, &h, task_body(&pid)).await;
    let user = |role| octopai_node::state::AuthUser {
        id: "usr_other".into(),
        username: "other".into(),
        display_name: "Other".into(),
        role,
        workspace_id: db::DEFAULT_WORKSPACE.into(),
        wallet_id: String::new(),
        created_at: String::new(),
        via_bearer: true,
    };
    use octopai_node::pipeline::cancel_task;
    use octopai_node::state::Role;
    let err = cancel_task(&state, &user(Role::Agent), &id)
        .await
        .unwrap_err();
    assert_eq!(err.status, StatusCode::FORBIDDEN);
    assert_eq!(get_task(&app, &h, &id).await["status"], "running");
    let mut stranger = user(Role::Admin);
    stranger.workspace_id = "ws_other".into();
    let err = cancel_task(&state, &stranger, &id).await.unwrap_err();
    assert_eq!(err.status, StatusCode::NOT_FOUND);
    let t = cancel_task(&state, &user(Role::Operator), &id)
        .await
        .unwrap();
    assert_eq!(t["status"], "cancelled");
}

#[tokio::test]
async fn the_same_idempotency_key_never_starts_a_second_task() {
    let (app, state, h, pid, calls) = setup(base_cfg(), 200).await;
    let mut keyed = h.clone();
    keyed.push(("idempotency-key".into(), "job-42".into()));
    let futs = (0..4).map(|_| call(&app, "/api/v1/tasks", &keyed, task_body(&pid)));
    let all = futures_util::future::join_all(futs).await;
    let id = all[0].1["task"]["id"].clone();
    assert!(all.iter().all(|(_, v)| v["task"]["id"] == id), "{all:?}");
    assert_eq!(
        all.iter()
            .filter(|(s, _)| *s == StatusCode::ACCEPTED)
            .count(),
        1
    );
    wait_done(&app, &h, id.as_str().unwrap()).await;

    let (st, v) = call(&app, "/api/v1/tasks", &keyed, task_body(&pid)).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        v["task"]["status"], "completed",
        "a repeat shows the current state"
    );
    assert_eq!(calls.lock().unwrap().len(), 1);
    assert_eq!(count(&state, "SELECT COUNT(*) FROM tasks"), 1);

    let mut other = task_body(&pid);
    other["prompt"] = json!("Something else");
    let (st, _) = call(&app, "/api/v1/tasks", &keyed, other).await;
    assert_eq!(st, StatusCode::CONFLICT, "one key cannot name two requests");
}

#[tokio::test]
async fn full_background_slots_do_not_block_ordinary_tasks() {
    let mut cfg = base_cfg();
    cfg.background.slots = 1;
    let (app, state, h, pid, _) = setup(cfg, 20_000).await;
    let id = submit(&app, &h, task_body(&pid)).await;
    let (st, _) = call(&app, "/api/v1/tasks", &h, task_body(&pid)).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        count(&state, "SELECT COUNT(*) FROM tasks"),
        1,
        "nothing is held for a refused task"
    );
    let quick = json!({"prompt": "Plan", "capability": "reason", "require_bft": false});
    let (st, _) = call(&app, "/api/v1/tasks/route", &h, quick.clone()).await;
    assert_eq!(st, StatusCode::CREATED);

    call(&app, &format!("/api/v1/tasks/{id}/cancel"), &h, json!({})).await;
    // The slot is free again as soon as the task has ended.
    tokio::time::sleep(Duration::from_millis(100)).await;
    submit(&app, &h, quick).await;
}

#[tokio::test]
async fn shutdown_stops_background_tasks_and_refunds_them() {
    let (app, state, h, pid, _) = setup(base_cfg(), 20_000).await;
    let id = submit(&app, &h, task_body(&pid)).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    state.begin_shutdown();
    assert_eq!(state.drain_tasks(Duration::from_secs(4)).await, 0);
    let t = get_task(&app, &h, &id).await;
    assert_eq!(t["status"], "interrupted", "{t}");
    assert_fully_refunded(&state);
}

#[tokio::test]
async fn a2a_cancel_stops_the_running_task() {
    let (app, state, h, pid, _) = setup(base_cfg(), 20_000).await;
    {
        let conn = state.db.lock().unwrap();
        conn.execute("UPDATE arms SET default_provider_id = ?1", [pid])
            .unwrap();
    }
    let msg = json!({"jsonrpc":"2.0","id":1,"method":"message/send",
        "params":{"message":{"messageId":"m-1","parts":[{"kind":"text","text":"Plan it"}]}}});
    let waiting = call(&app, "/a2a", &h, msg);
    let cancel = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let id: String = {
            let conn = state.db.lock().unwrap();
            conn.query_row("SELECT id FROM a2a_tasks", [], |r| r.get(0))
                .unwrap()
        };
        let rpc = json!({"jsonrpc":"2.0","id":2,"method":"tasks/cancel","params":{"id":id}});
        let first = call(&app, "/a2a", &h, rpc.clone()).await.1;
        (first, call(&app, "/a2a", &h, rpc).await.1)
    };
    let ((_, sent), (cancelled, again)) = tokio::join!(waiting, cancel);
    assert_eq!(
        cancelled["result"]["status"]["state"], "canceled",
        "{cancelled}"
    );
    assert_eq!(sent["result"]["status"]["state"], "canceled", "{sent}");
    assert_eq!(again["error"]["code"], -32002, "{again}");
    assert_fully_refunded(&state);
}
