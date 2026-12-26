//! Tests of queues, probes and delivery, without a runtime. Packets are carried by hand.

use super::*;
use crate::cert::{FleetKey, Role};
use crate::DeviceKey;
use std::collections::HashSet;

const FAR: UnixSeconds = 10_000;
const NOW: UnixSeconds = 1_000;

struct Device {
    engine: Engine,
    id: DeviceId,
    urgent: mpsc::Receiver<Received>,
    normal: mpsc::Receiver<Received>,
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Devices named `d0`, `d1` and so on, all enrolled with each other.
fn devices(n: usize, links: &[(LinkProfile, usize)], inbox: usize, queue: usize) -> Vec<Device> {
    let fleet = FleetKey::generate();
    let keys: Vec<_> = (0..n).map(|_| DeviceKey::generate()).collect();
    keys.iter()
        .map(|key| {
            let mut node = Node::new(key.clone());
            for (i, k) in keys.iter().enumerate() {
                let cert = fleet.issue(&format!("d{i}"), Role::Sensor, k.public(), FAR);
                node.enroll(cert, &fleet.public(), NOW).unwrap();
            }
            let (urgent_tx, urgent) = mpsc::channel(inbox);
            let (normal_tx, normal) = mpsc::channel(inbox);
            let inboxes = Inboxes {
                urgent: urgent_tx,
                normal: normal_tx,
            };
            Device {
                engine: Engine::new(node, links.to_vec(), queue, inboxes),
                id: key.id(),
                urgent,
                normal,
            }
        })
        .collect()
}

fn fast(name: &str) -> (LinkProfile, usize) {
    (LinkProfile::fast(name), 1200)
}

/// Carry packets between all devices until nothing is left. `carries(from, to, link)` says who
/// hears whom.
fn settle(all: &mut [Device], now: Instant, carries: impl Fn(usize, usize, usize) -> bool) {
    loop {
        let mut quiet = true;
        for from in 0..all.len() {
            for link in 0..all[from].engine.links.len() {
                while let Some(packet) = all[from].engine.next_packet(link, now) {
                    quiet = false;
                    for (to, device) in all.iter_mut().enumerate() {
                        if to != from && carries(from, to, link) {
                            device.engine.receive(link, &[from as u8], &packet, now);
                        }
                    }
                }
            }
        }
        if quiet {
            return;
        }
    }
}

fn tick(all: &mut [Device], now: Instant) {
    all.iter_mut().for_each(|d| d.engine.tick(now, NOW));
}

fn drain(engine: &mut Engine, link: usize, now: Instant) -> Vec<Vec<u8>> {
    std::iter::from_fn(|| engine.next_packet(link, now)).collect()
}

const ALL: fn(usize, usize, usize) -> bool = |_, _, _| true;

fn connected(links: &[(LinkProfile, usize)], inbox: usize) -> (Vec<Device>, Instant) {
    let mut all = devices(2, links, inbox, 64);
    let t = Instant::now();
    tick(&mut all, t);
    settle(&mut all, t, ALL);
    (all, t)
}

#[test]
fn devices_connect_and_report_every_link() {
    let (all, t) = connected(&[fast("wifi"), (LinkProfile::slow("lora", 100), 64)], 10);
    for (device, other) in [(&all[0], "d1"), (&all[1], "d0")] {
        let status = device.engine.status(t);
        assert_eq!(status.len(), 1);
        let s = &status[0];
        assert_eq!(
            (s.name.as_str(), s.connected, s.via_relay),
            (other, true, false)
        );
        assert_eq!(s.last_heard, Some(Duration::ZERO));
        assert_eq!(s.certificate_expires, FAR);
        let names: Vec<_> = s.links.iter().map(|l| (l.link.as_str(), l.up)).collect();
        assert_eq!(names, [("wifi", true), ("lora", true)]);
        assert_eq!(s.links[0].round_trip, Some(Duration::ZERO));
        assert_eq!(s.links[0].loss, Some(0.0));
    }
}

#[test]
fn a_link_goes_down_after_three_missed_probes_and_shows_loss() {
    let (mut all, t) = connected(&[fast("wifi")], 10);
    for tenth in 1..=40 {
        let now = t + ms(tenth * 100);
        tick(&mut all, now);
        settle(&mut all, now, |_, _, _| false);
        let link = &all[0].engine.status(now)[0].links[0];
        assert_eq!(link.up, tenth < 30, "after {tenth} tenths");
    }
    // Two were answered while connecting, three have been lost since, and the last is still due.
    let loss = all[0].engine.status(t + ms(4_000))[0].links[0].loss;
    assert_eq!(loss, Some(0.6));
}

#[test]
fn an_urgent_message_overtakes_a_large_one_that_is_under_way() {
    let (mut all, t) = connected(&[(LinkProfile::fast("radio"), 64)], 10);
    let (a, b) = all.split_at_mut(1);
    let (a, b) = (&mut a[0], &mut b[0]);
    for _ in 0..5 {
        a.engine
            .send(b.id, &[0; 2_000], Priority::Normal, t)
            .unwrap();
    }
    let first = a.engine.next_packet(0, t).unwrap();
    a.engine.send(b.id, b"stop", Priority::Urgent, t).unwrap();
    // "stop" needs two packets of 64 bytes. They are the very next ones.
    b.engine.receive(0, b"", &first, t);
    for _ in 0..2 {
        let packet = a.engine.next_packet(0, t).unwrap();
        b.engine.receive(0, b"", &packet, t);
    }
    let stop = b.urgent.try_recv().expect("urgent message is there");
    assert_eq!(
        (&stop.payload[..], stop.priority),
        (&b"stop"[..], Priority::Urgent)
    );
    assert!(b.normal.try_recv().is_err());
    // The interrupted message still arrives whole.
    for packet in drain(&mut a.engine, 0, t) {
        b.engine.receive(0, b"", &packet, t);
    }
    for _ in 0..5 {
        assert_eq!(b.normal.try_recv().unwrap().payload, [0; 2_000]);
    }
}

#[test]
fn a_reliable_message_is_acknowledged_only_once_it_is_queued() {
    let (mut all, t) = connected(&[fast("wifi")], 1);
    let to = all[1].id;
    all[0]
        .engine
        .send(to, b"fills the queue", Priority::Normal, t)
        .unwrap();
    settle(&mut all, t, ALL);

    let (number, mut done) = all[0].engine.begin_reliable(to, 3).unwrap();
    let mut sent = Vec::new();
    let mut repeat = |all: &mut Vec<Device>, now| {
        all[0]
            .engine
            .repeat_reliable(number, b"yes", Priority::Normal, &mut sent, now);
        settle(all, now, ALL);
    };
    repeat(&mut all, t);
    assert!(
        done.try_recv().is_err(),
        "queue full, so no acknowledgement"
    );
    assert_eq!(all[1].engine.overflowed, 1);

    assert_eq!(
        all[1].normal.try_recv().unwrap().payload,
        b"fills the queue"
    );
    repeat(&mut all, t + ms(250));
    assert_eq!(done.try_recv(), Ok(()));
    let got = all[1].normal.try_recv().unwrap();
    assert!(got.reliable);
    assert_eq!(got.payload, b"yes");
}

#[test]
fn a_repeat_is_acknowledged_again_but_delivered_once() {
    let (mut all, t) = connected(&[fast("wifi"), fast("ethernet")], 10);
    let to = all[1].id;
    let (number, mut done) = all[0].engine.begin_reliable(to, 1).unwrap();
    let mut sent = Vec::new();
    for i in 0..5 {
        let now = t + ms(i * 250);
        all[0]
            .engine
            .repeat_reliable(number, b"x", Priority::Normal, &mut sent, now);
        // Every acknowledgement is lost.
        settle(&mut all, now, |from, _, _| from == 0);
        assert!(done.try_recv().is_err());
    }
    let now = t + ms(1_250);
    all[0]
        .engine
        .repeat_reliable(number, b"x", Priority::Normal, &mut sent, now);
    settle(&mut all, now, ALL);
    assert_eq!(done.try_recv(), Ok(()));
    assert!(all[1].normal.try_recv().is_ok());
    assert!(all[1].normal.try_recv().is_err());
}

#[test]
fn only_the_addressee_can_acknowledge() {
    let mut all = devices(3, &[fast("wifi")], 10, 64);
    let t = Instant::now();
    tick(&mut all, t);
    settle(&mut all, t, ALL);
    let (a, b) = (all[0].id, all[1].id);
    let (number, mut done) = all[0].engine.begin_reliable(b, 1).unwrap();
    let mut forged = vec![ACK];
    forged.extend_from_slice(&number.to_be_bytes());
    assert!(all[2]
        .engine
        .push_plain(0, a, true, 0, forged.clone(), Tag::None));
    settle(&mut all, t, ALL);
    assert!(done.try_recv().is_err());
    assert!(all[0].engine.waiting.contains_key(&number));

    assert!(all[1].engine.push_plain(0, a, true, 0, forged, Tag::None));
    settle(&mut all, t, ALL);
    assert_eq!(done.try_recv(), Ok(()));
}

#[test]
fn removal_empties_the_queue_and_ends_waiting_messages() {
    let mut all = devices(3, &[(LinkProfile::fast("radio"), 64)], 10, 64);
    let t = Instant::now();
    tick(&mut all, t);
    settle(&mut all, t, ALL);
    let (b, c) = (all[1].id, all[2].id);
    let a = &mut all[0].engine;
    a.send(b, &[1; 500], Priority::Normal, t).unwrap();
    a.send(c, b"other", Priority::Normal, t).unwrap();
    let (_, mut done) = a.begin_reliable(b, 1).unwrap();
    a.next_packet(0, t).unwrap(); // The first is under way.
    assert!(a.revoke(&b));
    assert_eq!(done.try_recv(), Err(oneshot::error::TryRecvError::Closed));
    let rest = drain(a, 0, t);
    assert_eq!(rest.len(), 2, "only the message to the other device");
    assert_eq!(
        a.send(b, b"x", Priority::Normal, t),
        Err(Refusal::UnknownDevice)
    );
    assert!(a.status(t).iter().all(|s| s.id != b));

    // A certificate that expires has the same effect.
    a.send(c, b"late", Priority::Normal, t).unwrap();
    a.tick(t, FAR);
    assert!(drain(a, 0, t).is_empty());
}

#[test]
fn junk_between_one_pair_does_not_shut_out_others_at_a_relay() {
    let mut all = devices(4, &[(LinkProfile::fast("radio"), 200)], 10, 64);
    let t = Instant::now();
    tick(&mut all, t);
    settle(&mut all, t, ALL);
    let ids: Vec<_> = all.iter().map(|d| d.id).collect();
    let real = all[2]
        .engine
        .node
        .seal(&ids[0], false, HOP_LIMIT, b"real", t)
        .unwrap();
    let (others, relay) = all.split_at_mut(3);
    let relay = &mut relay[0].engine;
    let pass = |relay: &mut Engine, number: u16, frame: Vec<u8>| {
        for packet in Fragments::new([9, 9], number, frame, 200).unwrap() {
            relay.receive(0, b"", &packet, t);
        }
    };
    for n in 0..1_000u16 {
        let mut junk = real.clone();
        junk[3..11].copy_from_slice(&ids[0].0);
        junk[11..19].copy_from_slice(&ids[1].0);
        junk[23..31].copy_from_slice(&u64::from(n).to_be_bytes());
        pass(relay, n, junk);
    }
    assert_eq!(
        relay.links[0].lanes[RELAY].len(),
        16,
        "a quarter of the lane"
    );
    pass(relay, 1_000, real.clone());
    assert_eq!(relay.links[0].lanes[RELAY].len(), 17);
    // This device's own messages take turns with relayed ones.
    relay.send(ids[0], b"own", Priority::Normal, t).unwrap();
    let mut own_at = None;
    for i in 0..3 {
        let packet = relay.next_packet(0, t).unwrap();
        others[0].engine.receive(0, b"", &packet, t);
        if own_at.is_none() && others[0].normal.try_recv().is_ok() {
            own_at = Some(i);
        }
    }
    assert!(own_at.is_some_and(|i| i <= 1), "sent at once or second");
}

#[test]
fn a_device_out_of_reach_is_served_through_a_relay() {
    let mut all = devices(3, &[fast("radio")], 10, 64);
    let t = Instant::now();
    // 0 and 2 hear only the relay, 1.
    let line = |from: usize, to: usize, _: usize| from.abs_diff(to) == 1;
    for s in 0..3 {
        let now = t + ms(s * 1_000);
        tick(&mut all, now);
        settle(&mut all, now, line);
    }
    let now = t + ms(2_000);
    let status = all[0].engine.status(now);
    let far = status.iter().find(|s| s.name == "d2").unwrap();
    assert!(far.connected && far.via_relay && !far.links[0].up);
    let near = status.iter().find(|s| s.name == "d1").unwrap();
    assert!(near.connected && !near.via_relay && near.links[0].up);

    let to = all[2].id;
    all[0]
        .engine
        .send(to, b"far", Priority::Normal, now)
        .unwrap();
    let (number, mut done) = all[0].engine.begin_reliable(to, 4).unwrap();
    let mut sent = Vec::new();
    all[0]
        .engine
        .repeat_reliable(number, b"sure", Priority::Normal, &mut sent, now);
    settle(&mut all, now, line);
    assert_eq!(all[2].normal.try_recv().unwrap().payload, b"far");
    assert_eq!(all[2].normal.try_recv().unwrap().payload, b"sure");
    assert_eq!(done.try_recv(), Ok(()));
    assert!(all[1].normal.try_recv().is_err(), "the relay got nothing");

    // Without the relay, the far device is lost after a while.
    for s in 3..12 {
        let now = t + ms(s * 1_000);
        tick(&mut all, now);
        settle(&mut all, now, |_, _, _| false);
    }
    assert!(!all[0].engine.status(t + ms(11_000))[1].via_relay);
}

#[test]
fn sending_is_refused_with_a_reason() {
    let mut all = devices(2, &[(LinkProfile::fast("ble"), 20)], 10, 4);
    let t = Instant::now();
    let to = all[1].id;
    let send =
        |all: &mut Vec<Device>, n: usize| all[0].engine.send(to, &vec![0; n], Priority::Normal, t);
    assert_eq!(send(&mut all, 1), Err(Refusal::NotConnected));
    // 255 packets with 14 bytes of content, less header, tag and message number.
    assert_eq!(send(&mut all, 3_515), Err(Refusal::TooLarge(3_514)));
    tick(&mut all, t);
    settle(&mut all, t, ALL);
    assert_eq!(send(&mut all, 3_514), Ok(()));
    settle(&mut all, t, ALL);
    assert_eq!(all[1].normal.try_recv().unwrap().payload.len(), 3_514);
    for _ in 0..4 {
        assert_eq!(send(&mut all, 1), Ok(()));
    }
    assert_eq!(send(&mut all, 1), Err(Refusal::Busy));
    // The packet size may change while running.
    all[0].engine.set_packet_bytes(0, 244);
    assert_eq!(
        send(&mut all, MAX_PAYLOAD_BYTES + 1),
        Err(Refusal::TooLarge(MAX_PAYLOAD_BYTES))
    );
    assert_eq!(
        all[0]
            .engine
            .begin_reliable(DeviceId([0; 8]), 1)
            .unwrap_err(),
        Refusal::UnknownDevice
    );
}

#[test]
fn a_slow_link_is_not_flooded_with_repeats_and_hellos() {
    let mut all = devices(2, &[(LinkProfile::slow("lora", 100), 200)], 10, 64);
    let t = Instant::now();
    let mut hellos = 0;
    for s in 0..60 {
        all[0].engine.tick(t + ms(s * 1_000), NOW);
        hellos += drain(&mut all[0].engine, 0, t + ms(s * 1_000)).len();
    }
    assert_eq!(hellos, 2, "one hello in 30 seconds");

    let (mut all, t) = connected(&[(LinkProfile::slow("lora", 100), 200)], 10);
    let to = all[1].id;
    let (number, _done) = all[0].engine.begin_reliable(to, 1).unwrap();
    let mut sent = Vec::new();
    for i in 0..40 {
        let now = t + ms(i * 250);
        all[0]
            .engine
            .repeat_reliable(number, b"x", Priority::Normal, &mut sent, now);
    }
    // Nothing was taken from the queue, so there is one copy however often it was offered.
    assert_eq!(all[0].engine.links[0].lanes[NORMAL].len(), 1);
    all[0].engine.end_reliable(number);
    assert!(all[0].engine.links[0].lanes[NORMAL].is_empty());
}

#[test]
fn a_quiet_slow_link_is_not_mistaken_for_a_dead_session() {
    let (mut all, t) = connected(&[(LinkProfile::slow("lora", 100), 200)], 10);
    let mut packets = 0;
    for s in 1..=300 {
        let now = t + ms(s * 1_000);
        tick(&mut all, now);
        while let Some(p) = all[0].engine.next_packet(0, now) {
            packets += 1;
            all[1].engine.receive(0, b"", &p, now);
        }
        for p in drain(&mut all[1].engine, 0, now) {
            all[0].engine.receive(0, b"", &p, now);
        }
        for p in drain(&mut all[0].engine, 0, now) {
            packets += 1;
            all[1].engine.receive(0, b"", &p, now);
        }
    }
    // Ten probes and ten answers in five minutes, and no new handshakes.
    assert_eq!(packets, 20);
}

#[test]
fn malformed_messages_from_an_enrolled_device_are_ignored() {
    let (mut all, t) = connected(&[fast("wifi")], 10);
    let to = all[1].id;
    for kind in 0..=255u8 {
        for len in [0, 1, 3, 4, 5, 7, 8, 9] {
            if matches!(kind & 0x7f, DATA | RELIABLE) && len >= 8 {
                continue;
            }
            let mut body = vec![kind];
            body.extend(vec![0xff; len]);
            all[0].engine.push_plain(0, to, true, 0, body, Tag::None);
            settle(&mut all, t, ALL);
        }
    }
    assert!(all[1].normal.try_recv().is_err() && all[1].urgent.try_recv().is_err());
    all[0].engine.send(to, b"ok", Priority::Normal, t).unwrap();
    settle(&mut all, t, ALL);
    assert_eq!(all[1].normal.try_recv().unwrap().payload, b"ok");
}

#[test]
fn order_tells_newer_from_older() {
    let a = Order {
        run: [1; 8],
        number: 5,
    };
    let b = Order {
        run: [1; 8],
        number: 6,
    };
    let c = Order {
        run: [2; 8],
        number: 9,
    };
    assert_eq!(b.is_after(&a), Some(true));
    assert_eq!(a.is_after(&b), Some(false));
    assert_eq!(a.is_after(&a), Some(false));
    assert_eq!(c.is_after(&a), None);
}

// ---- Found in review -----------------------------------------------------------------------

struct TestFleet {
    key: FleetKey,
    keys: Vec<DeviceKey>,
}

impl TestFleet {
    fn new(n: usize) -> Self {
        Self {
            key: FleetKey::generate(),
            keys: (0..n).map(|_| DeviceKey::generate()).collect(),
        }
    }

    /// Start device `i`. Calling it again is a restart.
    fn start(&self, i: usize, links: &[(LinkProfile, usize)]) -> Device {
        let mut node = Node::new(self.keys[i].clone());
        for (j, k) in self.keys.iter().enumerate() {
            let cert = self
                .key
                .issue(&format!("d{j}"), Role::Sensor, k.public(), FAR);
            node.enroll(cert, &self.key.public(), NOW).unwrap();
        }
        let (urgent_tx, urgent) = mpsc::channel(100_000);
        let (normal_tx, normal) = mpsc::channel(100_000);
        let inboxes = Inboxes {
            urgent: urgent_tx,
            normal: normal_tx,
        };
        Device {
            engine: Engine::new(node, links.to_vec(), 256, inboxes),
            id: self.keys[i].id(),
            urgent,
            normal,
        }
    }
}

// A network with delay, loss and link rates, in steps of 10 ms.

struct Net {
    all: Vec<Device>,
    air: Vec<(u64, usize, usize, usize, Vec<u8>)>,
    ready: Vec<Vec<u64>>,
    delay: Vec<u64>,
    rng: u64,
    loss: u64,
    start: Instant,
    now: u64,
}

impl Net {
    fn new(all: Vec<Device>, delay: &[u64], loss: u64, seed: u64) -> Self {
        Self {
            ready: vec![vec![0; delay.len()]; all.len()],
            all,
            air: Vec::new(),
            delay: delay.to_vec(),
            rng: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
            loss,
            start: Instant::now(),
            now: 0,
        }
    }

    fn random(&mut self, n: u64) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 16) % n
    }

    fn at(&self) -> Instant {
        self.start + ms(self.now)
    }

    fn step(&mut self, reach: impl Fn(usize, usize, usize) -> bool) {
        self.now += 10;
        let t = self.at();
        let due: Vec<_> = {
            let now = self.now;
            let (due, rest) = std::mem::take(&mut self.air)
                .into_iter()
                .partition(|p: &(u64, usize, usize, usize, Vec<u8>)| p.0 <= now);
            self.air = rest;
            due
        };
        for (_, from, to, link, p) in due {
            self.all[to].engine.receive(link, &[from as u8], &p, t);
        }
        for i in 0..self.all.len() {
            // Device ticks are 100 ms apart and not in step with each other.
            if (self.now / 10 + i as u64 * 3).is_multiple_of(10) {
                self.all[i].engine.tick(t, NOW);
            }
            for link in 0..self.delay.len() {
                while self.ready[i][link] <= self.now {
                    let Some(p) = self.all[i].engine.next_packet(link, t) else {
                        break;
                    };
                    let rate = self.all[i].engine.links[link].profile.bytes_per_second;
                    if let Some(rate) = rate {
                        self.ready[i][link] =
                            self.now + (p.len() as u64 + 10) * 1_000 / u64::from(rate);
                    }
                    for to in 0..self.all.len() {
                        if to != i && reach(i, to, link) && self.random(100) >= self.loss {
                            let at = self.now + self.delay[link] + self.random(10) * 10;
                            self.air.push((at, i, to, link, p.clone()));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn an_acknowledgement_does_not_outlive_the_run_it_was_meant_for() {
    let links = [fast("wifi"), (LinkProfile::slow("lora", 100), 200)];
    let fleet = TestFleet::new(2);
    let mut all = vec![fleet.start(0, &links), fleet.start(1, &links)];
    let t = Instant::now();
    tick(&mut all, t);
    settle(&mut all, t, ALL);
    let to = all[1].id;
    let (first, _done) = all[0].engine.begin_reliable(to, 5).unwrap();
    let mut sent = Vec::new();
    all[0]
        .engine
        .repeat_reliable(first, b"first", Priority::Urgent, &mut sent, t);
    // The copy over the slow link arrives; the acknowledgement waits its turn on that link.
    let p = all[0].engine.next_packet(1, t).unwrap();
    all[1].engine.receive(1, &[0], &p, t);
    assert_eq!(all[1].urgent.try_recv().unwrap().payload, b"first");

    // The sender restarts and connects over the fast link before that turn comes.
    all[0] = fleet.start(0, &links);
    let now = t + ms(500);
    tick(&mut all, now);
    for _ in 0..20 {
        while let Some(p) = all[0].engine.next_packet(0, now) {
            all[1].engine.receive(0, &[0], &p, now);
        }
        while let Some(p) = all[1].engine.next_packet(0, now) {
            all[0].engine.receive(0, &[1], &p, now);
        }
    }
    assert!(all[0].engine.node.is_connected(&to, now));
    let (second, mut done) = all[0].engine.begin_reliable(to, 4).unwrap();
    assert_eq!(first, second);
    // Every copy of the new message is lost; only the slow link's queue drains.
    while let Some(p) = all[1].engine.next_packet(1, now) {
        all[0].engine.receive(1, &[1], &p, now);
    }
    assert!(all[1].urgent.try_recv().is_err(), "never delivered");
    assert!(done.try_recv().is_err(), "reported as arrived");
}

#[test]
fn a_best_effort_message_is_delivered_once_through_a_relay() {
    let links = [fast("wifi"), fast("radio")];
    let mut all = devices(3, &links, 10, 64);
    let t = Instant::now();
    let line = |from: usize, to: usize, _: usize| from.abs_diff(to) == 1;
    for s in 0..3 {
        tick(&mut all, t + ms(s * 1_000));
        settle(&mut all, t + ms(s * 1_000), line);
    }
    let now = t + ms(2_000);
    let to = all[2].id;
    all[0]
        .engine
        .send(to, b"drop one", Priority::Urgent, now)
        .unwrap();
    settle(&mut all, now, line);
    let got: Vec<_> = std::iter::from_fn(|| all[2].urgent.try_recv().ok()).collect();
    assert_eq!(
        got.len(),
        1,
        "{:?}",
        got.iter().map(|m| m.order).collect::<Vec<_>>()
    );
}

#[test]
fn forged_pairs_do_not_shut_out_a_real_one_at_a_relay() {
    let mut all = devices(4, &[(LinkProfile::fast("radio"), 200)], 10, 64);
    let t = Instant::now();
    tick(&mut all, t);
    settle(&mut all, t, ALL);
    let ids: Vec<_> = all.iter().map(|d| d.id).collect();
    let real = all[2]
        .engine
        .node
        .seal(&ids[0], false, HOP_LIMIT, b"real", t)
        .unwrap();
    let relay = &mut all[3].engine;
    let mut number = 0;
    for (from, to) in [(0, 1), (0, 2), (1, 0), (1, 2)] {
        for n in 0..16u64 {
            let mut junk = real.clone();
            junk[3..11].copy_from_slice(&ids[from].0);
            junk[11..19].copy_from_slice(&ids[to].0);
            junk[23..31].copy_from_slice(&n.to_be_bytes());
            number += 1;
            for p in Fragments::new([9, 9], number, junk, 200).unwrap() {
                relay.receive(0, b"", &p, t);
            }
        }
    }
    assert_eq!(relay.links[0].lanes[RELAY].len(), 64, "the lane is full");
    for p in Fragments::new([9, 9], 1_000, real, 200).unwrap() {
        relay.receive(0, b"", &p, t);
    }
    let lane = &relay.links[0].lanes[RELAY];
    assert_eq!(lane.len(), 64);
    assert_eq!(lane.back().unwrap().ends, (ids[2], ids[0]));
}

/// Seconds until both directions work again after an outage of `outage` ms.
fn recovery(seed: u64, stagger: u64, outage: u64) -> f64 {
    let links = [fast("wifi")];
    let fleet = TestFleet::new(2);
    let mut net = Net::new(
        vec![fleet.start(0, &links), fleet.start(1, &links)],
        &[20],
        0,
        seed,
    );
    // With `stagger`, only one device hears the other's first hello.
    while net.now < 10_000 {
        let early = net.now < stagger;
        net.step(|from, _, _| !early || from == 0);
    }
    let end = net.now + outage;
    while net.now < end {
        net.step(|_, _, _| false);
    }
    let ids = [net.all[0].id, net.all[1].id];
    let from = net.now;
    let mut got = [false; 2];
    while net.now < from + 120_000 {
        for i in 0..2 {
            let t = net.at();
            let _ = net.all[i]
                .engine
                .send(ids[1 - i], b"x", Priority::Urgent, t);
        }
        net.step(|_, _, _| true);
        for i in 0..2 {
            got[i] |= net.all[i].urgent.try_recv().is_ok();
        }
        if got == [true; 2] {
            return (net.now - from) as f64 / 1_000.0;
        }
    }
    f64::INFINITY
}

#[test]
fn a_link_that_returns_is_used_at_once() {
    let mut worst = Vec::new();
    for outage in [20_000, 35_000, 50_000] {
        let times: Vec<_> = (1..=20).map(|s| recovery(s, 0, outage)).collect();
        let max = times.iter().copied().fold(0.0, f64::max);
        println!("outage {outage} ms: {times:?}");
        worst.push((outage, max));
    }
    assert!(worst.iter().all(|w| w.1 < 3.0), "{worst:?}");
}

/// Two devices for 70 minutes, best effort every 100 ms and a reliable message a second.
fn long_run(seed: u64, loss: u64, links: &[(LinkProfile, usize)], delay: &[u64]) -> (u64, u64) {
    let fleet = TestFleet::new(2);
    let mut net = Net::new(
        vec![fleet.start(0, links), fleet.start(1, links)],
        delay,
        loss,
        seed,
    );
    let ids = [net.all[0].id, net.all[1].id];
    let (mut last, mut gap, mut twice) = ([10_000u64; 2], 0, 0);
    let mut seen = [HashSet::new(), HashSet::new()];
    let every = if delay[0] > 500 { 5_000 } else { 500 };
    while net.now < 4_200_000 {
        if net.now > 10_000 && net.now.is_multiple_of(every) {
            for i in 0..2 {
                let t = net.at();
                let _ = net.all[i]
                    .engine
                    .send(ids[1 - i], b"x", Priority::Normal, t);
            }
        }
        net.step(|_, _, _| true);
        for i in 0..2 {
            while let Ok(m) = net.all[i].normal.try_recv() {
                gap = gap.max(net.now.saturating_sub(last[i]));
                last[i] = net.now;
                twice += u64::from(!seen[i].insert(m.order.number));
            }
        }
    }
    (gap, twice)
}

#[test]
fn a_reliable_message_is_delivered_once_although_an_old_confirmation_comes_late() {
    let links = [fast("wifi")];
    let fleet = TestFleet::new(2);
    let mut all = vec![fleet.start(0, &links), fleet.start(1, &links)];
    let t = Instant::now();
    let to = all[1].id;
    // First run of `d0`: hello, answer, and a confirmation that the attacker keeps.
    all[0].engine.tick(t, NOW);
    for p in drain(&mut all[0].engine, 0, t) {
        all[1].engine.receive(0, &[0], &p, t);
    }
    for p in drain(&mut all[1].engine, 0, t) {
        all[0].engine.receive(0, &[1], &p, t);
    }
    let held = drain(&mut all[0].engine, 0, t);
    // Second run, two seconds later. It connects and sends a reliable message.
    all[0] = fleet.start(0, &links);
    let now = t + ms(2_000);
    tick(&mut all, now);
    settle(&mut all, now, ALL);
    let (number, mut done) = all[0].engine.begin_reliable(to, 8).unwrap();
    let mut sent = Vec::new();
    all[0]
        .engine
        .repeat_reliable(number, b"drop one", Priority::Urgent, &mut sent, now);
    settle(&mut all, now, |from, _, _| from == 0); // The acknowledgement is lost.
    for p in &held {
        all[1].engine.receive(0, &[0], p, now);
    }
    // The sender keeps repeating for ten seconds (`MeshConfig::reliable_for` is 5 by default).
    for i in 1..100 {
        let now = now + ms(i * 100);
        tick(&mut all, now);
        settle(&mut all, now, ALL);
        all[0]
            .engine
            .repeat_reliable(number, b"drop one", Priority::Urgent, &mut sent, now);
        settle(&mut all, now, ALL);
    }
    let got = std::iter::from_fn(|| all[1].urgent.try_recv().ok()).count();
    assert_eq!((got, done.try_recv().is_ok()), (1, true));
}

#[test]
fn a_reliable_message_is_delivered_once_although_an_old_reply_comes_late() {
    let links = [fast("wifi")];
    let fleet = TestFleet::new(2);
    let mut all = vec![fleet.start(0, &links), fleet.start(1, &links)];
    let t = Instant::now();
    let to = all[1].id;
    // `d1` greets the first run of `d0`, whose answer the attacker keeps.
    all[1].engine.tick(t, NOW);
    for p in drain(&mut all[1].engine, 0, t) {
        all[0].engine.receive(0, &[1], &p, t);
    }
    let held = drain(&mut all[0].engine, 0, t);
    // `d0` restarts, connects and sends a reliable message.
    all[0] = fleet.start(0, &links);
    let now = t + ms(500);
    all[0].engine.tick(now, NOW);
    settle(&mut all, now, ALL);
    let (number, mut done) = all[0].engine.begin_reliable(to, 8).unwrap();
    let mut sent = Vec::new();
    all[0]
        .engine
        .repeat_reliable(number, b"drop one", Priority::Urgent, &mut sent, now);
    settle(&mut all, now, |from, _, _| from == 0); // The acknowledgement is lost.
    for p in &held {
        all[1].engine.receive(0, &[0], p, now);
    }
    // The sender repeats for its usual five seconds.
    for i in 1..50 {
        let now = now + ms(i * 100);
        tick(&mut all, now);
        settle(&mut all, now, ALL);
        all[0]
            .engine
            .repeat_reliable(number, b"drop one", Priority::Urgent, &mut sent, now);
        settle(&mut all, now, ALL);
    }
    let got = std::iter::from_fn(|| all[1].urgent.try_recv().ok()).count();
    assert_eq!((got, done.try_recv().is_ok()), (1, true));
}

#[test]
fn an_hour_boundary_passes_without_a_gap_or_a_repeat() {
    // The keys are replaced once in 70 minutes, on a link that loses a tenth of all packets.
    let (gap, twice) = long_run(2, 10, &[fast("wifi")], &[20]);
    assert!(gap < 10_000, "longest gap {gap} ms");
    assert_eq!(twice, 0);
}

/// Prints how many devices a slow channel can carry. Run with `--ignored --nocapture`.
#[test]
#[ignore = "prints measurements"]
fn how_slow_a_link_can_be() {
    for (n, rate, bytes) in [
        (2, 100, 200),
        (2, 20, 64),
        (2, 7, 64),
        (4, 100, 200),
        (4, 20, 64),
        (8, 100, 64),
    ] {
        let links = [(LinkProfile::slow("lora", rate), bytes)];
        let fleet = TestFleet::new(n);
        let all = (0..n).map(|i| fleet.start(i, &links)).collect();
        let mut net = Net::new(all, &[100], 0, 7);
        let mut first = None;
        let mut samples = Vec::new();
        while net.now < 1_800_000 {
            net.step(|_, _, _| true);
            if net.now.is_multiple_of(100_000) {
                let t = net.at();
                let up: usize = net
                    .all
                    .iter()
                    .map(|d| d.engine.status(t).iter().filter(|s| s.links[0].up).count())
                    .sum();
                samples.push(up);
                if up == n * (n - 1) && first.is_none() {
                    first = Some(net.now / 1_000);
                }
            }
        }
        println!("{n} devices, {rate} B/s, {bytes} B packets: all up first at {first:?} s; pairs up of {} every 100 s: {samples:?}", n * (n - 1));
    }
}

#[test]
fn no_relay_is_reported_when_there_is_none() {
    let (mut all, t) = connected(&[fast("wifi")], 10);
    for tenth in 1..=100 {
        let now = t + ms(tenth * 100);
        tick(&mut all, now);
        settle(&mut all, now, |_, _, _| false);
        assert!(!all[0].engine.status(now)[0].via_relay, "tenth {tenth}");
    }
}

#[test]
fn a_run_of_urgent_messages_does_not_make_a_link_look_dead() {
    let links = [(LinkProfile::slow("lora", 100), 200)];
    let fleet = TestFleet::new(2);
    let all = vec![fleet.start(0, &links), fleet.start(1, &links)];
    let mut net = Net::new(all, &[100], 0, 3);
    let is_up = |net: &Net| net.all[0].engine.status(net.at())[0].links[0].up;
    while net.now < 60_000 {
        net.step(|_, _, _| true);
    }
    assert!(is_up(&net));
    let (to, t) = (net.all[1].id, net.at());
    for _ in 0..200 {
        let sent = net.all[0].engine.send(to, &[0; 40], Priority::Urgent, t);
        sent.unwrap();
    }
    while net.now < 360_000 {
        net.step(|_, _, _| true);
        assert!(is_up(&net), "down after {} s", net.now / 1_000);
    }
}

#[test]
fn a_very_slow_link_still_carries_a_message_of_two_packets() {
    // Six bytes per second: a packet takes over half a minute.
    let mut profile = LinkProfile::slow("lora", 6);
    profile.probe_every = Duration::from_secs(600);
    let links = [(profile, 200)];
    let fleet = TestFleet::new(2);
    let all = vec![fleet.start(0, &links), fleet.start(1, &links)];
    let mut net = Net::new(all, &[100], 0, 5);
    let to = net.all[1].id;
    let mut sent = false;
    while net.now < 1_200_000 {
        let t = net.at();
        sent = sent || {
            let result = net.all[0].engine.send(to, &[7; 300], Priority::Normal, t);
            result.is_ok()
        };
        net.step(|_, _, _| true);
        if let Ok(m) = net.all[1].normal.try_recv() {
            assert_eq!(m.payload, [7; 300]);
            return;
        }
    }
    panic!("nothing arrived; sent: {sent}");
}

/// Hellos from an earlier run of device `i`, as an attacker recorded them.
fn recorded(fleet: &TestFleet, i: usize, to: DeviceId, n: u64) -> Vec<Vec<u8>> {
    let mut old = fleet.start(i, &[fast("x")]);
    let t = Instant::now();
    (0..n)
        .map(|k| {
            let now = t + Duration::from_secs(k * 100);
            old.engine.node.tick(now, NOW);
            old.engine.node.greet(&to, now).unwrap()
        })
        .collect()
}

#[test]
fn replayed_hellos_do_not_silence_a_slow_link() {
    let delays: Vec<_> = [(1, true), (3, true), (3, false)]
        .into_iter()
        .map(|(n, urgent)| silence(n, urgent))
        .collect();
    assert!(
        delays.iter().all(|d| d.is_some_and(|ms| ms < 10_000)),
        "{delays:?}"
    );
}

fn silence(recordings: u64, urgent: bool) -> Option<u64> {
    let priority = if urgent {
        Priority::Urgent
    } else {
        Priority::Normal
    };
    let links = [(LinkProfile::slow("lora", 100), 200)];
    let fleet = TestFleet::new(2);
    let ids = [fleet.keys[0].id(), fleet.keys[1].id()];
    let recorded = recorded(&fleet, 0, ids[1], recordings);
    let mut net = Net::new(
        vec![fleet.start(0, &links), fleet.start(1, &links)],
        &[100],
        0,
        5,
    );
    while net.now < 60_000 {
        net.step(|_, _, _| true);
    }
    let (mut frames, mut bytes, mut arrived) = (0u64, 0, None);
    let from = net.now;
    while net.now < from + 60_000 {
        if net.now == from + 5_000 {
            // The attack is under way when a real urgent message is sent.
            let at = net.at();
            net.all[1]
                .engine
                .send(ids[0], b"stop", priority, at)
                .unwrap();
        }
        if net.now.is_multiple_of(700) {
            let hello = &recorded[frames as usize % recorded.len()];
            let at = net.at();
            for p in Fragments::new([7, 7], frames as u16, hello.clone(), 200).unwrap() {
                bytes += p.len();
                net.all[1].engine.receive(0, &[9], &p, at);
            }
            frames += 1;
        }
        net.step(|_, _, _| true);
        let d = &mut net.all[0];
        if arrived.is_none() && (d.urgent.try_recv().is_ok() || d.normal.try_recv().is_ok()) {
            arrived = Some(net.now - from - 5_000);
        }
    }
    println!("{recordings} recordings, urgent {urgent}: {frames} replayed frames, {bytes} bytes in 60 s; message after {arrived:?} ms");
    arrived
}

#[test]
fn many_forged_pairs_do_not_shut_out_a_real_one() {
    // Eighteen devices besides the relay, and the default queue of 256.
    let links = [(LinkProfile::slow("lora", 100), 200)];
    let fleet = TestFleet::new(19);
    let mut relay = fleet.start(18, &links);
    let ids: Vec<_> = fleet.keys.iter().map(DeviceKey::id).collect();
    let t = Instant::now();
    let mut frame = {
        let mut f = vec![0u8; HEADER_BYTES + TAG_BYTES];
        f[..3].copy_from_slice(&[1, 3, 4]);
        f
    };
    let mut sent = 0u16;
    let mut pass = |relay: &mut Device, from: usize, to: usize| {
        frame[3..11].copy_from_slice(&ids[from].0);
        frame[11..19].copy_from_slice(&ids[to].0);
        sent += 1;
        frame[29..31].copy_from_slice(&sent.to_be_bytes());
        for p in Fragments::new([9, 9], sent, frame.clone(), 200).unwrap() {
            relay.engine.receive(0, b"", &p, t);
        }
    };
    for from in 0..17 {
        for to in 0..17 {
            if from != to {
                pass(&mut relay, from, to);
            }
        }
    }
    pass(&mut relay, 17, 0); // The real one.
    let lane = &relay.engine.links[0].lanes[RELAY];
    assert!(
        lane.iter().any(|j| j.ends == (ids[17], ids[0])),
        "lane {}",
        lane.len()
    );
}

#[test]
fn a_third_device_cannot_shake_hands_for_another() {
    let links = [fast("wifi")];
    let fleet = TestFleet::new(3);
    let mut all: Vec<_> = (0..3).map(|i| fleet.start(i, &links)).collect();
    let t = Instant::now();
    tick(&mut all, t);
    settle(&mut all, t, ALL);
    let (a, b) = (all[0].id, all[1].id);
    let hello = recorded(&fleet, 0, b, 1).remove(0);
    let body = [&[HANDSHAKE][..], &hello[..]].concat();
    all[2].engine.push_plain(0, b, true, 0, body, Tag::None);
    let mut answers = 0;
    for p in drain(&mut all[2].engine, 0, t) {
        all[1].engine.receive(0, &[2], &p, t);
        answers += drain(&mut all[1].engine, 0, t).len();
    }
    assert_eq!(answers, 0);
    let _ = a;
}

/// Random restarts, removals, returns, expiry, outages and lossy links. Checks that nothing is
/// delivered twice to one run, that an acknowledgement is true, and that all is well after.
fn fuzz(seed: u64, trace: &mut Vec<String>) -> Result<(), String> {
    let links = [fast("wifi"), (LinkProfile::slow("lora", 200), 200)];
    let fleet = TestFleet::new(3);
    let ids: Vec<_> = fleet.keys.iter().map(DeviceKey::id).collect();
    let all = (0..3).map(|i| fleet.start(i, &links)).collect();
    let mut net = Net::new(all, &[20, 400], 15, seed);
    let mut air_until = [[0u64; 2]; 3];
    // Messages: (from, to) by a payload that never repeats.
    let mut delivered = HashSet::new();
    #[allow(clippy::type_complexity)]
    let mut sending: Vec<(
        usize,
        usize,
        u64,
        u64,
        oneshot::Receiver<()>,
        Vec<Option<Instant>>,
        u64,
    )> = Vec::new();
    let mut life = [0u64; 3];
    let (mut unique, mut acknowledged) = (0u64, 0);
    let end = 900_000;
    let mut expires = [FAR; 3];
    let mut good_at = [[0u64; 3]; 3];
    while net.now < end + 200_000 {
        let calm = net.now >= end;
        if calm {
            net.loss = 0;
            air_until = [[0; 2]; 3];
        }
        if !calm && net.now.is_multiple_of(1_000) && net.random(12) == 0 {
            let (i, j) = (net.random(3) as usize, net.random(3) as usize);
            let what = net.random(6);
            if i != j {
                trace.push(format!("{} {what} {i} {j}", net.now));
                match what {
                    0 => {
                        net.all[i] = fleet.start(i, &links);
                        life[i] += 1;
                        sending.retain(|s| s.0 != i);
                    }
                    1 | 2 => {
                        let e = &mut net.all[i].engine;
                        e.revoke(&ids[j]);
                        e.node.reinstate(&ids[j]);
                        expires[j] += 1;
                        let c = fleet.key.issue(
                            &format!("d{j}"),
                            Role::Sensor,
                            fleet.keys[j].public(),
                            expires[j],
                        );
                        e.node.enroll(c, &fleet.key.public(), NOW).unwrap();
                    }
                    3 => {
                        let t = net.at();
                        net.all[i].engine.tick(t, FAR * 2); // The clock jumps and returns.
                    }
                    _ => {
                        air_until[i][(what - 4) as usize] = net.now + 5_000 + net.random(60) * 1_000
                    }
                }
            }
        }
        if net.now.is_multiple_of(1_000) {
            let (i, j) = (net.random(3) as usize, net.random(3) as usize);
            if i != j {
                if let Ok((number, done)) = net.all[i].engine.begin_reliable(ids[j], 8) {
                    unique += 1;
                    sending.push((i, j, number, unique, done, Vec::new(), net.now + 15_000));
                }
            }
        }
        let t = net.at();
        let mut keep = Vec::new();
        for mut s in std::mem::take(&mut sending) {
            match s.4.try_recv() {
                Ok(()) => {
                    acknowledged += 1;
                    if !delivered
                        .iter()
                        .any(|d: &(usize, u64, u64)| d.0 == s.1 && d.2 == s.3)
                    {
                        return Err(format!(
                            "{}: message {} acknowledged, not delivered",
                            net.now, s.3
                        ));
                    }
                    net.all[s.0].engine.end_reliable(s.2);
                }
                Err(oneshot::error::TryRecvError::Closed) => net.all[s.0].engine.end_reliable(s.2),
                Err(_) if net.now > s.6 => net.all[s.0].engine.end_reliable(s.2),
                Err(_) => {
                    net.all[s.0].engine.repeat_reliable(
                        s.2,
                        &s.3.to_be_bytes(),
                        Priority::Urgent,
                        &mut s.5,
                        t,
                    );
                    keep.push(s);
                }
            }
        }
        sending = keep;
        let now = net.now;
        net.step(|from, to, link| air_until[from][link] <= now && air_until[to][link] <= now);
        for i in 0..3 {
            while let Ok(m) = net.all[i].urgent.try_recv() {
                let n = u64::from_be_bytes(m.payload[..].try_into().unwrap());
                if !delivered.insert((i, life[i], n)) {
                    return Err(format!("{}: message {n} delivered twice to {i}", net.now));
                }
            }
        }
        if calm && net.now.is_multiple_of(1_000) {
            let t = net.at();
            for i in 0..3 {
                for s in net.all[i].engine.status(t) {
                    let j = ids.iter().position(|x| *x == s.id).unwrap();
                    if s.links[0].up && good_at[i][j] == 0 {
                        good_at[i][j] = net.now - end;
                    }
                }
            }
        }
    }
    let slowest = (0..3)
        .flat_map(|i| (0..3).filter(move |j| *j != i).map(move |j| (i, j)))
        .map(|(i, j)| {
            if good_at[i][j] == 0 {
                u64::MAX
            } else {
                good_at[i][j]
            }
        })
        .max()
        .unwrap();
    trace.push(format!(
        "acknowledged {acknowledged} of {unique}, all up {slowest} ms after the calm"
    ));
    if slowest > 40_000 {
        return Err(format!("not all up after 40 s: {good_at:?}"));
    }
    Ok(())
}

/// Fifteen simulated minutes each, with restarts, removals, clock changes and outages at random.
/// Set `LINK_RUNS` for more than the few that suit CI.
#[test]
fn random_events_break_no_promise() {
    let runs = std::env::var("LINK_RUNS").map_or(5, |n| n.parse().unwrap());
    let mut bad = Vec::new();
    for seed in 1..=runs {
        let mut trace = Vec::new();
        let r = fuzz(seed, &mut trace);
        println!("seed {seed}: {r:?} {}", trace.last().unwrap());
        if r.is_err() {
            bad.push((seed, r, trace));
        }
    }
    assert!(
        bad.is_empty(),
        "{:#?}",
        bad.iter().take(2).collect::<Vec<_>>()
    );
}

#[test]
fn a_message_to_a_device_dropped_for_its_name_ends_at_once() {
    let links = [fast("wifi")];
    let fleet = TestFleet::new(2);
    let mut all: Vec<_> = (0..2).map(|i| fleet.start(i, &links)).collect();
    let t = Instant::now();
    tick(&mut all, t);
    settle(&mut all, t, ALL);
    let to = all[1].id;
    let (_, mut done) = all[0].engine.begin_reliable(to, 1).unwrap();
    // The certificate runs out and its name goes to another device before the next tick.
    let other = DeviceKey::generate();
    let cert = fleet.key.issue("d1", Role::Sensor, other.public(), FAR * 2);
    let public = fleet.key.public();
    all[0].engine.node.enroll(cert, &public, FAR).unwrap();
    all[0].engine.tick(t, FAR);
    assert_eq!(done.try_recv(), Err(oneshot::error::TryRecvError::Closed));
}

#[test]
fn a_record_survives_every_way_out_and_back() {
    let links = [fast("wifi")];
    let fleet = TestFleet::new(2);
    let mut all: Vec<_> = (0..2).map(|i| fleet.start(i, &links)).collect();
    let t = Instant::now();
    tick(&mut all, t);
    settle(&mut all, t, ALL);
    let (from, public) = (all[1].id, fleet.key.public());
    let node = &mut all[0].engine.node;
    node.mark_delivered(&from, 7);
    let back = |node: &mut Node, name: &str, until: u64, now: u64| {
        let cert = fleet
            .key
            .issue(name, Role::Sensor, fleet.keys[1].public(), until);
        node.enroll(cert, &public, now).unwrap();
        assert_eq!(node.delivery(&from, 7), Delivery::Repeat);
        assert!(!node.is_connected(&from, t), "no old session comes back");
    };
    // Removed twice, and returned twice.
    node.revoke(&from);
    node.revoke(&from);
    node.reinstate(&from);
    node.reinstate(&from);
    back(node, "d1", FAR, NOW);
    // Removed, returned, and removed again before it was enrolled.
    node.revoke(&from);
    node.reinstate(&from);
    assert!(!node.revoke(&from));
    assert!(node.is_removed(&from));
    node.reinstate(&from);
    back(node, "renamed", FAR, NOW);
    // Expired and dropped for its name, removed while dropped, and returned.
    let other = DeviceKey::generate();
    let cert = fleet
        .key
        .issue("renamed", Role::Sensor, other.public(), FAR * 2);
    node.enroll(cert, &public, FAR).unwrap();
    node.revoke(&from);
    node.reinstate(&from);
    back(node, "third", FAR * 2, FAR);
}

#[test]
fn a_burst_of_forged_frames_does_not_hold_up_a_slow_relay_for_long() {
    let links = [(LinkProfile::slow("lora", 100), 200)];
    let fleet = TestFleet::new(6);
    let mut relay = fleet.start(5, &links);
    let ids: Vec<_> = fleet.keys.iter().map(DeviceKey::id).collect();
    let t = Instant::now();
    let forged = |number: u16, from: usize, to: usize, bytes: usize| {
        let mut frame = vec![0u8; HEADER_BYTES + TAG_BYTES + bytes];
        frame[..3].copy_from_slice(&[1, 3, 4]);
        frame[3..11].copy_from_slice(&ids[from].0);
        frame[11..19].copy_from_slice(&ids[to].0);
        frame[29..31].copy_from_slice(&number.to_be_bytes());
        Fragments::new([9, 9], number, frame, 200).unwrap()
    };
    let mut number = 0;
    for from in 0..4 {
        for to in (0..4).filter(|to| *to != from) {
            for _ in 0..20 {
                number += 1;
                for p in forged(number, from, to, 1_000) {
                    relay.engine.receive(0, b"", &p, t);
                }
            }
        }
    }
    let queued = relay.engine.links[0].lanes[RELAY].len();
    assert!(queued > 100, "only {queued} frames were queued");

    // The first forged frame is being sent when the burst ends. It is finished, not cut off.
    let first = relay.engine.next_packet(0, t).unwrap();
    let later = t + relay.engine.links[0].relay_wait();
    for p in forged(1_000, 4, 0, 10) {
        relay.engine.receive(0, b"", &p, later); // Stands for a real frame.
    }
    let lane = &relay.engine.links[0].lanes[RELAY];
    assert_eq!(lane.len(), 2, "the one under way and the new one");
    assert_eq!(lane.back().unwrap().ends, (ids[4], ids[0]));
    let rest = drain(&mut relay.engine, 0, later);
    let mut reassembly = Reassembly::new(MAX_FRAME_BYTES, PARTIAL_TTL);
    let whole: Vec<_> = std::iter::once(first)
        .chain(rest)
        .filter_map(|p| reassembly.add(b"", &p, later))
        .collect();
    assert_eq!(whole.len(), 2, "both frames arrive complete");
}

#[test]
fn only_relayed_frames_go_stale() {
    let (mut all, t) = connected(&[(LinkProfile::fast("wifi"), 1200)], 10);
    let to = all[1].id;
    let me = &mut all[0].engine;
    me.send(to, b"own", Priority::Normal, t).unwrap();
    me.links[0].drop_stale(t + ms(3_600_000));
    assert_eq!(me.links[0].lanes[NORMAL].len(), 1);
}

/// Seconds from queueing three relayed frames until the last is sent, on a link that is paced as
/// `write_link` does it. `None` if it was dropped.
fn relayed_after(rate: u32, packet_bytes: usize, sizes: [usize; 3], own: bool) -> Option<f64> {
    let fleet = TestFleet::new(4);
    let mut relay = fleet.start(3, &[(LinkProfile::slow("lora", rate), packet_bytes)]);
    let ids: Vec<_> = fleet.keys.iter().map(DeviceKey::id).collect();
    let t = Instant::now();
    for (i, size) in sizes.into_iter().enumerate() {
        let mut frame = vec![0u8; size];
        frame[..3].copy_from_slice(&[1, 3, 4]);
        frame[3..11].copy_from_slice(&ids[i % 2].0);
        frame[11..19].copy_from_slice(&ids[2].0);
        frame[30] = i as u8;
        for p in Fragments::new([9, 9], i as u16, frame, packet_bytes).unwrap() {
            relay.engine.receive(0, b"", &p, t);
        }
    }
    assert_eq!(relay.engine.links[0].lanes[RELAY].len(), 3);
    let largest = max_frame(packet_bytes).min(MAX_FRAME_BYTES);
    let mut reassembly = Reassembly::new(MAX_FRAME_BYTES, Duration::from_secs(36_000));
    let mut now = t;
    let mut relayed = 0;
    loop {
        // This device's own large frames take turns with the relayed ones.
        if own && relay.engine.links[0].lanes[NORMAL].is_empty() {
            relay.engine.links[0].push(
                NORMAL,
                256,
                Job {
                    content: Content::Frame(vec![0xEE; largest]),
                    tag: Tag::None,
                    ends: (ids[3], ids[0]),
                    relayed_at: None,
                    under_way: None,
                },
            );
        }
        if relay.engine.links[0].lanes[RELAY].is_empty() {
            return None;
        }
        let packet = relay.engine.next_packet(0, now)?;
        now += Duration::from_secs_f64((packet.len() + STREAM_BYTES) as f64 / f64::from(rate));
        if let Some(frame) = reassembly.add(b"", &packet, now) {
            relayed += usize::from(frame[0] != 0xEE);
            if relayed == 3 {
                return Some((now - t).as_secs_f64());
            }
        }
    }
}

#[test]
fn a_real_frame_behind_large_ones_is_not_taken_for_stale() {
    for (rate, packet_bytes) in [
        (5, 200),
        (20, 200),
        (100, 200),
        (130, 200),
        (1_000, 200),
        (100, 64),
        (100, 32),
    ] {
        let full = max_frame(packet_bytes).min(MAX_FRAME_BYTES);
        for sizes in [[full, 60, 60], [full, full, full]] {
            let after = relayed_after(rate, packet_bytes, sizes, false);
            assert!(after.is_some(), "{rate} B/s, {packet_bytes}: {sizes:?}");
        }
        let after = relayed_after(rate, packet_bytes, [full, 60, 60], true);
        assert!(after.is_some(), "{rate} B/s, {packet_bytes}, with own");
    }
}
