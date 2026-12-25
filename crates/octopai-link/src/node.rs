//! One device's view of the fleet: who is enrolled, the sessions with them, and what to relay.
//!
//! [`Node`] does no input or output and never reads a clock. Everything that depends on time
//! takes it as an argument, so tests can move time freely.
//!
//! # Sessions
//!
//! A session comes from the handshake `Noise_KK_25519_ChaChaPoly_BLAKE2s`. The initiator sends a
//! hello, the responder a reply, and the initiator then confirms with an empty message:
//!
//! * The initiator holds a live session as soon as the reply verifies, because a reply can only
//!   be made by the holder of the peer's key, for this hello.
//! * The responder holds an *unproven* session until a message arrives on it. A recorded hello
//!   can be sent again by anyone, so a hello alone must not disturb anything. Unproven sessions
//!   live in their own short list and are never used for sending.
//!
//! A device may hold several live sessions with one peer, for example after both sides started a
//! handshake at the same moment. All of them can receive. A session is dropped only when it is
//! too old, when the one in use has been heard on since and it has been quiet for a while, or
//! when the peer has restarted. So the two sides never need to agree on which one is current.
//!
//! While a session works, the handshake that replaces it travels inside it. Outsiders can delay
//! a first handshake by sending recorded or forged ones, but not the renewal of a session.

use crate::cert::{Certificate, DeviceId, DeviceKey, EnrolError, FleetPublic, UnixSeconds};
use crate::frame::{with_hops, Header, Kind, HEADER_BYTES, HOP_LIMIT, MAX_FRAME_BYTES, TAG_BYTES};
use crate::limits::{Backoff, Bucket, Window};
use octopai_crypto::{blake3_bytes, random_bytes};
use snow::{HandshakeState, StatelessTransportState};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

const NOISE: &str = "Noise_KK_25519_ChaChaPoly_BLAKE2s";
const PROLOGUE: &[u8] = b"octopai-link/1\0";
/// Boot ID and hello number.
const HELLO_BODY: usize = 32 + 12 + TAG_BYTES;
/// Boot ID.
const REPLY_BODY: usize = 32 + 8 + TAG_BYTES;

/// Live sessions kept for one peer.
const MAX_SESSIONS: usize = 4;
/// Unproven sessions kept for one peer.
const MAX_UNPROVEN: usize = 4;
/// Earlier boot IDs remembered for one peer, so that recordings from before a restart are refused.
const MAX_RETIRED: usize = 16;
/// Frames remembered so that each is forwarded once.
const MAX_FORWARDED: usize = 4096;
/// Most a body may hold: a full frame without header and tag.
pub(crate) const MAX_BODY_BYTES: usize = MAX_FRAME_BYTES - HEADER_BYTES - TAG_BYTES;

/// Handshakes answered per peer, and in total. A handshake costs an attacker nothing to ask for
/// and this device four key agreements to answer.
const HELLO_BURST: u32 = 20;
const HELLO_PER_SECOND: u32 = 10;
const ALL_HELLO_BURST: u32 = 200;
const ALL_HELLO_PER_SECOND: u32 = 100;

/// A name for one run of a device. A new one is drawn at every start.
pub(crate) type Boot = [u8; 8];

#[derive(Debug, Clone)]
pub(crate) struct SessionLimits {
    /// Start replacing a session after this long, or this many messages.
    pub rekey_after: Duration,
    pub rekey_messages: u64,
    /// Stop using one this much later, if it could not be replaced.
    pub extra_time: Duration,
    pub extra_messages: u64,
    /// How long an attempted handshake may take.
    pub handshake: Duration,
    /// Drop a replaced session when nothing has arrived on it for this long.
    pub idle: Duration,
}

impl Default for SessionLimits {
    fn default() -> Self {
        Self {
            rekey_after: Duration::from_secs(3600),
            rekey_messages: 1 << 20,
            extra_time: Duration::from_secs(300),
            extra_messages: 1 << 16,
            handshake: Duration::from_secs(30),
            idle: Duration::from_secs(30),
        }
    }
}

/// How much one pair of devices may have forwarded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayLimits {
    /// Forward traffic between other enrolled devices at all.
    pub enabled: bool,
    pub frames_per_second: u32,
    pub bytes_per_second: u32,
}

impl Default for RelayLimits {
    fn default() -> Self {
        Self {
            enabled: true,
            frames_per_second: 50,
            bytes_per_second: 32 * 1024,
        }
    }
}

struct Session {
    id: u32,
    keys: StatelessTransportState,
    boot: Boot,
    since: Instant,
    sent: u64,
    received: Window<16>,
    /// When the last authentic message arrived on this session.
    heard: Option<Instant>,
}

struct Unproven {
    session: Session,
    /// The hello came inside a live session, so it is not an outsider's.
    private: bool,
    hello_number: u32,
    hello_hash: [u8; 32],
    reply: Vec<u8>,
}

struct Pending {
    session: u32,
    handshake: HandshakeState,
    frame: Vec<u8>,
    since: Instant,
}

/// What has been seen of a peer. Kept when the peer is removed, so that nothing is accepted a
/// second time if it is enrolled again.
struct Record {
    boot: Option<Boot>,
    retired: VecDeque<Boot>,
    /// Highest hello number that led to a proven session in this run of the peer.
    proven_hello: Option<u32>,
    /// Numbers of the reliable messages delivered in this run.
    delivered: Window<128>,
    /// Numbers of the best-effort messages received in this run.
    received: Window<128>,
}

impl Record {
    fn new() -> Self {
        Self {
            boot: None,
            retired: VecDeque::new(),
            proven_hello: None,
            delivered: Window::new(),
            received: Window::new(),
        }
    }
}

struct Peer {
    cert: Certificate,
    sessions: Vec<Session>,
    unproven: VecDeque<Unproven>,
    pending: Option<Pending>,
    record: Record,
    heard: Option<Instant>,
    /// Greet the peer again when nothing authentic has arrived for this long.
    greet_after: Duration,
    greeting: Backoff,
    hellos: Bucket,
    replies: Bucket,
    /// For handshakes inside a live session, which outsiders cannot use up.
    private: Bucket,
}

impl Peer {
    fn new(cert: Certificate, record: Record) -> Self {
        Self {
            cert,
            sessions: Vec::new(),
            unproven: VecDeque::new(),
            pending: None,
            record,
            heard: None,
            greet_after: Duration::from_secs(5),
            greeting: Backoff::new(Duration::from_secs(1), Duration::from_secs(30)),
            hellos: Bucket::new(HELLO_BURST, HELLO_PER_SECOND),
            replies: Bucket::new(HELLO_BURST, HELLO_PER_SECOND),
            private: Bucket::new(HELLO_BURST, HELLO_PER_SECOND),
        }
    }

    fn knows_session(&self, id: u32) -> bool {
        self.sessions.iter().any(|s| s.id == id)
            || self.unproven.iter().any(|u| u.session.id == id)
            || self.pending.as_ref().is_some_and(|p| p.session == id)
    }

    fn forget_sessions(&mut self) {
        self.sessions.clear();
        self.unproven.clear();
        self.pending = None;
        self.heard = None;
    }

    /// The session to send on: the newest the peer has been heard on, or else the newest.
    fn current(&self, limits: &SessionLimits, now: Instant) -> Option<usize> {
        let usable = |s: &&(usize, &Session)| {
            now.saturating_duration_since(s.1.since) < limits.rekey_after + limits.extra_time
                && s.1.sent < limits.rekey_messages + limits.extra_messages
        };
        let all: Vec<_> = self.sessions.iter().enumerate().collect();
        let newest = |heard: bool| {
            all.iter()
                .filter(usable)
                .filter(|s| !heard || s.1.heard.is_some())
                .max_by_key(|s| s.1.since)
                .map(|s| s.0)
        };
        newest(true).or_else(|| newest(false))
    }

    fn needs_greeting(&self, limits: &SessionLimits, now: Instant) -> bool {
        let Some(session) = self.current(limits, now).map(|i| &self.sessions[i]) else {
            return true;
        };
        session.heard.is_none()
            || session.sent >= limits.rekey_messages
            || now.saturating_duration_since(session.since) >= limits.rekey_after
            || !self.heard_lately(now)
    }

    fn heard_lately(&self, now: Instant) -> bool {
        self.heard
            .is_some_and(|t| now.saturating_duration_since(t) < self.greet_after)
    }

    /// Add a session that both sides have proved.
    fn adopt(&mut self, session: Session) {
        if self.record.boot != Some(session.boot) {
            // The peer restarted. It has lost its side of every earlier session, and handshakes
            // begun with an earlier run must not bring that run back.
            let mut retired = std::mem::take(&mut self.record.retired);
            retired.extend(self.record.boot);
            if retired.len() > MAX_RETIRED {
                retired.pop_front();
            }
            self.record = Record {
                boot: Some(session.boot),
                retired,
                ..Record::new()
            };
            self.sessions.clear();
            self.pending = None;
            self.unproven.retain(|u| u.session.boot == session.boot);
        }
        if self.sessions.len() >= MAX_SESSIONS {
            let quietest = (0..self.sessions.len())
                .min_by_key(|&i| (self.sessions[i].heard, self.sessions[i].since));
            if let Some(i) = quietest {
                self.sessions.remove(i);
            }
        }
        self.sessions.push(session);
    }
}

/// What a received frame led to.
pub(crate) enum Event {
    /// Send this handshake frame back over the link the hello came from.
    Reply(Vec<u8>),
    /// A handshake this device started is complete. Send an empty message on `session`.
    Confirm { peer: DeviceId, session: u32 },
    /// Send this frame on over every link.
    Forward {
        frame: Vec<u8>,
        pair: (DeviceId, DeviceId),
        urgent: bool,
    },
    /// An authentic message.
    Message(Opened),
}

pub(crate) struct Opened {
    pub from: DeviceId,
    pub boot: Boot,
    pub urgent: bool,
    pub hops: u8,
    pub body: Vec<u8>,
    /// This message proved a new session.
    pub new_session: bool,
}

/// Whether a reliable message has been handed to the application before.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Delivery {
    New,
    Repeat,
    /// So old that it cannot be told. It is neither delivered nor acknowledged.
    TooOld,
}

/// This device, the devices enrolled with it, and the sessions between them.
///
/// Create one with [`Node::new`], enrol the other devices, and pass it to
/// [`Mesh::start`](crate::Mesh::start).
pub struct Node {
    key: DeviceKey,
    id: DeviceId,
    own: Option<Certificate>,
    boot: Boot,
    peers: HashMap<DeviceId, Peer>,
    /// Removed devices, with what was seen of those that had been enrolled.
    removed: HashMap<DeviceId, Option<Record>>,
    /// The same for devices that may be enrolled again.
    left: HashMap<DeviceId, Record>,
    wall: UnixSeconds,
    pub(crate) limits: SessionLimits,
    pub(crate) relay: RelayLimits,
    next_hello: u32,
    next_message: u64,
    hellos: Bucket,
    pairs: HashMap<(DeviceId, DeviceId), (Bucket, Bucket)>,
    forwarded: HashSet<[u8; 16]>,
    forwarded_order: VecDeque<[u8; 16]>,
}

impl Node {
    pub fn new(key: DeviceKey) -> Self {
        let mut boot = Boot::default();
        boot.copy_from_slice(&random_bytes(8));
        Self {
            id: key.id(),
            key,
            own: None,
            boot,
            peers: HashMap::new(),
            removed: HashMap::new(),
            left: HashMap::new(),
            wall: 0,
            limits: SessionLimits::default(),
            relay: RelayLimits::default(),
            next_hello: 0,
            next_message: 0,
            hellos: Bucket::new(ALL_HELLO_BURST, ALL_HELLO_PER_SECOND),
            pairs: HashMap::new(),
            forwarded: HashSet::new(),
            forwarded_order: VecDeque::new(),
        }
    }

    pub fn id(&self) -> DeviceId {
        self.id
    }

    /// Accept a device into this device's list, or renew one that is already there.
    ///
    /// `now` is the wall-clock time and is compared with the certificate's expiry. Enrolling this
    /// device's own certificate records its name and role.
    pub fn enroll(
        &mut self,
        cert: Certificate,
        fleet: &FleetPublic,
        now: UnixSeconds,
    ) -> Result<DeviceId, EnrolError> {
        self.wall = now;
        let id = cert.id();
        if self.removed.contains_key(&id) {
            return Err(EnrolError::Removed);
        }
        cert.verify(fleet, now)?;
        let known = if id == self.id {
            self.own.as_ref()
        } else {
            self.peers.get(&id).map(|p| &p.cert)
        };
        if let Some(known) = known {
            if known.device != cert.device {
                return Err(EnrolError::IdTaken);
            }
            if known.expires > cert.expires {
                return Err(EnrolError::Older);
            }
        }
        let holder = self
            .certificates()
            .find(|c| c.name == cert.name && c.id() != id);
        if let Some(holder) = holder {
            let old = holder.id();
            if old == self.id || !holder.is_expired(now) {
                return Err(EnrolError::NameTaken);
            }
            // Drop the expired device, so that the name stays with one device even if the clock
            // was wrong and is put right.
            if let Some(peer) = self.peers.remove(&old) {
                self.left.insert(old, peer.record);
            }
        }
        if id == self.id {
            self.own = Some(cert);
        } else if let Some(peer) = self.peers.get_mut(&id) {
            peer.cert = cert;
        } else {
            let record = self.left.remove(&id).unwrap_or_else(Record::new);
            self.peers.insert(id, Peer::new(cert, record));
        }
        Ok(id)
    }

    /// Remove a device at once. Its sessions end, its traffic is no longer relayed, and its
    /// certificate is refused until [`Node::reinstate`] is called. Returns whether it was
    /// enrolled. An ID that is not enrolled yet can be removed in advance.
    pub fn revoke(&mut self, id: &DeviceId) -> bool {
        let peer = self.peers.remove(id);
        let known = peer.is_some();
        let record = peer.map(|p| p.record).or_else(|| self.left.remove(id));
        let kept = self.removed.entry(*id).or_default();
        if record.is_some() {
            *kept = record;
        }
        self.pairs.retain(|(a, b), _| a != id && b != id);
        if *id == self.id {
            // A removed device has no business talking to the others.
            for peer in self.peers.values_mut() {
                peer.forget_sessions();
            }
            return self.own.take().is_some();
        }
        known
    }

    /// Allow a removed device to be enrolled again.
    pub fn reinstate(&mut self, id: &DeviceId) {
        if let Some(Some(record)) = self.removed.remove(id) {
            self.left.insert(*id, record);
        }
    }

    pub fn is_removed(&self, id: &DeviceId) -> bool {
        self.removed.contains_key(id)
    }

    /// This device's own certificate, if it was enrolled here.
    pub fn own_certificate(&self) -> Option<&Certificate> {
        self.own.as_ref()
    }

    /// The enrolled devices, this one included if its certificate is known.
    pub fn certificates(&self) -> impl Iterator<Item = &Certificate> {
        self.own.iter().chain(self.peers.values().map(|p| &p.cert))
    }

    /// The device with this name, if it is another device with a certificate that is valid now.
    pub fn find(&self, name: &str) -> Option<DeviceId> {
        self.peers
            .iter()
            .find(|(id, p)| p.cert.name == name && self.may_talk(id))
            .map(|(id, _)| *id)
    }

    /// Whether `id` is another device with a certificate that is valid now.
    pub(crate) fn may_talk(&self, id: &DeviceId) -> bool {
        !self.removed.contains_key(&self.id)
            && self
                .peers
                .get(id)
                .is_some_and(|p| !p.cert.is_expired(self.wall))
    }

    pub(crate) fn peer_ids(&self) -> Vec<DeviceId> {
        self.peers.keys().copied().collect()
    }

    pub(crate) fn certificate(&self, id: &DeviceId) -> Option<&Certificate> {
        self.peers.get(id).map(|p| &p.cert)
    }

    pub(crate) fn last_heard(&self, id: &DeviceId) -> Option<Instant> {
        self.peers.get(id)?.heard
    }

    pub(crate) fn set_greet_after(&mut self, id: &DeviceId, silence: Duration) {
        if let Some(peer) = self.peers.get_mut(id) {
            peer.greet_after = silence;
        }
    }

    /// Whether there is a session to send on.
    pub(crate) fn is_connected(&self, id: &DeviceId, now: Instant) -> bool {
        self.may_talk(id)
            && self
                .peers
                .get(id)
                .is_some_and(|p| p.current(&self.limits, now).is_some())
    }

    /// A number for a new message, unique in this run of the device and rising.
    pub(crate) fn next_message_number(&mut self) -> u64 {
        self.next_message += 1;
        self.next_message
    }

    /// Let time pass: drop what has expired. Call at least once a second.
    pub(crate) fn tick(&mut self, now: Instant, wall: UnixSeconds) {
        self.wall = wall;
        let limits = &self.limits;
        for peer in self.peers.values_mut() {
            if peer.cert.is_expired(wall) {
                peer.forget_sessions();
                continue;
            }
            let age = |since: Instant| now.saturating_duration_since(since);
            peer.pending.take_if(|p| age(p.since) >= limits.handshake);
            peer.unproven
                .retain(|u| age(u.session.since) < limits.handshake);
            // Twice the extra time, so that the receiver never gives up before the sender.
            let oldest = limits.rekey_after + limits.extra_time * 2;
            let current = peer
                .current(limits, now)
                .map(|i| &peer.sessions[i])
                .map(|s| (s.id, s.since, s.heard));
            peer.sessions.retain(|s| {
                // The peer may be sending on another session than this device does. After a
                // pause, neither side may drop the one that the other will use next.
                let replaced = current.is_some_and(|(id, since, heard)| {
                    s.id != id && s.since <= since && heard >= s.heard
                });
                age(s.since) < oldest
                    && !(replaced && age(s.heard.unwrap_or(s.since)) >= limits.idle)
            });
        }
        self.pairs
            .retain(|_, (frames, bytes)| !(frames.is_full(now) && bytes.is_full(now)));
    }

    /// The hello to send to a peer now, if one is due. The same hello is repeated until it is
    /// answered or too old.
    pub(crate) fn greet(&mut self, id: &DeviceId, now: Instant) -> Option<Vec<u8>> {
        if !self.may_talk(id) {
            return None;
        }
        let peer = self.peers.get_mut(id)?;
        if !peer.needs_greeting(&self.limits, now) {
            peer.greeting.reset();
            return None;
        }
        if !peer.greeting.is_due(now) {
            return None;
        }
        peer.greeting.attempted(now);
        if let Some(pending) = &peer.pending {
            if now.saturating_duration_since(pending.since) < self.limits.handshake {
                return Some(pending.frame.clone());
            }
        }
        let session = loop {
            let r = random_bytes(4);
            let id = u32::from_be_bytes([r[0], r[1], r[2], r[3]]);
            if !peer.knows_session(id) {
                break id;
            }
        };
        let header = Header {
            kind: Kind::Hello,
            hops: HOP_LIMIT,
            source: self.id,
            destination: *id,
            session,
            counter: 0,
        };
        let mut handshake = handshake(&self.key, &peer.cert, &header, true)?;
        self.next_hello = self.next_hello.checked_add(1)?;
        let mut payload = self.boot.to_vec();
        payload.extend_from_slice(&self.next_hello.to_be_bytes());
        let frame = write_handshake(&mut handshake, &header, &payload)?;
        peer.pending = Some(Pending {
            session,
            handshake,
            frame: frame.clone(),
            since: now,
        });
        Some(frame)
    }

    /// Whether a hello to this peer should travel inside the session with it. Outside it, others
    /// could get in the way.
    pub(crate) fn greets_privately(&self, id: &DeviceId, now: Instant) -> bool {
        // Half the time is for trying inside, the other half for trying outside.
        let inside_for = self.limits.handshake / 2;
        self.peers.get(id).is_some_and(|p| {
            let trying = p.pending.as_ref().map(|p| p.since);
            p.heard_lately(now)
                && p.current(&self.limits, now).is_some()
                && trying.is_none_or(|t| now.saturating_duration_since(t) < inside_for)
        })
    }

    /// Take in a handshake frame that arrived inside a live session with `from`.
    pub(crate) fn handle_private(
        &mut self,
        from: &DeviceId,
        frame: &[u8],
        now: Instant,
    ) -> Option<Event> {
        let (header, body) = Header::decode(frame)?;
        let ours = header.source == *from && header.destination == self.id;
        if !ours || !self.may_talk(from) {
            return None;
        }
        match header.kind {
            Kind::Hello => self.answer(&header, frame, body, true, now),
            Kind::Reply => self.complete(&header, body, true, now),
            Kind::Message | Kind::UrgentMessage => None,
        }
    }

    /// Encrypt a message for a peer. Returns `None` when there is no session to send on.
    pub(crate) fn seal(
        &mut self,
        id: &DeviceId,
        urgent: bool,
        hops: u8,
        body: &[u8],
        now: Instant,
    ) -> Option<Vec<u8>> {
        if !self.may_talk(id) {
            return None;
        }
        let peer = self.peers.get_mut(id)?;
        let i = peer.current(&self.limits, now)?;
        seal_on(&mut peer.sessions[i], self.id, *id, urgent, hops, body)
    }

    /// Make the empty message that proves this device to a peer it has just greeted.
    pub(crate) fn confirm(&mut self, id: &DeviceId, session: u32) -> Option<Vec<u8>> {
        if !self.may_talk(id) {
            return None;
        }
        let sessions = &mut self.peers.get_mut(id)?.sessions;
        let session = sessions.iter_mut().find(|s| s.id == session)?;
        seal_on(session, self.id, *id, true, HOP_LIMIT, &[])
    }

    /// Take in one frame from a link.
    pub(crate) fn handle(&mut self, frame: &[u8], now: Instant) -> Option<Event> {
        let (header, body) = Header::decode(frame)?;
        if !self.may_talk(&header.source) {
            return None;
        }
        if header.destination != self.id {
            return self.forward(&header, frame, now);
        }
        match header.kind {
            Kind::Hello => self.answer(&header, frame, body, false, now),
            Kind::Reply => self.complete(&header, body, false, now),
            Kind::Message | Kind::UrgentMessage => self.open(&header, body, now),
        }
    }

    fn answer(
        &mut self,
        header: &Header,
        frame: &[u8],
        body: &[u8],
        private: bool,
        now: Instant,
    ) -> Option<Event> {
        if body.len() != HELLO_BODY || header.counter != 0 {
            return None;
        }
        let peer = self.peers.get_mut(&header.source)?;
        let budget = if private {
            &mut peer.private
        } else {
            &mut peer.hellos
        };
        if !budget.take(1, now) {
            return None;
        }
        let hash = blake3_bytes(&with_hops(frame, 0));
        if let Some(known) = peer
            .unproven
            .iter()
            .find(|u| u.session.id == header.session)
        {
            // The same hello again, over another link or because the reply was lost.
            return (known.hello_hash == hash).then(|| Event::Reply(known.reply.clone()));
        }
        if peer.knows_session(header.session) || !(private || self.hellos.take(1, now)) {
            return None;
        }
        let mut handshake = handshake(&self.key, &peer.cert, header, false)?;
        let mut payload = [0u8; HELLO_BODY];
        let n = handshake.read_message(body, &mut payload).ok()?;
        let (boot, number) = payload[..n].split_first_chunk::<8>()?;
        let number = u32::from_be_bytes(number.try_into().ok()?);
        let record = &peer.record;
        let stale = record.retired.contains(boot)
            || (record.boot == Some(*boot) && record.proven_hello.is_some_and(|n| number <= n));
        if stale {
            return None;
        }
        let answer = Header {
            kind: Kind::Reply,
            hops: HOP_LIMIT,
            source: self.id,
            destination: header.source,
            ..*header
        };
        let reply = write_handshake(&mut handshake, &answer, &self.boot)?;
        // Private ones have room of their own, where recorded hellos cannot push them out.
        let same = |u: &Unproven| u.private == private;
        if peer.unproven.iter().filter(|u| same(u)).count() >= MAX_UNPROVEN {
            let oldest = peer.unproven.iter().position(same);
            oldest.and_then(|i| peer.unproven.remove(i));
        }
        peer.unproven.push_back(Unproven {
            session: Session {
                id: header.session,
                keys: handshake.into_stateless_transport_mode().ok()?,
                boot: *boot,
                since: now,
                sent: 0,
                received: Window::new(),
                heard: None,
            },
            private,
            hello_number: number,
            hello_hash: hash,
            reply: reply.clone(),
        });
        Some(Event::Reply(reply))
    }

    fn complete(
        &mut self,
        header: &Header,
        body: &[u8],
        private: bool,
        now: Instant,
    ) -> Option<Event> {
        let peer = self.peers.get_mut(&header.source)?;
        let pending = peer.pending.as_mut()?;
        let budget = if private {
            &mut peer.private
        } else {
            &mut peer.replies
        };
        if pending.session != header.session
            || header.counter != 0
            || body.len() != REPLY_BODY
            || !budget.take(1, now)
        {
            return None;
        }
        // A reply that does not verify leaves the handshake as it was, ready for the real one.
        let mut boot = [0u8; REPLY_BODY];
        let n = pending.handshake.read_message(body, &mut boot).ok()?;
        let boot = Boot::try_from(&boot[..n]).ok()?;
        if peer.record.retired.contains(&boot) {
            peer.pending = None;
            return None;
        }
        let pending = peer.pending.take()?;
        peer.adopt(Session {
            id: pending.session,
            keys: pending.handshake.into_stateless_transport_mode().ok()?,
            boot,
            since: now,
            sent: 0,
            received: Window::new(),
            heard: None,
        });
        Some(Event::Confirm {
            peer: header.source,
            session: header.session,
        })
    }

    fn open(&mut self, header: &Header, sealed: &[u8], now: Instant) -> Option<Event> {
        // Checked before anything is computed from the counter: until the tag has been verified
        // it may be any number at all.
        if header.counter >= self.limits.rekey_messages + self.limits.extra_messages {
            return None;
        }
        let peer = self.peers.get_mut(&header.source)?;
        let proven = peer.sessions.iter().position(|s| s.id == header.session);
        let unproven = peer
            .unproven
            .iter()
            .position(|u| u.session.id == header.session);
        let session = match (proven, unproven) {
            (Some(i), _) => &mut peer.sessions[i],
            (None, Some(i)) => &mut peer.unproven[i].session,
            (None, None) => return None,
        };
        if !session.received.is_new(header.counter) {
            return None;
        }
        let mut body = vec![0u8; sealed.len()];
        let n = session
            .keys
            .read_message_with_additional_data(
                header.counter,
                &header.protected(),
                sealed,
                &mut body,
            )
            .ok()?;
        body.truncate(n);
        session.received.mark(header.counter);
        let first = session.heard.is_none();
        session.heard = Some(now);
        let boot = session.boot;
        peer.heard = Some(now);
        if proven.is_none() {
            let proof = peer.unproven.remove(unproven?)?;
            peer.adopt(proof.session);
            let proven = &mut peer.record.proven_hello;
            *proven = (*proven).max(Some(proof.hello_number));
            // Hellos before this one are out of date.
            let newest = proof.hello_number;
            peer.unproven
                .retain(|u| u.session.boot != boot || u.hello_number > newest);
        }
        if first {
            peer.greeting.reset();
        }
        Some(Event::Message(Opened {
            from: header.source,
            boot,
            urgent: header.kind == Kind::UrgentMessage,
            hops: header.hops,
            body,
            new_session: first,
        }))
    }

    /// Decide whether to forward a frame between two other devices.
    fn forward(&mut self, header: &Header, frame: &[u8], now: Instant) -> Option<Event> {
        let expected = match header.kind {
            Kind::Hello => header.counter == 0 && frame.len() == HEADER_BYTES + HELLO_BODY,
            Kind::Reply => header.counter == 0 && frame.len() == HEADER_BYTES + REPLY_BODY,
            Kind::Message | Kind::UrgentMessage => true,
        };
        if !self.relay.enabled
            || header.hops == 0
            || !expected
            || header.source == header.destination
            || !self.may_talk(&header.destination)
        {
            return None;
        }
        // The hash covers the whole frame, so a forged frame cannot stand in for a real one.
        let mut key = [0u8; 16];
        key.copy_from_slice(&blake3_bytes(&with_hops(frame, 0))[..16]);
        if self.forwarded.contains(&key) {
            return None;
        }
        let pair = (header.source, header.destination);
        let RelayLimits {
            frames_per_second: frames,
            bytes_per_second: bytes,
            ..
        } = self.relay;
        // At least one whole frame must fit into the burst.
        let byte_burst = bytes.saturating_mul(2).max(MAX_FRAME_BYTES as u32);
        let budget = self.pairs.entry(pair).or_insert_with(|| {
            (
                Bucket::new(frames.saturating_mul(2), frames),
                Bucket::new(byte_burst, bytes),
            )
        });
        if !budget.0.take(1, now) || !budget.1.take(frame.len() as u32, now) {
            return None;
        }
        if self.forwarded_order.len() >= MAX_FORWARDED {
            if let Some(old) = self.forwarded_order.pop_front() {
                self.forwarded.remove(&old);
            }
        }
        self.forwarded.insert(key);
        self.forwarded_order.push_back(key);
        Some(Event::Forward {
            frame: with_hops(frame, header.hops - 1),
            pair,
            urgent: header.kind == Kind::UrgentMessage,
        })
    }

    /// The run of a peer that this device has a session with, or had last.
    pub(crate) fn run_of(&self, id: &DeviceId) -> Option<Boot> {
        self.peers.get(id)?.record.boot
    }

    /// Record a best-effort message, and tell whether it is here for the first time. Copies may
    /// come over several links.
    pub(crate) fn is_first_copy(&mut self, from: &DeviceId, number: u64) -> bool {
        self.peers.get_mut(from).is_some_and(|p| {
            let new = p.record.received.is_new(number);
            p.record.received.mark(number);
            new
        })
    }

    /// Whether reliable message `number` from a peer still has to be delivered.
    pub(crate) fn delivery(&self, from: &DeviceId, number: u64) -> Delivery {
        match self.peers.get(from) {
            Some(p) if p.record.delivered.is_new(number) => Delivery::New,
            Some(p) if p.record.delivered.contains(number) => Delivery::Repeat,
            _ => Delivery::TooOld,
        }
    }

    /// Record that a reliable message is in the application's queue.
    pub(crate) fn mark_delivered(&mut self, from: &DeviceId, number: u64) {
        if let Some(peer) = self.peers.get_mut(from) {
            peer.record.delivered.mark(number);
        }
    }
}

fn handshake(
    key: &DeviceKey,
    peer: &Certificate,
    hello: &Header,
    initiator: bool,
) -> Option<HandshakeState> {
    let mut prologue = PROLOGUE.to_vec();
    prologue.extend_from_slice(&hello.protected());
    let secret = key.secret_bytes();
    let builder = snow::Builder::new(NOISE.parse().ok()?)
        .local_private_key(secret.as_ref())
        .ok()?
        .remote_public_key(&peer.device.0)
        .ok()?
        .prologue(&prologue)
        .ok()?;
    if initiator {
        builder.build_initiator().ok()
    } else {
        builder.build_responder().ok()
    }
}

fn write_handshake(
    handshake: &mut HandshakeState,
    header: &Header,
    payload: &[u8],
) -> Option<Vec<u8>> {
    let mut frame = header.encode().to_vec();
    frame.resize(HEADER_BYTES + 32 + payload.len() + TAG_BYTES, 0);
    let n = handshake
        .write_message(payload, &mut frame[HEADER_BYTES..])
        .ok()?;
    frame.truncate(HEADER_BYTES + n);
    Some(frame)
}

fn seal_on(
    session: &mut Session,
    from: DeviceId,
    to: DeviceId,
    urgent: bool,
    hops: u8,
    body: &[u8],
) -> Option<Vec<u8>> {
    if body.len() > MAX_BODY_BYTES {
        return None;
    }
    let header = Header {
        kind: if urgent {
            Kind::UrgentMessage
        } else {
            Kind::Message
        },
        hops,
        source: from,
        destination: to,
        session: session.id,
        counter: session.sent,
    };
    let mut frame = header.encode().to_vec();
    frame.resize(HEADER_BYTES + body.len() + TAG_BYTES, 0);
    session
        .keys
        .write_message_with_additional_data(
            header.counter,
            &header.protected(),
            body,
            &mut frame[HEADER_BYTES..],
        )
        .ok()?;
    session.sent += 1;
    Some(frame)
}

#[cfg(test)]
#[path = "node_tests.rs"]
mod tests;
