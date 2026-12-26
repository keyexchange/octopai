//! Everything the runtime decides, without doing any input or output.
//!
//! The runtime in `mesh` feeds packets in with [`Engine::receive`], takes packets out with
//! [`Engine::next_packet`] and calls [`Engine::tick`] regularly.
//!
//! Messages wait in a queue per link and are encrypted only when they are about to be sent. So
//! counters follow the order of sending, a removed device gets nothing that was still waiting,
//! and a message that waited through a change of keys uses the new ones.

use crate::cert::{DeviceId, Role, UnixSeconds};
use crate::frame::{Header, HEADER_BYTES, HOP_LIMIT, MAX_FRAME_BYTES, TAG_BYTES};
use crate::link::LinkProfile;
use crate::node::{Boot, Delivery, Event, Node, Opened, MAX_BODY_BYTES};
use crate::packet::{max_frame, Fragments, Reassembly, PACKET_HEADER_BYTES, PARTIAL_TTL};
use octopai_crypto::random_bytes;
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};

// First byte of a decrypted message. An empty one only proves the sender.
const PROBE: u8 = 1;
const PROBE_ANSWER: u8 = 2;
const DATA: u8 = 3;
const RELIABLE: u8 = 4;
const ACK: u8 = 5;
/// A handshake frame for the session that will replace this one.
const HANDSHAKE: u8 = 6;
/// Added when the message may have come through a relay, so the answer should be able to go back
/// the same way.
const RELAYED: u8 = 0x80;

/// Kind and message number.
const DATA_HEADER_BYTES: usize = 9;
/// Largest message an application can send.
pub const MAX_PAYLOAD_BYTES: usize = MAX_BODY_BYTES - DATA_HEADER_BYTES;

/// Probes remembered per peer and link, for the loss figure.
const PROBES_KEPT: usize = 10;
/// Shortest silence that makes a device greet a peer again.
const GREET_AFTER: Duration = Duration::from_secs(5);
/// Shortest time that a relayed frame may wait to be sent. Longer on slow links.
const RELAY_WAIT: Duration = Duration::from_secs(30);
/// How many frames of the largest size a slow link can send while a relayed frame waits. One may
/// be ahead of it, and its lane takes turns with two others.
const RELAY_WAIT_FRAMES: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Priority {
    /// Sent before anything of normal priority, even in the middle of a large message.
    Urgent,
    Normal,
}

/// Where a message stands among all messages from the same device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Order {
    /// Drawn at random each time the sender starts.
    pub run: [u8; 8],
    /// Rises with every message the sender sends, to anyone.
    pub number: u64,
}

impl Order {
    /// Whether this message was sent after `other`, by the same device. `None` if the device
    /// restarted in between, since the two cannot be compared then.
    pub fn is_after(&self, other: &Self) -> Option<bool> {
        (self.run == other.run).then_some(self.number > other.number)
    }
}

/// A message together with all that is known about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Received {
    /// The sender's name, from its certificate.
    pub from: String,
    pub device: DeviceId,
    pub role: Role,
    pub payload: Vec<u8>,
    pub priority: Priority,
    pub reliable: bool,
    pub order: Order,
}

/// A link's state for one peer.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkStatus {
    pub link: String,
    /// The peer has answered over this link recently, without a relay.
    pub up: bool,
    /// Time from sending a probe to its answer, for the last one answered.
    pub round_trip: Option<Duration>,
    /// Share of recent probes without an answer, from 0 to 1. `None` before the first result.
    pub loss: Option<f32>,
}

/// What is known about one enrolled device.
#[derive(Debug, Clone, PartialEq)]
pub struct PeerStatus {
    pub name: String,
    pub id: DeviceId,
    pub role: Role,
    pub certificate_expires: UnixSeconds,
    /// There is a session with this device. It may have gone out of reach since.
    pub connected: bool,
    /// No link reaches the device directly, but it answers through a relay.
    pub via_relay: bool,
    /// Time since the last authentic message.
    pub last_heard: Option<Duration>,
    pub links: Vec<LinkStatus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    UnknownDevice,
    TooLarge(usize),
    NotConnected,
    Busy,
}

/// Marks a queued job so that a second one for the same purpose is not added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tag {
    None,
    Hello(DeviceId),
    Reply(DeviceId, u32),
    Probe(DeviceId, bool),
    Reliable(u64),
    /// An acknowledgement of a message from this run of the peer. Another run numbers its
    /// messages from the start again.
    Ack(Boot, u64),
}

enum Content {
    /// Encrypt this for `to` when its turn comes.
    Plain {
        to: DeviceId,
        urgent: bool,
        hops: u8,
        body: Vec<u8>,
        probe: Option<u32>,
    },
    Frame(Vec<u8>),
}

struct Job {
    content: Content,
    tag: Tag,
    /// The devices at both ends, for dropping the job if one is removed.
    ends: (DeviceId, DeviceId),
    /// When a frame for two other devices was queued. `None` for this device's own jobs.
    relayed_at: Option<Instant>,
    /// Set once the first packet has gone out.
    under_way: Option<std::iter::Peekable<Fragments>>,
}

/// Bytes a byte stream adds to a packet at most, for packets up to 500 bytes.
pub(crate) const STREAM_BYTES: usize = 10;

/// Queue lanes. The first two always go first, in this order; the others take turns.
///
/// Handshakes, probes and acknowledgements are few and small. Behind a run of urgent messages
/// they would come too late, and a working link would look dead.
const CONTROL: usize = 0;
const URGENT: usize = 1;
const RELAY_URGENT: usize = 2;
const NORMAL: usize = 3;
const RELAY: usize = 4;

struct LinkState {
    profile: LinkProfile,
    packet_bytes: usize,
    lanes: [VecDeque<Job>; 5],
    turn: usize,
    sender: [u8; 2],
    next_frame: u16,
    reassembly: Reassembly,
}

impl LinkState {
    fn push(&mut self, lane: usize, capacity: usize, job: Job) -> bool {
        if job.tag != Tag::None && self.lanes[lane].iter().any(|j| j.tag == job.tag) {
            return true;
        }
        let relayed = lane == RELAY || lane == RELAY_URGENT;
        // One pair may fill a quarter of a relay lane. When a lane is full, others have to
        // make room, so that forged frames cannot shut out real ones for good.
        let pair_full = relayed
            && self.lanes[lane]
                .iter()
                .filter(|j| j.ends == job.ends)
                .count()
                >= capacity.div_ceil(4);
        if pair_full {
            return false;
        }
        if self.lanes[lane].len() >= capacity && !(relayed && self.make_room(lane, job.ends)) {
            return false;
        }
        self.lanes[lane].push_back(job);
        true
    }

    /// How long a relayed frame may wait. A relay cannot tell a forged frame from a real one, so
    /// without a limit a burst of forgeries would occupy a slow link long after it ended.
    fn relay_wait(&self) -> Duration {
        let Some(rate) = self.profile.bytes_per_second else {
            return RELAY_WAIT;
        };
        let part = self.packet_bytes.saturating_sub(PACKET_HEADER_BYTES).max(1);
        let packets = MAX_FRAME_BYTES.div_ceil(part);
        // What the link really spends on a frame, counted as `write_link` in `mesh` does.
        let frame = MAX_FRAME_BYTES + packets * (PACKET_HEADER_BYTES + STREAM_BYTES);
        let seconds = (RELAY_WAIT_FRAMES * frame).div_ceil(rate.max(1) as usize);
        Duration::from_secs(seconds as u64).max(RELAY_WAIT)
    }

    /// Drop relayed frames that have waited too long. One that is under way is finished.
    fn drop_stale(&mut self, now: Instant) {
        let limit = self.relay_wait();
        for lane in [RELAY_URGENT, RELAY] {
            self.lanes[lane].retain(|j| {
                j.under_way.is_some()
                    || j.relayed_at
                        .is_none_or(|t| now.saturating_duration_since(t) < limit)
            });
        }
    }

    /// Drop the last job of the pair with the most. If no pair has more than `ends` would have,
    /// drop one at random, so that no one can count on keeping others out.
    fn make_room(&mut self, lane: usize, ends: (DeviceId, DeviceId)) -> bool {
        let jobs = &mut self.lanes[lane];
        let mut counts: HashMap<(DeviceId, DeviceId), usize> = HashMap::new();
        for job in jobs.iter() {
            *counts.entry(job.ends).or_default() += 1;
        }
        let own = counts.get(&ends).copied().unwrap_or(0) + 1;
        let most = counts.into_iter().max_by_key(|(_, n)| *n);
        let victim = match most {
            Some((pair, n)) if n > own => jobs.iter().rposition(|j| j.ends == pair),
            _ => {
                let r = random_bytes(4);
                let r = u32::from_be_bytes([r[0], r[1], r[2], r[3]]) as usize;
                // The first may be under way already.
                jobs.len()
                    .checked_sub(1)
                    .filter(|n| *n > 0)
                    .map(|n| 1 + r % n)
            }
        };
        victim.and_then(|i| jobs.remove(i)).is_some()
    }

    fn pick(&mut self) -> Option<usize> {
        if let Some(first) = [CONTROL, URGENT]
            .into_iter()
            .find(|&lane| !self.lanes[lane].is_empty())
        {
            return Some(first);
        }
        let lane = (0..3)
            .map(|i| RELAY_URGENT + (self.turn + i) % 3)
            .find(|&lane| !self.lanes[lane].is_empty())?;
        self.turn = lane + 1 - RELAY_URGENT; // The lane after this one is first next time.
        Some(lane)
    }

    fn fits(&self, body_bytes: usize) -> bool {
        HEADER_BYTES + TAG_BYTES + body_bytes <= max_frame(self.packet_bytes)
    }
}

/// What probes have shown about one peer on one link.
#[derive(Default)]
struct Reach {
    /// Number, time sent, and whether it was answered.
    probes: VecDeque<(u32, Instant, bool)>,
    probed: Option<Instant>,
    probed_for_relay: Option<Instant>,
    answered: Option<Instant>,
    round_trip: Option<Duration>,
    greeted: Option<Instant>,
}

impl Reach {
    fn is_up(&self, profile: &LinkProfile, now: Instant) -> bool {
        self.answered
            .is_some_and(|t| now.saturating_duration_since(t) < profile.down_after())
    }

    fn loss(&self, profile: &LinkProfile, now: Instant) -> Option<f32> {
        // A probe still counts as on its way until the next one is due.
        let known = |p: &&(u32, Instant, bool)| {
            p.2 || now.saturating_duration_since(p.1) >= profile.probe_every
        };
        let all = self.probes.iter().filter(known).count();
        let lost = self.probes.iter().filter(known).filter(|p| !p.2).count();
        (all > 0).then(|| lost as f32 / all as f32)
    }
}

/// The tag for a reply frame, from the destination and session in its header.
fn reply_tag(reply: &[u8]) -> Tag {
    match Header::decode(reply) {
        Some((header, _)) => Tag::Reply(header.destination, header.session),
        None => Tag::None,
    }
}

fn is_due(last: Option<Instant>, every: Duration, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= every)
}

#[derive(Default)]
struct Contact {
    reach: Vec<Reach>,
    relay_until: Option<Instant>,
}

struct Waiting {
    peer: DeviceId,
    done: oneshot::Sender<()>,
}

pub(crate) struct Inboxes {
    pub urgent: mpsc::Sender<Received>,
    pub normal: mpsc::Sender<Received>,
}

pub(crate) struct Engine {
    pub node: Node,
    links: Vec<LinkState>,
    contacts: HashMap<DeviceId, Contact>,
    waiting: HashMap<u64, Waiting>,
    inboxes: Inboxes,
    capacity: usize,
    next_probe: u32,
    /// Messages that arrived but found the application's queue full.
    pub overflowed: u64,
}

impl Engine {
    pub fn new(
        mut node: Node,
        links: Vec<(LinkProfile, usize)>,
        capacity: usize,
        inboxes: Inboxes,
    ) -> Self {
        let slowest = links.iter().map(|l| l.0.down_after()).max();
        let slowest = slowest.unwrap_or_default();
        node.limits.idle = node.limits.idle.max(slowest);
        // Time for about ten handshake packets, on the slowest link.
        let at_rate = |p: &LinkProfile, bytes: usize| {
            let rate = p.bytes_per_second.unwrap_or(u32::MAX).max(1);
            Duration::from_secs(bytes as u64 / u64::from(rate))
        };
        let handshake = links.iter().map(|l| at_rate(&l.0, 1_000)).max();
        node.limits.handshake = node
            .limits
            .handshake
            .max(slowest)
            .max(handshake.unwrap_or_default());
        let links = links
            .into_iter()
            .map(|(profile, packet_bytes)| {
                let r = random_bytes(4);
                // Others may put a few packets of their own between two of one frame.
                let patience = at_rate(&profile, 5 * (packet_bytes + STREAM_BYTES));
                LinkState {
                    profile,
                    packet_bytes,
                    lanes: Default::default(),
                    turn: 0,
                    sender: [r[0], r[1]],
                    next_frame: u16::from_be_bytes([r[2], r[3]]),
                    reassembly: Reassembly::new(MAX_FRAME_BYTES, patience.max(PARTIAL_TTL)),
                }
            })
            .collect();
        Self {
            node,
            links,
            contacts: HashMap::new(),
            waiting: HashMap::new(),
            inboxes,
            capacity,
            next_probe: 0,
            overflowed: 0,
        }
    }

    pub fn set_packet_bytes(&mut self, link: usize, bytes: usize) {
        self.links[link].packet_bytes = bytes;
    }

    fn contact(&mut self, id: DeviceId) -> &mut Contact {
        let n = self.links.len();
        let contact = self.contacts.entry(id).or_default();
        contact.reach.resize_with(n, Reach::default);
        contact
    }

    fn is_up(&self, id: &DeviceId, link: usize, now: Instant) -> bool {
        self.contacts
            .get(id)
            .is_some_and(|c| c.reach[link].is_up(&self.links[link].profile, now))
    }

    fn any_up(&self, id: &DeviceId, now: Instant) -> bool {
        (0..self.links.len()).any(|l| self.is_up(id, l, now))
    }

    fn push_plain(
        &mut self,
        link: usize,
        to: DeviceId,
        urgent: bool,
        hops: u8,
        body: Vec<u8>,
        tag: Tag,
    ) -> bool {
        let job = Job {
            content: Content::Plain {
                to,
                urgent,
                hops,
                body,
                probe: None,
            },
            tag,
            ends: (self.node.id(), to),
            relayed_at: None,
            under_way: None,
        };
        let is_data = |job: &Job| match &job.content {
            Content::Plain { body, .. } => body
                .first()
                .is_some_and(|k| matches!(k & !RELAYED, DATA | RELIABLE)),
            Content::Frame(_) => false,
        };
        let lane = match (is_data(&job), urgent) {
            (false, _) => CONTROL,
            (true, true) => URGENT,
            (true, false) => NORMAL,
        };
        self.links[link].push(lane, self.capacity, job)
    }

    fn push_frame(&mut self, link: usize, to: DeviceId, frame: Vec<u8>, tag: Tag) {
        let job = Job {
            content: Content::Frame(frame),
            tag,
            ends: (self.node.id(), to),
            relayed_at: None,
            under_way: None,
        };
        // Anyone can have a recorded hello answered in the open. Such answers take turns with other
        // messages, or a few recordings would keep a slow link busy for good.
        let lane = match job.tag {
            Tag::Reply(..) => RELAY_URGENT,
            _ => CONTROL,
        };
        self.links[link].push(lane, self.capacity, job);
    }

    // ---- Sending ------------------------------------------------------------------------

    fn check(&self, to: &DeviceId, payload: usize) -> Result<(), Refusal> {
        if !self.node.may_talk(to) {
            return Err(Refusal::UnknownDevice);
        }
        let largest = self
            .links
            .iter()
            .map(|l| {
                max_frame(l.packet_bytes).min(MAX_FRAME_BYTES)
                    - HEADER_BYTES
                    - TAG_BYTES
                    - DATA_HEADER_BYTES
            })
            .max()
            .unwrap_or(0);
        if payload > largest {
            return Err(Refusal::TooLarge(largest));
        }
        Ok(())
    }

    fn data(kind: u8, number: u64, payload: &[u8]) -> Vec<u8> {
        let mut body = Vec::with_capacity(DATA_HEADER_BYTES + payload.len());
        body.push(kind);
        body.extend_from_slice(&number.to_be_bytes());
        body.extend_from_slice(payload);
        body
    }

    /// Queue a message on the best working link. With no direct link, queue it on every link
    /// for relays to pass on.
    pub fn send(
        &mut self,
        to: DeviceId,
        payload: &[u8],
        priority: Priority,
        now: Instant,
    ) -> Result<(), Refusal> {
        self.check(&to, payload.len())?;
        if !self.node.is_connected(&to, now) {
            return Err(Refusal::NotConnected);
        }
        let number = self.node.next_message_number();
        let body = Self::data(DATA, number, payload);
        let urgent = priority == Priority::Urgent;
        let mut links: Vec<_> = (0..self.links.len())
            .filter(|&l| self.links[l].fits(body.len()))
            .collect();
        if links.iter().any(|&l| self.is_up(&to, l, now)) {
            links.retain(|&l| self.is_up(&to, l, now));
            links.sort_by_key(|&l| {
                let reach = &self.contacts[&to].reach[l];
                let profile = &self.links[l].profile;
                let poor = reach.loss(profile, now).is_some_and(|x| x > 0.5);
                (poor, profile.cost, reach.round_trip)
            });
            let sent = links
                .into_iter()
                .any(|l| self.push_plain(l, to, urgent, 0, body.clone(), Tag::None));
            return if sent { Ok(()) } else { Err(Refusal::Busy) };
        }
        let mut sent = false;
        for l in links {
            sent |= self.push_plain(l, to, urgent, HOP_LIMIT, body.clone(), Tag::None);
        }
        if sent {
            Ok(())
        } else {
            Err(Refusal::Busy)
        }
    }

    /// Prepare a reliable message. The receiver end of the channel fires when it is acknowledged
    /// and closes if the device is removed.
    pub fn begin_reliable(
        &mut self,
        to: DeviceId,
        payload: usize,
    ) -> Result<(u64, oneshot::Receiver<()>), Refusal> {
        self.check(&to, payload)?;
        let number = self.node.next_message_number();
        let (done, acknowledged) = oneshot::channel();
        self.waiting.insert(number, Waiting { peer: to, done });
        Ok((number, acknowledged))
    }

    /// Queue another copy of a reliable message on every link where one is due. `sent` holds the
    /// time of the last copy per link.
    pub fn repeat_reliable(
        &mut self,
        number: u64,
        payload: &[u8],
        priority: Priority,
        sent: &mut Vec<Option<Instant>>,
        now: Instant,
    ) {
        sent.resize(self.links.len(), None);
        let Some(to) = self.waiting.get(&number).map(|w| w.peer) else {
            return;
        };
        if !self.node.is_connected(&to, now) {
            return;
        }
        // The first copies go to direct links only. If that was not enough, relays may help.
        let relayed = !self.any_up(&to, now) || sent.iter().any(Option::is_some);
        let (kind, hops) = if relayed {
            (RELIABLE | RELAYED, HOP_LIMIT)
        } else {
            (RELIABLE, 0)
        };
        let body = Self::data(kind, number, payload);
        for (link, last) in sent.iter_mut().enumerate() {
            let state = &self.links[link];
            if !state.fits(body.len()) || !is_due(*last, state.profile.retry_every, now) {
                continue;
            }
            let urgent = priority == Priority::Urgent;
            if self.push_plain(link, to, urgent, hops, body.clone(), Tag::Reliable(number)) {
                *last = Some(now);
            }
        }
    }

    /// Stop repeating a reliable message and drop copies that are still queued.
    pub fn end_reliable(&mut self, number: u64) {
        self.waiting.remove(&number);
        for lane in self.links.iter_mut().flat_map(|l| &mut l.lanes) {
            lane.retain(|j| j.tag != Tag::Reliable(number));
        }
    }

    /// The next packet to send on a link, encrypting its message if this is the first.
    pub fn next_packet(&mut self, link: usize, now: Instant) -> Option<Vec<u8>> {
        self.links[link].drop_stale(now);
        loop {
            let lane = self.links[link].pick()?;
            let mut job = self.links[link].lanes[lane].pop_front()?;
            let me = self.node.id();
            let allowed = |id: DeviceId| id == me || self.node.may_talk(&id);
            if !allowed(job.ends.0) || !allowed(job.ends.1) {
                continue;
            }
            // Encrypted for the peer's present run, so it has to be about that run.
            if matches!(job.tag, Tag::Ack(run, _) if self.node.run_of(&job.ends.1) != Some(run)) {
                continue;
            }
            let packets = match &mut job.under_way {
                Some(packets) => packets,
                None => {
                    let Some(packets) = self.start(link, &mut job.content, now) else {
                        continue;
                    };
                    job.under_way.insert(packets.peekable())
                }
            };
            let packet = packets.next()?;
            if packets.peek().is_some() {
                self.links[link].lanes[lane].push_front(job);
            }
            return Some(packet);
        }
    }

    fn start(&mut self, link: usize, content: &mut Content, now: Instant) -> Option<Fragments> {
        let (frame, probe) = match content {
            Content::Frame(frame) => (std::mem::take(frame), None),
            Content::Plain {
                to,
                urgent,
                hops,
                body,
                probe,
            } => {
                let frame = self.node.seal(to, *urgent, *hops, body, now)?;
                (frame, probe.map(|n| (*to, n)))
            }
        };
        if let Some((to, number)) = probe {
            let probes = &mut self.contact(to).reach[link].probes;
            if probes.len() >= PROBES_KEPT {
                probes.pop_front();
            }
            probes.push_back((number, now, false));
        }
        let state = &mut self.links[link];
        state.next_frame = state.next_frame.wrapping_add(1);
        Fragments::new(state.sender, state.next_frame, frame, state.packet_bytes)
    }

    // ---- Receiving ----------------------------------------------------------------------

    /// Take in one packet. Returns whether something may now be sent that could not before.
    pub fn receive(&mut self, link: usize, address: &[u8], packet: &[u8], now: Instant) -> bool {
        let Some(frame) = self.links[link].reassembly.add(address, packet, now) else {
            return false;
        };
        match self.node.handle(&frame, now) {
            None => false,
            Some(Event::Reply(reply)) => {
                let tag = reply_tag(&reply);
                if let Tag::Reply(to, _) = tag {
                    self.push_frame(link, to, reply, tag);
                }
                true
            }
            Some(Event::Confirm { peer, session }) => {
                self.confirm(peer, session, now);
                true
            }
            Some(Event::Forward {
                frame,
                pair,
                urgent,
            }) => {
                let lane = if urgent { RELAY_URGENT } else { RELAY };
                let capacity = self.capacity;
                for l in &mut self.links {
                    let job = Job {
                        content: Content::Frame(frame.clone()),
                        tag: Tag::None,
                        ends: pair,
                        relayed_at: Some(now),
                        under_way: None,
                    };
                    l.drop_stale(now);
                    l.push(lane, capacity, job);
                }
                true
            }
            Some(Event::Message(message)) => {
                if message.new_session {
                    self.probe_now(message.from, now);
                }
                self.message(link, message, now);
                true
            }
        }
    }

    /// Prove this device on a session it has just completed.
    fn confirm(&mut self, peer: DeviceId, session: u32, now: Instant) {
        if let Some(proof) = self.node.confirm(&peer, session) {
            for l in 0..self.links.len() {
                self.push_frame(l, peer, proof.clone(), Tag::None);
            }
        }
        self.probe_now(peer, now);
    }

    fn message(&mut self, link: usize, m: Opened, now: Instant) {
        let Some((&kind, rest)) = m.body.split_first() else {
            return;
        };
        let relayed = kind & RELAYED != 0;
        let answer = |kind: u8, content: &[u8]| {
            let mut body = vec![if relayed { kind | RELAYED } else { kind }];
            body.extend_from_slice(content);
            body
        };
        let hops = if relayed { HOP_LIMIT } else { 0 };
        // Probes and their answers are about one link, so they must not come through a relay.
        let direct = !relayed && m.hops == 0;
        match kind & !RELAYED {
            PROBE if rest.len() == 4 && (relayed || direct) => {
                let body = answer(PROBE_ANSWER, rest);
                self.push_plain(link, m.from, true, hops, body, Tag::None);
            }
            // Such an answer may also arrive directly, which says nothing about relays.
            PROBE_ANSWER if relayed && m.hops == HOP_LIMIT => {}
            PROBE_ANSWER if relayed => {
                let good_for = self.links[link].profile.probe_every * 6;
                self.contact(m.from).relay_until = Some(now + good_for);
            }
            PROBE_ANSWER if direct => {
                let reach = &mut self.contact(m.from).reach[link];
                let number = rest.iter().fold(0, |n: u64, b| n << 8 | u64::from(*b));
                let probe = reach
                    .probes
                    .iter_mut()
                    .find(|p| u64::from(p.0) == number && !p.2);
                if let Some((_, sent, answered)) = probe {
                    *answered = true;
                    reach.round_trip = Some(now.saturating_duration_since(*sent));
                    reach.answered = Some(now);
                }
            }
            kind @ (DATA | RELIABLE) => {
                let Some((number, payload)) = rest.split_first_chunk::<8>() else {
                    return;
                };
                let number_value = u64::from_be_bytes(*number);
                let reliable = kind == RELIABLE;
                if reliable {
                    match self.node.delivery(&m.from, number_value) {
                        Delivery::TooOld => return,
                        Delivery::Repeat => {
                            let (body, tag) = (answer(ACK, number), Tag::Ack(m.boot, number_value));
                            self.push_plain(link, m.from, true, hops, body, tag);
                            return;
                        }
                        Delivery::New => {}
                    }
                }
                if !reliable && !self.node.is_first_copy(&m.from, number_value) {
                    return;
                }
                if !self.deliver(&m, reliable, number_value, payload) {
                    // Not acknowledged, so a reliable message will come again.
                    self.overflowed += 1;
                    return;
                }
                if reliable {
                    self.node.mark_delivered(&m.from, number_value);
                    let (body, tag) = (answer(ACK, number), Tag::Ack(m.boot, number_value));
                    self.push_plain(link, m.from, true, hops, body, tag);
                }
            }
            ACK => {
                let Ok(number) = rest.try_into().map(u64::from_be_bytes) else {
                    return;
                };
                // Only the device the message was meant for can acknowledge it.
                if self.waiting.get(&number).is_some_and(|w| w.peer == m.from) {
                    if let Some(waiting) = self.waiting.remove(&number) {
                        let _ = waiting.done.send(());
                    }
                    self.end_reliable(number);
                }
            }
            HANDSHAKE => match self.node.handle_private(&m.from, rest, now) {
                Some(Event::Reply(reply)) => {
                    let tag = reply_tag(&reply);
                    self.push_plain(link, m.from, true, hops, answer(HANDSHAKE, &reply), tag);
                }
                Some(Event::Confirm { peer, session }) => self.confirm(peer, session, now),
                _ => {}
            },
            _ => {}
        }
    }

    /// Put a message into the application's queue. Returns whether it got there.
    fn deliver(&self, m: &Opened, reliable: bool, number: u64, payload: &[u8]) -> bool {
        let Some(cert) = self.node.certificate(&m.from) else {
            return false;
        };
        let (inbox, priority) = if m.urgent {
            (&self.inboxes.urgent, Priority::Urgent)
        } else {
            (&self.inboxes.normal, Priority::Normal)
        };
        let run: Boot = m.boot;
        inbox
            .try_send(Received {
                from: cert.name.clone(),
                device: m.from,
                role: cert.role,
                payload: payload.to_vec(),
                priority,
                reliable,
                order: Order { run, number },
            })
            .is_ok()
    }

    // ---- Time ---------------------------------------------------------------------------

    /// Send what is due: hellos and probes. Call several times a second.
    pub fn tick(&mut self, now: Instant, wall: UnixSeconds) {
        self.node.tick(now, wall);
        let peers = self.node.peer_ids();
        self.contacts.retain(|id, _| peers.contains(id));
        self.waiting.retain(|_, w| peers.contains(&w.peer));
        for id in peers {
            if !self.node.may_talk(&id) {
                self.forget(&id);
                continue;
            }
            let patience = self.patience(&id, now);
            self.node.set_greet_after(&id, patience);
            let private = self.node.greets_privately(&id, now);
            if let Some(hello) = self.node.greet(&id, now) {
                let relayed = !self.any_up(&id, now);
                for link in 0..self.links.len() {
                    let every = self.links[link].profile.probe_every;
                    let greeted = &mut self.contact(id).reach[link].greeted;
                    if is_due(*greeted, every, now) {
                        *greeted = Some(now);
                        if private {
                            let (flag, hops) = if relayed {
                                (RELAYED, HOP_LIMIT)
                            } else {
                                (0, 0)
                            };
                            let body = [&[HANDSHAKE | flag], &hello[..]].concat();
                            self.push_plain(link, id, true, hops, body, Tag::Hello(id));
                        } else {
                            self.push_frame(link, id, hello.clone(), Tag::Hello(id));
                        }
                    }
                }
            }
            if self.node.is_connected(&id, now) {
                self.probe(id, now);
            }
        }
    }

    /// How long a peer may be silent before it is greeted again: a few seconds, or longer if the
    /// links that reach it are checked less often.
    fn patience(&self, id: &DeviceId, now: Instant) -> Duration {
        let up = (0..self.links.len()).filter(|&l| self.is_up(id, l, now));
        let quickest = up.map(|l| self.links[l].profile.down_after()).min();
        let relayed = self
            .contacts
            .get(id)
            .and_then(|c| c.relay_until)
            .map(|until| until.saturating_duration_since(now));
        quickest.or(relayed).unwrap_or_default().max(GREET_AFTER)
    }

    fn probe_now(&mut self, id: DeviceId, now: Instant) {
        for reach in &mut self.contact(id).reach {
            reach.probed = None;
            reach.probed_for_relay = None;
        }
        self.probe(id, now);
    }

    fn probe(&mut self, id: DeviceId, now: Instant) {
        let reachable = self.any_up(&id, now);
        for link in 0..self.links.len() {
            let every = self.links[link].profile.probe_every;
            let reach = &mut self.contact(id).reach[link];
            if is_due(reach.probed, every, now) {
                reach.probed = Some(now);
                self.push_probe(link, id, false);
            }
            let reach = &mut self.contact(id).reach[link];
            if !reachable && is_due(reach.probed_for_relay, every * 2, now) {
                reach.probed_for_relay = Some(now);
                self.push_probe(link, id, true);
            }
        }
    }

    fn push_probe(&mut self, link: usize, to: DeviceId, relayed: bool) {
        self.next_probe = self.next_probe.wrapping_add(1);
        let number = self.next_probe;
        let (kind, hops) = if relayed {
            (PROBE | RELAYED, HOP_LIMIT)
        } else {
            (PROBE, 0)
        };
        let mut body = vec![kind];
        body.extend_from_slice(&number.to_be_bytes());
        let job = Job {
            content: Content::Plain {
                to,
                urgent: true,
                hops,
                body,
                probe: (!relayed).then_some(number),
            },
            tag: Tag::Probe(to, relayed),
            ends: (self.node.id(), to),
            relayed_at: None,
            under_way: None,
        };
        self.links[link].push(CONTROL, self.capacity, job);
    }

    // ---- Devices ------------------------------------------------------------------------

    pub fn revoke(&mut self, id: &DeviceId) -> bool {
        let known = self.node.revoke(id);
        self.forget(id);
        known
    }

    /// Drop everything queued for, from or about a device.
    fn forget(&mut self, id: &DeviceId) {
        self.contacts.remove(id);
        self.waiting.retain(|_, w| w.peer != *id);
        for lane in self.links.iter_mut().flat_map(|l| &mut l.lanes) {
            lane.retain(|j| j.ends.0 != *id && j.ends.1 != *id);
        }
    }

    pub fn status(&self, now: Instant) -> Vec<PeerStatus> {
        let mut all: Vec<_> = self
            .node
            .peer_ids()
            .iter()
            .filter_map(|id| {
                let cert = self.node.certificate(id)?;
                let contact = self.contacts.get(id);
                let links = self.links.iter().enumerate().map(|(l, link)| {
                    let reach = contact.map(|c| &c.reach[l]);
                    LinkStatus {
                        link: link.profile.name.clone(),
                        up: self.is_up(id, l, now),
                        round_trip: reach.and_then(|r| r.round_trip),
                        loss: reach.and_then(|r| r.loss(&link.profile, now)),
                    }
                });
                let relayed = contact
                    .and_then(|c| c.relay_until)
                    .is_some_and(|until| now < until);
                Some(PeerStatus {
                    name: cert.name.clone(),
                    id: *id,
                    role: cert.role,
                    certificate_expires: cert.expires,
                    connected: self.node.is_connected(id, now),
                    via_relay: relayed && !self.any_up(id, now),
                    last_heard: self
                        .node
                        .last_heard(id)
                        .map(|t| now.saturating_duration_since(t)),
                    links: links.collect(),
                })
            })
            .collect();
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
