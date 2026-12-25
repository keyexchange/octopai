//! `octopai-node` — Production OctopAI Cognitive Fabric server.
//! Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml)

#![forbid(unsafe_code)]

use anyhow::{Context, Result};
use clap::Parser;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as AutoBuilder;
use hyper_util::service::TowerToHyperService;
use octopai_fabric::OCTOPAI_VERSION;
use octopai_node::build_router;
use octopai_node::config::AppConfig;
use octopai_node::db;
use octopai_node::state::AppState;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use std::fs::File;
use std::io::BufReader;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_rustls::TlsAcceptor;
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(
    name = "octopai-node",
    version = OCTOPAI_VERSION,
    author = "Ash Mozano, Lars Mæhlum",
    about = "OctopAI distributed BFT cognitive routing fabric node"
)]
struct Cli {
    /// Path to TOML configuration file
    #[arg(short, long, env = "OCTOPAI_CONFIG")]
    config: Option<PathBuf>,

    /// Override bind address (default 127.0.0.1:8080)
    #[arg(long)]
    bind: Option<String>,

    /// Override node ID
    #[arg(long)]
    node_id: Option<String>,

    /// Override data directory
    #[arg(long)]
    data_dir: Option<PathBuf>,

    /// Path to TLS certificate chain PEM
    #[arg(long)]
    tls_cert: Option<PathBuf>,

    /// Path to TLS private key PEM
    #[arg(long)]
    tls_key: Option<PathBuf>,
}

#[allow(deprecated)]
fn tls_provider() -> rustls::crypto::CryptoProvider {
    // `ring` compiles cleanly on static musl without CMake; application-layer
    // signatures use hybrid Ed25519 + FIPS 204 ML-DSA-65.
    rustls::crypto::ring::default_provider()
}

fn load_tls_config(cert_path: &PathBuf, key_path: &PathBuf) -> Result<rustls::ServerConfig> {
    let _ = tls_provider().install_default();
    let mut cert_reader = BufReader::new(
        File::open(cert_path).with_context(|| format!("open TLS cert {}", cert_path.display()))?,
    );
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_reader_iter(&mut cert_reader)
        .collect::<std::result::Result<Vec<_>, _>>()
        .context("parse TLS certificate PEM")?;
    if certs.is_empty() {
        anyhow::bail!("no certificates found in {}", cert_path.display());
    }
    let mut key_reader = BufReader::new(
        File::open(key_path).with_context(|| format!("open TLS key {}", key_path.display()))?,
    );
    let key: PrivateKeyDer<'static> = PrivateKeyDer::from_pem_reader(&mut key_reader)
        .with_context(|| format!("parse TLS private key PEM in {}", key_path.display()))?;

    let mut cfg = rustls::ServerConfig::builder_with_provider(Arc::new(tls_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
        .context("select TLS protocol versions")?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .context("build rustls ServerConfig")?;
    cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(cfg)
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutdown signal received; draining connections");
}

#[tokio::main]
async fn main() -> Result<()> {
    let _ = tls_provider().install_default();
    let env_filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,octopai=info"));
    let json_logs = std::env::var("OCTOPAI_LOG_FORMAT")
        .map(|v| v.trim().eq_ignore_ascii_case("json"))
        .unwrap_or(false);
    if json_logs {
        tracing_subscriber::fmt()
            .json()
            .with_env_filter(env_filter)
            .init();
    } else {
        tracing_subscriber::fmt().with_env_filter(env_filter).init();
    }

    let cli = Cli::parse();
    let mut cfg = AppConfig::load(cli.config.as_deref())?;
    if let Some(b) = cli.bind {
        cfg.node.bind = b;
    }
    if let Some(id) = cli.node_id {
        cfg.node.id = id;
    }
    if let Some(d) = cli.data_dir {
        cfg.node.data_dir = d;
    }
    if let Some(c) = cli.tls_cert {
        cfg.tls.cert_path = Some(c);
    }
    if let Some(k) = cli.tls_key {
        cfg.tls.key_path = Some(k);
    }
    cfg.validate()?;

    let secret_box = cfg.resolve_master_key()?;
    let db_path = cfg.node.data_dir.join("octopai.db");
    let (conn, identity) = db::open_and_init(&db_path, &secret_box)?;
    let addr: SocketAddr = cfg
        .node
        .bind
        .parse()
        .with_context(|| format!("invalid bind address '{}'", cfg.node.bind))?;
    let tls_paths = match (&cfg.tls.cert_path, &cfg.tls.key_path) {
        (Some(c), Some(k)) => Some((c.clone(), k.clone())),
        _ => None,
    };
    let node_id = cfg.node.id.clone();
    let did = identity.ed25519.did_key();
    let pq_fp = identity.pq_public_key_fingerprint();

    let state = AppState::new(cfg, conn, secret_box, identity)?;
    // Longest a routed task can still need after the listener stops: one execute call plus one
    // round of reviews, plus a little for settlement.
    let task_drain = Duration::from_secs(
        state
            .config
            .providers
            .execute_timeout_secs
            .saturating_add(state.config.review.timeout_secs)
            .saturating_add(2),
    );
    let app = build_router(state.clone());
    let listener = TcpListener::bind(addr)
        .await
        .with_context(|| format!("failed to bind {addr}"))?;
    octopai_node::links::start(&state)
        .await
        .context("failed to start links")?;

    if let Some((cert_path, key_path)) = tls_paths {
        let tls_cfg = load_tls_config(&cert_path, &key_path)?;
        let acceptor = TlsAcceptor::from(Arc::new(tls_cfg));
        tracing::info!(
            version = OCTOPAI_VERSION,
            node_id = %node_id,
            did = %did,
            pq_fingerprint = %pq_fp,
            addr = %addr,
            "OctopAI node listening with TLS 1.3/1.2"
        );
        let shutdown = shutdown_signal();
        tokio::pin!(shutdown);
        let conn_limit = Arc::new(Semaphore::new(1024));
        let mut conns = JoinSet::new();
        loop {
            while conns.try_join_next().is_some() {}
            tokio::select! {
                _ = &mut shutdown => break,
                res = listener.accept() => {
                    let (stream, peer) = match res {
                        Ok(pair) => pair,
                        Err(e) => {
                            tracing::warn!(error = %e, "TCP accept error; backing off briefly");
                            tokio::time::sleep(Duration::from_millis(50)).await;
                            continue;
                        }
                    };
                    let Ok(permit) = conn_limit.clone().try_acquire_owned() else {
                        tracing::warn!(peer = %peer, "TLS connection limit (1024) reached; dropping connection");
                        drop(stream);
                        continue;
                    };
                    let acceptor = acceptor.clone();
                    let svc = app
                        .clone()
                        .layer(axum::Extension(axum::extract::ConnectInfo(peer)));
                    conns.spawn(async move {
                        let _permit = permit;
                        let Ok(Ok(tls_stream)) =
                            tokio::time::timeout(Duration::from_secs(10), acceptor.accept(stream))
                                .await
                        else {
                            return;
                        };
                        let io = TokioIo::new(tls_stream);
                        let hyper_svc = TowerToHyperService::new(svc);
                        let _ = AutoBuilder::new(TokioExecutor::new())
                            .serve_connection_with_upgrades(io, hyper_svc)
                            .await;
                    });
                }
            }
        }
        // Ask event streams and voice sockets to close so their connections can finish.
        state.begin_shutdown();
        let _ = tokio::time::timeout(Duration::from_secs(10), async {
            while conns.join_next().await.is_some() {}
        })
        .await;
    } else {
        tracing::info!(
            version = OCTOPAI_VERSION,
            node_id = %node_id,
            did = %did,
            pq_fingerprint = %pq_fp,
            addr = %addr,
            "OctopAI node listening over HTTP"
        );
        let st = state.clone();
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            // Event streams and voice sockets never finish on their own; ask them to close so
            // the graceful shutdown below can complete.
            st.begin_shutdown();
        })
        .await?;
    }
    let unfinished = state.drain_tasks(task_drain).await;
    if unfinished > 0 {
        tracing::warn!(
            unfinished,
            "shutdown wait ended with routed tasks still running; their held fees are refunded at next start"
        );
    }
    match state.checkpoint_wal() {
        Ok((busy, log_frames, checkpointed)) => {
            tracing::info!(
                busy,
                log_frames,
                checkpointed,
                "SQLite WAL checkpointed on shutdown"
            );
        }
        Err(e) => {
            tracing::warn!(error = %e, "SQLite WAL checkpoint on shutdown failed");
        }
    }
    Ok(())
}
