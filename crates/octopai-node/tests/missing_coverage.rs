//! Behavioral integration tests closing previously uncovered runtime paths (IVV-A-02, IVV-X-01):
//! - Voice WebSocket (`/api/v1/voice/ws`): binary PCM16 frames, operator turns, viewer RBAC,
//!   invalid transcript error frames, cookie Origin CSWSH check, 50 fps rate limit, 256 KiB limit
//! - Non-default workspace escrows (`db::list_escrows_for_workspace`) and `can_see_mesh_event`
//! - `GET /api/v1/model-prices` (empty list + persisted dated price read-back)
//! - `POST /api/v1/peers/{id}/probe` unreachable and oversized response paths
//! - Global 2 MiB `RequestBodyLimitLayer` returning `413 Payload Too Large`
//! - `octopai-node` binary startup over real TLS 1.3/1.2 with CLI flags, JSON logs, and clean shutdown
//! - All 10 previously untested `octopai-cli` subcommands (offline and online against live node)

#![forbid(unsafe_code)]

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use http_body_util::BodyExt;
use octopai_crypto::{Ed25519Identity, SecretBox};
use octopai_fabric::OCTOPAI_VERSION;
use octopai_node::build_router;
use octopai_node::config::AppConfig;
use octopai_node::db;
use octopai_node::routes_protocols::{WS_MAX_FRAMES_PER_SECOND, WS_MAX_MESSAGE_BYTES};
use octopai_node::state::{can_see_mesh_event, AppState, SharedState};
use serde_json::{json, Value};
use std::io::Read;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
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
            "username": "cov_admin",
            "display_name": "Coverage Admin",
            "password": "Strong-Coverage-Password-99!"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "setup failed: {b1}");
    let ck1 = cookies_from(&h1);
    let csrf1 = serde_json::from_str::<Value>(&b1).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    (ck1, csrf1)
}

async fn create_api_key(
    app: &axum::Router,
    ck: &str,
    csrf: &str,
    label: &str,
    role: &str,
) -> String {
    let (st, _, body) = req(
        app,
        Method::POST,
        "/api/v1/auth/api-keys",
        &[("cookie", ck), ("x-csrf-token", csrf)],
        Some(json!({ "label": label, "role": role })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create api key failed: {body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    v["key"]
        .as_str()
        .or_else(|| v["api_key"]["key"].as_str())
        .expect("expected key in create_api_key response")
        .to_string()
}

// ---------------------------------------------------------------------------
// Minimal RFC 6455 client helper (zero extra crate dependencies)
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct MiniWsClient {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl MiniWsClient {
    async fn connect(
        addr: SocketAddr,
        path: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<Self, String> {
        let mut stream = TcpStream::connect(addr).await.map_err(|e| e.to_string())?;
        let mut req_str = format!(
            "GET {path} HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n"
        );
        for (k, v) in extra_headers {
            req_str.push_str(&format!("{k}: {v}\r\n"));
        }
        req_str.push_str("\r\n");
        stream
            .write_all(req_str.as_bytes())
            .await
            .map_err(|e| e.to_string())?;

        let mut buf = Vec::new();
        let mut tmp = [0u8; 1024];
        loop {
            let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut tmp))
                .await
                .map_err(|_| "timeout waiting for handshake".to_string())?
                .map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("EOF during handshake".into());
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let header_bytes = buf[..pos].to_vec();
                let rest = buf[pos + 4..].to_vec();
                let header_text = String::from_utf8_lossy(&header_bytes).into_owned();
                if !header_text.starts_with("HTTP/1.1 101 ") {
                    return Err(header_text);
                }
                return Ok(Self { stream, buf: rest });
            }
        }
    }

    async fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
        let mut out = Vec::with_capacity(14 + payload.len());
        out.push(0x80 | (opcode & 0x0F));
        let len = payload.len();
        if len <= 125 {
            out.push(0x80 | (len as u8));
        } else if len <= 65535 {
            out.push(0x80 | 126);
            out.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            out.push(0x80 | 127);
            out.extend_from_slice(&(len as u64).to_be_bytes());
        }
        let mask = [0x12u8, 0x34, 0x56, 0x78];
        out.extend_from_slice(&mask);
        for (i, b) in payload.iter().enumerate() {
            out.push(b ^ mask[i % 4]);
        }
        self.stream.write_all(&out).await
    }

    async fn send_text(&mut self, text: &str) -> std::io::Result<()> {
        self.send_frame(0x1, text.as_bytes()).await
    }

    async fn send_binary(&mut self, data: &[u8]) -> std::io::Result<()> {
        self.send_frame(0x2, data).await
    }

    async fn read_exact_buf(&mut self, needed: usize) -> std::io::Result<()> {
        let mut tmp = [0u8; 4096];
        while self.buf.len() < needed {
            let n = tokio::time::timeout(Duration::from_secs(5), self.stream.read(&mut tmp))
                .await
                .map_err(|_| {
                    std::io::Error::new(std::io::ErrorKind::TimedOut, "ws read timeout")
                })??;
            if n == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "ws closed",
                ));
            }
            self.buf.extend_from_slice(&tmp[..n]);
        }
        Ok(())
    }

    async fn recv_frame(&mut self) -> std::io::Result<(u8, Vec<u8>)> {
        self.read_exact_buf(2).await?;
        let opcode = self.buf[0] & 0x0F;
        let masked = (self.buf[1] & 0x80) != 0;
        let len7 = (self.buf[1] & 0x7F) as usize;
        let mut header_len = 2;
        let payload_len = if len7 == 126 {
            self.read_exact_buf(4).await?;
            header_len = 4;
            u16::from_be_bytes([self.buf[2], self.buf[3]]) as usize
        } else if len7 == 127 {
            self.read_exact_buf(10).await?;
            header_len = 10;
            u64::from_be_bytes(self.buf[2..10].try_into().unwrap()) as usize
        } else {
            len7
        };
        let mask_len = if masked { 4 } else { 0 };
        self.read_exact_buf(header_len + mask_len + payload_len)
            .await?;
        let mut payload =
            self.buf[header_len + mask_len..header_len + mask_len + payload_len].to_vec();
        if masked {
            let mask = &self.buf[header_len..header_len + 4];
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i % 4];
            }
        }
        self.buf.drain(..header_len + mask_len + payload_len);
        Ok((opcode, payload))
    }

    async fn recv_json(&mut self) -> Value {
        loop {
            let (op, data) = self.recv_frame().await.expect("expected WS frame");
            if op == 0x1 {
                return serde_json::from_slice(&data).expect("valid JSON WS text frame");
            }
            if op == 0x9 {
                let _ = self.send_frame(0xA, &data).await;
                continue;
            }
            panic!("unexpected WS opcode {op}");
        }
    }
}

// ---------------------------------------------------------------------------
// Minimal ephemeral Ed25519 self-signed X.509 v3 cert + PKCS#8 DER builder
// (generates a fresh localhost/127.0.0.1 cert at test runtime; zero keys stored in git)
// ---------------------------------------------------------------------------

fn der_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let len = content.len();
    if len < 128 {
        out.push(len as u8);
    } else if len < 256 {
        out.push(0x81);
        out.push(len as u8);
    } else {
        out.push(0x82);
        out.push((len >> 8) as u8);
        out.push((len & 0xFF) as u8);
    }
    out.extend_from_slice(content);
    out
}

fn der_seq(parts: &[Vec<u8>]) -> Vec<u8> {
    let mut body = Vec::new();
    for p in parts {
        body.extend_from_slice(p);
    }
    der_tlv(0x30, &body)
}

fn der_bit_string(bytes: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(1 + bytes.len());
    body.push(0x00);
    body.extend_from_slice(bytes);
    der_tlv(0x03, &body)
}

fn to_pem(label: &str, der: &[u8]) -> String {
    let b64 = B64.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in b64.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

/// Generate a fresh ephemeral Ed25519 CA + leaf certificate pair (for `localhost` / `127.0.0.1`)
/// at test runtime so strict `rustls-webpki` verification succeeds without storing any keys in git.
fn generate_ephemeral_localhost_tls_pem() -> (String, String, String) {
    let ca_id = Ed25519Identity::generate();
    let leaf_id = Ed25519Identity::generate();
    let leaf_seed = leaf_id.seed_bytes();

    // AlgorithmIdentifier for Ed25519 (OID 1.3.101.112 = 2b 65 70)
    let alg_ed25519 = der_seq(&[der_tlv(0x06, &[0x2b, 0x65, 0x70])]);

    // PKCS#8 PrivateKeyInfo (RFC 8410) for leaf
    let pkcs8_der = der_seq(&[
        der_tlv(0x02, &[0x00]),
        alg_ed25519.clone(),
        der_tlv(0x04, &der_tlv(0x04, leaf_seed.as_ref())),
    ]);

    let make_name = |cn: &[u8]| {
        let cn_atv = der_seq(&[der_tlv(0x06, &[0x55, 0x04, 0x03]), der_tlv(0x0C, cn)]);
        der_seq(&[der_tlv(0x31, &cn_atv)])
    };
    let ca_name = make_name(b"OctopAI Test CA");
    let leaf_name = make_name(b"localhost");

    // Validity: 2025-01-01 to 2049-12-31
    let validity = der_seq(&[
        der_tlv(0x17, b"250101000000Z"),
        der_tlv(0x17, b"491231235959Z"),
    ]);

    // 1) CA certificate (CA=TRUE, KeyUsage=keyCertSign)
    let ca_spki = der_seq(&[
        alg_ed25519.clone(),
        der_bit_string(&ca_id.public_key_bytes()),
    ]);
    let ca_bc = der_seq(&[
        der_tlv(0x06, &[0x55, 0x1D, 0x13]),
        der_tlv(0x01, &[0xFF]),
        der_tlv(0x04, &der_seq(&[der_tlv(0x01, &[0xFF])])),
    ]);
    let ca_ku = der_seq(&[
        der_tlv(0x06, &[0x55, 0x1D, 0x0F]),
        der_tlv(0x01, &[0xFF]),
        // keyCertSign = bit 5 -> 0x04 with 2 unused bits
        der_tlv(0x04, &der_tlv(0x03, &[0x02, 0x04])),
    ]);
    let ca_tbs = der_seq(&[
        der_tlv(0xA0, &der_tlv(0x02, &[0x02])),
        der_tlv(0x02, &[0x01]),
        alg_ed25519.clone(),
        ca_name.clone(),
        validity.clone(),
        ca_name.clone(),
        ca_spki,
        der_tlv(0xA3, &der_seq(&[ca_bc, ca_ku])),
    ]);
    let ca_sig = hex::decode(ca_id.sign_hex(&ca_tbs)).unwrap();
    let ca_cert_der = der_seq(&[ca_tbs, alg_ed25519.clone(), der_bit_string(&ca_sig)]);

    // 2) Leaf certificate signed by CA (CA=FALSE, SAN=localhost/127.0.0.1, EKU=serverAuth)
    let leaf_spki = der_seq(&[
        alg_ed25519.clone(),
        der_bit_string(&leaf_id.public_key_bytes()),
    ]);
    let leaf_bc = der_seq(&[
        der_tlv(0x06, &[0x55, 0x1D, 0x13]),
        der_tlv(0x01, &[0xFF]),
        der_tlv(0x04, &der_seq(&[])),
    ]);
    let leaf_ku = der_seq(&[
        der_tlv(0x06, &[0x55, 0x1D, 0x0F]),
        der_tlv(0x01, &[0xFF]),
        // digitalSignature = bit 0 -> 0x80 with 7 unused bits
        der_tlv(0x04, &der_tlv(0x03, &[0x07, 0x80])),
    ]);
    // ExtendedKeyUsage: id-kp-serverAuth (1.3.6.1.5.5.7.3.1)
    let leaf_eku = der_seq(&[
        der_tlv(0x06, &[0x55, 0x1D, 0x25]),
        der_tlv(
            0x04,
            &der_seq(&[der_tlv(
                0x06,
                &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01],
            )]),
        ),
    ]);
    let san_val = der_seq(&[der_tlv(0x82, b"localhost"), der_tlv(0x87, &[127, 0, 0, 1])]);
    let leaf_san = der_seq(&[der_tlv(0x06, &[0x55, 0x1D, 0x11]), der_tlv(0x04, &san_val)]);
    let leaf_tbs = der_seq(&[
        der_tlv(0xA0, &der_tlv(0x02, &[0x02])),
        der_tlv(0x02, &[0x02]),
        alg_ed25519.clone(),
        ca_name,
        validity,
        leaf_name,
        leaf_spki,
        der_tlv(0xA3, &der_seq(&[leaf_bc, leaf_ku, leaf_eku, leaf_san])),
    ]);
    let leaf_sig = hex::decode(ca_id.sign_hex(&leaf_tbs)).unwrap();
    let leaf_cert_der = der_seq(&[leaf_tbs, alg_ed25519, der_bit_string(&leaf_sig)]);

    (
        to_pem("CERTIFICATE", &ca_cert_der),
        to_pem("CERTIFICATE", &leaf_cert_der),
        to_pem("PRIVATE KEY", &pkcs8_der),
    )
}

fn fresh_temp_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "octopai_{prefix}_{}",
        octopai_crypto::random_hex(6)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// ---------------------------------------------------------------------------
// 1. Voice WebSocket turn path, PCM16 binary frames, RBAC, Origin, & limits
// ---------------------------------------------------------------------------

#[tokio::test]
async fn voice_ws_full_turn_pcm_rbac_origin_and_limits() {
    let (app, _state) = test_app(AppConfig::default());
    let (ck, csrf) = setup_admin(&app).await;
    let op_key = create_api_key(&app, &ck, &csrf, "ws-operator", "operator").await;
    let viewer_key = create_api_key(&app, &ck, &csrf, "ws-viewer", "viewer").await;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });

    // 1) Cookie-authenticated WS upgrade without Origin header must fail closed (403 CSWSH).
    let no_origin = MiniWsClient::connect(addr, "/api/v1/voice/ws", &[("Cookie", &ck)]).await;
    assert!(
        no_origin.as_ref().is_err_and(|e| e.contains("403")),
        "missing Origin on cookie WS must return 403, got: {no_origin:?}"
    );

    // 2) Viewer can connect and analyze PCM frames, but voice turns return {type: error, code: forbidden}.
    let viewer_auth = format!("Bearer {viewer_key}");
    let mut viewer_ws =
        MiniWsClient::connect(addr, "/api/v1/voice/ws", &[("Authorization", &viewer_auth)])
            .await
            .expect("viewer WS handshake");
    let hello = viewer_ws.recv_json().await;
    assert_eq!(hello["type"], "ready");
    assert_eq!(hello["format"], "pcm_s16le_16000_mono");

    viewer_ws
        .send_text(&json!({ "type": "turn", "transcript": "Hello from viewer" }).to_string())
        .await
        .unwrap();
    let err = viewer_ws.recv_json().await;
    assert_eq!(err["type"], "error");
    assert_eq!(err["code"], "forbidden");

    // 3) Operator binary PCM16 frame + valid turn + empty transcript rejection + rate limit.
    let op_auth = format!("Bearer {op_key}");
    let mut op_ws = MiniWsClient::connect(addr, "/api/v1/voice/ws", &[("Authorization", &op_auth)])
        .await
        .expect("operator WS handshake");
    let hello2 = op_ws.recv_json().await;
    assert_eq!(hello2["type"], "ready");

    // Send 320 loud PCM16 samples (640 bytes).
    let mut pcm = Vec::with_capacity(640);
    for _ in 0..320 {
        pcm.extend_from_slice(&14_000i16.to_le_bytes());
    }
    op_ws.send_binary(&pcm).await.unwrap();
    let pcm_reply = op_ws.recv_json().await;
    assert_eq!(pcm_reply["type"], "pcm_frame");
    assert_eq!(pcm_reply["analysis"]["samples"], 320);
    assert_eq!(pcm_reply["analysis"]["speech_active"], true);

    // Valid operator turn.
    op_ws
        .send_text(
            &json!({
                "type": "turn",
                "transcript": "Summarize fabric status",
                "stt_ms": 45.0,
                "tts_ms": 35.0
            })
            .to_string(),
        )
        .await
        .unwrap();
    let turn_reply = op_ws.recv_json().await;
    assert!(turn_reply["selected_arm_name"].as_str().is_some());
    assert!(turn_reply["measured_reason_ms"].as_f64().is_some());
    assert!(turn_reply["total_ms"].as_f64().unwrap() >= 80.0);

    // Empty transcript returns invalid_input error frame without dropping connection.
    op_ws
        .send_text(&json!({ "type": "turn", "transcript": "   " }).to_string())
        .await
        .unwrap();
    let bad_turn = op_ws.recv_json().await;
    assert_eq!(bad_turn["type"], "error");
    assert_eq!(bad_turn["code"], "invalid_input");

    // Exceed WS_MAX_FRAMES_PER_SECOND (50/s) -> server sends rate_limited error frame & closes.
    for _ in 0..=(WS_MAX_FRAMES_PER_SECOND + 5) {
        if op_ws.send_binary(&[0u8; 4]).await.is_err() {
            break;
        }
    }
    let mut saw_rate_limited = false;
    for _ in 0..=(WS_MAX_FRAMES_PER_SECOND + 10) {
        match op_ws.recv_frame().await {
            Ok((0x1, data)) => {
                if let Ok(v) = serde_json::from_slice::<Value>(&data) {
                    if v["type"] == "error" && v["code"] == "rate_limited" {
                        saw_rate_limited = true;
                        break;
                    }
                }
            }
            Ok((0x8, _)) | Err(_) => break,
            Ok(_) => continue,
        }
    }
    assert!(
        saw_rate_limited,
        "exceeding WS_MAX_FRAMES_PER_SECOND must emit rate_limited error frame"
    );

    // 4) Oversized frame (> WS_MAX_MESSAGE_BYTES = 256 KiB) must be rejected / closed by server.
    let mut big_ws =
        MiniWsClient::connect(addr, "/api/v1/voice/ws", &[("Authorization", &op_auth)])
            .await
            .expect("oversized WS handshake");
    let _ = big_ws.recv_json().await; // ready
    let oversized = vec![0x41u8; WS_MAX_MESSAGE_BYTES + 1024];
    let _ = big_ws.send_binary(&oversized).await;
    let outcome = big_ws.recv_frame().await;
    match outcome {
        Ok((0x8, _)) | Err(_) => {}
        Ok((op, data)) => panic!(
            "oversized frame must close WS, got opcode {op} ({} bytes)",
            data.len()
        ),
    }

    server.abort();
}

// ---------------------------------------------------------------------------
// 2. Non-default workspace escrows & can_see_mesh_event isolation
// ---------------------------------------------------------------------------

#[tokio::test]
async fn non_default_workspace_escrows_and_mesh_event_visibility() {
    let (app, state) = test_app(AppConfig::default());
    let (admin_ck, admin_csrf) = setup_admin(&app).await;

    // Run a task in default workspace to create a default-workspace escrow.
    let (st_def, _, body_def) = req(
        &app,
        Method::POST,
        "/api/v1/tasks/route",
        &[("cookie", &admin_ck), ("x-csrf-token", &admin_csrf)],
        Some(json!({
            "prompt": "Default workspace escrow check",
            "strategy": "balanced",
            "require_bft": false
        })),
    )
    .await;
    assert_eq!(
        st_def,
        StatusCode::CREATED,
        "default task failed: {body_def}"
    );

    // Register a separate non-default workspace user.
    let (_, h0, b0) = req(&app, Method::GET, "/api/v1/auth/csrf", &[], None).await;
    let ck0 = cookies_from(&h0);
    let csrf0 = serde_json::from_str::<Value>(&b0).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let (st_reg, h_reg, b_reg) = req(
        &app,
        Method::POST,
        "/api/v1/auth/register",
        &[("cookie", &ck0), ("x-csrf-token", &csrf0)],
        Some(json!({
            "username": "tenant_escrow",
            "display_name": "Tenant User",
            "password": "Tenant-Strong-Password-42!"
        })),
    )
    .await;
    assert_eq!(st_reg, StatusCode::CREATED, "register failed: {b_reg}");
    let reg_json: Value = serde_json::from_str(&b_reg).unwrap();
    let tenant_ws = reg_json["user"]["workspace_id"]
        .as_str()
        .unwrap()
        .to_string();
    let tenant_wallet = reg_json["user"]["wallet_id"].as_str().unwrap().to_string();
    assert_ne!(tenant_ws, db::DEFAULT_WORKSPACE);
    let tenant_ck = cookies_from(&h_reg);
    let tenant_csrf = reg_json["csrf_token"].as_str().unwrap().to_string();

    // Run a task in the non-default workspace to create a tenant-owned escrow.
    let (st_t, _, body_t) = req(
        &app,
        Method::POST,
        "/api/v1/tasks/route",
        &[("cookie", &tenant_ck), ("x-csrf-token", &tenant_csrf)],
        Some(json!({
            "prompt": "Tenant workspace escrow check",
            "strategy": "balanced",
            "require_bft": false
        })),
    )
    .await;
    assert_eq!(st_t, StatusCode::CREATED, "tenant task failed: {body_t}");

    // GET /api/v1/ledger/overview calls db::list_escrows_for_workspace for non-default tenants.
    let (st_ov, _, body_ov) = req(
        &app,
        Method::GET,
        "/api/v1/ledger/overview",
        &[("cookie", &tenant_ck)],
        None,
    )
    .await;
    assert_eq!(st_ov, StatusCode::OK, "overview failed: {body_ov}");
    let ov: Value = serde_json::from_str(&body_ov).unwrap();
    let escrows = ov["escrows"].as_array().expect("escrows array");
    assert!(
        !escrows.is_empty(),
        "tenant workspace must see its own task escrow"
    );
    for es in escrows {
        let payer = es["payer_account"]
            .as_str()
            .or_else(|| es["from_account"].as_str())
            .expect("escrow payer account");
        assert_eq!(
            payer, tenant_wallet,
            "tenant must never see default workspace escrows: {es}"
        );
    }

    // Verify db::list_escrows_for_workspace directly returns only tenant escrows.
    {
        let conn = state.db.lock().unwrap();
        let tenant_rows = db::list_escrows_for_workspace(&conn, &tenant_ws, 50).unwrap();
        assert_eq!(tenant_rows.len(), escrows.len());
    }

    // Exercise every branch of state::can_see_mesh_event.
    assert!(can_see_mesh_event(&tenant_ws, &tenant_ws, "task"));
    assert!(!can_see_mesh_event(
        &tenant_ws,
        db::DEFAULT_WORKSPACE,
        "task"
    ));
    assert!(can_see_mesh_event(&tenant_ws, "", "bft"));
    assert!(!can_see_mesh_event(&tenant_ws, "", "mesh"));
    assert!(can_see_mesh_event(db::DEFAULT_WORKSPACE, "", "mesh"));
}

// ---------------------------------------------------------------------------
// 3. GET /api/v1/model-prices (empty and populated)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn get_model_prices_returns_empty_then_added_prices() {
    let (app, _state) = test_app(AppConfig::default());
    let (ck, csrf) = setup_admin(&app).await;

    let (st0, _, b0) = req(
        &app,
        Method::GET,
        "/api/v1/model-prices",
        &[("cookie", &ck)],
        None,
    )
    .await;
    assert_eq!(st0, StatusCode::OK, "GET model-prices failed: {b0}");
    let j0: Value = serde_json::from_str(&b0).unwrap();
    assert_eq!(j0["prices"].as_array().unwrap().len(), 0);
    assert_eq!(j0["unit"], "integer micro-USD per million tokens");

    let (st_add, _, b_add) = req(
        &app,
        Method::POST,
        "/api/v1/model-prices",
        &[("cookie", &ck), ("x-csrf-token", &csrf)],
        Some(json!({
            "model": "gpt-4o-mini",
            "provider_kind": "openai_compat",
            "input_usd_per_mtok": 0.15,
            "output_usd_per_mtok": 0.60,
            "note": "integration test price"
        })),
    )
    .await;
    assert_eq!(
        st_add,
        StatusCode::CREATED,
        "POST model-prices failed: {b_add}"
    );

    let (st1, _, b1) = req(
        &app,
        Method::GET,
        "/api/v1/model-prices",
        &[("cookie", &ck)],
        None,
    )
    .await;
    assert_eq!(st1, StatusCode::OK);
    let j1: Value = serde_json::from_str(&b1).unwrap();
    let prices = j1["prices"].as_array().unwrap();
    assert_eq!(prices.len(), 1);
    assert_eq!(prices[0]["model"], "gpt-4o-mini");
    assert_eq!(prices[0]["input_usd_micros_per_mtok"], 150_000);
    assert_eq!(prices[0]["output_usd_micros_per_mtok"], 600_000);
}

// ---------------------------------------------------------------------------
// 4. probe_peer unreachable & oversized response paths
// ---------------------------------------------------------------------------

#[tokio::test]
async fn probe_peer_marks_unreachable_and_rejects_oversized_response() {
    let mut cfg = AppConfig::default();
    cfg.security.allow_private_upstreams = true;
    let (app, _state) = test_app(cfg);
    let (ck, csrf) = setup_admin(&app).await;

    // Bind and immediately drop a TCP listener to obtain a guaranteed closed loopback port.
    let closed_port = {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap().port()
    };

    let (st_c, _, b_c) = req(
        &app,
        Method::POST,
        "/api/v1/peers",
        &[("cookie", &ck), ("x-csrf-token", &csrf)],
        Some(json!({
            "name": "Closed Peer",
            "url": format!("http://127.0.0.1:{closed_port}")
        })),
    )
    .await;
    assert_eq!(st_c, StatusCode::CREATED, "create peer failed: {b_c}");
    let peer_id = serde_json::from_str::<Value>(&b_c).unwrap()["peer"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (st_p, _, b_p) = req(
        &app,
        Method::POST,
        &format!("/api/v1/peers/{peer_id}/probe"),
        &[("cookie", &ck), ("x-csrf-token", &csrf)],
        None,
    )
    .await;
    assert_eq!(
        st_p,
        StatusCode::OK,
        "probe unreachable returned unexpected status: {b_p}"
    );
    let probe_json: Value = serde_json::from_str(&b_p).unwrap();
    assert_eq!(probe_json["status"], "unreachable");

    // Verify persisted status updated in SQLite.
    let (st_list, _, b_list) =
        req(&app, Method::GET, "/api/v1/peers", &[("cookie", &ck)], None).await;
    assert_eq!(st_list, StatusCode::OK);
    let list_json: Value = serde_json::from_str(&b_list).unwrap();
    let stored = list_json["peers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == peer_id)
        .unwrap();
    assert_eq!(stored["status"], "unreachable");
    assert!(stored["last_probed_at"].as_str().is_some());

    // Oversized peer status response (> 256 KiB) must be refused cleanly.
    let big_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let big_port = big_listener.local_addr().unwrap().port();
    let big_srv = tokio::spawn(async move {
        if let Ok((mut s, _)) = big_listener.accept().await {
            let mut req_buf = [0u8; 1024];
            let _ = s.read(&mut req_buf).await;
            let body = "A".repeat(300 * 1024);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = s.write_all(resp.as_bytes()).await;
        }
    });

    let (st_c2, _, b_c2) = req(
        &app,
        Method::POST,
        "/api/v1/peers",
        &[("cookie", &ck), ("x-csrf-token", &csrf)],
        Some(json!({
            "name": "Oversized Peer",
            "url": format!("http://127.0.0.1:{big_port}")
        })),
    )
    .await;
    assert_eq!(st_c2, StatusCode::CREATED);
    let peer2_id = serde_json::from_str::<Value>(&b_c2).unwrap()["peer"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (st_p2, _, b_p2) = req(
        &app,
        Method::POST,
        &format!("/api/v1/peers/{peer2_id}/probe"),
        &[("cookie", &ck), ("x-csrf-token", &csrf)],
        None,
    )
    .await;
    assert!(
        st_p2 == StatusCode::BAD_GATEWAY
            || (st_p2 == StatusCode::OK && b_p2.contains("unreachable")),
        "oversized peer body must be rejected as 502 or unreachable, got {st_p2}: {b_p2}"
    );
    big_srv.abort();
}

// ---------------------------------------------------------------------------
// 5. Global 2 MiB RequestBodyLimitLayer -> 413 Payload Too Large
// ---------------------------------------------------------------------------

#[tokio::test]
async fn global_body_limit_returns_413_payload_too_large() {
    let (app, _state) = test_app(AppConfig::default());
    let (ck, csrf) = setup_admin(&app).await;

    let huge = "x".repeat(2 * 1024 * 1024 + 4096);
    let payload = format!(r#"{{"data":"{huge}"}}"#);
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/codec/toon/encode")
        .header("cookie", &ck)
        .header("x-csrf-token", &csrf)
        .header("content-type", "application/json")
        .body(Body::from(payload))
        .unwrap();
    let resp = app.oneshot(request).await.unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::PAYLOAD_TOO_LARGE,
        "bodies over 2 MiB must return 413 Payload Too Large"
    );
}

// ---------------------------------------------------------------------------
// 6. octopai-node binary TLS 1.3/1.2 startup, JSON logs, and graceful shutdown
// ---------------------------------------------------------------------------

#[tokio::test]
async fn octopai_node_binary_tls_startup_json_logs_and_shutdown() {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let dir = fresh_temp_dir("node_tls");
    let cert_path = dir.join("localhost.crt");
    let key_path = dir.join("localhost.key");
    let (ca_pem, leaf_pem, key_pem) = generate_ephemeral_localhost_tls_pem();
    std::fs::write(&cert_path, format!("{leaf_pem}{ca_pem}")).unwrap();
    std::fs::write(&key_path, &key_pem).unwrap();

    // Reserve a free local port then drop the listener right before spawning octopai-node.
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap().port()
    };

    let bin = env!("CARGO_BIN_EXE_octopai-node");
    let master_key = octopai_crypto::random_hex(32);
    let mut child = Command::new(bin)
        .args([
            "--bind",
            &format!("127.0.0.1:{port}"),
            "--node-id",
            "tls-coverage-node",
            "--data-dir",
            dir.to_str().unwrap(),
            "--tls-cert",
            cert_path.to_str().unwrap(),
            "--tls-key",
            key_path.to_str().unwrap(),
        ])
        .env("OCTOPAI_MASTER_KEY", &master_key)
        .env("OCTOPAI_LOG_FORMAT", "json")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn octopai-node");

    let ca_cert = reqwest::Certificate::from_pem(ca_pem.as_bytes()).expect("parse ephemeral CA");
    let client = reqwest::Client::builder()
        .no_proxy()
        .add_root_certificate(ca_cert)
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap();

    let status_url = format!("https://127.0.0.1:{port}/api/v1/status");
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut status_json: Option<Value> = None;
    let mut last_err = String::new();
    while Instant::now() < deadline {
        if let Ok(Some(exited)) = child.try_wait() {
            let mut err_s = String::new();
            if let Some(mut se) = child.stderr.take() {
                let _ = se.read_to_string(&mut err_s);
            }
            panic!("octopai-node exited prematurely ({exited}): {err_s}");
        }
        match client.get(&status_url).send().await {
            Ok(resp) if resp.status() == reqwest::StatusCode::OK => {
                status_json = Some(resp.json::<Value>().await.unwrap());
                break;
            }
            Ok(resp) => last_err = format!("HTTP {}", resp.status()),
            Err(e) => last_err = format!("{e:?}"),
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let status = status_json.unwrap_or_else(|| {
        let _ = child.kill();
        panic!("octopai-node did not answer HTTPS /api/v1/status in time; last_err={last_err}");
    });
    assert_eq!(status["node_id"], "tls-coverage-node");
    assert_eq!(status["tls_enabled"], true);
    assert_eq!(status["version"], OCTOPAI_VERSION);

    // Graceful shutdown on Unix (SIGTERM -> exit 0 + WAL checkpoint); clean kill on Windows.
    #[cfg(unix)]
    {
        let pid = child.id();
        let kill_status = Command::new("sh")
            .args(["-c", &format!("kill -TERM {pid}")])
            .status()
            .expect("send SIGTERM via sh");
        assert!(kill_status.success());
        let out = child.wait_with_output().expect("wait for octopai-node");
        assert!(
            out.status.success(),
            "expected clean exit on SIGTERM, got {:?}; stderr={}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.lines().any(
                |l| l.trim_start().starts_with('{') && serde_json::from_str::<Value>(l).is_ok()
            ),
            "OCTOPAI_LOG_FORMAT=json must emit valid JSON log lines, got:\n{stdout}"
        );
    }
    #[cfg(not(unix))]
    {
        let _ = child.kill();
        let _ = child.wait();
    }

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// 7. All 10 previously untested octopai-cli subcommands (offline + online)
// ---------------------------------------------------------------------------

fn run_cli(args: &[&str]) -> (bool, String, String) {
    let bin = env!("CARGO_BIN_EXE_octopai-cli");
    let out = Command::new(bin)
        .args(args)
        .output()
        .expect("run octopai-cli");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[tokio::test]
async fn octopai_cli_all_offline_and_online_subcommands() {
    // 1) toon-encode & 2) toon-decode roundtrip
    let (ok, enc_out, enc_err) = run_cli(&["toon-encode", r#"{"alpha":1,"items":["x","y"]}"#]);
    assert!(ok, "toon-encode failed: {enc_err}");
    let enc_json: Value = serde_json::from_str(&enc_out).expect("toon-encode JSON");
    assert_eq!(enc_json["roundtrip_lossless"], true);
    let toon_str = enc_json["toon"].as_str().unwrap();

    let (ok, dec_out, dec_err) = run_cli(&["toon-decode", toon_str]);
    assert!(ok, "toon-decode failed: {dec_err}");
    let dec_json: Value = serde_json::from_str(&dec_out).expect("toon-decode JSON");
    assert_eq!(dec_json, json!({"alpha": 1, "items": ["x", "y"]}));

    // 3) delta
    let (ok, delta_out, delta_err) = run_cli(&[
        "delta",
        "Line one. Line two.",
        "Line one. Line three.",
        "--mode",
        "i8",
    ]);
    assert!(ok, "delta failed: {delta_err}");
    let delta_json: Value = serde_json::from_str(&delta_out).expect("delta JSON");
    assert!(delta_json["vector_stats"].is_object());
    assert!(!delta_json["added_segments"].as_array().unwrap().is_empty());

    // 4) keygen-master
    let (ok, mk_out, mk_err) = run_cli(&["keygen-master"]);
    assert!(ok, "keygen-master failed: {mk_err}");
    let mk = mk_out.trim();
    assert_eq!(mk.len(), 64);
    assert!(mk.chars().all(|c| c.is_ascii_hexdigit()));

    // 5) keygen-identity
    let (ok, id_out, id_err) = run_cli(&["keygen-identity"]);
    assert!(ok, "keygen-identity failed: {id_err}");
    let id_json: Value = serde_json::from_str(&id_out).expect("keygen-identity JSON");
    assert!(id_json["did"].as_str().unwrap().starts_with("did:key:z"));
    assert_eq!(
        id_json["ed25519_public_key_hex"].as_str().unwrap().len(),
        64
    );
    assert!(id_json["ml_dsa_65_fingerprint"]
        .as_str()
        .unwrap()
        .starts_with("blake3:"));

    // Boot an in-process HTTP server for the 5 online CLI subcommands.
    let (app, _state) = test_app(AppConfig::default());
    let (ck, csrf) = setup_admin(&app).await;
    let api_key = create_api_key(&app, &ck, &csrf, "cli-test", "admin").await;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    let srv = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });

    // 6) status
    let (ok, st_out, st_err) = tokio::task::spawn_blocking({
        let u = base_url.clone();
        move || run_cli(&["--url", &u, "status"])
    })
    .await
    .unwrap();
    assert!(ok, "cli status failed: {st_err}");
    let st_json: Value = serde_json::from_str(&st_out).unwrap();
    assert_eq!(st_json["version"], OCTOPAI_VERSION);

    // 7) agent-card
    let (ok, card_out, card_err) = tokio::task::spawn_blocking({
        let u = base_url.clone();
        move || run_cli(&["--url", &u, "agent-card"])
    })
    .await
    .unwrap();
    assert!(ok, "cli agent-card failed: {card_err}");
    let card_json: Value = serde_json::from_str(&card_out).unwrap();
    assert!(card_json["name"].as_str().is_some());
    assert!(card_json["skills"].is_array());

    // 8) arms
    let (ok, arms_out, arms_err) = tokio::task::spawn_blocking({
        let u = base_url.clone();
        let k = api_key.clone();
        move || run_cli(&["--url", &u, "--api-key", &k, "arms"])
    })
    .await
    .unwrap();
    assert!(ok, "cli arms failed: {arms_err}");
    let arms_json: Value = serde_json::from_str(&arms_out).unwrap();
    assert_eq!(arms_json["arms"].as_array().unwrap().len(), 8);

    // 9) route
    let (ok, route_out, route_err) = tokio::task::spawn_blocking({
        let u = base_url.clone();
        let k = api_key.clone();
        move || {
            run_cli(&[
                "--url",
                &u,
                "--api-key",
                &k,
                "route",
                "CLI route verification test",
                "--strategy",
                "balanced",
                "--no-bft",
            ])
        }
    })
    .await
    .unwrap();
    assert!(ok, "cli route failed: {route_err}");
    let route_json: Value = serde_json::from_str(&route_out).unwrap();
    assert_eq!(route_json["task"]["status"], "completed");

    // 10) verify
    let (ok, ver_out, ver_err) = tokio::task::spawn_blocking({
        let u = base_url.clone();
        let k = api_key.clone();
        move || run_cli(&["--url", &u, "--api-key", &k, "verify"])
    })
    .await
    .unwrap();
    assert!(ok, "cli verify failed: {ver_err}");
    let ver_json: Value = serde_json::from_str(&ver_out).unwrap();
    assert_eq!(ver_json["bft"]["valid"], true);
    assert_eq!(ver_json["ledger"]["balanced"], true);
    assert_eq!(ver_json["ledger"]["chain_valid"], true);

    srv.abort();
}

#[tokio::test]
async fn sandbox_limits_out_of_range_are_refused() {
    let (app, _state) = test_app(AppConfig::default());
    let (ck, csrf) = setup_admin(&app).await;
    let headers = [("cookie", ck.as_str()), ("x-csrf-token", csrf.as_str())];
    for (fuel, pages, want) in [
        (99, 1, StatusCode::BAD_REQUEST),
        (5_000_001, 1, StatusCode::BAD_REQUEST),
        (1_000, 0, StatusCode::BAD_REQUEST),
        (1_000, 65, StatusCode::BAD_REQUEST),
        (5_000_000, 64, StatusCode::OK),
    ] {
        let (st, _, body) = req(
            &app,
            Method::POST,
            "/api/v1/sandbox/execute",
            &headers,
            Some(json!({
                "module_id": "octo-math",
                "function": "gcd",
                "args": [12, 8],
                "fuel_limit": fuel,
                "max_memory_pages": pages
            })),
        )
        .await;
        assert_eq!(st, want, "{fuel} {pages}: {body}");
        if want == StatusCode::BAD_REQUEST {
            assert!(body.contains("must be between"), "{body}");
        }
        let (st, _, body) = req(
            &app,
            Method::POST,
            "/mcp",
            &headers,
            Some(json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "octopai_wasm_exec",
                    "arguments": {
                        "module_id": "octo-math",
                        "function": "gcd",
                        "args": [12, 8],
                        "fuel_limit": fuel,
                        "max_memory_pages": pages
                    }
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{body}");
        let refused = serde_json::from_str::<Value>(&body).unwrap()["result"]["isError"] == true;
        assert_eq!(refused, want == StatusCode::BAD_REQUEST, "MCP: {body}");
    }
}
