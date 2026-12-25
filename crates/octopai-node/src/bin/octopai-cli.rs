//! `octopai-cli` — Command-line client and offline codec/key utility for OctopAI.
//! Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml)

#![forbid(unsafe_code)]

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use octopai_codec::{context_delta, decode_toon, encode_toon_report, QuantMode};
use octopai_crypto::{random_hex, HybridIdentity};
use octopai_fabric::OCTOPAI_VERSION;
use serde_json::{json, Value};
use std::net::IpAddr;
use std::time::Duration;

#[derive(Parser, Debug)]
#[command(
    name = "octopai-cli",
    version = OCTOPAI_VERSION,
    author = "Ash Mozano, Lars Mæhlum",
    about = "Inspect, route, verify, and encode payloads on an OctopAI cognitive fabric"
)]
struct Cli {
    /// OctopAI node base URL
    #[arg(long, env = "OCTOPAI_URL", default_value = "http://127.0.0.1:8080")]
    url: String,

    /// Optional API key (oct_...) for authenticated commands
    #[arg(long, env = "OCTOPAI_API_KEY")]
    api_key: Option<String>,

    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Print live node status
    Status,
    /// Print the node's A2A 1.0 Agent Card
    AgentCard,
    /// List registered arms and BFT quorum
    Arms,
    /// Route a cognitive task through the fabric
    Route {
        /// Prompt text
        prompt: String,
        /// Strategy: balanced, lowest_latency, lowest_cost, highest_trust, privacy_first
        #[arg(long, default_value = "balanced")]
        strategy: String,
        /// Skip BFT consensus round
        #[arg(long)]
        no_bft: bool,
    },
    /// Verify the BFT chain and KeyExchange ledger invariants
    Verify,
    /// Encode a JSON string to TOON (offline)
    ToonEncode {
        /// JSON input string
        json: String,
    },
    /// Decode a TOON string to JSON (offline)
    ToonDecode {
        /// TOON input string
        toon: String,
    },
    /// Compute a Graphlink v2 semantic context delta between two strings (offline)
    Delta {
        previous: String,
        current: String,
        #[arg(long, default_value = "i8")]
        mode: String,
    },
    /// Generate a fresh 32-byte (64-hex) master key for OCTOPAI_MASTER_KEY
    KeygenMaster,
    /// Generate and display a new hybrid Ed25519 + ML-DSA-65 public identity (offline)
    KeygenIdentity,
}

fn warn_if_insecure_key_transport(base_url: &str, has_api_key: bool) {
    if !has_api_key {
        return;
    }
    if let Ok(parsed) = reqwest::Url::parse(base_url) {
        if parsed.scheme() == "http" {
            let is_loopback = match parsed.host_str() {
                Some("localhost") | Some("127.0.0.1") | Some("::1") | Some("[::1]") => true,
                Some(h) => h
                    .trim_matches(|c| c == '[' || c == ']')
                    .parse::<IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback()),
                None => false,
            };
            if !is_loopback {
                eprintln!(
                    "warning: sending API key over plaintext http:// to non-loopback host '{}'; use https:// for remote nodes.",
                    parsed.host_str().unwrap_or(base_url)
                );
            }
        }
    }
}

async fn read_json_checked(resp: reqwest::Response) -> Result<Value> {
    let status = resp.status();
    let text = resp.text().await.context("failed to read response body")?;
    if !status.is_success() {
        bail!("HTTP {status}: {}", text.trim());
    }
    serde_json::from_str(&text)
        .with_context(|| format!("invalid JSON in HTTP {status} response: {}", text.trim()))
}

#[tokio::main]
async fn main() -> Result<()> {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let cli = Cli::parse();
    let base = cli.url.trim_end_matches('/');
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;

    let authed_get = |path: &str| {
        let mut r = client.get(format!("{base}{path}"));
        if let Some(k) = &cli.api_key {
            r = r.bearer_auth(k);
        }
        r
    };

    match cli.cmd {
        Command::Status => {
            let resp = client.get(format!("{base}/api/v1/status")).send().await?;
            let v = read_json_checked(resp).await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
        }
        Command::AgentCard => {
            let resp = client
                .get(format!("{base}/.well-known/agent-card.json"))
                .send()
                .await?;
            let v = read_json_checked(resp).await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
        }
        Command::Arms => {
            warn_if_insecure_key_transport(base, cli.api_key.is_some());
            let resp = authed_get("/api/v1/arms").send().await?;
            let v = read_json_checked(resp).await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
        }
        Command::Route {
            prompt,
            strategy,
            no_bft,
        } => {
            warn_if_insecure_key_transport(base, cli.api_key.is_some());
            let mut r = client
                .post(format!("{base}/api/v1/tasks/route"))
                .json(&json!({
                    "prompt": prompt,
                    "strategy": strategy,
                    "require_bft": !no_bft,
                }));
            if let Some(k) = &cli.api_key {
                r = r.bearer_auth(k);
            }
            let resp = r.send().await?;
            let v = read_json_checked(resp).await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
        }
        Command::Verify => {
            warn_if_insecure_key_transport(base, cli.api_key.is_some());
            let bft_resp = authed_get("/api/v1/bft/verify").send().await?;
            let bft = read_json_checked(bft_resp).await?;
            let ledger_resp = authed_get("/api/v1/ledger/verify").send().await?;
            let ledger = read_json_checked(ledger_resp).await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({ "bft": bft, "ledger": ledger }))?
            );
        }
        Command::ToonEncode { json: raw } => {
            let v: Value = serde_json::from_str(&raw).context("invalid JSON")?;
            println!("{}", serde_json::to_string_pretty(&encode_toon_report(&v))?);
        }
        Command::ToonDecode { toon } => {
            let v = decode_toon(&toon)?;
            println!("{}", serde_json::to_string_pretty(&v)?);
        }
        Command::Delta {
            previous,
            current,
            mode,
        } => {
            let qm = match mode.as_str() {
                "f32" => QuantMode::F32,
                "bit1" => QuantMode::Bit1,
                _ => QuantMode::I8,
            };
            let rep = context_delta(&previous, &current, 0.02, qm)?;
            println!("{}", serde_json::to_string_pretty(&rep)?);
        }
        Command::KeygenMaster => {
            println!("{}", random_hex(32));
        }
        Command::KeygenIdentity => {
            let id = HybridIdentity::generate()?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "did": id.ed25519.did_key(),
                    "ed25519_public_key_hex": id.ed25519.public_key_hex(),
                    "ml_dsa_65_fingerprint": id.pq_public_key_fingerprint(),
                }))?
            );
        }
    }
    Ok(())
}
