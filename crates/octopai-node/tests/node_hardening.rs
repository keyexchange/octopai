//! Integration tests for node security hardening: zero rate-limit env rejection, memory search
//! query caps and MCP error propagation, built-in Wasm refresh on startup, untouched refused
//! 1.0.x databases, and provider/arm model identifier validation parity.

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use octopai_crypto::{blake3_hex, SecretBox};
use octopai_node::build_router;
use octopai_node::config::AppConfig;
use octopai_node::db;
use octopai_node::state::{AppState, SharedState, MAX_MEMORY_QUERY_BYTES};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tower::ServiceExt;

#[derive(Default)]
struct EnvGuard(Vec<(&'static str, Option<String>)>);

impl EnvGuard {
    fn set(&mut self, name: &'static str, value: &str) {
        if !self.0.iter().any(|(k, _)| *k == name) {
            self.0.push((name, std::env::var(name).ok()));
        }
        std::env::set_var(name, value);
    }

    fn remove(&mut self, name: &'static str) {
        if !self.0.iter().any(|(k, _)| *k == name) {
            self.0.push((name, std::env::var(name).ok()));
        }
        std::env::remove_var(name);
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (name, prev) in self.0.drain(..).rev() {
            match prev {
                Some(v) => std::env::set_var(name, v),
                None => std::env::remove_var(name),
            }
        }
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "octopai-hardening-{label}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn test_app() -> (Router, SharedState) {
    let mut cfg = AppConfig::default();
    cfg.security.rate_limit_per_minute = 10_000;
    cfg.security.auth_rate_limit_per_minute = 1_000;
    cfg.security.allow_private_upstreams = true;
    let sb = SecretBox::generate();
    let (conn, id) = db::open_memory(&sb).expect("db");
    let state = AppState::new(cfg, conn, sb, id).expect("state");
    (build_router(state.clone()), state)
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

async fn admin_headers(app: &Router) -> Vec<(String, String)> {
    let r = app
        .clone()
        .oneshot(
            Request::get("/api/v1/auth/csrf")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let ck = cookies_of(r.headers());
    let v: Value =
        serde_json::from_slice(&r.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let csrf = v["csrf_token"].as_str().unwrap().to_string();

    let r = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/setup")
                .header("cookie", ck)
                .header("x-csrf-token", &csrf)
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
    assert_eq!(r.status(), StatusCode::CREATED);
    let ck = cookies_of(r.headers());
    let v: Value =
        serde_json::from_slice(&r.into_body().collect().await.unwrap().to_bytes()).unwrap();
    vec![
        ("cookie".into(), ck),
        (
            "x-csrf-token".into(),
            v["csrf_token"].as_str().unwrap().to_string(),
        ),
    ]
}

async fn send_json(
    app: &Router,
    method: Method,
    uri: &str,
    h: &[(String, String)],
    body: Value,
) -> (StatusCode, Value) {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json");
    for (k, v) in h {
        b = b.header(k.as_str(), v.as_str());
    }
    let resp = app
        .clone()
        .oneshot(b.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let st = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let v = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes) }));
    (st, v)
}

#[test]
fn zero_rate_limit_env_vars_fail_validation_instead_of_clamping() {
    let mut env = EnvGuard::default();
    for (name, field) in [
        ("OCTOPAI_RATE_LIMIT_PER_MINUTE", "rate_limit_per_minute"),
        (
            "OCTOPAI_AUTH_RATE_LIMIT_PER_MINUTE",
            "auth_rate_limit_per_minute",
        ),
    ] {
        env.set(name, "0");
        let mut cfg = AppConfig::default();
        cfg.apply_env().unwrap();
        let err = cfg.validate().unwrap_err().to_string();
        assert!(
            err.contains(field),
            "{name}=0 should fail on {field}: {err}"
        );
        env.remove(name);
    }
}

#[tokio::test]
async fn memory_search_caps_query_length_and_mcp_reports_load_errors() {
    let (app, state) = test_app();
    let h = admin_headers(&app).await;

    let exact = "a".repeat(MAX_MEMORY_QUERY_BYTES);
    let (st, v) = send_json(
        &app,
        Method::POST,
        "/api/v1/memory/search",
        &h,
        json!({ "query": exact }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");

    let too_long = "a".repeat(MAX_MEMORY_QUERY_BYTES + 1);
    let (st, v) = send_json(
        &app,
        Method::POST,
        "/api/v1/memory/search",
        &h,
        json!({ "query": too_long }),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{v}");

    let (st, mv) = send_json(
        &app,
        Method::POST,
        "/mcp",
        &h,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "octopai_memory_search",
                "arguments": { "query": too_long }
            }
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{mv}");
    assert_eq!(mv["result"]["isError"], true, "{mv}");

    // When loading memories fails, MCP returns an error instead of an empty result list, without
    // leaking raw SQLite schema details.
    state
        .db
        .lock()
        .unwrap()
        .execute("DROP TABLE memories", [])
        .unwrap();
    let (st, mv) = send_json(
        &app,
        Method::POST,
        "/mcp",
        &h,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "octopai_memory_search",
                "arguments": { "query": "quorum" }
            }
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{mv}");
    assert_eq!(mv["result"]["isError"], true, "{mv}");
    let text = mv["result"]["content"][0]["text"].as_str().unwrap_or("");
    assert!(text.contains("memory search failed"), "{text}");
    assert!(!text.contains("no such table"), "{text}");
}

#[test]
fn reopen_refreshes_stale_builtin_wasm_without_touching_user_modules() {
    let dir = TempDir::new("wasm-refresh");
    let db_path = dir.0.join("octopai.db");
    let sb = SecretBox::generate();

    let (orig_id, orig_hash, orig_bytes): (String, String, Vec<u8>) = {
        let (conn, _) = db::open_and_init(&db_path, &sb).unwrap();
        let row: (String, String, Vec<u8>) = conn
            .query_row(
                "SELECT id, blake3, wasm_bytes FROM wasm_modules WHERE builtin = 1 ORDER BY id LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        // Simulate an outdated built-in module and an unrelated user module.
        conn.execute(
            "UPDATE wasm_modules SET blake3 = 'stale-hash', wasm_bytes = X'0061736d01000000', size_bytes = 8
             WHERE id = ?1",
            params![row.0],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO wasm_modules (id, workspace_id, name, description, builtin, size_bytes, blake3, exports_json, wasm_bytes, created_at)
             VALUES ('wasm-custom-1', 'ws_default', 'custom', 'user mod', 0, 8, 'user-hash', '[]', X'0061736d01000000', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        row
    };

    let (conn, _) = db::open_and_init(&db_path, &sb).unwrap();
    let (new_hash, new_bytes): (String, Vec<u8>) = conn
        .query_row(
            "SELECT blake3, wasm_bytes FROM wasm_modules WHERE id = ?1",
            params![orig_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(new_hash, orig_hash);
    assert_eq!(new_bytes, orig_bytes);

    let custom_hash: String = conn
        .query_row(
            "SELECT blake3 FROM wasm_modules WHERE id = 'wasm-custom-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(custom_hash, "user-hash");
}

#[test]
fn refused_legacy_1_0_database_is_not_converted_to_wal() {
    let dir = TempDir::new("legacy-wal");
    let db_path = dir.0.join("legacy.db");
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = DELETE;
             CREATE TABLE node_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE mesh_events (id TEXT PRIMARY KEY, event_type TEXT NOT NULL);
             CREATE TABLE bft_blocks (height INTEGER PRIMARY KEY, block_hash TEXT NOT NULL);
             INSERT INTO bft_blocks (height, block_hash) VALUES (1, 'abc');",
        )
        .unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&db_path, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    let before = std::fs::read(&db_path).unwrap();
    let before_hash = blake3_hex(&before);

    let sb = SecretBox::generate();
    let err = match db::open_and_init(&db_path, &sb) {
        Ok(_) => panic!("expected legacy 1.0 database refusal"),
        Err(e) => e.to_string(),
    };
    assert!(err.contains("OctopAI 1.0.x"), "{err}");

    assert!(!dir.0.join("legacy.db-wal").exists());
    assert!(!dir.0.join("legacy.db-shm").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&db_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o644, "refused legacy database mode must not change");
    }
    let after = std::fs::read(&db_path).unwrap();
    assert_eq!(blake3_hex(&after), before_hash);
}

#[tokio::test]
async fn model_identifier_validation_matches_between_providers_and_arms() {
    let (app, _) = test_app();
    let h = admin_headers(&app).await;

    // Non-Gemini providers accept tags and slashes (e.g. Ollama and OpenRouter IDs).
    for (kind, model) in [
        ("openai_compat", "llama3.2:latest"),
        ("openai_compat", "meta-llama/Llama-3.3-70B-Instruct"),
        ("anthropic", "claude-sonnet:2026"),
    ] {
        let (st, v) = send_json(
            &app,
            Method::POST,
            "/api/v1/providers",
            &h,
            json!({
                "name": format!("p-{kind}"),
                "kind": kind,
                "base_url": "http://127.0.0.1:11434/v1",
                "model": model
            }),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{kind} {model}: {v}");
    }

    // Both create_provider and set_arm_model accept exact 128-byte non-Gemini IDs and reject
    // 129-byte IDs, whitespace, and control characters with the same 400 message.
    let (st, pv) = send_json(
        &app,
        Method::POST,
        "/api/v1/providers",
        &h,
        json!({
            "name": "ollama",
            "kind": "openai_compat",
            "base_url": "http://127.0.0.1:11434/v1",
            "model": "x".repeat(128)
        }),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{pv}");
    let pid = pv["provider"]["id"].as_str().unwrap().to_string();

    let (st, av) = send_json(
        &app,
        Method::POST,
        "/api/v1/arms/arm-coral/model",
        &h,
        json!({ "provider_id": pid, "model": "x".repeat(128) }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{av}");

    let too_long = "x".repeat(129);
    for bad in [too_long.as_str(), "llama 3", "llama\n3"] {
        let (st_p, vp) = send_json(
            &app,
            Method::POST,
            "/api/v1/providers",
            &h,
            json!({
                "name": "bad-prov",
                "kind": "openai_compat",
                "base_url": "http://127.0.0.1:11434/v1",
                "model": bad
            }),
        )
        .await;
        assert_eq!(st_p, StatusCode::BAD_REQUEST, "provider {bad:?}: {vp}");
        let msg_p = vp["error"]["message"].as_str().unwrap_or("");
        assert!(msg_p.contains("128 bytes"), "provider {bad:?}: {msg_p}");

        let (st_a, va) = send_json(
            &app,
            Method::POST,
            "/api/v1/arms/arm-coral/model",
            &h,
            json!({ "provider_id": pid, "model": bad }),
        )
        .await;
        assert_eq!(st_a, StatusCode::BAD_REQUEST, "arm {bad:?}: {va}");
        assert_eq!(va["error"]["message"].as_str().unwrap_or(""), msg_p);
    }

    // Gemini remains strictly path-safe on both create_provider and set_arm_model.
    let (st, gv) = send_json(
        &app,
        Method::POST,
        "/api/v1/providers",
        &h,
        json!({
            "name": "good-gem",
            "kind": "gemini",
            "base_url": "https://generativelanguage.googleapis.com",
            "model": "gemini-2.5-flash"
        }),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{gv}");
    let gpid = gv["provider"]["id"].as_str().unwrap().to_string();

    for bad in ["gemini-2.5:latest", "models/gemini-2.5"] {
        let (st, _) = send_json(
            &app,
            Method::POST,
            "/api/v1/providers",
            &h,
            json!({
                "name": "bad-gem",
                "kind": "gemini",
                "base_url": "https://generativelanguage.googleapis.com",
                "model": bad
            }),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "gemini provider {bad}");

        let (st, _) = send_json(
            &app,
            Method::POST,
            "/api/v1/arms/arm-coral/model",
            &h,
            json!({ "provider_id": gpid, "model": bad }),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "gemini arm {bad}");
    }
}

#[tokio::test]
async fn memory_searches_wait_for_a_slot_and_tasks_wait_longer() {
    let (app, state) = test_app();
    let h = admin_headers(&app).await;
    let slots = state.search_semaphore.available_permits();
    assert!((2..=8).contains(&slots), "{slots}");
    let search = || {
        send_json(
            &app,
            Method::POST,
            "/api/v1/memory/search",
            &h,
            json!({ "query": "quorum" }),
        )
    };
    let task = {
        let (app, h) = (app.clone(), h.clone());
        move || async move {
            send_json(
                &app,
                Method::POST,
                "/api/v1/tasks/route",
                &h,
                json!({ "prompt": "summarize the quorum rules" }),
            )
            .await
        }
    };

    // Every slot is taken: REST and MCP give up after the wait, a task keeps waiting.
    let all = state
        .search_semaphore
        .clone()
        .acquire_many_owned(slots as u32)
        .await
        .unwrap();
    let running = tokio::spawn(task());
    let ((st, v), (mst, mv)) = tokio::join!(
        search(),
        send_json(
            &app,
            Method::POST,
            "/mcp",
            &h,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "octopai_memory_search", "arguments": { "query": "quorum" } }
            }),
        )
    );
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{v}");
    assert_eq!(v["error"]["code"], "rate_limited", "{v}");
    assert_eq!(mst, StatusCode::OK, "{mv}");
    assert_eq!(mv["result"]["isError"], true, "{mv}");
    let text = mv["result"]["content"][0]["text"].as_str().unwrap_or("");
    assert!(text.contains("Too many memory searches"), "{text}");
    assert!(!running.is_finished(), "a task must wait for a slot");

    // A search that is still waiting when a slot frees up runs normally.
    let (_, (st, v)) = tokio::join!(
        async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            drop(all);
        },
        search()
    );
    assert_eq!(st, StatusCode::OK, "{v}");
    let (st, v) = tokio::time::timeout(Duration::from_secs(30), running)
        .await
        .expect("the task finishes once slots are free")
        .unwrap();
    assert_eq!(st, StatusCode::CREATED, "{v}");
    assert_eq!(v["task"]["status"], "completed", "{v}");
    assert_eq!(state.search_semaphore.available_permits(), slots);
}

/// Copy a database and one of its side files while a connection has them open, which leaves the
/// copy in the state a crash would.
fn copy_as_after_crash(from: &Path, to: &Path, side: &str) {
    let with = |p: &Path| PathBuf::from(format!("{}{side}", p.display()));
    std::fs::copy(from, to).unwrap();
    std::fs::copy(with(from), with(to)).unwrap();
}

#[test]
fn a_database_with_a_leftover_rollback_journal_is_recovered() {
    let dir = TempDir::new("hot-journal");
    let (live, crashed) = (dir.0.join("live.db"), dir.0.join("crashed.db"));
    let sb = SecretBox::generate();
    drop(db::open_and_init(&live, &sb).unwrap());
    {
        let conn = Connection::open(&live).unwrap();
        // A tiny page cache makes SQLite write the open transaction to the file early.
        conn.execute_batch(
            "PRAGMA journal_mode = DELETE;
             CREATE TABLE filler (v TEXT NOT NULL);
             PRAGMA cache_size = 2;
             BEGIN;
             UPDATE arms SET name = 'half-written';
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000)
             INSERT INTO filler SELECT hex(randomblob(200)) FROM n;",
        )
        .unwrap();
        copy_as_after_crash(&live, &crashed, "-journal");
        conn.execute_batch("ROLLBACK").unwrap();
    }
    // The read-only check cannot read this file, which used to stop every start.
    let ro =
        Connection::open_with_flags(&crashed, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let err = ro
        .query_row("SELECT COUNT(*) FROM node_meta", [], |r| r.get::<_, i64>(0))
        .unwrap_err();
    assert_eq!(
        err.sqlite_error().map(|e| e.extended_code.get()),
        Some(rusqlite::ffi::SQLITE_READONLY_ROLLBACK),
        "{err}"
    );
    drop(ro);

    let (conn, _) = db::open_and_init(&crashed, &sb).expect("the node recovers the file");
    let left: i64 = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM filler)
                  + (SELECT COUNT(*) FROM arms WHERE name = 'half-written')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0, "the unfinished transaction must be rolled back");
}

#[test]
fn a_refused_legacy_database_in_wal_mode_keeps_its_data_and_wal() {
    let dir = TempDir::new("legacy-real-wal");
    let (live, legacy) = (dir.0.join("live.db"), dir.0.join("legacy.db"));
    let conn = Connection::open(&live).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA wal_autocheckpoint = 0;
         CREATE TABLE node_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE mesh_events (id TEXT PRIMARY KEY, event_type TEXT NOT NULL);
         CREATE TABLE bft_blocks (height INTEGER PRIMARY KEY, block_hash TEXT NOT NULL);
         INSERT INTO bft_blocks (height, block_hash) VALUES (1, 'abc');",
    )
    .unwrap();
    copy_as_after_crash(&live, &legacy, "-wal");
    drop(conn);
    let wal = dir.0.join("legacy.db-wal");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&legacy, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    let before = (
        std::fs::read(&legacy).unwrap(),
        std::fs::read(&wal).unwrap(),
    );
    assert!(!before.1.is_empty(), "the block must still be in the WAL");

    let err = match db::open_and_init(&legacy, &SecretBox::generate()) {
        Ok(_) => panic!("expected legacy 1.0 database refusal"),
        Err(e) => e.to_string(),
    };
    assert!(err.contains("OctopAI 1.0.x"), "{err}");
    // The read-only check may create a `-shm` file, so only the data files are compared.
    assert!(
        std::fs::read(&legacy).unwrap() == before.0,
        "main file changed"
    );
    assert!(std::fs::read(&wal).unwrap() == before.1, "WAL changed");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&legacy).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o644, "refused legacy database mode must not change");
    }
}

#[cfg(unix)]
#[test]
fn the_database_file_is_private_before_startup_writes_to_it() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("mode");
    let path = dir.0.join("octopai.db");
    drop(db::open_and_init(&path, &SecretBox::generate()).unwrap());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    // Another master key makes startup fail at the identity keys, before it finishes.
    assert!(db::open_and_init(&path, &SecretBox::generate()).is_err());
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}
