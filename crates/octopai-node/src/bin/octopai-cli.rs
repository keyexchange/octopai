//! `octopai-cli` — Command-line client and offline codec/key utility for OctopAI.
//! Authors: Ash Mozano (<https://github.com/amozano>), Lars Mæhlum (<https://github.com/maehluml>)

#![forbid(unsafe_code)]

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use octopai_codec::{context_delta, decode_toon, encode_toon_report, QuantMode};
use octopai_crypto::{random_hex, HybridIdentity};
use octopai_fabric::OCTOPAI_VERSION;
use octopai_link::{check_name, system_time, Certificate, DeviceKey, DevicePublic, FleetKey, Role};
use serde_json::{json, Value};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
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
    /// Make keys and certificates for direct links between devices (offline)
    #[command(subcommand)]
    Links(LinksCommand),
}

#[derive(Subcommand, Debug)]
enum LinksCommand {
    /// Make a fleet key. Keep it offline; it is needed only to enrol devices
    FleetKey {
        /// File for the private key; must not exist yet
        #[arg(long)]
        out: PathBuf,
        /// File for the public key, which every device needs; must not exist yet
        #[arg(long)]
        public: PathBuf,
    },
    /// Make a device key on the device itself, and print its public key
    DeviceKey {
        /// File for the private key; must not exist yet
        #[arg(long)]
        out: PathBuf,
    },
    /// Sign a certificate that enrols a device
    Issue {
        #[arg(long)]
        fleet_key: PathBuf,
        /// 1 to 64 ASCII letters, digits, '-', '_' or '.'
        #[arg(long)]
        name: String,
        /// ground, vehicle, wearable, node, relay or sensor
        #[arg(long)]
        role: String,
        /// Public key, as printed by `links device-key`
        #[arg(long)]
        device: String,
        /// Days until the certificate expires
        #[arg(long, default_value_t = 90, value_parser = clap::value_parser!(u64).range(1..=3650))]
        days: u64,
        /// File for the certificate
        #[arg(long)]
        out: PathBuf,
    },
}

/// Write a private key that only this user can read. Never replaces a file.
fn write_secret(path: &Path, text: &str) -> Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .open(path)
        .with_context(|| format!("cannot create {}", path.display()))?;
    fill(&mut file, path, text)
}

/// Write a file that is not secret. Never replaces one.
fn write_new(path: &Path, text: &str) -> Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("cannot create {}", path.display()))?;
    fill(&mut file, path, text)
}

/// Write to a file that was just created. If that fails, for example on a full disk, remove it:
/// half a key is of no use and would block the next try.
fn fill(file: &mut std::fs::File, path: &Path, text: &str) -> Result<()> {
    let written = std::io::Write::write_all(file, text.as_bytes()).and_then(|()| file.sync_all());
    if written.is_err() {
        let _ = std::fs::remove_file(path);
    }
    written.with_context(|| format!("cannot write {}", path.display()))
}

/// Put new text into a file in one step, so that a failed write leaves the old file as it was.
fn write_over(path: &Path, text: &str) -> Result<()> {
    // Through a link, replace the file it points to and not the link.
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut name = path.file_name().context("not a file name")?.to_os_string();
    name.push(format!(".{}.tmp", random_hex(4)));
    let temporary = path.with_file_name(name);
    write_new(&temporary, text)?;
    let moved = std::fs::rename(&temporary, &path);
    if moved.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    moved.with_context(|| format!("cannot write {}", path.display()))
}

/// Run a `links` command on a thread with room for ML-DSA. Without optimization, its keys and
/// signatures need more stack than the 1 MiB that Windows gives a program's first thread.
fn run_links_with_room(command: LinksCommand) -> Result<()> {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(move || run_links(command))
        .context("cannot start a thread")?
        .join()
        .map_err(|_| anyhow::anyhow!("the command failed unexpectedly"))?
}

fn run_links(command: LinksCommand) -> Result<()> {
    match command {
        LinksCommand::FleetKey { out, public } => {
            let key = FleetKey::generate();
            write_secret(&out, &hex::encode(key.secret_bytes().as_slice()))?;
            // If both paths name one file, this fails instead of replacing the private key.
            // The key is of no use without its public half, so do not leave it behind.
            if let Err(e) = write_new(&public, &serde_json::to_string_pretty(&key.public())?) {
                let _ = std::fs::remove_file(&out);
                return Err(e);
            }
            println!(
                "Fleet key written. Copy {} to every device.",
                public.display()
            );
        }
        LinksCommand::DeviceKey { out } => {
            let key = DeviceKey::generate();
            write_secret(&out, &hex::encode(key.secret_bytes().as_slice()))?;
            println!("Device ID:  {}\nPublic key: {}", key.id(), key.public());
        }
        LinksCommand::Issue {
            fleet_key,
            name,
            role,
            device,
            days,
            out,
        } => {
            let text = std::fs::read_to_string(&fleet_key)
                .with_context(|| format!("cannot read {}", fleet_key.display()))?;
            let raw = hex::decode(text.trim()).context("the fleet key file is damaged")?;
            let key = FleetKey::from_secret_bytes(&raw).context("the fleet key file is damaged")?;
            check_name(&name)?;
            let role: Role = serde_json::from_value(json!(role)).context("unknown role")?;
            let device: DevicePublic = device.parse().context("not a device public key")?;
            let expires = system_time() + days * 24 * 3600;
            let same_file = std::fs::canonicalize(&out)
                .is_ok_and(|o| std::fs::canonicalize(&fleet_key).is_ok_and(|k| k == o));
            if same_file {
                bail!("--out is the fleet key file; choose another file for the certificate");
            }
            // A certificate may be renewed in place. Anything else, such as a private key, is kept.
            if out.exists() {
                let is_certificate = std::fs::read_to_string(&out)
                    .is_ok_and(|text| serde_json::from_str::<Certificate>(&text).is_ok());
                if !is_certificate {
                    bail!(
                        "{} exists and is not a certificate; choose another file",
                        out.display()
                    );
                }
            }
            let certificate = key.issue(&name, role, device, expires);
            write_over(&out, &serde_json::to_string_pretty(&certificate)?)?;
            println!(
                "Certificate for {name} ({}) written to {}.",
                device.id(),
                out.display()
            );
        }
    }
    Ok(())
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
        Command::Links(command) => run_links_with_room(command)?,
        Command::KeygenMaster => {
            println!("{}", random_hex(32));
        }
        Command::KeygenIdentity => {
            // Run on an 8 MiB stack thread so unoptimized ML-DSA-65 key generation never
            // overflows the 1 MiB main thread stack in Windows debug builds.
            let id = std::thread::Builder::new()
                .stack_size(8 * 1024 * 1024)
                .spawn(HybridIdentity::generate)
                .context("cannot start identity keygen thread")?
                .join()
                .map_err(|_| anyhow::anyhow!("identity keygen thread panicked"))??;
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
