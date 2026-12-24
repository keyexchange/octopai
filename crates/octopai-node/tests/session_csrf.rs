//! Integration tests for session-bound CSRF tokens.

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use octopai_crypto::{blake3_hex, SecretBox};
use octopai_node::build_router;
use octopai_node::config::AppConfig;
use octopai_node::db;
use octopai_node::state::{AppState, SharedState};
use rusqlite::params;
use serde_json::{json, Value};
use tower::ServiceExt;

fn test_app() -> (Router, SharedState) {
    let mut cfg = AppConfig::default();
    cfg.security.rate_limit_per_minute = 10_000;
    cfg.security.auth_rate_limit_per_minute = 1_000;
    cfg.security.allow_public_registration = true;
    let sb = SecretBox::generate();
    let (conn, id) = db::open_memory(&sb).expect("db");
    let state = AppState::new(cfg, conn, sb, id).expect("state");
    (build_router(state.clone()), state)
}

fn cookie_value(h: &axum::http::HeaderMap, name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    h.get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|s| s.split(';').next())
        .map(str::trim)
        .find_map(|pair| pair.strip_prefix(&prefix).map(str::to_string))
}

async fn get_csrf(app: &Router, cookie_header: Option<&str>) -> (String, String) {
    let mut req = Request::get("/api/v1/auth/csrf");
    if let Some(ck) = cookie_header {
        req = req.header("cookie", ck);
    }
    let resp = app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let ck = cookie_value(resp.headers(), "octopai_csrf").expect("csrf cookie");
    let v: Value =
        serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let tok = v["csrf_token"].as_str().unwrap().to_string();
    assert_eq!(ck, tok);
    (ck, tok)
}

async fn post_auth(app: &Router, uri: &str, body: Value) -> (String, String, String) {
    let (pre_ck, pre_tok) = get_csrf(app, None).await;
    let resp = app
        .clone()
        .oneshot(
            Request::post(uri)
                .header("cookie", format!("octopai_csrf={pre_ck}"))
                .header("x-csrf-token", &pre_tok)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(
        resp.status() == StatusCode::CREATED || resp.status() == StatusCode::OK,
        "{uri} failed: {}",
        resp.status()
    );
    let sess = cookie_value(resp.headers(), "octopai_session").expect("session cookie");
    let csrf_ck = cookie_value(resp.headers(), "octopai_csrf").expect("csrf cookie");
    let v: Value =
        serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let csrf_body = v["csrf_token"].as_str().unwrap().to_string();
    assert_eq!(csrf_ck, csrf_body);
    (sess, csrf_body, pre_tok)
}

async fn post_memory(
    app: &Router,
    sess: &str,
    csrf_cookie: &str,
    csrf_header: &str,
) -> (StatusCode, Value) {
    let resp = app
        .clone()
        .oneshot(
            Request::post("/api/v1/memory")
                .header(
                    "cookie",
                    format!("octopai_session={sess}; octopai_csrf={csrf_cookie}"),
                )
                .header("x-csrf-token", csrf_header)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "title": "t", "content": "c" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let st = resp.status();
    let v: Value =
        serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    (st, v)
}

#[tokio::test]
async fn csrf_token_is_bound_to_the_session() {
    let (app, _state) = test_app();
    let (sess_a, csrf_a, pre_a) = post_auth(
        &app,
        "/api/v1/auth/setup",
        json!({
            "username": "opsadmin",
            "display_name": "Ops Admin",
            "password": "pelagic-coral-lantern-2026!"
        }),
    )
    .await;
    let (sess_b, csrf_b, _pre_b) = post_auth(
        &app,
        "/api/v1/auth/register",
        json!({
            "username": "otheruser",
            "display_name": "Other User",
            "password": "cobalt-kelp-harbor-2026!"
        }),
    )
    .await;

    // Session A's matching cookie+header pair is rejected when presented with Session B.
    let (st, v) = post_memory(&app, &sess_b, &csrf_a, &csrf_a).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{v}");
    assert_eq!(v["error"]["code"], "csrf_failed", "{v}");

    // The pre-login CSRF pair is rejected once a session is established.
    let (st, v) = post_memory(&app, &sess_a, &pre_a, &pre_a).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{v}");
    assert_eq!(v["error"]["code"], "csrf_failed", "{v}");

    // Each session's own bound token succeeds.
    let (st, v) = post_memory(&app, &sess_a, &csrf_a, &csrf_a).await;
    assert_eq!(st, StatusCode::CREATED, "{v}");
    let (st, v) = post_memory(&app, &sess_b, &csrf_b, &csrf_b).await;
    assert_eq!(st, StatusCode::CREATED, "{v}");
}

#[tokio::test]
async fn legacy_empty_csrf_hash_recovers_via_csrf_endpoint_and_reuses_matching_token() {
    let (app, state) = test_app();
    let (sess, csrf1, _) = post_auth(
        &app,
        "/api/v1/auth/setup",
        json!({
            "username": "opsadmin",
            "display_name": "Ops Admin",
            "password": "pelagic-coral-lantern-2026!"
        }),
    )
    .await;

    // Repeated GET /api/v1/auth/csrf with the matching cookie returns the same token.
    let (_, same) = get_csrf(
        &app,
        Some(&format!("octopai_session={sess}; octopai_csrf={csrf1}")),
    )
    .await;
    assert_eq!(same, csrf1);

    // Calling GET /api/v1/auth/csrf with a valid session but no CSRF cookie binds a fresh token
    // and invalidates the previous one.
    let (_, rotated) = get_csrf(&app, Some(&format!("octopai_session={sess}"))).await;
    assert_ne!(rotated, csrf1);
    let (st, _) = post_memory(&app, &sess, &csrf1, &csrf1).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, v) = post_memory(&app, &sess, &rotated, &rotated).await;
    assert_eq!(st, StatusCode::CREATED, "{v}");

    // Simulate a legacy session row upgraded from before csrf_hash existed (empty default).
    let sess_hash = blake3_hex(sess.as_bytes());
    state
        .db
        .lock()
        .unwrap()
        .execute(
            "UPDATE sessions SET csrf_hash = '' WHERE token_hash = ?1",
            params![sess_hash],
        )
        .unwrap();

    let (st, v) = post_memory(&app, &sess, &rotated, &rotated).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{v}");
    assert_eq!(v["error"]["code"], "csrf_failed", "{v}");

    // Refreshing via GET /api/v1/auth/csrf binds a fresh token and restores writes.
    let (_, recovered) = get_csrf(
        &app,
        Some(&format!("octopai_session={sess}; octopai_csrf={rotated}")),
    )
    .await;
    assert_ne!(recovered, rotated);
    let (st, v) = post_memory(&app, &sess, &recovered, &recovered).await;
    assert_eq!(st, StatusCode::CREATED, "{v}");
}

#[tokio::test]
async fn pre_login_csrf_with_invalid_session_cookie_falls_back_to_double_submit() {
    let (app, _state) = test_app();
    let (_, tok) = get_csrf(&app, Some("octopai_session=bogus-expired-session")).await;
    let resp = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/setup")
                .header(
                    "cookie",
                    format!("octopai_session=bogus-expired-session; octopai_csrf={tok}"),
                )
                .header("x-csrf-token", &tok)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "username": "opsadmin",
                        "display_name": "Ops Admin",
                        "password": "pelagic-coral-lantern-2026!"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
}

#[tokio::test]
async fn csrf_endpoint_returns_500_on_database_error_instead_of_swallowing() {
    let (app, state) = test_app();
    let (sess, _csrf, _) = post_auth(
        &app,
        "/api/v1/auth/setup",
        json!({
            "username": "opsadmin",
            "display_name": "Ops Admin",
            "password": "pelagic-coral-lantern-2026!"
        }),
    )
    .await;
    state
        .db
        .lock()
        .unwrap()
        .execute("DROP TABLE sessions", [])
        .unwrap();
    let resp = app
        .clone()
        .oneshot(
            Request::get("/api/v1/auth/csrf")
                .header("cookie", format!("octopai_session={sess}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
}
