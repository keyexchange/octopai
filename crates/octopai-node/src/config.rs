//! Configuration loading for `octopai-node` (TOML + environment overrides).

use anyhow::{bail, Context, Result};
use octopai_crypto::SecretBox;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppConfig {
    pub node: NodeConfig,
    pub security: SecurityConfig,
    pub tls: TlsConfig,
    pub memory: MemoryConfig,
    pub voice: VoiceConfig,
    pub providers: ProvidersConfig,
    pub review: ReviewConfig,
    pub background: BackgroundConfig,
    pub trust: TrustConfig,
    pub links: LinksConfig,
}

/// Who may receive workspace memories as reference material.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemorySharing {
    /// Never send memories to any external provider.
    None,
    /// Send memories only to providers on this machine or a private network (default).
    #[default]
    LocalOnly,
    /// Send memories to any provider, including cloud APIs.
    All,
}

impl MemorySharing {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::LocalOnly => "local_only",
            Self::All => "all",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" => Some(Self::None),
            "local_only" => Some(Self::LocalOnly),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProvidersConfig {
    /// Whether recalled memories may be sent to external model providers.
    pub memory_sharing: MemorySharing,
    /// Upper bound on reference material (memories + attached context) per call, in characters.
    pub max_reference_chars: usize,
    /// Output-token cap for task execution calls.
    pub max_output_tokens: u32,
    /// Timeout for the task execution call, in seconds.
    pub execute_timeout_secs: u64,
    /// Most that model calls may cost in any 24 hours across the node, in millionths of a US
    /// dollar. `0` means no limit. Refunded tasks still count: the provider was paid.
    pub daily_spend_limit_usd_micros: i64,
}

impl Default for ProvidersConfig {
    fn default() -> Self {
        Self {
            memory_sharing: MemorySharing::LocalOnly,
            max_reference_chars: 8_000,
            max_output_tokens: 1024,
            execute_timeout_secs: 30,
            daily_spend_limit_usd_micros: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ReviewConfig {
    /// Refund the held fee when reviewers reject the answer.
    pub refund_on_reject: bool,
    /// Reviewers used when a request asks for review without a count (1..=3).
    pub default_reviewers: u8,
    /// Timeout for each reviewer call, in seconds. Reviews run in parallel.
    pub timeout_secs: u64,
}

/// Tasks submitted with `POST /api/v1/tasks`, whose caller does not wait for the answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BackgroundConfig {
    /// Background tasks that may run at once. Separate from the slots of ordinary tasks, so long
    /// work cannot block short work.
    pub slots: u32,
    /// Timeout for the execution call of a background task, in seconds.
    pub execute_timeout_secs: u64,
}

impl Default for BackgroundConfig {
    fn default() -> Self {
        Self {
            slots: 16,
            execute_timeout_secs: 600,
        }
    }
}

impl Default for ReviewConfig {
    fn default() -> Self {
        Self {
            refund_on_reject: true,
            default_reviewers: 2,
            timeout_secs: 20,
        }
    }
}

/// How an arm's trust score moves. Trust is one of the inputs to routing (see
/// `RoutingStrategy::weights`) and is kept between `min` and `max`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TrustConfig {
    /// Added when a task completes without an approving review (not reviewed, or inconclusive).
    pub completed_delta: f64,
    /// Added when a task completes and its reviewers approved the answer.
    pub approved_delta: f64,
    /// Added (so zero or negative) when reviewers reject the answer.
    pub rejected_delta: f64,
    /// Refunded rejections per arm that lower trust for one `agent`-role user in any 24 hours,
    /// on top of one for each task that user completed on that arm. Refunded rejections cost
    /// nothing, so without a limit one user could sink an arm's trust for free.
    pub free_rejections_per_day: u32,
    /// Added (so zero or negative) when the arm is slashed for equivocation.
    pub slash_delta: f64,
    /// Lowest score an adjustment can leave.
    pub min: f64,
    /// Highest score an adjustment can leave.
    pub max: f64,
    /// Rehabilitating a quarantined arm raises its score to at least this value.
    pub rehabilitate_floor: f64,
}

impl Default for TrustConfig {
    fn default() -> Self {
        Self {
            completed_delta: 0.002,
            approved_delta: 0.005,
            rejected_delta: -0.02,
            free_rejections_per_day: 3,
            slash_delta: -0.35,
            min: 0.10,
            max: 0.999,
            rehabilitate_floor: 0.80,
        }
    }
}

impl TrustConfig {
    fn validate(&self) -> Result<()> {
        // Range checks are false for NaN, so a non-number is refused too.
        for (name, v) in [
            ("completed_delta", self.completed_delta),
            ("approved_delta", self.approved_delta),
        ] {
            if !(0.0..=1.0).contains(&v) {
                bail!("trust.{name} ({v}) must be between 0 and 1");
            }
        }
        for (name, v) in [
            ("rejected_delta", self.rejected_delta),
            ("slash_delta", self.slash_delta),
        ] {
            if !(-1.0..=0.0).contains(&v) {
                bail!("trust.{name} ({v}) must be between -1 and 0; write it as a negative number");
            }
        }
        if !(0.0..=1.0).contains(&self.min)
            || !(0.0..=1.0).contains(&self.max)
            || self.min >= self.max
        {
            bail!(
                "trust.min ({}) and trust.max ({}) must be between 0 and 1, with min below max",
                self.min,
                self.max
            );
        }
        if !(self.min..=self.max).contains(&self.rehabilitate_floor) {
            bail!(
                "trust.rehabilitate_floor ({}) must be between trust.min ({}) and trust.max ({})",
                self.rehabilitate_floor,
                self.min,
                self.max
            );
        }
        Ok(())
    }
}

/// Direct links to other nodes over UDP and serial radios. Off by default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LinksConfig {
    pub enabled: bool,
    /// This node's private key, made with `octopai-cli links device-key`.
    pub device_key_file: Option<PathBuf>,
    /// The fleet's public key, made with `octopai-cli links fleet-key`.
    pub fleet_public_file: Option<PathBuf>,
    /// Folder with one certificate (`*.json`) per enrolled device. Read again every 5 seconds;
    /// deleting a file removes the device.
    pub certificates_dir: Option<PathBuf>,
    /// Which published events to carry, in both directions. `*` and `**` work as in
    /// `GET /api/v1/mesh/events`.
    pub key_exprs: Vec<String>,
    /// Forward traffic between other enrolled devices.
    pub relay: bool,
    /// How long to repeat an event until the other node acknowledges it, in seconds.
    pub reliable_secs: u64,
    pub udp: Vec<UdpLinkConfig>,
    pub serial: Vec<SerialLinkConfig>,
}

impl Default for LinksConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            device_key_file: None,
            fleet_public_file: None,
            certificates_dir: None,
            key_exprs: Vec::new(),
            relay: true,
            reliable_secs: 5,
            udp: Vec::new(),
            serial: Vec::new(),
        }
    }
}

/// One UDP link. Set either `targets` or `multicast`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UdpLinkConfig {
    pub name: String,
    /// Address and port to receive on.
    pub bind: String,
    /// Addresses to send to: single devices or a broadcast address.
    pub targets: Vec<String>,
    /// IPv4 multicast group to join and send to, on the port of `bind`.
    pub multicast: Option<String>,
    /// The working link with the lowest cost is preferred.
    pub cost: u32,
}

impl Default for UdpLinkConfig {
    fn default() -> Self {
        Self {
            name: "udp".into(),
            bind: String::new(),
            targets: Vec::new(),
            multicast: None,
            cost: 10,
        }
    }
}

/// One serial port with a modem that passes bytes through.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SerialLinkConfig {
    pub name: String,
    /// Such as `/dev/ttyUSB0` or `COM3`.
    pub path: PathBuf,
    pub baud: u32,
    /// Largest packet, without 10 bytes of framing. Choose it to fit what the modem sends at once.
    pub packet_bytes: usize,
    /// Most bytes to send per second. Set it to what the modem and the local rules on time on
    /// air allow.
    pub bytes_per_second: u32,
    /// How often to check each device over this link, in seconds. The link counts as down after
    /// three checks without an answer.
    pub probe_secs: u64,
    pub cost: u32,
}

impl Default for SerialLinkConfig {
    fn default() -> Self {
        Self {
            name: "serial".into(),
            path: PathBuf::new(),
            baud: 57_600,
            packet_bytes: 200,
            bytes_per_second: 0,
            probe_secs: 30,
            cost: 100,
        }
    }
}

impl LinksConfig {
    fn validate(&self) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        for (name, path) in [
            ("device_key_file", &self.device_key_file),
            ("fleet_public_file", &self.fleet_public_file),
            ("certificates_dir", &self.certificates_dir),
        ] {
            if path.as_ref().is_none_or(|p| p.as_os_str().is_empty()) {
                bail!("links.{name} must be set when links are enabled");
            }
        }
        for pattern in &self.key_exprs {
            octopai_fabric::validate_key_expr(pattern, true)
                .map_err(|e| anyhow::anyhow!("links.key_exprs entry '{pattern}': {e}"))?;
        }
        if !(1..=300).contains(&self.reliable_secs) {
            bail!("links.reliable_secs must be between 1 and 300");
        }
        if self.udp.is_empty() && self.serial.is_empty() {
            bail!("links are enabled but there is no [[links.udp]] or [[links.serial]] section");
        }
        let mut names = std::collections::HashSet::new();
        let all = self.udp.iter().map(|l| &l.name);
        for name in all.chain(self.serial.iter().map(|l| &l.name)) {
            if name.is_empty() || !names.insert(name) {
                bail!("links need different names that are not empty; check '{name}'");
            }
        }
        for udp in &self.udp {
            let name = &udp.name;
            let Ok(bind) = udp.bind.parse::<std::net::SocketAddr>() else {
                bail!("link '{name}': bind must be an address and port, such as 0.0.0.0:7400");
            };
            for target in &udp.targets {
                let usable = target
                    .parse::<std::net::SocketAddr>()
                    .is_ok_and(|t| t.port() != 0 && t.is_ipv4() == bind.is_ipv4());
                if !usable {
                    bail!(
                        "link '{name}': target '{target}' must be an IP address and port, of the \
                         same IP version as bind"
                    );
                }
            }
            match &udp.multicast {
                Some(_) if !udp.targets.is_empty() => {
                    bail!("link '{name}': set targets or multicast, not both")
                }
                Some(group) => {
                    let ok = group
                        .parse::<std::net::Ipv4Addr>()
                        .is_ok_and(|g| g.is_multicast());
                    if !ok || !bind.is_ipv4() || bind.port() == 0 {
                        bail!(
                            "link '{name}': multicast needs an IPv4 group (224.0.0.0 to \
                             239.255.255.255) and an IPv4 bind address with a port"
                        );
                    }
                }
                None if udp.targets.is_empty() => {
                    bail!("link '{name}': set targets or multicast")
                }
                None => {}
            }
        }
        let mut paths = std::collections::HashSet::new();
        for serial in &self.serial {
            let name = &serial.name;
            if !paths.insert(&serial.path) {
                bail!("link '{name}': another link already uses this port");
            }
            if serial.path.as_os_str().is_empty() || serial.baud == 0 {
                bail!("link '{name}': set path and baud");
            }
            if !(20..=4_096).contains(&serial.packet_bytes) {
                bail!("link '{name}': packet_bytes must be between 20 and 4096");
            }
            if serial.bytes_per_second < 5 {
                bail!("link '{name}': set bytes_per_second to what the modem can send, at least 5");
            }
            if !(1..=3_600).contains(&serial.probe_secs) {
                bail!("link '{name}': probe_secs must be between 1 and 3600");
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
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
#[serde(default, deny_unknown_fields)]
pub struct SecurityConfig {
    pub allowed_origins: Vec<String>,
    pub trusted_proxies: Vec<String>,
    pub session_ttl_seconds: i64,
    pub session_idle_seconds: i64,
    pub rate_limit_per_minute: u32,
    pub auth_rate_limit_per_minute: u32,
    pub allow_private_upstreams: bool,
    pub allow_public_registration: bool,
    /// Most workspaces that may be created through public registration. Registration returns
    /// `403` once this many self-registered workspaces exist.
    pub max_registered_workspaces: u32,
    pub force_secure_cookies: bool,
    /// Most live event streams and voice sockets across all users.
    pub max_streams_total: u32,
    /// Most live event streams and voice sockets for one user.
    pub max_streams_per_user: u32,
    /// How often an open stream re-checks that its session or API key is still valid, in seconds.
    pub stream_recheck_seconds: u64,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            allowed_origins: vec![
                "http://127.0.0.1:8080".into(),
                "http://localhost:8080".into(),
                "http://127.0.0.1:5173".into(),
            ],
            trusted_proxies: Vec::new(),
            session_ttl_seconds: 28_800,
            session_idle_seconds: 3_600,
            rate_limit_per_minute: 240,
            auth_rate_limit_per_minute: 30,
            allow_private_upstreams: false,
            allow_public_registration: false,
            max_registered_workspaces: 100,
            force_secure_cookies: false,
            max_streams_total: 256,
            max_streams_per_user: 8,
            stream_recheck_seconds: 30,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TlsConfig {
    pub cert_path: Option<PathBuf>,
    pub key_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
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
#[serde(default, deny_unknown_fields)]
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
        cfg.apply_env()?;
        Ok(cfg)
    }

    pub fn apply_env(&mut self) -> Result<()> {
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
        if let Ok(v) = std::env::var("OCTOPAI_TRUSTED_PROXIES") {
            let list: Vec<String> = v
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            if !list.is_empty() {
                self.security.trusted_proxies = list;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_ALLOW_PRIVATE_UPSTREAMS") {
            if let Some(b) = parse_bool_env("OCTOPAI_ALLOW_PRIVATE_UPSTREAMS", &v)? {
                self.security.allow_private_upstreams = b;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_ALLOW_PUBLIC_REGISTRATION") {
            if let Some(b) = parse_bool_env("OCTOPAI_ALLOW_PUBLIC_REGISTRATION", &v)? {
                self.security.allow_public_registration = b;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_RATE_LIMIT_PER_MINUTE") {
            if let Some(n) = parse_u32_env("OCTOPAI_RATE_LIMIT_PER_MINUTE", &v)? {
                self.security.rate_limit_per_minute = n;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_AUTH_RATE_LIMIT_PER_MINUTE") {
            if let Some(n) = parse_u32_env("OCTOPAI_AUTH_RATE_LIMIT_PER_MINUTE", &v)? {
                self.security.auth_rate_limit_per_minute = n;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_MAX_REGISTERED_WORKSPACES") {
            if let Some(n) = parse_u32_env("OCTOPAI_MAX_REGISTERED_WORKSPACES", &v)? {
                self.security.max_registered_workspaces = n;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_MAX_STREAMS_TOTAL") {
            if let Some(n) = parse_u32_env("OCTOPAI_MAX_STREAMS_TOTAL", &v)? {
                self.security.max_streams_total = n;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_MAX_STREAMS_PER_USER") {
            if let Some(n) = parse_u32_env("OCTOPAI_MAX_STREAMS_PER_USER", &v)? {
                self.security.max_streams_per_user = n;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_STREAM_RECHECK_SECONDS") {
            if !v.trim().is_empty() {
                self.security.stream_recheck_seconds =
                    v.trim().parse::<u64>().with_context(|| {
                        "invalid OCTOPAI_STREAM_RECHECK_SECONDS; set an integer 1..=3600"
                    })?;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_FORCE_SECURE_COOKIES") {
            if let Some(b) = parse_bool_env("OCTOPAI_FORCE_SECURE_COOKIES", &v)? {
                self.security.force_secure_cookies = b;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_MEMORY_SHARING") {
            if !v.trim().is_empty() {
                self.providers.memory_sharing = MemorySharing::parse(&v).ok_or_else(|| {
                    anyhow::anyhow!(
                        "invalid OCTOPAI_MEMORY_SHARING '{}'; set to none, local_only, or all",
                        v.trim()
                    )
                })?;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_MAX_REFERENCE_CHARS") {
            if !v.trim().is_empty() {
                self.providers.max_reference_chars =
                    v.trim().parse::<usize>().with_context(|| {
                        "invalid OCTOPAI_MAX_REFERENCE_CHARS; set an integer 0..=100000"
                    })?;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_MAX_OUTPUT_TOKENS") {
            if !v.trim().is_empty() {
                self.providers.max_output_tokens = v.trim().parse::<u32>().with_context(|| {
                    "invalid OCTOPAI_MAX_OUTPUT_TOKENS; set an integer 1..=32768"
                })?;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_EXECUTE_TIMEOUT_SECS") {
            if !v.trim().is_empty() {
                self.providers.execute_timeout_secs =
                    v.trim().parse::<u64>().with_context(|| {
                        "invalid OCTOPAI_EXECUTE_TIMEOUT_SECS; set a positive integer in seconds"
                    })?;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_DAILY_SPEND_LIMIT_USD_MICROS") {
            if !v.trim().is_empty() {
                self.providers.daily_spend_limit_usd_micros =
                    v.trim().parse::<i64>().with_context(|| {
                        "invalid OCTOPAI_DAILY_SPEND_LIMIT_USD_MICROS; set a whole number of millionths of a US dollar (0 for no limit)"
                    })?;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_BACKGROUND_SLOTS") {
            if !v.trim().is_empty() {
                self.background.slots = v
                    .trim()
                    .parse::<u32>()
                    .with_context(|| "invalid OCTOPAI_BACKGROUND_SLOTS; set an integer 1..=256")?;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_BACKGROUND_EXECUTE_TIMEOUT_SECS") {
            if !v.trim().is_empty() {
                self.background.execute_timeout_secs =
                    v.trim().parse::<u64>().with_context(|| {
                        "invalid OCTOPAI_BACKGROUND_EXECUTE_TIMEOUT_SECS; set an integer 1..=3600"
                    })?;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_REVIEW_REFUND_ON_REJECT") {
            if let Some(b) = parse_bool_env("OCTOPAI_REVIEW_REFUND_ON_REJECT", &v)? {
                self.review.refund_on_reject = b;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_REVIEW_DEFAULT_REVIEWERS") {
            if !v.trim().is_empty() {
                self.review.default_reviewers = v
                    .trim()
                    .parse::<u8>()
                    .with_context(|| "invalid OCTOPAI_REVIEW_DEFAULT_REVIEWERS; set 1, 2, or 3")?;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_REVIEW_TIMEOUT_SECS") {
            if !v.trim().is_empty() {
                self.review.timeout_secs = v.trim().parse::<u64>().with_context(|| {
                    "invalid OCTOPAI_REVIEW_TIMEOUT_SECS; set a positive integer in seconds"
                })?;
            }
        }
        for (name, slot) in [
            (
                "OCTOPAI_TRUST_COMPLETED_DELTA",
                &mut self.trust.completed_delta,
            ),
            (
                "OCTOPAI_TRUST_APPROVED_DELTA",
                &mut self.trust.approved_delta,
            ),
            (
                "OCTOPAI_TRUST_REJECTED_DELTA",
                &mut self.trust.rejected_delta,
            ),
            ("OCTOPAI_TRUST_SLASH_DELTA", &mut self.trust.slash_delta),
            ("OCTOPAI_TRUST_MIN", &mut self.trust.min),
            ("OCTOPAI_TRUST_MAX", &mut self.trust.max),
            (
                "OCTOPAI_TRUST_REHABILITATE_FLOOR",
                &mut self.trust.rehabilitate_floor,
            ),
        ] {
            if let Ok(v) = std::env::var(name) {
                if !v.trim().is_empty() {
                    *slot = v
                        .trim()
                        .parse::<f64>()
                        .with_context(|| format!("invalid {name}; set a decimal number"))?;
                }
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_TRUST_FREE_REJECTIONS_PER_DAY") {
            if !v.trim().is_empty() {
                self.trust.free_rejections_per_day =
                    v.trim().parse::<u32>().with_context(|| {
                        "invalid OCTOPAI_TRUST_FREE_REJECTIONS_PER_DAY; set an integer of 0 or more"
                    })?;
            }
        }
        if let Ok(v) = std::env::var("OCTOPAI_LINKS_ENABLED") {
            if let Some(b) = parse_bool_env("OCTOPAI_LINKS_ENABLED", &v)? {
                self.links.enabled = b;
            }
        }
        Ok(())
    }

    /// Fail-closed validation of configuration invariants (e.g. partial TLS configuration).
    pub fn validate(&self) -> Result<()> {
        if self.tls.cert_path.is_some() != self.tls.key_path.is_some() {
            bail!("both tls.cert_path and tls.key_path must be configured together");
        }
        if self.security.session_ttl_seconds < 60 || self.security.session_idle_seconds < 60 {
            bail!("session_ttl_seconds and session_idle_seconds must be at least 60");
        }
        if self.security.rate_limit_per_minute == 0 || self.security.auth_rate_limit_per_minute == 0
        {
            bail!(
                "security.rate_limit_per_minute and security.auth_rate_limit_per_minute must be at least 1; \
                 0 would reject every request"
            );
        }
        for entry in &self.security.trusted_proxies {
            if let Err(why) = check_trusted_proxy(entry) {
                bail!("security.trusted_proxies entry '{entry}' {why}");
            }
        }
        if self.security.max_streams_total == 0 || self.security.max_streams_per_user == 0 {
            bail!(
                "security.max_streams_total and security.max_streams_per_user must be at least 1"
            );
        }
        if !(1..=3_600).contains(&self.security.stream_recheck_seconds) {
            bail!("security.stream_recheck_seconds must be between 1 and 3600");
        }
        if self.memory.working_budget_tokens < 64 {
            bail!("memory.working_budget_tokens must be at least 64");
        }
        if !(1..=3).contains(&self.review.default_reviewers) {
            bail!("review.default_reviewers must be 1, 2, or 3");
        }
        if !(1..=32_768).contains(&self.providers.max_output_tokens) {
            bail!("providers.max_output_tokens must be between 1 and 32768");
        }
        if self.providers.daily_spend_limit_usd_micros < 0 {
            bail!("providers.daily_spend_limit_usd_micros must be 0 (no limit) or more");
        }
        if self.providers.max_reference_chars > 100_000 {
            bail!("providers.max_reference_chars must be at most 100000");
        }
        let (exec, rev) = (
            self.providers.execute_timeout_secs,
            self.review.timeout_secs,
        );
        if exec == 0 || rev == 0 || exec.saturating_add(rev) > 58 {
            bail!(
                "providers.execute_timeout_secs ({exec}) + review.timeout_secs ({rev}) must be 2..=58 so a reviewed task \
                 answers within the 60 s request timeout; lower one of them"
            );
        }
        if !(1..=256).contains(&self.background.slots) {
            bail!("background.slots must be between 1 and 256");
        }
        if !(1..=3_600).contains(&self.background.execute_timeout_secs) {
            bail!("background.execute_timeout_secs must be between 1 and 3600");
        }
        self.trust.validate()?;
        self.links.validate()?;
        Ok(())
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
    /// - Non-production: uses `OCTOPAI_MASTER_KEY` if set, otherwise generates a random CSPRNG
    ///   key persisted at `<data_dir>/.dev_master_key` (`0600` inside `0700` `data_dir`) so local
    ///   dev restarts can reopen sealed arm keys (never a hardcoded literal!).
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
            "OCTOPAI_MASTER_KEY is not set; generating a random instance-isolated development key \
             persisted at {}. Set OCTOPAI_MASTER_KEY via a secret manager for production and horizontal scaling.",
            key_file.display()
        );
        let hex_key = octopai_crypto::random_hex(32);
        std::fs::create_dir_all(&self.node.data_dir)?;
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            let _ = std::fs::set_permissions(
                &self.node.data_dir,
                std::fs::Permissions::from_mode(0o700),
            );
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&key_file)?;
            f.write_all(hex_key.as_bytes())?;
            let _ = std::fs::set_permissions(&key_file, std::fs::Permissions::from_mode(0o600));
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&key_file, &hex_key)?;
        }
        SecretBox::from_hex(&hex_key).map_err(|e| anyhow::anyhow!("{e}"))
    }
}

/// Parse one `security.trusted_proxies` entry: a bare IP address or an `address/prefix` range.
/// Returns the network address and prefix length, or `None` if the entry is not acceptable. See
/// [`check_trusted_proxy`] for the rules and the reason an entry is refused.
pub fn parse_trusted_proxy(entry: &str) -> Option<(std::net::IpAddr, u8)> {
    check_trusted_proxy(entry).ok()
}

/// Check one `security.trusted_proxies` entry and return its network address and prefix length,
/// or a message saying what is wrong and what was probably meant.
///
/// * The prefix must be plain digits with no sign, spaces, or leading zeros.
/// * The address must be the network address: no bits set beyond the prefix. `10.0.0.1/8` is
///   refused (write `10.0.0.0/8`), so a typo cannot quietly widen what is trusted.
/// * An IPv4-mapped address (`::ffff:a.b.c.d`) needs a prefix of /96 or longer and is returned as
///   the IPv4 address or range it stands for, so it matches IPv4 peers however the socket reports
///   them. With a shorter prefix it would cover far more than the IPv4 range it names.
/// * Other IPv6 ranges (including `::/0` and `::/64`) match IPv6 peers only and do not cover
///   IPv4 peers; list `0.0.0.0/0` or `::ffff:0:0/96` explicitly if you mean all IPv4 addresses.
pub fn check_trusted_proxy(entry: &str) -> std::result::Result<(std::net::IpAddr, u8), String> {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    let entry = entry.trim();
    let (addr, prefix_text) = match entry.split_once('/') {
        Some((a, p)) => (a, Some(p)),
        None => (entry, None),
    };
    let ip: IpAddr = addr.parse().map_err(|_| {
        "is not an IP address or CIDR range (examples: 10.0.0.5, 10.0.0.0/8, fd00::/8)".to_string()
    })?;
    let max: u8 = if ip.is_ipv4() { 32 } else { 128 };
    let prefix = match prefix_text {
        None => max,
        Some(p) => {
            let plain = !p.is_empty()
                && p.len() <= 3
                && p.bytes().all(|b| b.is_ascii_digit())
                && (p == "0" || !p.starts_with('0'));
            match p.parse::<u8>().ok().filter(|n| plain && *n <= max) {
                Some(n) => n,
                None => {
                    return Err(format!(
                        "has prefix length '{p}'; write a whole number from 0 to {max} with no sign, spaces, or leading zeros"
                    ))
                }
            }
        }
    };
    let v4_net = |v4: Ipv4Addr, p: u8| -> Ipv4Addr {
        let mask = if p == 0 {
            0
        } else {
            u32::MAX << (32 - u32::from(p))
        };
        Ipv4Addr::from(u32::from(v4) & mask)
    };
    let (ip, prefix) = match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) if prefix < 96 => {
                let meant = if prefix <= 32 {
                    format!("{}/{prefix}", v4_net(v4, prefix))
                } else {
                    format!("{v4}/N (the same range is ::ffff:{v4}/(96+N))")
                };
                return Err(format!(
                    "is an IPv4-mapped address with a prefix shorter than /96, which would trust far more than an IPv4 range; did you mean {meant}?"
                ));
            }
            Some(v4) => (IpAddr::V4(v4), prefix - 96),
            None => (ip, prefix),
        },
        IpAddr::V4(_) => (ip, prefix),
    };
    let network = match ip {
        IpAddr::V4(v4) => IpAddr::V4(v4_net(v4, prefix)),
        IpAddr::V6(v6) => {
            let mask = if prefix == 0 {
                0
            } else {
                u128::MAX << (128 - u32::from(prefix))
            };
            IpAddr::V6(Ipv6Addr::from(u128::from(v6) & mask))
        }
    };
    if network != ip {
        let suggestion = if matches!(ip, IpAddr::V6(v6) if v6.is_loopback()) && prefix < 128 {
            "::1".to_string()
        } else {
            format!("{network}/{prefix}")
        };
        return Err(format!(
            "has address bits set beyond its /{prefix} prefix; did you mean {suggestion}?"
        ));
    }
    Ok((ip, prefix))
}

fn parse_u32_env(name: &str, v: &str) -> Result<Option<u32>> {
    let t = v.trim();
    if t.is_empty() {
        return Ok(None);
    }
    match t.parse::<u32>() {
        Ok(n) => Ok(Some(n)),
        Err(_) => bail!("invalid {name} '{t}'; set a whole number"),
    }
}

fn parse_bool_env(name: &str, v: &str) -> Result<Option<bool>> {
    match v.trim().to_ascii_lowercase().as_str() {
        "" => Ok(None),
        "1" | "true" | "yes" => Ok(Some(true)),
        "0" | "false" | "no" => Ok(Some(false)),
        other => bail!("invalid {name} '{other}'; set true or false"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_load_toml_validate_and_helpers() {
        let dir =
            std::env::temp_dir().join(format!("octopai_cfg_{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let toml_path = dir.join("test.toml");
        std::fs::write(
            &toml_path,
            r#"
[node]
id = "node-test"
fabric_name = "test-mesh"
environment = "staging"
bind = "127.0.0.1:9090"
public_url = "https://mesh.example.org/"
data_dir = "/tmp/octo-test"

[security]
allowed_origins = ["https://mesh.example.org"]
session_ttl_seconds = 3600
session_idle_seconds = 900
force_secure_cookies = true

[memory]
working_budget_tokens = 2048
"#,
        )
        .unwrap();
        let cfg = AppConfig::load(Some(&toml_path)).unwrap();
        assert!(cfg.validate().is_ok());
        assert_eq!(cfg.node.id, "node-test");
        assert!(!cfg.is_production());
        assert!(!cfg.tls_enabled());
        assert!(cfg.secure_cookies());
        assert_eq!(cfg.effective_public_url(), "https://mesh.example.org");

        // Partial TLS config must fail closed
        let mut bad_tls = cfg.clone();
        bad_tls.tls.cert_path = Some(PathBuf::from("/etc/tls.crt"));
        assert!(bad_tls.validate().is_err());

        // Invalid session TTL / working budget fail validation
        let mut bad_ttl = cfg.clone();
        bad_ttl.security.session_ttl_seconds = 10;
        assert!(bad_ttl.validate().is_err());

        let mut bad_mem = cfg.clone();
        bad_mem.memory.working_budget_tokens = 16;
        assert!(bad_mem.validate().is_err());

        // Invalid reviewer count and timeout sum (> 58 s) fail validation
        let mut bad_rev = cfg.clone();
        bad_rev.review.default_reviewers = 4;
        assert!(bad_rev.validate().is_err());
        let mut bad_timeout = cfg.clone();
        bad_timeout.providers.execute_timeout_secs = 40;
        bad_timeout.review.timeout_secs = 25;
        assert!(bad_timeout.validate().is_err());

        type Change = fn(&mut TrustConfig);
        let set: [(&str, Change); 8] = [
            ("completed_delta", |t| t.completed_delta = -0.1),
            ("approved_delta", |t| t.approved_delta = f64::NAN),
            ("rejected_delta", |t| t.rejected_delta = 0.05),
            ("slash_delta", |t| t.slash_delta = -1.5),
            ("trust.min", |t| t.min = 0.999),
            ("trust.max", |t| t.max = 1.1),
            ("rehabilitate_floor", |t| t.rehabilitate_floor = 0.05),
            ("rehabilitate_floor", |t| t.max = 0.7),
        ];
        for (name, change) in set {
            let mut bad = AppConfig::default();
            change(&mut bad.trust);
            let err = bad.validate().unwrap_err().to_string();
            assert!(err.contains(name), "{name}: {err}");
        }
        assert_eq!(
            MemorySharing::parse("local_only"),
            Some(MemorySharing::LocalOnly)
        );
        assert_eq!(MemorySharing::parse("off"), None);

        // Non-production dev master key generation & reload roundtrip
        let mut dev_cfg = AppConfig::default();
        dev_cfg.node.data_dir = dir.join("data");
        if std::env::var("OCTOPAI_MASTER_KEY").is_err() {
            let sb1 = dev_cfg.resolve_master_key().unwrap();
            let ct = sb1.seal(b"secret", b"aad").unwrap();
            let sb2 = dev_cfg.resolve_master_key().unwrap();
            assert_eq!(sb2.open(&ct, b"aad").unwrap().as_slice(), b"secret");
        }

        // Default public URL uses scheme from TLS setting
        let mut https_cfg = AppConfig::default();
        https_cfg.tls.cert_path = Some(PathBuf::from("c.pem"));
        https_cfg.tls.key_path = Some(PathBuf::from("k.pem"));
        assert!(https_cfg.tls_enabled());
        assert!(https_cfg.effective_public_url().starts_with("https://"));

        // Production config file in repo parses cleanly
        let prod = AppConfig::load(Some(Path::new("../../config/production.toml")));
        assert!(prod.is_ok(), "production.toml must parse: {prod:?}");
        let prod = prod.unwrap();
        assert!(prod.validate().is_ok());
        assert_eq!(prod.trust, TrustConfig::default());
        let local = AppConfig::load(Some(Path::new("../../config/local_mesh.toml")));
        assert!(local.is_ok(), "local_mesh.toml must parse: {local:?}");
        let local = local.unwrap();
        assert!(local.validate().is_ok());
        assert_eq!(local.trust, TrustConfig::default());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn links_config_is_off_by_default_and_checked_when_on() {
        assert!(!AppConfig::default().links.enabled);
        let good = r#"
            [links]
            enabled = true
            device_key_file = "device.key"
            fleet_public_file = "fleet.json"
            certificates_dir = "certificates"
            key_exprs = ["fleet/**"]
            [[links.udp]]
            name = "wifi"
            bind = "0.0.0.0:7400"
            targets = ["192.0.2.7:7400"]
            [[links.udp]]
            name = "group"
            bind = "0.0.0.0:7401"
            multicast = "239.1.2.3"
            [[links.serial]]
            name = "lora"
            path = "/dev/ttyUSB0"
            bytes_per_second = 100
        "#;
        let parse = |text: &str| toml::from_str::<AppConfig>(text).unwrap();
        parse(good).validate().unwrap();

        for (from, to, reason) in [
            (r#"device_key_file = "device.key""#, "", "device_key_file"),
            (
                r#"fleet_public_file = "fleet.json""#,
                "",
                "fleet_public_file",
            ),
            (r#""certificates""#, r#""""#, "certificates_dir"),
            ("fleet/**", "/bad", "key_exprs"),
            ("key_exprs", "reliable_secs = 0\nkey_exprs", "reliable_secs"),
            (r#""group""#, r#""wifi""#, "different names"),
            ("0.0.0.0:7400", "0.0.0.0", "bind"),
            ("192.0.2.7:7400", "raider.local:7400", "raider.local"),
            ("192.0.2.7:7400", "192.0.2.7:0", "192.0.2.7:0"),
            ("192.0.2.7:7400", "[::1]:7400", "same IP version"),
            (r#"["192.0.2.7:7400"]"#, "[]", "set targets or multicast"),
            ("239.1.2.3", "10.1.2.3", "IPv4 group"),
            (
                "multicast",
                "targets = [\"192.0.2.7:1\"]\nmulticast",
                "not both",
            ),
            (r#""/dev/ttyUSB0""#, r#""""#, "path and baud"),
            ("bytes_per_second = 100", "", "bytes_per_second"),
            (
                "bytes_per_second = 100",
                "bytes_per_second = 100\npacket_bytes = 10",
                "packet_bytes",
            ),
            (
                "bytes_per_second = 100",
                "bytes_per_second = 100\nprobe_secs = 0",
                "probe_secs",
            ),
        ] {
            assert!(good.contains(from), "{from}");
            let bad = parse(&good.replacen(from, to, 1));
            let error = bad.validate().expect_err(reason).to_string();
            assert!(error.contains(reason), "{reason}: {error}");
            // The same mistakes do not matter while links are off.
            let mut off = bad;
            off.links.enabled = false;
            off.validate().unwrap();
        }
        let mut twice = parse(good);
        let mut second = twice.links.serial[0].clone();
        second.name = "lora-2".into();
        twice.links.serial.push(second);
        assert!(twice.validate().is_err(), "one port cannot serve two links");
        let misspelt = good.replacen("key_exprs", "key_expr", 1);
        assert!(toml::from_str::<AppConfig>(&misspelt).is_err());
        let mut none = parse(good);
        none.links.udp.clear();
        none.links.serial.clear();
        assert!(none.validate().is_err());
    }

    #[test]
    fn config_rejects_unknown_top_level_and_nested_keys() {
        for bad in [
            "unknown_top = true\n",
            "[unknown_section]\nfoo = 1\n",
            "[node]\nid = \"n\"\nbin_addr = \"127.0.0.1:8080\"\n",
            "[security]\nallow_public_reg = true\n",
            "[tls]\ncert = \"a.pem\"\n",
            "[memory]\nbudget = 1024\n",
            "[voice]\nbudget = 300\n",
            "[providers]\nmax_tokens = 512\n",
            "[review]\nreviewers = 2\n",
            "[background]\nmax_slots = 8\n",
            "[trust]\nreject_delta = -0.02\n",
        ] {
            let err = toml::from_str::<AppConfig>(bad)
                .expect_err(&format!("must reject unknown key in:\n{bad}"));
            assert!(
                err.to_string().contains("unknown field"),
                "unexpected error for {bad}: {err}"
            );
        }
    }
}
