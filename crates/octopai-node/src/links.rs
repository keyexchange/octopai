//! Direct links to other nodes: carries chosen mesh events over UDP and serial radios.
//!
//! Off unless `[links] enabled = true`. The list of devices is a folder of certificates. It is
//! read again every few seconds, so adding, renewing or deleting a file takes effect without a
//! restart.

use crate::config::{LinksConfig, UdpLinkConfig};
use crate::db::DEFAULT_WORKSPACE;
use crate::state::{MeshEvent, SharedState};
use anyhow::{bail, Context, Result};
use octopai_crypto::blake3_hex;
use octopai_fabric::{key_expr_matches, validate_key_expr};
use octopai_link::{
    Certificate, DeviceId, DeviceKey, EnrolError, FleetPublic, Inbox, Link, LinkProfile, Mesh,
    MeshConfig, Node, Priority, Received, RelayLimits, Role, SendError, StreamLink, UdpLink,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, OwnedSemaphorePermit, Semaphore};

/// Type of the events that arrived over a link. Only events of type `mesh` are sent out, so
/// nothing travels in circles. Users publish those, and the node does for WebAssembly runs.
pub const LINK_EVENT: &str = "link";
const PUBLISHED_EVENT: &str = "mesh";

/// How often the folder of certificates is read.
const REFRESH: Duration = Duration::from_secs(5);
/// Events on their way to one device at a time. More are dropped and counted.
const IN_FLIGHT: usize = 256;
/// Events accepted from one device per minute. The sender is not told about refused ones.
const RECEIVED_PER_MINUTE: u32 = 600;

/// An event as it travels between nodes.
#[derive(Serialize, Deserialize)]
struct Carried {
    key_expr: String,
    payload: Value,
}

#[derive(Default)]
struct Counters {
    delivered: AtomicU64,
    undelivered: AtomicU64,
    /// Events of any kind that came too fast to look at.
    missed: AtomicU64,
    too_large: AtomicU64,
    received: AtomicU64,
    refused: AtomicU64,
}

/// The node's links while it runs.
pub struct LinkService {
    mesh: Mesh,
    counters: Arc<Counters>,
}

impl LinkService {
    /// The answer to `GET /api/v1/links` while links are on.
    pub fn status(&self, config: &LinksConfig) -> Value {
        let ms = |d: Duration| d.as_secs_f64() * 1_000.0;
        let own = self.mesh.id();
        let name = self
            .mesh
            .certificates()
            .into_iter()
            .find(|c| c.id() == own)
            .map(|c| c.name);
        let peers: Vec<Value> = self
            .mesh
            .status()
            .into_iter()
            .map(|p| {
                let links: Vec<Value> = p
                    .links
                    .into_iter()
                    .map(|l| {
                        json!({
                            "link": l.link,
                            "up": l.up,
                            "round_trip_ms": l.round_trip.map(ms),
                            "loss": l.loss,
                        })
                    })
                    .collect();
                json!({
                    "name": p.name,
                    "id": p.id.to_string(),
                    "role": p.role.as_str(),
                    "certificate_expires": p.certificate_expires,
                    "connected": p.connected,
                    "via_relay": p.via_relay,
                    "last_heard_ms": p.last_heard.map(ms),
                    "links": links,
                })
            })
            .collect();
        let n = |c: &AtomicU64| c.load(Ordering::Relaxed);
        json!({
            "enabled": true,
            "device": { "id": own.to_string(), "name": name },
            "key_exprs": config.key_exprs,
            "peers": peers,
            "events": {
                "delivered": n(&self.counters.delivered),
                "undelivered": n(&self.counters.undelivered),
                "missed": n(&self.counters.missed),
                "too_large": n(&self.counters.too_large),
                "received": n(&self.counters.received),
                "refused": n(&self.counters.refused),
            },
        })
    }
}

/// Start the links if they are configured. Fails if a file is missing or a socket cannot be
/// opened, so that a mistake shows at startup. A serial port that is not there is tried again
/// later instead, since it may be plugged in at any time.
pub async fn start(state: &SharedState) -> Result<()> {
    let config = state.config.links.clone();
    if !config.enabled {
        return Ok(());
    }
    let need = |path: &Option<PathBuf>, name: &str| {
        path.clone()
            .with_context(|| format!("links.{name} must be set"))
    };
    if config.key_exprs.is_empty() {
        tracing::warn!("links.key_exprs is empty, so no events are carried");
    }
    let key = read_device_key(&need(&config.device_key_file, "device_key_file")?)?;
    let fleet = read_json(&need(&config.fleet_public_file, "fleet_public_file")?)?;
    let folder = need(&config.certificates_dir, "certificates_dir")?;

    let mut links: Vec<Box<dyn Link>> = Vec::new();
    for udp in &config.udp {
        let link = open_udp(udp)
            .await
            .with_context(|| format!("cannot open link '{}'", udp.name))?;
        links.push(link.boxed());
    }
    for serial in &config.serial {
        let profile = LinkProfile {
            cost: serial.cost,
            probe_every: Duration::from_secs(serial.probe_secs),
            ..LinkProfile::slow(&serial.name, serial.bytes_per_second)
        };
        let link = StreamLink::serial_port(profile, serial.packet_bytes, &serial.path, serial.baud);
        links.push(link.boxed());
    }

    let mesh_config = MeshConfig {
        relay: RelayLimits {
            enabled: config.relay,
            ..RelayLimits::default()
        },
        reliable_for: Duration::from_secs(config.reliable_secs),
        ..MeshConfig::default()
    };
    let own = key.id();
    let (mesh, inbox) = Mesh::start_with(Node::new(key), links, mesh_config);
    let mut list = DeviceList::new(folder, fleet, own);
    // Deleting the node's own certificate stops its links. That has to survive a restart, so the
    // node starts removed, and its certificate in the folder enrols it again, now or later.
    mesh.revoke(&own);
    list.refresh(&mesh)?;
    if !mesh.certificates().iter().any(|c| c.id() == own) {
        tracing::warn!(
            device = %own,
            "this node has no valid certificate of its own, so its links stay off until one is added"
        );
    }

    let counters = Arc::new(Counters::default());
    let service = LinkService {
        mesh: mesh.clone(),
        counters: counters.clone(),
    };
    if state.links.set(service).is_err() {
        bail!("the links are already running");
    }
    let work = run(
        state.clone(),
        state.events_tx.subscribe(),
        mesh,
        inbox,
        list,
        counters,
    );
    let st = state.clone();
    tokio::spawn(async move {
        tokio::select! {
            () = st.shutdown_requested() => {}
            () = work => {}
        }
    });
    Ok(())
}

async fn run(
    state: SharedState,
    events: broadcast::Receiver<MeshEvent>,
    mesh: Mesh,
    inbox: Inbox,
    list: DeviceList,
    counters: Arc<Counters>,
) {
    tokio::join!(
        send_events(&state, events, &mesh, &counters),
        receive_events(&state, inbox, &counters),
        keep_list(list, &mesh),
    );
}

async fn open_udp(config: &UdpLinkConfig) -> Result<UdpLink> {
    let bind: SocketAddr = config.bind.parse().context("invalid bind address")?;
    let link = if let Some(group) = &config.multicast {
        let SocketAddr::V4(bind) = bind else {
            bail!("multicast needs an IPv4 bind address");
        };
        let group: Ipv4Addr = group.parse().context("invalid multicast group")?;
        UdpLink::multicast(&config.name, group, bind.port(), *bind.ip()).await?
    } else {
        let targets = config
            .targets
            .iter()
            .map(|t| t.parse().with_context(|| format!("invalid target '{t}'")))
            .collect::<Result<Vec<SocketAddr>>>()?;
        UdpLink::bind(&config.name, bind, targets).await?
    };
    let profile = LinkProfile {
        cost: config.cost,
        ..LinkProfile::fast(&config.name)
    };
    Ok(link.with_profile(profile))
}

fn read(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_str(&read(path)?).with_context(|| format!("cannot use {}", path.display()))
}

/// Read a device key as written by `octopai-cli links device-key`.
pub fn read_device_key(path: &Path) -> Result<DeviceKey> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(path) {
            if meta.permissions().mode() & 0o077 != 0 {
                tracing::warn!(
                    path = %path.display(),
                    "other users can read this device key; set its mode to 600"
                );
            }
        }
    }
    let text = read(path)?;
    let mut secret = [0u8; 32];
    hex::decode_to_slice(text.trim(), &mut secret)
        .with_context(|| format!("{} does not hold a device key", path.display()))?;
    let key = DeviceKey::from_secret_bytes(&secret);
    secret.fill(0);
    Ok(key)
}

/// The enrolled devices, as given by the certificates in a folder.
struct DeviceList {
    folder: PathBuf,
    fleet: FleetPublic,
    /// This node. Its certificate goes first, so that no other file can take its name.
    own: DeviceId,
    /// For each file: the hash of what was last read, and the device it enrolled.
    files: HashMap<PathBuf, (String, Option<DeviceId>)>,
    /// Files whose certificate had expired by the clock when it was read.
    expired: HashSet<PathBuf>,
}

impl DeviceList {
    fn new(folder: PathBuf, fleet: FleetPublic, own: DeviceId) -> Self {
        Self {
            folder,
            fleet,
            own,
            files: HashMap::new(),
            expired: HashSet::new(),
        }
    }

    /// Bring the mesh into line with the folder. If the folder cannot be read, nothing changes.
    fn refresh(&mut self, mesh: &Mesh) -> Result<()> {
        self.refresh_at(mesh, octopai_link::system_time())
    }

    fn refresh_at(&mut self, mesh: &Mesh, now: u64) -> Result<()> {
        let mut found = HashMap::new();
        let entries = std::fs::read_dir(&self.folder)
            .with_context(|| format!("cannot read {}", self.folder.display()))?;
        for entry in entries {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "json") {
                // A file that is there but cannot be read keeps its device enrolled.
                let text = read(&path).inspect_err(|e| tracing::warn!("{e:#}")).ok();
                found.insert(path, text);
            }
        }

        // Deleted files first, so that a replacement can take over a name.
        let gone: Vec<_> = self
            .files
            .keys()
            .filter(|p| !found.contains_key(*p))
            .cloned()
            .collect();
        for path in gone {
            self.expired.remove(&path);
            if let Some((_, Some(id))) = self.files.remove(&path) {
                self.drop_device(mesh, id);
            }
        }
        let mut found: Vec<_> = found
            .into_iter()
            .filter_map(|(path, text)| {
                let text = text?;
                let cert = serde_json::from_str::<Certificate>(&text);
                let other = !cert.as_ref().is_ok_and(|c| c.id() == self.own);
                Some((other, path, text, cert))
            })
            .collect();
        found.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        for (_, path, text, cert) in found {
            let hash = blake3_hex(text.as_bytes());
            let known = self.files.get(&path);
            // The clock may have been wrong when a certificate looked expired, so try it again.
            let same = known.is_some_and(|(h, _)| *h == hash);
            let retry = same && self.expired.contains(&path);
            if same && !retry {
                continue;
            }
            let before = known.and_then(|(_, id)| *id);
            self.expired.remove(&path);
            let cert = cert.map_err(anyhow::Error::from).and_then(|c| {
                c.verify(&self.fleet, now)?;
                Ok(c)
            });
            let cert = match cert {
                Ok(cert) => cert,
                Err(e) => {
                    if e.downcast_ref() == Some(&EnrolError::Expired) {
                        self.expired.insert(path.clone());
                    }
                    if !retry {
                        tracing::warn!(path = %path.display(), "certificate not used: {e:#}");
                    }
                    self.files.insert(path, (hash, before));
                    continue;
                }
            };
            let id = cert.id();
            self.files.insert(path.clone(), (hash, Some(id)));
            if let Some(old) = before.filter(|old| *old != id) {
                self.drop_device(mesh, old);
            }
            mesh.reinstate(&id);
            match mesh.enroll(cert, &self.fleet) {
                Ok(id) => tracing::info!(path = %path.display(), device = %id, "device enrolled"),
                Err(e) => {
                    tracing::warn!(path = %path.display(), "certificate not used: {e}");
                    // It was allowed again above, which must not outlast the failure. Without
                    // this, a node could use its links although it is not enrolled.
                    if !mesh.certificates().iter().any(|c| c.id() == id) {
                        mesh.revoke(&id);
                    }
                    // Look at the file again next time, since the reason may be another file. A
                    // device that this file enrolled before stays tied to it, so that deleting
                    // the file still removes the device.
                    let before = before.filter(|b| *b == id);
                    self.files.insert(path, (String::new(), before));
                }
            }
        }
        Ok(())
    }

    /// Remove a device, unless another file still enrols it.
    fn drop_device(&self, mesh: &Mesh, id: DeviceId) {
        if !self.files.values().any(|(_, other)| *other == Some(id)) {
            mesh.revoke(&id);
            tracing::info!(device = %id, "device removed");
        }
    }
}

async fn keep_list(list: DeviceList, mesh: &Mesh) {
    let list = Arc::new(Mutex::new(list));
    loop {
        tokio::time::sleep(REFRESH).await;
        let (list, mesh) = (list.clone(), mesh.clone());
        let read = tokio::task::spawn_blocking(move || {
            let mut list = list.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(e) = list.refresh(&mesh) {
                tracing::warn!("the list of devices was not updated: {e:#}");
            }
        });
        let _ = read.await;
    }
}

/// Whether an event is one to carry. Only the default workspace takes part, which is the one
/// that the node's operators use.
fn is_carried(config: &LinksConfig, event: &MeshEvent) -> bool {
    event.event_type == PUBLISHED_EVENT
        && event.workspace_id == DEFAULT_WORKSPACE
        && is_chosen(config, &event.key_expr)
}

fn is_chosen(config: &LinksConfig, key_expr: &str) -> bool {
    config
        .key_exprs
        .iter()
        .any(|pattern| key_expr_matches(pattern, key_expr))
}

async fn send_events(
    state: &SharedState,
    mut events: broadcast::Receiver<MeshEvent>,
    mesh: &Mesh,
    counters: &Arc<Counters>,
) {
    let mut slots: HashMap<DeviceId, Arc<Semaphore>> = HashMap::new();
    loop {
        let event = match events.recv().await {
            Ok(event) => event,
            Err(broadcast::error::RecvError::Lagged(missed)) => {
                tracing::warn!(missed, "events came faster than the links could take them");
                counters.missed.fetch_add(missed, Ordering::Relaxed);
                continue;
            }
            Err(broadcast::error::RecvError::Closed) => return,
        };
        if !is_carried(&state.config.links, &event) {
            continue;
        }
        let carried = Carried {
            key_expr: event.key_expr,
            payload: event.payload,
        };
        let Ok(bytes) = serde_json::to_vec(&carried) else {
            continue;
        };
        let bytes: Arc<[u8]> = bytes.into();
        let nodes: Vec<_> = mesh
            .status()
            .into_iter()
            .filter(|p| p.role == Role::Node)
            .collect();
        slots.retain(|id, _| nodes.iter().any(|n| n.id == *id));
        for node in nodes {
            let slot = slots
                .entry(node.id)
                .or_insert_with(|| Arc::new(Semaphore::new(IN_FLIGHT)))
                .clone()
                .try_acquire_owned();
            // A device that cannot be reached must not hold up the others.
            let Ok(slot) = slot else {
                counters.undelivered.fetch_add(1, Ordering::Relaxed);
                continue;
            };
            tokio::spawn(send_event(
                mesh.clone(),
                node.name,
                bytes.clone(),
                counters.clone(),
                slot,
            ));
        }
    }
}

async fn send_event(
    mesh: Mesh,
    to: String,
    bytes: Arc<[u8]>,
    counters: Arc<Counters>,
    _slot: OwnedSemaphorePermit,
) {
    let counter = match mesh.send_reliable(&to, &bytes, Priority::Normal).await {
        Ok(true) => &counters.delivered,
        Err(SendError::TooLarge(most)) => {
            tracing::warn!(
                to,
                bytes = bytes.len(),
                most,
                "event is too large for the links"
            );
            &counters.too_large
        }
        Ok(false) | Err(_) => &counters.undelivered,
    };
    counter.fetch_add(1, Ordering::Relaxed);
}

async fn receive_events(state: &SharedState, mut inbox: Inbox, counters: &Counters) {
    while let Ok(message) = inbox.recv_detailed().await {
        let counter = match accept_event(state, message) {
            Ok(()) => &counters.received,
            Err(why) => {
                tracing::warn!(why, "event from a link refused");
                &counters.refused
            }
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }
}

/// Publish an event from another node here. That node is enrolled, but what it sends is still
/// checked like any other input.
fn accept_event(state: &SharedState, message: Received) -> Result<(), &'static str> {
    if message.role != Role::Node {
        return Err("the sender is not a node");
    }
    let limit_key = format!("link:{}", message.device);
    if !state.limiter.allow(&limit_key, RECEIVED_PER_MINUTE) {
        return Err("too many events from this device");
    }
    let carried: Carried = serde_json::from_slice(&message.payload).map_err(|_| "not an event")?;
    if validate_key_expr(&carried.key_expr, false).is_err()
        || !is_chosen(&state.config.links, &carried.key_expr)
    {
        return Err("the key expression is not one that is carried here");
    }
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    state
        .emit_workspace_event(
            &conn,
            DEFAULT_WORKSPACE,
            &carried.key_expr,
            LINK_EVENT,
            json!({
                "from": message.from,
                "run": hex::encode(message.order.run),
                "number": message.order.number,
                "payload": carried.payload,
            }),
        )
        .map(|_| ())
        .ok_or("the event could not be stored")
}

#[cfg(test)]
mod tests {
    use super::*;
    use octopai_link::{system_time, FleetKey};

    #[tokio::test]
    async fn a_certificate_that_looked_expired_is_used_once_the_clock_is_right() {
        let folder = std::env::temp_dir().join(format!("octopai_clock_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let (fleet, key) = (FleetKey::generate(), DeviceKey::generate());
        let own = key.id();
        let now = system_time();
        let cert = fleet.issue("node-0", Role::Node, key.public(), now + 3_600);
        for name in ["own.json", "copy.json"] {
            std::fs::write(folder.join(name), serde_json::to_string(&cert).unwrap()).unwrap();
        }
        let (mesh, _inbox) = Mesh::start(Node::new(key), Vec::new());
        mesh.revoke(&own);
        let mut list = DeviceList::new(folder.clone(), fleet.public(), own);
        list.refresh_at(&mesh, now + 7_200).unwrap();
        assert!(
            mesh.certificates().is_empty(),
            "the clock is two hours fast"
        );
        list.refresh_at(&mesh, now).unwrap();
        assert_eq!(mesh.certificates().len(), 1);
        // Both copies count, so the node stays enrolled until the last one is gone.
        std::fs::remove_file(folder.join("own.json")).unwrap();
        list.refresh_at(&mesh, now).unwrap();
        assert_eq!(mesh.certificates().len(), 1, "the copy still enrols it");
        std::fs::remove_file(folder.join("copy.json")).unwrap();
        list.refresh_at(&mesh, now).unwrap();
        assert!(mesh.certificates().is_empty());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
