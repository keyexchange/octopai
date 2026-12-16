//! Configuration loading for `octopai-node` (TOML + environment overrides).

use anyhow::{bail, Context, Result};
use octopai_crypto::SecretBox;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub node: NodeConfig,
    pub security: SecurityConfig,
    pub tls: TlsConfig,
    pub memory: MemoryConfig,
    pub voice: VoiceConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct NodeConfig {
    pub id: String,
    pub fabric_name: String,
    pub environment: String,
    pub bind: String,
    pub public_url: Option<String>,
    pub data_dir: PathBuf,
    pub web_dir: PathBuf,
    pub docs_dir: PathBuf,
    pub brand_dir: PathBuf,
}

impl Default for NodeConfig {
    fn default() -> Self {
        Self {
            id: "node-alpha".into(),
            fabric_name: "keyexchange-local".into(),
            environment: "development".into(),
            bind: "127.0.0.1:8080".into(),
            public_url: None,
            data_dir: PathBuf::from("./data"),
            web_dir: PathBuf::from("./web/dist"),
            docs_dir: PathBuf::from("./docs/site"),
            brand_dir: PathBuf::from("./assets/brand"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SecurityConfig {
    pub allowed_origins: Vec<String>,
    pub session_ttl_seconds: i64,
    pub session_idle_seconds: i64,
    pub rate_limit_per_minute: u32,
    pub auth_rate_limit_per_minute: u32,
    pub allow_private_upstreams: bool,
    pub allow_public_registration: bool,
    pub force_secure_cookies: bool,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            allowed_origins: vec![
                "http://127.0.0.1:8080".into(),
                "http://localhost:8080".into(),
                "http://127.0.0.1:5173".into(),
            ],
            session_ttl_seconds: 28_800,
            session_idle_seconds: 3_600,
            rate_limit_per_minute: 240,
            auth_rate_limit_per_minute: 30,
            allow_private_upstreams: false,
            allow_public_registration: true,
            force_secure_cookies: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TlsConfig {
    pub cert_path: Option<PathBuf>,
    pub key_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryConfig {
    pub working_budget_tokens: usize,
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            working_budget_tokens: 4096,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceConfig {
    pub budget_ms: u64,
    pub stt_budget_ms: u64,
    pub reason_budget_ms: u64,
    pub tts_budget_ms: u64,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            budget_ms: 300,
            stt_budget_ms: 150,
            reason_budget_ms: 50,
            tts_budget_ms: 100,
        }
    }
}

impl AppConfig {
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let mut cfg = if let Some(p) = path {
            let raw = std::fs::read_to_string(p)
                .with_context(|| format!("failed to read config {}", p.display()))?;
            toml::from_str(&raw).with_context(|| format!("failed to parse TOML {}", p.display()))?
        } else {
            Self::default()
        };
        cfg.apply_env();
        Ok(cfg)
    }

    pub fn apply_env(&mut self) {
        if let Ok(v) = std::env::var("OCTOPAI_ENV") {
            if !v.trim().is_empty() {
                self.node.environment = v.trim().to_string();
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_NODE_ID") {
            if !v.trim().is_empty() {
                self.node.id = v.trim().to_string();
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_FABRIC_NAME") {
            if !v.trim().is_empty() {
                self.node.fabric_name = v.trim().to_string();
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_BIND") {
            if !v.trim().is_empty() {
                self.node.bind = v.trim().to_string();
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_PUBLIC_URL") {
            if !v.trim().is_empty() {
                self.node.public_url = Some(v.trim().to_string());
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_DATA_DIR") {
            if !v.trim().is_empty() {
                self.node.data_dir = PathBuf::from(v.trim());
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_WEB_DIR") {
            if !v.trim().is_empty() {
                self.node.web_dir = PathBuf::from(v.trim());
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_DOCS_DIR") {
            if !v.trim().is_empty() {
                self.node.docs_dir = PathBuf::from(v.trim());
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_BRAND_DIR") {
            if !v.trim().is_empty() {
                self.node.brand_dir = PathBuf::from(v.trim());
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_TLS_CERT") {
            if !v.trim().is_empty() {
                self.tls.cert_path = Some(PathBuf::from(v.trim()));
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_TLS_KEY") {
            if !v.trim().is_empty() {
                self.tls.key_path = Some(PathBuf::from(v.trim()));
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_ALLOWED_ORIGINS") {
            let list: Vec<String> = v
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            if !list.is_empty() {
                self.security.allowed_origins = list;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_ALLOW_PRIVATE_UPSTREAMS") {
            self.security.allow_private_upstreams = matches!(v.trim(), "1" | "true" | "yes");
        }
        if let Ok(v) = std::env::var("OCTOPAI_ALLOW_PUBLIC_REGISTRATION") {
            self.security.allow_public_registration = matches!(v.trim(), "1" | "true" | "yes");
        }
        if let Ok(v) = std::env::var("OCTOPAI_RATE_LIMIT_PER_MINUTE") {
            if let Ok(n) = v.trim().parse::<u32>() {
                self.security.rate_limit_per_minute = n.max(10);
            }
        }
    }

    pub fn is_production(&self) -> bool {
        self.node.environment.eq_ignore_ascii_case("production")
    }

    pub fn tls_enabled(&self) -> bool {
        self.tls.cert_path.is_some() && self.tls.key_path.is_some()
    }

    pub fn secure_cookies(&self) -> bool {
        self.tls_enabled() || self.security.force_secure_cookies || self.is_production()
    }

    pub fn effective_public_url(&self) -> String {
        if let Some(u) = &self.node.public_url {
            return u.trim_end_matches('/').to_string();
        }
        let scheme = if self.tls_enabled() { "https" } else { "http" };
        format!("{scheme}://{}", self.node.bind)
    }

    /// Resolve the 32-byte AES-256-GCM master key.
    /// - Production: MUST come from `OCTOPAI_MASTER_KEY` (fails closed if missing).
    /// - Non-production: uses `OCTOPAI_MASTER_KEY` if set, otherwise generates an ephemeral
    ///   CSPRNG key and logs a severe warning (never a hardcoded literal!).
    pub fn resolve_master_key(&self) -> Result<SecretBox> {
        if let Ok(hex_key) = std::env::var("OCTOPAI_MASTER_KEY") {
            if !hex_key.trim().is_empty() {
                return SecretBox::from_hex(&hex_key)
                    .map_err(|e| anyhow::anyhow!("invalid OCTOPAI_MASTER_KEY: {e}"));
            }
        }
        if self.is_production() {
            bail!(
                "OCTOPAI_MASTER_KEY (64 hex chars / 32 random bytes) is required in production mode"
            );
        }
        // Check optional local dev key file inside data_dir so dev restarts can reopen sealed arm keys.
        let key_file = self.node.data_dir.join(".dev_master_key");
        if key_file.is_file() {
            let content = std::fs::read_to_string(&key_file)
                .context("failed to read local dev master key")?;
            return SecretBox::from_hex(&content)
                .map_err(|e| anyhow::anyhow!("invalid local dev master key: {e}"));
        }
        tracing::warn!(
            "OCTOPAI_MASTER_KEY is not set; generating a random instance-isolated development key. \
             Set OCTOPAI_MASTER_KEY via a secret manager for production and horizontal scaling."
        );
        let hex_key = octopai_crypto::random_hex(32);
        std::fs::create_dir_all(&self.node.data_dir)?;
        std::fs::write(&key_file, &hex_key)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&key_file, std::fs::Permissions::from_mode(0o600));
        }
        SecretBox::from_hex(&hex_key).map_err(|e| anyhow::anyhow!("{e}"))
    }
}
