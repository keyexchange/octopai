//! `octopai-node` library surface — router builder and modules for `octopai-node` and integration tests.

#![forbid(unsafe_code)]

pub mod config;
pub mod db;
pub mod error;
pub mod links;
pub mod pipeline;
pub mod routes_auth;
pub mod routes_exchange;
pub mod routes_fabric;
pub mod routes_protocols;
pub mod routes_quality;
pub mod state;

use axum::http::StatusCode;
use axum::middleware;
use axum::routing::{get, post};
use axum::Router;
use state::{security_middleware, SharedState};
use std::time::Duration;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

/// Build the complete Axum router with strict `GET`/`POST` routes, body limits,
/// request timeout, and global security/CORS/CSP/rate-limit middleware.
pub fn build_router(state: SharedState) -> Router {
    Router::new()
        // Public health, metrics, status & discovery
        .route("/healthz", get(routes_auth::healthz))
        .route("/readyz", get(routes_auth::readyz))
        .route("/metrics", get(routes_auth::metrics))
        .route("/.well-known/agent-card.json", get(routes_auth::agent_card))
        .route("/api/v1/status", get(routes_auth::status))
        // Auth & RBAC
        .route("/api/v1/auth/csrf", get(routes_auth::csrf_token))
        .route("/api/v1/auth/me", get(routes_auth::me))
        .route("/api/v1/auth/setup", post(routes_auth::setup))
        .route("/api/v1/auth/login", post(routes_auth::login))
        .route("/api/v1/auth/register", post(routes_auth::register))
        .route("/api/v1/auth/logout", post(routes_auth::logout))
        .route("/api/v1/auth/password", post(routes_auth::change_password))
        .route(
            "/api/v1/auth/api-keys",
            get(routes_auth::list_api_keys).post(routes_auth::create_api_key),
        )
        .route(
            "/api/v1/auth/api-keys/{id}/revoke",
            post(routes_auth::revoke_api_key),
        )
        .route(
            "/api/v1/admin/users",
            get(routes_auth::admin_list_users).post(routes_auth::admin_create_user),
        )
        .route(
            "/api/v1/admin/users/{id}/deactivate",
            post(routes_auth::admin_deactivate_user),
        )
        .route("/api/v1/audit", get(routes_auth::audit_log))
        // Arms & Router
        .route(
            "/api/v1/arms",
            get(routes_fabric::list_arms).post(routes_fabric::create_arm),
        )
        .route(
            "/api/v1/arms/{id}/fault",
            post(routes_fabric::set_arm_fault),
        )
        .route(
            "/api/v1/arms/{id}/brief",
            get(routes_quality::get_arm_brief).post(routes_quality::set_arm_brief),
        )
        .route(
            "/api/v1/arms/{id}/model",
            post(routes_quality::set_arm_model),
        )
        .route(
            "/api/v1/model-prices",
            get(routes_quality::list_model_prices).post(routes_quality::add_model_price),
        )
        .route("/api/v1/model-calls", get(routes_quality::list_model_calls))
        .route("/api/v1/reviews/stats", get(routes_quality::review_stats))
        .route(
            "/api/v1/tasks",
            get(routes_fabric::list_tasks).post(routes_fabric::submit_task),
        )
        .route(
            "/api/v1/tasks/{id}/cancel",
            post(routes_fabric::cancel_task),
        )
        .route("/api/v1/tasks/{id}", get(routes_fabric::get_task))
        .route("/api/v1/tasks/route", post(routes_fabric::route_task))
        .route(
            "/api/v1/tasks/preview-route",
            post(routes_fabric::preview_route),
        )
        // BFT Consensus
        .route("/api/v1/bft/status", get(routes_fabric::bft_status))
        .route("/api/v1/bft/propose", post(routes_fabric::bft_propose))
        .route("/api/v1/bft/verify", get(routes_fabric::bft_verify))
        // Codecs
        .route(
            "/api/v1/codec/toon/encode",
            post(routes_fabric::toon_encode),
        )
        .route(
            "/api/v1/codec/toon/decode",
            post(routes_fabric::toon_decode),
        )
        .route(
            "/api/v1/codec/graphlink/compress",
            post(routes_fabric::graphlink_compress_route),
        )
        .route(
            "/api/v1/codec/graphlink/context-delta",
            post(routes_fabric::graphlink_context_delta),
        )
        .route("/api/v1/codec/history", get(routes_fabric::codec_history))
        // 3-Tier Memory
        .route(
            "/api/v1/memory",
            get(routes_fabric::list_memory).post(routes_fabric::create_memory),
        )
        .route("/api/v1/memory/search", post(routes_fabric::search_memory))
        .route("/api/v1/memory/{id}/page", post(routes_fabric::page_memory))
        .route(
            "/api/v1/memory/{id}/delete",
            post(routes_fabric::delete_memory),
        )
        // Wasm Sandbox
        .route(
            "/api/v1/sandbox/modules",
            get(routes_fabric::sandbox_modules),
        )
        .route(
            "/api/v1/sandbox/execute",
            post(routes_fabric::sandbox_execute),
        )
        .route(
            "/api/v1/sandbox/upload",
            post(routes_fabric::sandbox_upload),
        )
        // KeyExchange Ledger, AP2 & x402 Marketplace
        .route(
            "/api/v1/ledger/overview",
            get(routes_exchange::ledger_overview),
        )
        .route(
            "/api/v1/ledger/transfer",
            post(routes_exchange::ledger_transfer),
        )
        .route("/api/v1/ledger/verify", get(routes_exchange::ledger_verify))
        .route("/api/v1/ledger/anchor", get(routes_exchange::ledger_anchor))
        .route(
            "/api/v1/ledger/mandates",
            post(routes_exchange::create_mandate),
        )
        .route(
            "/api/v1/ledger/mandates/{id}/revoke",
            post(routes_exchange::revoke_mandate),
        )
        .route(
            "/api/v1/marketplace/products",
            get(routes_exchange::list_products).post(routes_exchange::create_product),
        )
        .route(
            "/api/v1/marketplace/products/{id}/access",
            get(routes_exchange::access_product),
        )
        .route(
            "/api/v1/marketplace/products/{id}/purchase",
            post(routes_exchange::purchase_product),
        )
        // Mesh, SSE, MCP, A2A, Peers, Providers, Voice
        .route("/api/v1/mesh/events", get(routes_protocols::mesh_events))
        .route("/api/v1/mesh/publish", post(routes_protocols::mesh_publish))
        .route("/api/v1/links", get(routes_protocols::links_status))
        .route("/api/v1/events", get(routes_protocols::sse_events))
        .route("/mcp", post(routes_protocols::mcp_endpoint))
        .route("/api/v1/mcp/catalog", get(routes_protocols::mcp_catalog))
        .route(
            "/api/v1/mcp/servers",
            post(routes_protocols::create_mcp_server),
        )
        .route("/a2a", post(routes_protocols::a2a_endpoint))
        .route(
            "/api/v1/peers",
            get(routes_protocols::list_peers).post(routes_protocols::create_peer),
        )
        .route(
            "/api/v1/peers/{id}/probe",
            post(routes_protocols::probe_peer),
        )
        .route(
            "/api/v1/providers",
            get(routes_protocols::list_providers).post(routes_protocols::create_provider),
        )
        .route(
            "/api/v1/providers/{id}/delete",
            post(routes_protocols::delete_provider),
        )
        .route("/api/v1/voice/probe", post(routes_protocols::voice_probe))
        .route("/api/v1/voice/ws", get(routes_protocols::voice_ws))
        // Docs & static SPA
        .route("/docs", get(routes_protocols::docs_redirect))
        .fallback(get(routes_protocols::static_fallback))
        .layer(RequestBodyLimitLayer::new(2 * 1024 * 1024)) // 2 MiB
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(60),
        ))
        .layer(TraceLayer::new_for_http())
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security_middleware,
        ))
        .with_state(state)
}
