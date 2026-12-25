//! Mesh pub/sub, SSE stream, MCP 2026-07-28, A2A 1.0, peer federation,
//! encrypted provider registry, 16 kHz PCM WebSocket voice loop, and hardened static serving.

use crate::db;
use crate::error::{ApiError, ApiResult};
use crate::pipeline::execute_observed_task;
use crate::routes_fabric::{
    exec_wasm_inner, execute_routed_task, insert_memory_inner, search_workspace_memories,
    CreateMemoryReq, RouteTaskReq, WasmExecReq,
};
use crate::state::{
    authenticate, can_see_mesh_event, check_model_name, require_default_workspace,
    stream_credential, AppState, AuthUser, Role, SharedState, StreamCredential, StreamPermit,
    MAX_MEMORY_QUERY_BYTES, MEMORY_SEARCH_WAIT,
};
use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Json;
use chrono::Utc;
use futures_util::stream::Stream;
use octopai_codec::{context_delta, encode_toon_report, QuantMode};
use octopai_crypto::blake3_hex;
use octopai_fabric::{
    analyze_pcm16_frame, build_agent_card, infer_capability, key_expr_matches, mcp_builtin_catalog,
    resolve_and_pin_client, score_arms, validate_key_expr, validate_upstream_url, RoutingStrategy,
    MCP_PROTOCOL_VERSION, OCTOPAI_VERSION,
};
use octopai_ledger::verify_ledger;
use octopai_memory::MemoryTier;
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::path::{Component, Path as FsPath, PathBuf};
use std::time::{Duration, Instant};
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Zenoh-style Key-Expression Mesh & SSE
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct MeshQuery {
    pub limit: Option<usize>,
    pub key_expr: Option<String>,
}

pub async fn mesh_events(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(q): Query<MeshQuery>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            let pattern = q
                .key_expr
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("**");
            validate_key_expr(pattern, true).map_err(|e| ApiError::bad_request(e.to_string()))?;
            let lim = q.limit.unwrap_or(50).clamp(1, 200);
            let is_default_ws = i64::from(user.workspace_id == db::DEFAULT_WORKSPACE);
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let mut stmt = conn
                .prepare(
                    "SELECT seq, id, workspace_id, key_expr, event_type, payload_json, created_at
                     FROM mesh_events
                     WHERE workspace_id = ?1
                        OR (workspace_id = '' AND (?2 = 1 OR event_type = 'bft'))
                     ORDER BY seq DESC LIMIT 500",
                )
                .map_err(|e| ApiError::internal("mesh_q", e))?;
            let mut topic_counts: BTreeMap<String, usize> = BTreeMap::new();
            let mut events = Vec::new();
            let rows = stmt
                .query_map(params![user.workspace_id, is_default_ws], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                    ))
                })
                .map_err(|e| ApiError::internal("mesh_m", e))?;
            for row in rows.flatten() {
                let (seq, id, ws_id, ke, et, pj, ts) = row;
                if !key_expr_matches(pattern, &ke) {
                    continue;
                }
                *topic_counts.entry(ke.clone()).or_insert(0) += 1;
                if events.len() < lim {
                    events.push(json!({
                        "seq": seq,
                        "id": id,
                        "workspace_id": ws_id,
                        "key_expr": ke,
                        "event_type": et,
                        "payload": serde_json::from_str::<Value>(&pj).unwrap_or(Value::Null),
                        "created_at": ts,
                    }));
                }
            }
            let topics: Vec<Value> = topic_counts
                .into_iter()
                .map(|(k, c)| json!({ "key_expr": k, "count": c }))
                .collect();
            Ok(Json(json!({ "events": events, "topics": topics })))
        })
        .await
}

#[derive(Deserialize)]
pub struct MeshPublishReq {
    pub key_expr: String,
    pub payload: Value,
}

pub async fn mesh_publish(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<MeshPublishReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Operator, true)?;
            let ke = req.key_expr.trim();
            validate_key_expr(ke, false).map_err(|e| ApiError::bad_request(e.to_string()))?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let ev = state
                .emit_workspace_event(&conn, &user.workspace_id, ke, "mesh", req.payload)
                .ok_or_else(|| ApiError::internal("mesh_pub", "failed to persist event"))?;
            db::record_audit(
                &conn,
                &user.username,
                user.role.as_str(),
                &user.workspace_id,
                "mesh.publish",
                ke,
                "ok",
                &ev.id,
            );
            Ok((StatusCode::CREATED, Json(json!({ "event": ev }))))
        })
        .await
}

/// Direct links to other nodes. They belong to the node as a whole, so only the default workspace
/// may see them.
pub async fn links_status(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            if user.workspace_id != db::DEFAULT_WORKSPACE {
                return Err(ApiError::forbidden(
                    "Only members of the node's default workspace can see its links.",
                ));
            }
            Ok(Json(match state.links.get() {
                Some(links) => links.status(&state.config.links),
                None => json!({ "enabled": false }),
            }))
        })
        .await
}

pub async fn sse_events(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    let (user, cred) = state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            let cred = stream_credential(state, &headers)
                .ok_or_else(|| ApiError::unauthorized("Please sign in to continue."))?;
            Ok((user, cred))
        })
        .await?;
    let permit = state.open_stream(&user.id)?;
    let user_ws = user.workspace_id;
    let rx = state.events_tx.subscribe();
    let events = BroadcastStream::new(rx).filter_map(move |item| match item {
        Ok(ev) => {
            if !can_see_mesh_event(&user_ws, &ev.workspace_id, &ev.event_type) {
                return None;
            }
            let data = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".into());
            Some(Ok(Event::default()
                .event(ev.event_type)
                .id(ev.id)
                .data(data)))
        }
        Err(_) => None,
    });
    // A watchdog task owns the stream's slot. It gives the slot back as soon as the node shuts
    // down, the session or API key stops being valid, or the client goes away, whether or not the
    // client is still reading. Dropping `end_tx` then ends the stream the next time it is polled.
    let (mut end_tx, end_rx) = tokio::sync::oneshot::channel::<()>();
    let st = state.clone();
    tokio::spawn(async move {
        tokio::select! {
            () = st.stream_should_end(&cred) => {}
            () = end_tx.closed() => {}
        }
        drop(permit);
        drop(end_tx);
    });
    let stream = futures_util::StreamExt::take_until(events, async move {
        let _ = end_rx.await;
    });
    Ok(Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .event(Event::default().event("heartbeat").data("{\"ok\":true}")),
    ))
}

// ---------------------------------------------------------------------------
// MCP 2026-07-28 (Stateless JSON-RPC 2.0 over Streamable HTTP)
// ---------------------------------------------------------------------------

pub async fn mcp_catalog(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            let mut cat = mcp_builtin_catalog();
            // Externally registered MCP servers are operator configuration; other workspaces see none.
            let servers: Vec<Value> = if user.workspace_id == db::DEFAULT_WORKSPACE {
                let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                let mut stmt = conn
                    .prepare("SELECT id, name, url, description, created_at FROM mcp_servers ORDER BY created_at DESC")
                    .map_err(|e| ApiError::internal("mcp_q", e))?;
                let rows = stmt
                    .query_map([], |r| {
                        Ok(json!({
                            "id": r.get::<_, String>(0)?,
                            "name": r.get::<_, String>(1)?,
                            "url": r.get::<_, String>(2)?,
                            "description": r.get::<_, String>(3)?,
                            "created_at": r.get::<_, String>(4)?,
                        }))
                    })
                    .map_err(|e| ApiError::internal("mcp_m", e))?
                    .filter_map(Result::ok)
                    .collect();
                rows
            } else {
                Vec::new()
            };
            cat["external_servers"] = json!(servers);
            Ok(Json(cat))
        })
        .await
}

#[derive(Deserialize)]
pub struct CreateMcpServerReq {
    pub name: String,
    pub url: String,
    pub description: Option<String>,
}

pub async fn create_mcp_server(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<CreateMcpServerReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    state
        .run_blocking(move |state| {
            let admin = authenticate(state, &headers, Role::Admin, true)?;
            require_default_workspace(&admin, "Registering external MCP servers")?;
            let name = req.name.trim();
            if name.is_empty() || name.len() > 80 {
                return Err(ApiError::bad_request("Name must be 1 to 80 characters."));
            }
            // Persisted-only registry entry in v1.1.1; any future outbound dialer MUST use
            // `octopai_fabric::resolve_and_pin_client` to prevent DNS rebinding SSRF.
            validate_upstream_url(&req.url, state.config.security.allow_private_upstreams)
                .map_err(|e| ApiError::bad_request(e.to_string()))?;
            let id = format!("mcp_{}", &Uuid::new_v4().simple().to_string()[..12]);
            let desc = req.description.unwrap_or_default();
            let now = Utc::now().to_rfc3339();
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            conn.execute(
                "INSERT INTO mcp_servers (id, name, url, description, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, name, req.url.trim(), desc.trim(), now],
            )
            .map_err(|e| ApiError::internal("mcp_ins", e))?;
            db::record_audit(
                &conn,
                &admin.username,
                "admin",
                &admin.workspace_id,
                "mcp.register",
                &id,
                "ok",
                name,
            );
            Ok((
                StatusCode::CREATED,
                Json(
                    json!({ "server": { "id": id, "name": name, "url": req.url.trim(), "description": desc.trim(), "created_at": now } }),
                ),
            ))
        })
        .await
}

#[derive(Deserialize)]
pub struct JsonRpcReq {
    #[allow(dead_code)]
    pub jsonrpc: Option<String>,
    pub id: Option<Value>,
    pub method: String,
    pub params: Option<Value>,
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_err(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } })
}

/// A JSON-RPC error for a failed API call. Bad input maps to `-32602` (invalid params); anything
/// else to `-32000` (server error). The HTTP status and error code the REST API would have
/// returned are kept in `error.data`.
fn rpc_err_from_api(id: Value, e: &ApiError) -> Value {
    let code = if e.status == StatusCode::BAD_REQUEST {
        -32602
    } else {
        -32000
    };
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": e.message,
            "data": { "http_status": e.status.as_u16(), "code": e.code },
        }
    })
}

/// The last MCP version that opens with an `initialize` handshake. Answered for older clients;
/// `2026-07-28` removed the handshake.
const MCP_HANDSHAKE_VERSION: &str = "2025-11-25";
const MCP_SUPPORTED_VERSIONS: [&str; 2] = [MCP_PROTOCOL_VERSION, MCP_HANDSHAKE_VERSION];

/// The first version named by the request, in the header or in `_meta`, that this node does not
/// speak. `initialize` is exempt: it negotiates the version in its own parameters.
fn unsupported_mcp_version(headers: &HeaderMap, method: &str, params: &Value) -> Option<String> {
    if method == "initialize" {
        return None;
    }
    let in_header = headers
        .get("mcp-protocol-version")
        .map(|v| v.to_str().unwrap_or("(unreadable)"));
    let in_meta = params["_meta"]["io.modelcontextprotocol/protocolVersion"].as_str();
    [in_header, in_meta]
        .into_iter()
        .flatten()
        .find(|v| !MCP_SUPPORTED_VERSIONS.contains(v))
        .map(|v| v.chars().take(64).collect())
}

/// Add the result fields `2026-07-28` requires. Older clients ignore them.
fn complete_mcp_result(method: &str, body: &mut Value) {
    let Some(result) = body.get_mut("result").and_then(Value::as_object_mut) else {
        return;
    };
    result.insert("resultType".into(), json!("complete"));
    // The catalogue is compiled in, so it is the same for everyone until the node is upgraded.
    // Resources show live and partly private data.
    let cache = match method {
        "server/discover" | "tools/list" | "resources/list" | "prompts/list" => {
            Some((3_600_000, "public"))
        }
        "resources/read" => Some((0, "private")),
        _ => None,
    };
    if let Some((ttl_ms, scope)) = cache {
        result.insert("ttlMs".into(), json!(ttl_ms));
        result.insert("cacheScope".into(), json!(scope));
    }
}

pub async fn mcp_endpoint(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<JsonRpcReq>,
) -> ApiResult<Response> {
    let auth_headers = headers.clone();
    let user = state
        .run_blocking(move |state| authenticate(state, &auth_headers, Role::Agent, true))
        .await?;
    let params = req.params.unwrap_or_else(|| json!({}));
    if req.id.is_none() && req.method.starts_with("notifications/") {
        return Ok(StatusCode::ACCEPTED.into_response());
    }
    let id = req.id.unwrap_or(Value::Null);
    if let Some(requested) = unsupported_mcp_version(&headers, &req.method, &params) {
        let mut body = rpc_err(id, -32022, "Unsupported protocol version");
        body["error"]["data"] =
            json!({ "supported": MCP_SUPPORTED_VERSIONS, "requested": requested });
        return Ok((StatusCode::BAD_REQUEST, Json(body)).into_response());
    }
    let thread_id = headers
        .get("mcp-thread-id")
        .and_then(|v| v.to_str().ok())
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 128
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        })
        .map(str::to_string)
        .unwrap_or_else(|| format!("thr_{}", &Uuid::new_v4().simple().to_string()[..16]));

    let cat = mcp_builtin_catalog();
    let mut body = match req.method.as_str() {
        "server/discover" => rpc_ok(
            id,
            json!({
                "supportedVersions": MCP_SUPPORTED_VERSIONS,
                "capabilities": { "tools": {}, "resources": {}, "prompts": {} },
                "_meta": {
                    "io.modelcontextprotocol/serverInfo": { "name": "octopai", "version": OCTOPAI_VERSION }
                }
            }),
        ),
        "initialize" => rpc_ok(
            id,
            json!({
                "protocolVersion": MCP_HANDSHAKE_VERSION,
                "serverInfo": { "name": "octopai", "version": OCTOPAI_VERSION },
                "capabilities": { "tools": {}, "resources": {}, "prompts": {} }
            }),
        ),
        "ping" => rpc_ok(id, json!({})),
        "tools/list" => rpc_ok(id, json!({ "tools": cat["tools"] })),
        "resources/list" => rpc_ok(id, json!({ "resources": cat["resources"] })),
        "prompts/list" => rpc_ok(id, json!({ "prompts": cat["prompts"] })),
        "prompts/get" => {
            let name = params["name"].as_str().unwrap_or("");
            match name {
                "bft_decision_brief" => {
                    let topic = params["arguments"]["topic"].as_str().unwrap_or("proposal");
                    rpc_ok(
                        id,
                        json!({
                            "description": "BFT decision brief",
                            "messages": [{ "role": "user", "content": { "type": "text", "text": format!("State the claim, evidence digest, and rollback condition for '{topic}' so 6 of 8 arms can verify and precommit.") } }]
                        }),
                    )
                }
                "cost_aware_route" => {
                    let goal = params["arguments"]["goal"].as_str().unwrap_or("task");
                    rpc_ok(
                        id,
                        json!({
                            "description": "Cost-aware route prompt",
                            "messages": [{ "role": "user", "content": { "type": "text", "text": format!("Route '{goal}' with explicit strategy, max_budget_ukex, and privacy tier.") } }]
                        }),
                    )
                }
                _ => rpc_err(id, -32602, "Unknown prompt name"),
            }
        }
        "resources/read" => {
            let uri = params["uri"].as_str().unwrap_or("");
            let content = match uri {
                "octopai://fabric/status" => {
                    let st = state.clone();
                    Some(
                        tokio::task::spawn_blocking(move || st.build_status_json())
                            .await
                            .map_err(|e| ApiError::internal("mcp_status_join", e))??,
                    )
                }
                "octopai://fabric/arms" => {
                    let arms = state
                        .run_blocking(|state| {
                            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                            Ok(db::list_arms(&conn).unwrap_or_default())
                        })
                        .await?;
                    Some(json!(arms))
                }
                "octopai://ledger/invariant" => Some(json!(state.verify_ledger_offloaded().await?)),
                _ => None,
            };
            match content {
                Some(v) => rpc_ok(
                    id,
                    json!({
                        "contents": [{ "uri": uri, "mimeType": "application/json", "text": v.to_string() }]
                    }),
                ),
                None => rpc_err(id, -32602, "Resource not found"),
            }
        }
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or("");
            let args = &params["arguments"];
            let tool_res: Result<Value, String> = match name {
                "octopai_route_task" => {
                    match serde_json::from_value::<RouteTaskReq>(args.clone()) {
                        Ok(r) => execute_routed_task(&state, &user, r)
                            .await
                            .map_err(|e| e.message),
                        Err(e) => Err(e.to_string()),
                    }
                }
                "octopai_memory_search" => {
                    let q = args["query"].as_str().unwrap_or("").trim();
                    if q.is_empty() {
                        Err("query is required".into())
                    } else if q.len() > MAX_MEMORY_QUERY_BYTES {
                        Err(format!(
                            "query must be at most {MAX_MEMORY_QUERY_BYTES} bytes"
                        ))
                    } else {
                        let k = args["top_k"].as_u64().unwrap_or(5) as usize;
                        search_workspace_memories(
                            &state,
                            &user.workspace_id,
                            None,
                            q,
                            k,
                            true,
                            Some(MEMORY_SEARCH_WAIT),
                        )
                        .await
                        .map(|resp| json!(resp))
                        .map_err(|e| match e.code {
                            // The cause is already in the node's log.
                            "internal_error" => "memory search failed".to_string(),
                            _ => e.message,
                        })
                    }
                }
                "octopai_memory_store" => {
                    let title = args["title"].as_str().unwrap_or("").to_string();
                    let content = args["content"].as_str().unwrap_or("").to_string();
                    let tier = args["tier"].as_str().and_then(MemoryTier::parse);
                    let tags = args["tags"].as_array().map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    });
                    let ws = user.workspace_id.clone();
                    state
                        .run_blocking(move |state| {
                            insert_memory_inner(
                                state,
                                &ws,
                                CreateMemoryReq {
                                    title,
                                    content,
                                    tier,
                                    tags,
                                    salience: None,
                                },
                            )
                        })
                        .await
                        .map(|(item, ev)| json!({ "item": item, "evicted_to_semantic": ev }))
                        .map_err(|e| e.message)
                }
                "octopai_toon_encode" => Ok(json!(encode_toon_report(&args["data"]))),
                "octopai_graphlink_delta" => {
                    let prev = args["previous_text"].as_str().unwrap_or("");
                    let curr = args["current_text"].as_str().unwrap_or("");
                    if prev.len() > MAX_DELTA_TEXT_BYTES || curr.len() > MAX_DELTA_TEXT_BYTES {
                        Err("Text exceeds 100 KB limit.".to_string())
                    } else {
                        let mode = match args["mode"].as_str() {
                            Some("f32") => QuantMode::F32,
                            Some("bit1") => QuantMode::Bit1,
                            _ => QuantMode::I8,
                        };
                        context_delta(prev, curr, 0.02, mode)
                            .map(|r| json!(r))
                            .map_err(|e| e.to_string())
                    }
                }
                "octopai_bft_verify" => state
                    .verify_bft_offloaded()
                    .await
                    .map(|rep| json!(rep))
                    .map_err(|e| e.message),
                "octopai_ledger_balance" => {
                    let wallet = user.wallet_id.clone();
                    state
                        .with_ledger_snapshot(move |st, accounts, entries| {
                            let inv = verify_ledger(
                                accounts,
                                entries,
                                &st.identity.ed25519.public_key_hex(),
                            );
                            let mine = accounts.iter().find(|x| x.id == wallet).cloned();
                            json!({ "wallet": mine, "invariant": inv })
                        })
                        .await
                        .map_err(|e| e.message)
                }
                "octopai_wasm_exec" => {
                    if user.role < Role::Operator {
                        Err("operator role required for Wasm execution".into())
                    } else {
                        match serde_json::from_value::<WasmExecReq>(args.clone()) {
                            Ok(r) => exec_wasm_inner(&state, &user.workspace_id, r)
                                .await
                                .map(|v| json!(v))
                                .map_err(|e| e.message),
                            Err(e) => Err(e.to_string()),
                        }
                    }
                }
                _ => Err(format!("Unknown tool '{name}'")),
            };
            match tool_res {
                Ok(v) => rpc_ok(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default() }],
                        "structuredContent": v,
                        "isError": false
                    }),
                ),
                Err(msg) => rpc_ok(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": msg }],
                        "isError": true
                    }),
                ),
            }
        }
        _ => rpc_err(id, -32601, format!("Method '{}' not found", req.method)),
    };
    complete_mcp_result(&req.method, &mut body);

    let mut resp = Json(body).into_response();
    resp.headers_mut().insert(
        "mcp-protocol-version",
        HeaderValue::from_static(MCP_PROTOCOL_VERSION),
    );
    if let Ok(hv) = HeaderValue::from_str(&thread_id) {
        resp.headers_mut().insert("mcp-thread-id", hv);
    }
    Ok(resp)
}

// ---------------------------------------------------------------------------
// A2A 1.0 (Opaque-Peer Agent-to-Agent JSON-RPC 2.0)
// ---------------------------------------------------------------------------

/// Longest accepted A2A `messageId`, in bytes.
const MAX_A2A_MESSAGE_ID_BYTES: usize = 256;

enum A2aOpen {
    /// A new task was recorded as `working` and still has to be run.
    New(String),
    /// This message was received before; here is its task as it stands now.
    Known(Value),
    /// The message ID was used before with other text.
    DifferentMessage,
}

/// Record an A2A task before its work starts. A message ID the same user already sent returns the
/// first task instead, so a client that retries after a lost reply does not pay twice.
fn open_a2a_task(
    state: &AppState,
    user: &AuthUser,
    message_id: Option<&str>,
    text: &str,
) -> ApiResult<A2aOpen> {
    // User IDs contain no colon, so two users cannot produce the same key.
    let key = message_id.map(|m| format!("{}:{m}", user.id));
    let hash = blake3_hex(text.as_bytes());
    let a2a_id = format!("a2a_{}", Uuid::new_v4().simple());
    let now = Utc::now().to_rfc3339();
    let task = json!({
        "id": a2a_id,
        "kind": "task",
        "status": { "state": "working", "timestamp": now },
    });
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = key.as_deref() {
        let known: Option<(String, String)> = conn
            .query_row(
                "SELECT message_hash, task_json FROM a2a_tasks WHERE workspace_id = ?1 AND message_key = ?2",
                params![user.workspace_id, k],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| ApiError::internal("a2a_known", e))?;
        if let Some((known_hash, task)) = known {
            if known_hash != hash {
                return Ok(A2aOpen::DifferentMessage);
            }
            return serde_json::from_str(&task)
                .map(A2aOpen::Known)
                .map_err(|e| ApiError::internal("a2a_known_json", e));
        }
    }
    conn.execute(
        "INSERT INTO a2a_tasks (id, workspace_id, status, task_json, created_at, message_key, message_hash)
         VALUES (?1, ?2, 'working', ?3, ?4, ?5, ?6)",
        params![a2a_id, user.workspace_id, task.to_string(), now, key, hash],
    )
    .map_err(|e| ApiError::internal("a2a_ins", e))?;
    Ok(A2aOpen::New(a2a_id))
}

/// Run the routed task behind an A2A task and store the outcome. After an error the A2A task is
/// removed: nothing was charged, so the client may send the same message again.
async fn run_a2a_task(
    state: &SharedState,
    user: &AuthUser,
    a2a_id: &str,
    text: String,
) -> ApiResult<Value> {
    let req = RouteTaskReq {
        prompt: text,
        strategy: Some(RoutingStrategy::Balanced),
        require_bft: Some(true),
        compress_payload: Some(true),
        ..RouteTaskReq::default()
    };
    let (tx, reserved) = tokio::sync::oneshot::channel::<Value>();
    // Link the A2A task to the routed one as soon as that exists, so it can be cancelled.
    let link_id = a2a_id.to_string();
    let link = async {
        if let Ok(task) = reserved.await {
            let tid = task["id"].as_str().map(str::to_string);
            let _ = state
                .run_blocking(move |state| {
                    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                    if let Err(e) = conn.execute(
                        "UPDATE a2a_tasks SET task_id = ?1 WHERE id = ?2",
                        params![tid, link_id],
                    ) {
                        tracing::warn!(a2a_id = %link_id, error = %e, "could not link A2A task; it cannot be cancelled");
                    }
                    Ok(())
                })
                .await;
        }
    };
    let (routed, ()) = tokio::join!(execute_observed_task(state, user, req, Some(tx)), link);
    let aid = a2a_id.to_string();
    state
        .run_blocking(move |state| {
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let routed = match routed {
                Ok(v) => v,
                Err(e) if e.code == "task_cancelled" => {
                    let task = json!({
                        "id": aid,
                        "kind": "task",
                        "status": { "state": "canceled", "timestamp": Utc::now().to_rfc3339() },
                    });
                    conn.execute(
                        "UPDATE a2a_tasks SET status = 'canceled', task_json = ?1 WHERE id = ?2",
                        params![task.to_string(), aid],
                    )
                    .map_err(|e| ApiError::internal("a2a_cancel", e))?;
                    return Ok(task);
                }
                Err(e) => {
                    conn.execute("DELETE FROM a2a_tasks WHERE id = ?1", params![aid])
                        .map_err(|e| ApiError::internal("a2a_del", e))?;
                    return Err(e);
                }
            };
            let t = &routed["task"];
            let state_str = if t["status"] == "completed" {
                "completed"
            } else {
                "failed"
            };
            let a2a_task = json!({
                "id": aid,
                "kind": "task",
                "status": { "state": state_str, "timestamp": Utc::now().to_rfc3339() },
                "artifacts": [{
                    "artifactId": format!("art_{}", &Uuid::new_v4().simple().to_string()[..12]),
                    "name": "octopai-routed-result",
                    "parts": [
                        { "kind": "text", "text": t["output_text"] },
                        { "kind": "data", "data": {
                            "provenance_hash": t["provenance_hash"],
                            "ed25519_sig": t["ed25519_sig"],
                            "pq_sig_fingerprint": t["pq_sig_fingerprint"],
                            "bft_height": t["bft_height"],
                            "latency_ms": t["latency_ms"],
                            "review_status": t["review"]["status"],
                            "task_status": t["status"],
                        }}
                    ]
                }]
            });
            conn.execute(
                "UPDATE a2a_tasks SET status = ?1, task_json = ?2 WHERE id = ?3",
                params![state_str, a2a_task.to_string(), aid],
            )
            .map_err(|e| ApiError::internal("a2a_upd", e))?;
            Ok(a2a_task)
        })
        .await
}

pub async fn a2a_endpoint(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<JsonRpcReq>,
) -> ApiResult<Json<Value>> {
    let user = state
        .run_blocking(move |state| authenticate(state, &headers, Role::Agent, true))
        .await?;
    let id = req.id.unwrap_or(Value::Null);
    let params = req.params.unwrap_or_else(|| json!({}));
    match req.method.as_str() {
        "agent/authenticatedExtendedCard" => {
            let mut card = build_agent_card(
                &state.config.node.id,
                &state.identity.ed25519.did_key(),
                &state.config.node.fabric_name,
                &state.config.effective_public_url(),
                &state.identity.pq_public_key_fingerprint(),
            );
            card["authenticatedWorkspace"] = json!(user.workspace_id);
            Ok(Json(rpc_ok(id, card)))
        }
        "message/send" => {
            let text = params["message"]["parts"]
                .as_array()
                .and_then(|arr| arr.iter().find_map(|p| p["text"].as_str()))
                .or_else(|| params["message"]["text"].as_str())
                .or_else(|| params["text"].as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if text.is_empty() {
                return Ok(Json(rpc_err(
                    id,
                    -32602,
                    "message.parts[].text is required",
                )));
            }
            let message_id = params["message"]["messageId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if message_id
                .as_deref()
                .is_some_and(|m| m.len() > MAX_A2A_MESSAGE_ID_BYTES)
            {
                return Ok(Json(rpc_err(
                    id,
                    -32602,
                    format!("message.messageId must be at most {MAX_A2A_MESSAGE_ID_BYTES} bytes"),
                )));
            }
            let open_user = user.clone();
            let open_text = text.clone();
            let opened = state
                .run_blocking(move |state| {
                    open_a2a_task(state, &open_user, message_id.as_deref(), &open_text)
                })
                .await?;
            let a2a_id = match opened {
                A2aOpen::New(a2a_id) => a2a_id,
                A2aOpen::Known(task) => return Ok(Json(rpc_ok(id, task))),
                A2aOpen::DifferentMessage => {
                    return Ok(Json(rpc_err(
                        id,
                        -32602,
                        "message.messageId was already used for a different message",
                    )))
                }
            };
            // Runs on its own task, so the result is recorded even if the caller goes away.
            let (st, u) = (state.clone(), user.clone());
            let done = tokio::spawn(async move { run_a2a_task(&st, &u, &a2a_id, text).await })
                .await
                .map_err(|e| ApiError::internal("a2a_join", e))?;
            match done {
                Ok(task) => Ok(Json(rpc_ok(id, task))),
                // A failed task is reported in the protocol's own error shape, not as an HTTP error.
                Err(e) => Ok(Json(rpc_err_from_api(id, &e))),
            }
        }
        "tasks/get" => {
            let tid = params["id"].as_str().unwrap_or("").to_string();
            let ws = user.workspace_id.clone();
            let row = state
                .run_blocking(move |state| {
                    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                    conn.query_row(
                        "SELECT task_json FROM a2a_tasks WHERE id = ?1 AND workspace_id = ?2",
                        params![tid, ws],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()
                    .map_err(|e| ApiError::internal("a2a_get", e))
                })
                .await?;
            match row.and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
                Some(v) => Ok(Json(rpc_ok(id, v))),
                None => Ok(Json(rpc_err(id, -32001, "A2A task not found"))),
            }
        }
        "tasks/cancel" => {
            let tid = params["id"].as_str().unwrap_or("").to_string();
            let ws = user.workspace_id.clone();
            let load_a2a = |state: SharedState, tid: String, ws: String| async move {
                state
                    .run_blocking(move |state| {
                        let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                        let row: Option<(String, Option<String>)> = conn
                            .query_row(
                                "SELECT task_json, task_id FROM a2a_tasks WHERE id = ?1 AND workspace_id = ?2",
                                params![tid, ws],
                                |r| Ok((r.get(0)?, r.get(1)?)),
                            )
                            .optional()
                            .map_err(|e| ApiError::internal("a2a_c", e))?;
                        Ok(row.map(|(task, routed)| {
                            (
                                serde_json::from_str::<Value>(&task).unwrap_or_else(|_| json!({})),
                                routed,
                            )
                        }))
                    })
                    .await
            };
            let Some((task, routed_id)) = load_a2a(state.clone(), tid.clone(), ws.clone()).await?
            else {
                return Ok(Json(rpc_err(id, -32001, "A2A task not found")));
            };
            if task["status"]["state"] != "working" {
                return Ok(Json(rpc_err(
                    id,
                    -32002,
                    "Terminal task cannot be canceled",
                )));
            }
            let Some(routed_id) = routed_id else {
                return Ok(Json(rpc_err(
                    id,
                    -32002,
                    "Task is still starting and cannot be canceled yet; try again",
                )));
            };
            if let Err(e) = crate::pipeline::cancel_task(&state, &user, &routed_id).await {
                // It ended in the meantime: fall through and report its state.
                if e.code != "conflict" {
                    return Ok(Json(rpc_err_from_api(id, &e)));
                }
            }
            // The A2A record is written just after the routed task has settled.
            for _ in 0..40 {
                match load_a2a(state.clone(), tid.clone(), ws.clone()).await? {
                    Some((t, _)) if t["status"]["state"] == "canceled" => {
                        return Ok(Json(rpc_ok(id, t)))
                    }
                    Some((t, _)) if t["status"]["state"] == "working" => {
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    }
                    _ => break,
                }
            }
            Ok(Json(rpc_err(
                id,
                -32002,
                "Task ended before it could be canceled; read its state with tasks/get",
            )))
        }
        _ => Ok(Json(rpc_err(
            id,
            -32601,
            format!("Method '{}' not found", req.method),
        ))),
    }
}

// ---------------------------------------------------------------------------
// Federated Peers
// ---------------------------------------------------------------------------

pub async fn list_peers(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            if user.workspace_id != db::DEFAULT_WORKSPACE {
                return Err(ApiError::forbidden(
                    "Peer management is restricted to the default workspace.",
                ));
            }
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let mut stmt = conn
                .prepare("SELECT id, name, url, status, last_node_id, last_did, last_bft_height, last_latency_ms, last_probed_at, created_at FROM peers ORDER BY created_at DESC")
                .map_err(|e| ApiError::internal("peer_q", e))?;
            let peers: Vec<Value> = stmt
                .query_map([], |r| {
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "name": r.get::<_, String>(1)?,
                        "url": r.get::<_, String>(2)?,
                        "status": r.get::<_, String>(3)?,
                        "last_node_id": r.get::<_, Option<String>>(4)?,
                        "last_did": r.get::<_, Option<String>>(5)?,
                        "last_bft_height": r.get::<_, Option<i64>>(6)?,
                        "last_latency_ms": r.get::<_, Option<f64>>(7)?,
                        "last_probed_at": r.get::<_, Option<String>>(8)?,
                        "created_at": r.get::<_, String>(9)?,
                    }))
                })
                .map_err(|e| ApiError::internal("peer_m", e))?
                .filter_map(Result::ok)
                .collect();
            Ok(Json(json!({ "peers": peers })))
        })
        .await
}

#[derive(Deserialize)]
pub struct CreatePeerReq {
    pub name: String,
    pub url: String,
}

pub async fn create_peer(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<CreatePeerReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    state
        .run_blocking(move |state| {
            let admin = authenticate(state, &headers, Role::Admin, true)?;
            require_default_workspace(&admin, "Registering federated peers")?;
            let url = validate_upstream_url(&req.url, state.config.security.allow_private_upstreams)
                .map_err(|e| ApiError::bad_request(e.to_string()))?;
            let clean = url.as_str().trim_end_matches('/').to_string();
            let name = req.name.trim();
            if name.is_empty() || name.len() > 80 {
                return Err(ApiError::bad_request(
                    "Peer name must be 1 to 80 characters.",
                ));
            }
            let id = format!("peer_{}", &Uuid::new_v4().simple().to_string()[..10]);
            let now = Utc::now().to_rfc3339();
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            conn.execute(
                "INSERT INTO peers (id, name, url, status, created_at) VALUES (?1, ?2, ?3, 'unknown', ?4)",
                params![id, name, clean, now],
            )
            .map_err(|_| ApiError::conflict("Peer URL is already registered."))?;
            db::record_audit(
                &conn,
                &admin.username,
                "admin",
                &admin.workspace_id,
                "peer.add",
                &id,
                "ok",
                name,
            );
            Ok((
                StatusCode::CREATED,
                Json(
                    json!({ "peer": { "id": id, "name": name, "url": clean, "status": "unknown", "created_at": now } }),
                ),
            ))
        })
        .await
}

pub async fn probe_peer(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let id_q = id.clone();
    let peer_url: String = state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Operator, true)?;
            if user.workspace_id != db::DEFAULT_WORKSPACE {
                return Err(ApiError::forbidden(
                    "Peer probing is restricted to the default workspace.",
                ));
            }
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            conn.query_row("SELECT url FROM peers WHERE id = ?1", params![id_q], |r| {
                r.get(0)
            })
            .optional()
            .map_err(|e| ApiError::internal("peer_g", e))?
            .ok_or_else(|| ApiError::not_found("Peer not found."))
        })
        .await?;
    let (checked, pinned_client) = resolve_and_pin_client(
        &peer_url,
        state.config.security.allow_private_upstreams,
        Duration::from_secs(5),
    )
    .await
    .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let base = checked.as_str().trim_end_matches('/');
    let start = Instant::now();
    let status_res = pinned_client
        .get(format!("{base}/api/v1/status"))
        .timeout(Duration::from_secs(5))
        .send()
        .await;
    let lat = ((start.elapsed().as_secs_f64() * 1000.0) * 100.0).round() / 100.0;
    let now = Utc::now().to_rfc3339();
    match status_res {
        Ok(resp) if resp.status().is_success() => {
            let body: Value = match octopai_fabric::read_response_bounded(resp, 256 * 1024).await {
                Ok(raw) => serde_json::from_slice(&raw).unwrap_or_else(|_| json!({})),
                Err(e) => {
                    let id_u = id.clone();
                    let now_u = now.clone();
                    let _ = state
                        .run_blocking(move |state| {
                            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                            if let Err(err) = conn.execute(
                                "UPDATE peers SET status = 'unreachable', last_latency_ms = ?1, last_probed_at = ?2 WHERE id = ?3",
                                params![lat, now_u, id_u],
                            ) {
                                tracing::warn!(error = %err, peer_id = %id_u, "failed to record unreachable peer probe status");
                            }
                            Ok(())
                        })
                        .await;
                    return Err(ApiError::upstream(format!(
                        "Peer status response rejected: {e}"
                    )));
                }
            };
            let nid = body["node_id"].as_str().map(str::to_string);
            let did = body["node_did"].as_str().map(str::to_string);
            let bh = body["bft_height"].as_i64();
            let id_u = id.clone();
            let _ = state
                .run_blocking(move |state| {
                    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                    if let Err(err) = conn.execute(
                        "UPDATE peers SET status = 'online', last_node_id = ?1, last_did = ?2, last_bft_height = ?3,
                                          last_latency_ms = ?4, last_probed_at = ?5 WHERE id = ?6",
                        params![nid, did, bh, lat, now, id_u],
                    ) {
                        tracing::warn!(error = %err, peer_id = %id_u, "failed to record online peer probe status");
                    }
                    Ok(())
                })
                .await;
            Ok(Json(
                json!({ "id": id, "status": "online", "latency_ms": lat, "remote": body }),
            ))
        }
        _ => {
            let id_u = id.clone();
            let _ = state
                .run_blocking(move |state| {
                    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
                    if let Err(err) = conn.execute(
                        "UPDATE peers SET status = 'unreachable', last_latency_ms = ?1, last_probed_at = ?2 WHERE id = ?3",
                        params![lat, now, id_u],
                    ) {
                        tracing::warn!(error = %err, peer_id = %id_u, "failed to record unreachable peer probe status");
                    }
                    Ok(())
                })
                .await;
            Ok(Json(
                json!({ "id": id, "status": "unreachable", "latency_ms": lat }),
            ))
        }
    }
}

// ---------------------------------------------------------------------------
// Providers (AES-256-GCM encrypted API keys at rest; never returned in GET)
// ---------------------------------------------------------------------------

pub async fn list_providers(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            if user.workspace_id != db::DEFAULT_WORKSPACE {
                return Ok(Json(json!({
                    "providers": [],
                    "scope": "default_workspace_only",
                    "note": "Model providers are managed by the node operator and are available only in the operator's workspace. Tasks in this workspace run on the built-in local kernel.",
                })));
            }
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let mut stmt = conn
                .prepare("SELECT id, name, kind, base_url, model, sealed_api_key IS NOT NULL, key_hint, created_at FROM providers ORDER BY created_at DESC")
                .map_err(|e| ApiError::internal("prov_q", e))?;
            let providers: Vec<Value> = stmt
                .query_map([], |r| {
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "name": r.get::<_, String>(1)?,
                        "kind": r.get::<_, String>(2)?,
                        "base_url": r.get::<_, String>(3)?,
                        "model": r.get::<_, String>(4)?,
                        "has_api_key": r.get::<_, i64>(5)? != 0,
                        "key_hint": r.get::<_, Option<String>>(6)?,
                        "created_at": r.get::<_, String>(7)?,
                    }))
                })
                .map_err(|e| ApiError::internal("prov_m", e))?
                .filter_map(Result::ok)
                .collect();
            Ok(Json(json!({ "providers": providers })))
        })
        .await
}

#[derive(Deserialize)]
pub struct CreateProviderReq {
    pub name: String,
    pub kind: String,
    pub base_url: String,
    pub model: Option<String>,
    pub api_key: Option<String>,
}

pub async fn create_provider(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<CreateProviderReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    state
        .run_blocking(move |state| {
            let admin = authenticate(state, &headers, Role::Admin, true)?;
            require_default_workspace(&admin, "Configuring model providers")?;
            if !matches!(
                req.kind.as_str(),
                "openai_compat" | "anthropic" | "gemini" | "qdrant" | "zenoh_rest"
            ) {
                return Err(ApiError::bad_request(
                    "kind must be openai_compat, anthropic, gemini, qdrant, or zenoh_rest.",
                ));
            }
            let name = req.name.trim();
            if name.is_empty() || name.len() > 80 {
                return Err(ApiError::bad_request(
                    "Provider name must be 1 to 80 characters.",
                ));
            }
            validate_upstream_url(&req.base_url, state.config.security.allow_private_upstreams)
                .map_err(|e| ApiError::bad_request(e.to_string()))?;
            let id = format!("prv_{}", &Uuid::new_v4().simple().to_string()[..12]);
            let (sealed, hint) = match req
                .api_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(k) => {
                    let s = state
                        .secret_box
                        .seal(k.as_bytes(), format!("provider:{id}").as_bytes())
                        .map_err(|e| ApiError::internal("prov_seal", e))?;
                    let hint = if k.chars().count() < 12 {
                        "(configured)".to_string()
                    } else {
                        let tail: String = k
                            .chars()
                            .rev()
                            .take(4)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect();
                        format!("••••{tail}")
                    };
                    (Some(s), Some(hint))
                }
                None => (None, None),
            };
            let model = req.model.unwrap_or_default().trim().to_string();
            if req.kind == "gemini"
                || (matches!(req.kind.as_str(), "openai_compat" | "anthropic") && !model.is_empty())
            {
                check_model_name(&req.kind, &model)?;
            }
            let now = Utc::now().to_rfc3339();
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            conn.execute(
                "INSERT INTO providers (id, name, kind, base_url, model, sealed_api_key, key_hint, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![id, name, req.kind, req.base_url.trim(), model, sealed, hint, now],
            )
            .map_err(|e| ApiError::internal("prov_ins", e))?;
            db::record_audit(
                &conn,
                &admin.username,
                "admin",
                &admin.workspace_id,
                "provider.create",
                &id,
                "ok",
                &req.kind,
            );
            Ok((
                StatusCode::CREATED,
                Json(json!({
                    "provider": {
                        "id": id, "name": name, "kind": req.kind, "base_url": req.base_url.trim(),
                        "model": model, "has_api_key": sealed.is_some(), "key_hint": hint, "created_at": now
                    }
                })),
            ))
        })
        .await
}

pub async fn delete_provider(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let admin = authenticate(state, &headers, Role::Admin, true)?;
            require_default_workspace(&admin, "Deleting model providers")?;
            let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
            let tx = conn
                .unchecked_transaction()
                .map_err(|e| ApiError::internal("prov_del_tx", e))?;
            tx.execute(
                "UPDATE arms SET default_provider_id = NULL, default_model = NULL WHERE default_provider_id = ?1",
                params![id],
            )
            .map_err(|e| ApiError::internal("prov_del_arms", e))?;
            let changed = tx
                .execute("DELETE FROM providers WHERE id = ?1", params![id])
                .map_err(|e| ApiError::internal("prov_del", e))?;
            if changed == 0 {
                return Err(ApiError::not_found("Provider not found."));
            }
            tx.commit()
                .map_err(|e| ApiError::internal("prov_del_commit", e))?;
            db::record_audit(
                &conn,
                &admin.username,
                "admin",
                &admin.workspace_id,
                "provider.delete",
                &id,
                "ok",
                "Removed",
            );
            Ok(Json(json!({ "ok": true, "id": id })))
        })
        .await
}

// ---------------------------------------------------------------------------
// Voice Loop (16 kHz 16-bit mono PCM WebSocket + HTTP 300ms budget probe)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct VoiceProbeReq {
    pub transcript: String,
    pub stt_ms: Option<f64>,
    pub tts_ms: Option<f64>,
}

fn measure_voice_turn(
    state: &AppState,
    transcript: &str,
    stt_ms: Option<f64>,
    tts_ms: Option<f64>,
) -> Value {
    let t0 = Instant::now();
    let cap = infer_capability(transcript);
    let (arm_id, arm_name) = {
        let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
        let arms = db::list_arms(&conn).unwrap_or_default();
        let scored = score_arms(&arms, &cap, RoutingStrategy::LowestLatency, None);
        scored
            .into_iter()
            .find(|c| c.eligible)
            .map(|c| (c.arm_id, c.arm_name))
            .unwrap_or_else(|| ("none".into(), "None".into()))
    };
    let reason_ms = ((t0.elapsed().as_secs_f64() * 1000.0) * 1000.0).round() / 1000.0;
    let stt_val = stt_ms.map(|v| v.clamp(0.0, 10_000.0));
    let tts_val = tts_ms.map(|v| v.clamp(0.0, 10_000.0));
    let total_ms = stt_val.unwrap_or(0.0) + reason_ms + tts_val.unwrap_or(0.0);
    let budget = &state.config.voice;
    json!({
        "type": "turn_result",
        "transcript": transcript,
        "inferred_capability": cap,
        "selected_arm_id": arm_id,
        "selected_arm_name": arm_name,
        "measured_reason_ms": reason_ms,
        "reported_stt_ms": stt_val,
        "reported_tts_ms": tts_val,
        "total_ms": (total_ms * 100.0).round() / 100.0,
        "within_reason_budget": reason_ms <= budget.reason_budget_ms as f64,
        "within_total_budget": total_ms <= budget.budget_ms as f64,
        "budget": {
            "total_ms": budget.budget_ms,
            "stt_ms": budget.stt_budget_ms,
            "reason_ms": budget.reason_budget_ms,
            "tts_ms": budget.tts_budget_ms,
        },
        "stt_adapter": "not_configured (accepts browser Web Speech or external 16kHz PCM)",
        "tts_adapter": "not_configured (pluggable Kyutai / Kokoro / Lightning TTS)",
    })
}

pub async fn voice_probe(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<VoiceProbeReq>,
) -> ApiResult<Json<Value>> {
    state
        .run_blocking(move |state| {
            let _user = authenticate(state, &headers, Role::Operator, true)?;
            let t = req.transcript.trim();
            if t.is_empty() || t.len() > 4000 {
                return Err(ApiError::bad_request(
                    "Transcript must be 1 to 4,000 characters.",
                ));
            }
            Ok(Json(measure_voice_turn(state, t, req.stt_ms, req.tts_ms)))
        })
        .await
}

pub async fn voice_ws(
    State(state): State<SharedState>,
    headers: HeaderMap,
    ws: Result<WebSocketUpgrade, axum::extract::ws::rejection::WebSocketUpgradeRejection>,
) -> ApiResult<Response> {
    let (user, cred) = state
        .run_blocking(move |state| {
            let user = authenticate(state, &headers, Role::Viewer, false)?;
            // Enforce Origin allow-list (fail closed on missing Origin) on cookie-authenticated
            // WebSocket upgrades to prevent CSWSH.
            if !user.via_bearer {
                let orig = headers
                    .get(header::ORIGIN)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| {
                        ApiError::forbidden(
                            "Origin header is required for cookie-authenticated WebSocket upgrades.",
                        )
                    })?;
                let allowed = state
                    .config
                    .security
                    .allowed_origins
                    .iter()
                    .any(|a| a == orig)
                    || orig == state.config.effective_public_url();
                if !allowed {
                    return Err(ApiError::forbidden(
                        "Cross-origin WebSocket upgrade is not permitted.",
                    ));
                }
            }
            let cred = stream_credential(state, &headers)
                .ok_or_else(|| ApiError::unauthorized("Please sign in to continue."))?;
            Ok((user, cred))
        })
        .await?;
    let ws = match ws {
        Ok(up) => up,
        Err(rej) => return Ok(rej.into_response()),
    };
    let permit = state.open_stream(&user.id)?;
    let role = user.role;
    Ok(ws
        .max_message_size(WS_MAX_MESSAGE_BYTES)
        .max_frame_size(WS_MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| handle_voice_socket(state, role, cred, permit, socket)))
}

/// Largest WebSocket frame and message the voice socket accepts.
pub const WS_MAX_MESSAGE_BYTES: usize = 256 * 1024;
/// Most frames the voice socket accepts per second before it closes the connection.
pub const WS_MAX_FRAMES_PER_SECOND: u32 = 50;
/// The voice socket closes after this long without a frame from the client.
pub const WS_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// Longest the voice socket waits for the client to accept one outgoing message. A client that
/// stops reading is disconnected after this long, which also frees its stream slot.
pub const WS_SEND_TIMEOUT: Duration = Duration::from_secs(10);

/// Send one message, giving up after `limit`. Returns `false` if the message could not be handed
/// over in time or the peer is gone; the caller then closes the connection.
pub async fn send_within<S>(sink: &mut S, msg: Message, limit: Duration) -> bool
where
    S: futures_util::Sink<Message> + Unpin,
{
    matches!(
        tokio::time::timeout(limit, futures_util::SinkExt::send(sink, msg)).await,
        Ok(Ok(()))
    )
}
const MAX_DELTA_TEXT_BYTES: usize = 100_000;

async fn handle_voice_socket(
    state: SharedState,
    user_role: Role,
    cred: StreamCredential,
    permit: StreamPermit,
    mut socket: WebSocket,
) {
    let _slot = permit;
    let hello = json!({
        "type": "ready",
        "format": "pcm_s16le_16000_mono",
        "budget_ms": state.config.voice.budget_ms,
    });
    if !send_within(
        &mut socket,
        Message::Text(hello.to_string().into()),
        WS_SEND_TIMEOUT,
    )
    .await
    {
        return;
    }
    // The socket closes when the node shuts down, when the session or key it was opened with
    // stops being valid, after a minute of silence, or when the client sends frames too fast.
    let end = state.stream_should_end(&cred);
    tokio::pin!(end);
    let mut window_start = Instant::now();
    let mut frames_in_window = 0u32;
    loop {
        let msg = tokio::select! {
            () = &mut end => break,
            m = tokio::time::timeout(WS_IDLE_TIMEOUT, socket.recv()) => match m {
                Ok(Some(Ok(msg))) => msg,
                _ => break,
            },
        };
        if window_start.elapsed() >= Duration::from_secs(1) {
            window_start = Instant::now();
            frames_in_window = 0;
        }
        frames_in_window += 1;
        if frames_in_window > WS_MAX_FRAMES_PER_SECOND {
            let err = json!({
                "type": "error",
                "code": "rate_limited",
                "message": "Too many frames per second. The connection is being closed.",
            });
            let _ = send_within(
                &mut socket,
                Message::Text(err.to_string().into()),
                WS_SEND_TIMEOUT,
            )
            .await;
            break;
        }
        match msg {
            Message::Binary(bytes) => {
                let analysis = analyze_pcm16_frame(&bytes);
                let out = json!({ "type": "pcm_frame", "analysis": analysis });
                if !send_within(
                    &mut socket,
                    Message::Text(out.to_string().into()),
                    WS_SEND_TIMEOUT,
                )
                .await
                {
                    break;
                }
            }
            Message::Text(txt) => {
                if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                    if v["type"] == "turn" {
                        if user_role < Role::Operator {
                            let err = json!({
                                "type": "error",
                                "code": "forbidden",
                                "message": "Operator role is required to submit voice turns.",
                            });
                            if !send_within(
                                &mut socket,
                                Message::Text(err.to_string().into()),
                                WS_SEND_TIMEOUT,
                            )
                            .await
                            {
                                break;
                            }
                            continue;
                        }
                        let transcript = v["transcript"].as_str().unwrap_or("").trim();
                        if transcript.is_empty() || transcript.chars().count() > 4_000 {
                            let err = json!({
                                "type": "error",
                                "code": "invalid_input",
                                "message": "Transcript must be 1 to 4,000 characters.",
                            });
                            if !send_within(
                                &mut socket,
                                Message::Text(err.to_string().into()),
                                WS_SEND_TIMEOUT,
                            )
                            .await
                            {
                                break;
                            }
                            continue;
                        }
                        let transcript_owned = transcript.to_string();
                        let stt_ms = v["stt_ms"].as_f64();
                        let tts_ms = v["tts_ms"].as_f64();
                        let Ok(res) = state
                            .run_blocking(move |state| {
                                Ok(measure_voice_turn(state, &transcript_owned, stt_ms, tts_ms))
                            })
                            .await
                        else {
                            break;
                        };
                        if !send_within(
                            &mut socket,
                            Message::Text(res.to_string().into()),
                            WS_SEND_TIMEOUT,
                        )
                        .await
                        {
                            break;
                        }
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
    let _ = send_within(&mut socket, Message::Close(None), WS_SEND_TIMEOUT).await;
}

// ---------------------------------------------------------------------------
// Hardened Static File Serving (canonical path-boundary check, zero dotfiles)
// ---------------------------------------------------------------------------

fn mime_for(path: &FsPath) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "txt" | "md" => "text/plain; charset=utf-8",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

/// Safely resolve `rel` strictly inside `root` (blocks `..`, backslashes, NUL, dotfiles, symlinks escaping root).
pub fn safe_resolve(root: &FsPath, rel: &str) -> Option<PathBuf> {
    if rel.contains('\0') || rel.contains('\\') {
        return None;
    }
    let canon_root = std::fs::canonicalize(root).ok()?;
    let mut candidate = canon_root.clone();
    for comp in FsPath::new(rel.trim_start_matches('/')).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str()?;
                if s.starts_with('.') {
                    return None;
                }
                candidate.push(seg);
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    let canon = std::fs::canonicalize(&candidate).ok()?;
    if !canon.starts_with(&canon_root) || !canon.is_file() {
        return None;
    }
    let rel_canon = canon.strip_prefix(&canon_root).ok()?;
    for comp in rel_canon.components() {
        match comp {
            Component::Normal(seg) => {
                if seg.to_str()?.starts_with('.') {
                    return None;
                }
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(canon)
}

fn serve_file(path: &FsPath, cache: &'static str) -> Response {
    match std::fs::read(path) {
        Ok(bytes) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, mime_for(path))
            .header(header::CACHE_CONTROL, cache)
            .body(Body::from(bytes))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

pub async fn docs_redirect() -> Redirect {
    Redirect::permanent("/docs/")
}

pub async fn static_fallback(State(state): State<SharedState>, uri: Uri) -> Response {
    let raw_path = uri.path().to_string();
    if raw_path.starts_with("/api/") {
        return ApiError::not_found("API endpoint not found.").into_response();
    }
    let st = state.clone();
    tokio::task::spawn_blocking(move || {
        if let Some(rest) = raw_path.strip_prefix("/docs/") {
            let rel = if rest.is_empty() { "index.html" } else { rest };
            if let Some(p) = safe_resolve(&st.config.node.docs_dir, rel) {
                return serve_file(&p, "public, max-age=300");
            }
            return StatusCode::NOT_FOUND.into_response();
        }
        if let Some(rest) = raw_path.strip_prefix("/brand/") {
            if let Some(p) = safe_resolve(&st.config.node.brand_dir, rest) {
                return serve_file(&p, "public, max-age=3600");
            }
            let web_brand = st.config.node.web_dir.join("brand");
            if let Some(p) = safe_resolve(&web_brand, rest) {
                return serve_file(&p, "public, max-age=3600");
            }
            return StatusCode::NOT_FOUND.into_response();
        }
        let rel = raw_path.trim_start_matches('/');
        if !rel.is_empty() {
            if let Some(p) = safe_resolve(&st.config.node.web_dir, rel) {
                let cache = if rel.starts_with("assets/") {
                    "public, max-age=31536000, immutable"
                } else {
                    "public, max-age=300"
                };
                return serve_file(&p, cache);
            }
            // Do not serve index.html for missing static assets with file extensions or traversal probes
            if rel.contains("..") || rel.contains('.') {
                return StatusCode::NOT_FOUND.into_response();
            }
        }
        if let Some(idx) = safe_resolve(&st.config.node.web_dir, "index.html") {
            return serve_file(&idx, "no-cache");
        }
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            format!(
                "OctopAI v{OCTOPAI_VERSION} node '{}' is running. Build the web UI (cd web && npm run build) or visit /api/v1/status and /docs/.",
                st.config.node.id
            ),
        )
            .into_response()
    })
    .await
    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    /// A peer that never accepts another message, like a client that stopped reading.
    struct Stalled;
    impl futures_util::Sink<Message> for Stalled {
        type Error = std::io::Error;
        fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }
        fn start_send(self: Pin<&mut Self>, _: Message) -> Result<(), Self::Error> {
            Ok(())
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }
        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }
    }

    #[tokio::test]
    async fn a_send_to_a_client_that_stopped_reading_gives_up_within_the_limit() {
        let started = Instant::now();
        let sent = send_within(
            &mut Stalled,
            Message::Text("x".to_string().into()),
            Duration::from_millis(100),
        )
        .await;
        assert!(
            !sent,
            "a stalled peer must be reported so the socket is closed"
        );
        assert!(started.elapsed() < Duration::from_secs(2));

        // A healthy peer takes the message.
        let mut ok = futures_util::sink::drain::<Message>();
        let mut ok = futures_util::SinkExt::sink_map_err(&mut ok, |_| ());
        assert!(
            send_within(
                &mut ok,
                Message::Text("x".to_string().into()),
                Duration::from_secs(1)
            )
            .await
        );
    }
}
