//! The runtime: one device, many links, on Tokio.

use crate::cert::{Certificate, DeviceId, EnrolError, FleetPublic, UnixSeconds};
use crate::engine::{Engine, Inboxes, PeerStatus, Priority, Received, Refusal, STREAM_BYTES};
use crate::link::Link;
use crate::node::{Node, RelayLimits};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};
use thiserror::Error;
use tokio::sync::{mpsc, Notify};
use tokio::task::AbortHandle;
use tokio::time::{sleep, timeout, timeout_at, MissedTickBehavior};

/// How often hellos, probes and expiry are looked at.
const TICK: Duration = Duration::from_millis(100);
/// Longest a link may take over one packet.
const LINK_SEND_TIMEOUT: Duration = Duration::from_secs(10);

/// A message from another device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// The sender's name, from its certificate.
    pub from: String,
    pub payload: Vec<u8>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SendError {
    #[error("no enrolled device with a valid certificate has this name")]
    UnknownDevice,
    #[error("the message is too large; {0} bytes is the most that fits")]
    TooLarge(usize),
    #[error("the device has not been reached")]
    NotConnected,
    #[error("too much is waiting to be sent")]
    Busy,
}

impl From<Refusal> for SendError {
    fn from(r: Refusal) -> Self {
        match r {
            Refusal::UnknownDevice => Self::UnknownDevice,
            Refusal::TooLarge(most) => Self::TooLarge(most),
            Refusal::NotConnected => Self::NotConnected,
            Refusal::Busy => Self::Busy,
        }
    }
}

/// The mesh has stopped, so no more messages will come.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("the mesh has stopped")]
pub struct Stopped;

/// Settings of a [`Mesh`]. The defaults suit most devices.
#[derive(Clone)]
pub struct MeshConfig {
    /// Messages that may wait for the application, for each priority.
    pub inbox: usize,
    /// Messages that may wait on each link, for each priority.
    pub queue: usize,
    /// How long [`Mesh::send`] waits for a session or for room in the queue.
    pub send_wait: Duration,
    /// How long [`Mesh::send_reliable`] keeps trying. Raise it for slow links.
    pub reliable_for: Duration,
    pub relay: RelayLimits,
    /// The wall clock, used only to tell whether certificates have expired.
    pub wall_clock: Arc<dyn Fn() -> UnixSeconds + Send + Sync>,
}

impl Default for MeshConfig {
    fn default() -> Self {
        Self {
            inbox: 1024,
            queue: 256,
            send_wait: Duration::from_secs(2),
            reliable_for: Duration::from_secs(5),
            relay: RelayLimits::default(),
            wall_clock: Arc::new(system_time),
        }
    }
}

/// The system's wall clock in Unix seconds.
pub fn system_time() -> UnixSeconds {
    // A clock set before 1970 reads as 0. Certificates then count as valid, which cannot be
    // helped: without the time there is no telling whether one has expired.
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A monotonic clock that tests can control.
fn monotonic() -> Instant {
    tokio::time::Instant::now().into_std()
}

struct Shared {
    engine: Mutex<Engine>,
    links: Vec<Arc<dyn Link>>,
    /// One per link: something was queued.
    queued: Vec<Notify>,
    /// A session was made, or there is room in a queue.
    changed: Notify,
}

impl Shared {
    fn engine(&self) -> MutexGuard<'_, Engine> {
        self.engine.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wake_links(&self) {
        self.queued.iter().for_each(Notify::notify_one);
    }
}

struct Running {
    shared: Arc<Shared>,
    config: MeshConfig,
    tasks: Vec<AbortHandle>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.tasks.iter().for_each(AbortHandle::abort);
    }
}

/// A running device. Clones share it. It stops when the last clone is dropped.
#[derive(Clone)]
pub struct Mesh {
    running: Arc<Running>,
}

impl Mesh {
    /// Start a device on its links. Must be called within a Tokio runtime.
    pub fn start(node: Node, links: Vec<Box<dyn Link>>) -> (Self, Inbox) {
        Self::start_with(node, links, MeshConfig::default())
    }

    pub fn start_with(
        mut node: Node,
        links: Vec<Box<dyn Link>>,
        config: MeshConfig,
    ) -> (Self, Inbox) {
        node.relay = config.relay;
        let links: Vec<Arc<dyn Link>> = links.into_iter().map(Arc::from).collect();
        let (urgent, urgent_inbox) = mpsc::channel(config.inbox.max(1));
        let (normal, normal_inbox) = mpsc::channel(config.inbox.max(1));
        let mut engine = Engine::new(
            node,
            links
                .iter()
                .map(|l| (l.profile(), l.packet_bytes()))
                .collect(),
            config.queue.max(1),
            Inboxes { urgent, normal },
        );
        engine.tick(monotonic(), (config.wall_clock)());
        let shared = Arc::new(Shared {
            engine: Mutex::new(engine),
            queued: links.iter().map(|_| Notify::new()).collect(),
            links,
            changed: Notify::new(),
        });
        let mut tasks =
            vec![tokio::spawn(keep_time(shared.clone(), config.wall_clock.clone())).abort_handle()];
        for link in 0..shared.links.len() {
            tasks.push(tokio::spawn(read_link(shared.clone(), link)).abort_handle());
            tasks.push(tokio::spawn(write_link(shared.clone(), link)).abort_handle());
        }
        let mesh = Self {
            running: Arc::new(Running {
                shared,
                config,
                tasks,
            }),
        };
        let inbox = Inbox {
            urgent: urgent_inbox,
            normal: normal_inbox,
        };
        (mesh, inbox)
    }

    fn engine(&self) -> MutexGuard<'_, Engine> {
        self.running.shared.engine()
    }

    /// Send on the best working link, without repeating. The message may be lost on the way, but
    /// it is not delivered twice.
    ///
    /// Waits a short time (see [`MeshConfig::send_wait`]) if there is no session yet or the queue
    /// is full. `Ok` means that the message was queued, not that it arrived.
    pub async fn send(
        &self,
        to: &str,
        payload: impl AsRef<[u8]>,
        priority: Priority,
    ) -> Result<(), SendError> {
        let shared = &self.running.shared;
        let deadline = tokio::time::Instant::now() + self.running.config.send_wait;
        loop {
            // Registered before looking, so that a change in between is not missed.
            let changed = shared.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let result = {
                let mut engine = self.engine();
                let to = engine.node.find(to).ok_or(SendError::UnknownDevice)?;
                engine.send(to, payload.as_ref(), priority, monotonic())
            };
            match result {
                Ok(()) => {
                    shared.wake_links();
                    return Ok(());
                }
                Err(e @ (Refusal::NotConnected | Refusal::Busy)) => {
                    if timeout_at(deadline, changed).await.is_err() {
                        return Err(e.into());
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Send on every link and repeat until the device acknowledges the message.
    ///
    /// `Ok(true)` means that the message is in the other application's queue, exactly once.
    /// `Ok(false)` means that no acknowledgement came in time: the message may or may not have
    /// arrived. Dropping the future stops the repeats.
    ///
    /// A repeat can arrive after messages that were sent later. Use [`Received::order`] or
    /// [`Latest`] where that matters.
    pub async fn send_reliable(
        &self,
        to: &str,
        payload: impl AsRef<[u8]>,
        priority: Priority,
    ) -> Result<bool, SendError> {
        let shared = &self.running.shared;
        let payload = payload.as_ref();
        let deadline = tokio::time::Instant::now() + self.running.config.reliable_for;
        let (number, mut acknowledged) = {
            let mut engine = self.engine();
            let to = engine.node.find(to).ok_or(SendError::UnknownDevice)?;
            engine.begin_reliable(to, payload.len())?
        };
        let _stop = StopRepeating { shared, number };
        let mut sent = Vec::new();
        loop {
            let changed = shared.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            self.engine()
                .repeat_reliable(number, payload, priority, &mut sent, monotonic());
            shared.wake_links();
            tokio::select! {
                biased;
                result = &mut acknowledged => {
                    // Closed without a value: the device was removed or its certificate expired.
                    return result.map(|()| true).map_err(|_| SendError::UnknownDevice);
                }
                () = tokio::time::sleep_until(deadline) => return Ok(false),
                () = sleep(Duration::from_millis(50)) => {}
                () = changed => {}
            }
        }
    }

    /// Every other enrolled device and how it can be reached, ordered by name.
    pub fn status(&self) -> Vec<PeerStatus> {
        self.engine().status(monotonic())
    }

    /// Enrol or renew a device while running. See [`Node::enroll`].
    pub fn enroll(&self, cert: Certificate, fleet: &FleetPublic) -> Result<DeviceId, EnrolError> {
        let now = (self.running.config.wall_clock)();
        self.engine().node.enroll(cert, fleet, now)
    }

    /// Remove a device at once, with everything queued for it. See [`Node::revoke`].
    pub fn revoke(&self, id: &DeviceId) -> bool {
        self.engine().revoke(id)
    }

    /// Allow a removed device to be enrolled again.
    pub fn reinstate(&self, id: &DeviceId) {
        self.engine().node.reinstate(id);
    }

    /// This device's ID.
    pub fn id(&self) -> DeviceId {
        self.engine().node.id()
    }

    /// The enrolled devices, this one included if its certificate is known.
    pub fn certificates(&self) -> Vec<Certificate> {
        self.engine().node.certificates().cloned().collect()
    }

    /// Messages lost, or refused and left for the sender to repeat, because the application did
    /// not take messages out of the [`Inbox`] fast enough.
    pub fn overflowed(&self) -> u64 {
        self.engine().overflowed
    }
}

struct StopRepeating<'a> {
    shared: &'a Shared,
    number: u64,
}

impl Drop for StopRepeating<'_> {
    fn drop(&mut self) {
        self.shared.engine().end_reliable(self.number);
        self.shared.changed.notify_waiters();
    }
}

/// Messages from other devices. Urgent ones come out first.
pub struct Inbox {
    urgent: mpsc::Receiver<Received>,
    normal: mpsc::Receiver<Received>,
}

impl Inbox {
    /// Wait for the next message.
    pub async fn recv(&mut self) -> Result<Message, Stopped> {
        let Received { from, payload, .. } = self.recv_detailed().await?;
        Ok(Message { from, payload })
    }

    /// Like [`Inbox::recv`], with the sender's ID and role and the message's place in the order
    /// of sending.
    pub async fn recv_detailed(&mut self) -> Result<Received, Stopped> {
        tokio::select! {
            biased;
            Some(m) = self.urgent.recv() => Ok(m),
            Some(m) = self.normal.recv() => Ok(m),
            else => Err(Stopped),
        }
    }
}

/// Picks out messages that are newer than all before them from the same device.
///
/// For values where only the latest counts, such as a position or a set speed. Use one per kind
/// of message: a newer message of another kind must not hide this one.
#[derive(Debug, Default)]
pub struct Latest {
    seen: HashMap<DeviceId, Runs>,
}

#[derive(Debug)]
struct Runs {
    run: [u8; 8],
    number: u64,
    earlier: VecDeque<[u8; 8]>,
}

impl Latest {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether this message is newer than every one accepted before it.
    pub fn accept(&mut self, message: &Received) -> bool {
        let order = message.order;
        let runs = self.seen.entry(message.device).or_insert(Runs {
            run: order.run,
            number: 0,
            earlier: VecDeque::new(),
        });
        if runs.run != order.run {
            // A leftover from before a restart, or the first message after one.
            if runs.earlier.contains(&order.run) {
                return false;
            }
            if runs.earlier.len() >= 8 {
                runs.earlier.pop_front();
            }
            runs.earlier.push_back(runs.run);
            runs.run = order.run;
            runs.number = 0;
        }
        // Numbers start at 1.
        let newer = order.number > runs.number;
        if newer {
            runs.number = order.number;
        }
        newer
    }
}

async fn keep_time(shared: Arc<Shared>, wall_clock: Arc<dyn Fn() -> UnixSeconds + Send + Sync>) {
    let mut ticks = tokio::time::interval(TICK);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        {
            let mut engine = shared.engine();
            for (i, link) in shared.links.iter().enumerate() {
                engine.set_packet_bytes(i, link.packet_bytes());
            }
            engine.tick(monotonic(), wall_clock());
        }
        shared.wake_links();
    }
}

async fn read_link(shared: Arc<Shared>, i: usize) {
    let link = shared.links[i].clone();
    let mut pause = Duration::from_millis(100);
    loop {
        match link.recv().await {
            Ok(packet) => {
                pause = Duration::from_millis(100);
                let more = shared
                    .engine()
                    .receive(i, &packet.address, &packet.data, monotonic());
                if more {
                    shared.wake_links();
                    shared.changed.notify_waiters();
                }
            }
            Err(error) => {
                tracing::debug!(link = link.profile().name, %error, "link cannot receive");
                sleep(pause).await;
                pause = (pause * 2).min(Duration::from_secs(5));
            }
        }
    }
}

async fn write_link(shared: Arc<Shared>, i: usize) {
    let link = shared.links[i].clone();
    let rate = link.profile().bytes_per_second.map(|r| r.max(1));
    loop {
        // `notify_one` stores a permit, so nothing queued after this look is missed.
        let Some(packet) = shared.engine().next_packet(i, monotonic()) else {
            shared.queued[i].notified().await;
            continue;
        };
        shared.changed.notify_waiters();
        let started = tokio::time::Instant::now();
        match timeout(LINK_SEND_TIMEOUT, link.send(&packet)).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::debug!(link = link.profile().name, %error, "packet not sent");
                // Do not spin through the queue while the link is away.
                sleep(Duration::from_millis(10)).await;
            }
            Err(_) => tracing::debug!(link = link.profile().name, "link is stuck"),
        }
        if let Some(rate) = rate {
            let bytes = (packet.len() + STREAM_BYTES) as f64;
            let air = Duration::from_secs_f64(bytes / f64::from(rate));
            tokio::time::sleep_until(started + air).await;
        }
    }
}
