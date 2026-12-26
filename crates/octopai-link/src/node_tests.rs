//! Tests of the session and relay rules. Frames are passed by hand and time is made up, so
//! every order of events can be tried.

use super::*;
use crate::cert::{FleetKey, Role};

const FAR: UnixSeconds = 10_000;
const NOW: UnixSeconds = 1_000;

struct Fleet {
    key: FleetKey,
    devices: Vec<(String, DeviceKey)>,
}

impl Fleet {
    fn new(names: &[&str]) -> Self {
        Self {
            key: FleetKey::generate(),
            devices: names
                .iter()
                .map(|n| (n.to_string(), DeviceKey::generate()))
                .collect(),
        }
    }

    fn cert(&self, i: usize, expires: UnixSeconds) -> Certificate {
        let (name, key) = &self.devices[i];
        self.key.issue(name, Role::Vehicle, key.public(), expires)
    }

    /// Start device `i` with everyone enrolled. Calling it twice is a restart.
    fn start(&self, i: usize) -> Node {
        let mut node = Node::new(self.devices[i].1.clone());
        for j in 0..self.devices.len() {
            node.enroll(self.cert(j, FAR), &self.key.public(), NOW)
                .unwrap();
        }
        node
    }
}

fn two() -> (Fleet, Node, Node) {
    let fleet = Fleet::new(&["a", "b"]);
    let (a, b) = (fleet.start(0), fleet.start(1));
    (fleet, a, b)
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn reply(event: Option<Event>) -> Vec<u8> {
    match event {
        Some(Event::Reply(frame)) => frame,
        _ => panic!("expected a reply"),
    }
}

/// Finish a handshake whose reply is `frame`, and return the initiator's confirmation.
fn confirm(node: &mut Node, frame: &[u8], t: Instant) -> Vec<u8> {
    match node.handle(frame, t) {
        Some(Event::Confirm { peer, session }) => node.confirm(&peer, session).unwrap(),
        _ => panic!("expected the handshake to complete"),
    }
}

fn message(event: Option<Event>) -> Opened {
    match event {
        Some(Event::Message(m)) => m,
        _ => panic!("expected a message"),
    }
}

fn connect(a: &mut Node, b: &mut Node, t: Instant) {
    let hello = a.greet(&b.id(), t).unwrap();
    let answer = reply(b.handle(&hello, t));
    let proof = confirm(a, &answer, t);
    assert!(message(b.handle(&proof, t)).new_session);
    // Something back, so that `a` has heard `b` on this session too.
    let back = b.seal(&a.id(), false, 0, b"", t).unwrap();
    message(a.handle(&back, t));
}

/// `from` can reach `to` right now.
fn assert_talks(from: &mut Node, to: &mut Node, t: Instant) {
    let frame = from.seal(&to.id(), false, 0, b"hi", t).expect("a session");
    assert_eq!(message(to.handle(&frame, t)).body, b"hi");
}

#[test]
fn a_session_carries_messages_both_ways() {
    let (_, mut a, mut b) = two();
    let t = Instant::now();
    assert!(a.seal(&b.id(), false, 0, b"early", t).is_none());
    connect(&mut a, &mut b, t);
    let sealed = a.seal(&b.id(), true, 2, b"hello", t).unwrap();
    assert!(!sealed.windows(5).any(|w| w == b"hello"));
    let got = message(b.handle(&sealed, t));
    assert_eq!((got.from, got.urgent, got.hops), (a.id(), true, 2));
    assert_eq!(got.body, b"hello");
    assert_talks(&mut b, &mut a, t);
    assert!(a
        .seal(&b.id(), false, 0, &vec![0; MAX_BODY_BYTES], t)
        .is_some());
    assert!(a
        .seal(&b.id(), false, 0, &vec![0; MAX_BODY_BYTES + 1], t)
        .is_none());
}

#[test]
fn every_protected_byte_is_checked() {
    let (_, mut a, mut b) = two();
    let t = Instant::now();
    let hello = a.greet(&b.id(), t).unwrap();
    // Each byte of a hello. Hops is byte 2 and is allowed to change.
    for i in (0..hello.len()).filter(|i| *i != 2) {
        let mut bad = hello.clone();
        bad[i] ^= 1;
        assert!(
            b.handle(&bad, t + secs(i as u64)).is_none(),
            "hello byte {i}"
        );
    }
    let answer = reply(b.handle(&hello, t));
    for i in (0..answer.len()).filter(|i| *i != 2) {
        let mut bad = answer.clone();
        bad[i] ^= 1;
        assert!(
            a.handle(&bad, t + secs(i as u64)).is_none(),
            "reply byte {i}"
        );
    }
    let proof = confirm(&mut a, &answer, t + secs(200));
    message(b.handle(&proof, t));
    let sealed = a
        .seal(&b.id(), false, HOP_LIMIT, b"payload", t + secs(200))
        .unwrap();
    for i in (0..sealed.len()).filter(|i| *i != 2) {
        for bit in 0..8 {
            let mut bad = sealed.clone();
            bad[i] ^= 1 << bit;
            assert!(b.handle(&bad, t).is_none(), "message byte {i} bit {bit}");
        }
    }
    for n in 0..sealed.len() {
        assert!(b.handle(&sealed[..n], t).is_none(), "cut to {n} bytes");
    }
    assert_eq!(message(b.handle(&sealed, t)).body, b"payload");
}

#[test]
fn a_message_is_accepted_once_and_in_any_order() {
    let (_, mut a, mut b) = two();
    let t = Instant::now();
    connect(&mut a, &mut b, t);
    let mut frames: Vec<_> = (0..200u8)
        .map(|n| a.seal(&b.id(), false, HOP_LIMIT, &[n], t).unwrap())
        .collect();
    frames.reverse();
    for frame in &frames {
        message(b.handle(frame, t));
    }
    for frame in &frames {
        assert!(b.handle(frame, t).is_none());
        // Changing the unprotected hop count does not make it new.
        assert!(b.handle(&with_hops(frame, 1), t).is_none());
    }
}

#[test]
fn strangers_expired_and_removed_devices_are_refused() {
    let fleet = Fleet::new(&["a", "b", "c"]);
    let t = Instant::now();
    let mut b = fleet.start(1);

    // Same name and same victim, but not enrolled with `b`.
    let other = Fleet::new(&["a"]);
    let mut stranger = Node::new(other.devices[0].1.clone());
    stranger
        .enroll(fleet.cert(1, FAR), &fleet.key.public(), NOW)
        .unwrap();
    let hello = stranger.greet(&b.id(), t).unwrap();
    assert!(b.handle(&hello, t).is_none());
    assert_eq!(
        b.enroll(other.cert(0, FAR), &fleet.key.public(), NOW),
        Err(EnrolError::Signature)
    );
    // A stranger that claims an enrolled device's ID does not hold its key.
    let mut claimed = hello;
    claimed[3..11].copy_from_slice(&fleet.devices[0].1.id().0);
    assert!(b.handle(&claimed, t).is_none());

    // Expiry ends live sessions, in both directions.
    let mut a = fleet.start(0);
    connect(&mut a, &mut b, t);
    let late = a.seal(&b.id(), false, 0, b"late", t).unwrap();
    b.tick(t, FAR);
    assert!(b.handle(&late, t).is_none());
    assert!(b.seal(&a.id(), false, 0, b"x", t).is_none());
    assert!(b.greet(&a.id(), t).is_none());
    assert_eq!(b.find("a"), None);
    // Renewal brings the device back.
    b.enroll(fleet.cert(0, FAR * 2), &fleet.key.public(), FAR)
        .unwrap();
    assert_eq!(b.find("a"), Some(a.id()));
    a = fleet.start(0);
    connect(&mut a, &mut b, t + secs(1));

    // Removal takes effect on the very next frame.
    let late = a.seal(&b.id(), false, 0, b"late", t).unwrap();
    assert!(b.revoke(&a.id()));
    assert!(b.handle(&late, t).is_none());
    assert!(b.seal(&a.id(), false, 0, b"x", t).is_none());
    assert_eq!(
        b.enroll(fleet.cert(0, FAR * 3), &fleet.key.public(), NOW),
        Err(EnrolError::Removed)
    );
    b.reinstate(&a.id());
    b.enroll(fleet.cert(0, FAR * 3), &fleet.key.public(), NOW)
        .unwrap();
    // The old session is gone for good; a new handshake is needed.
    assert!(b.handle(&late, t).is_none());
}

#[test]
fn a_removed_device_stops_talking() {
    let (_, mut a, mut b) = two();
    let t = Instant::now();
    connect(&mut a, &mut b, t);
    let own = a.id();
    assert!(a.own_certificate().is_some());
    assert!(a.revoke(&own));
    assert!(a.is_removed(&own));
    assert!(a.seal(&b.id(), false, 0, b"x", t).is_none());
    assert!(a.greet(&b.id(), t + secs(60)).is_none());
}

#[test]
fn enrolment_conflicts_are_refused() {
    let fleet = Fleet::new(&["a", "b"]);
    let public = fleet.key.public();
    let mut a = fleet.start(0);
    assert_eq!(
        a.enroll(fleet.cert(1, FAR - 1), &public, NOW),
        Err(EnrolError::Older)
    );
    let replacement = DeviceKey::generate();
    let same_name = fleet
        .key
        .issue("b", Role::Vehicle, replacement.public(), FAR);
    assert_eq!(
        a.enroll(same_name.clone(), &public, NOW),
        Err(EnrolError::NameTaken)
    );
    // Once the old device is removed, its name is free for the replacement.
    a.revoke(&fleet.devices[1].1.id());
    assert_eq!(a.enroll(same_name, &public, NOW).unwrap(), replacement.id());
    assert_eq!(a.find("b"), Some(replacement.id()));
    assert_eq!(a.find("a"), None, "a device cannot send to itself");
}

// ---- Faults found before in an earlier implementation -------------------------------------

#[test]
fn a_forged_largest_counter_is_harmless() {
    let (_, mut a, mut b) = two();
    let t = Instant::now();
    connect(&mut a, &mut b, t);
    let sealed = a.seal(&b.id(), false, 0, b"x", t).unwrap();
    for counter in [u64::MAX, u64::MAX - 1, 1 << 63, (1 << 20) + (1 << 16)] {
        let mut forged = sealed.clone();
        forged[23..31].copy_from_slice(&counter.to_be_bytes());
        assert!(b.handle(&forged, t).is_none());
    }
    assert_eq!(message(b.handle(&sealed, t)).body, b"x");
}

#[test]
fn both_sides_may_start_at_the_same_moment() {
    let (_, mut a, mut b) = two();
    let t = Instant::now();
    let (from_a, from_b) = (a.greet(&b.id(), t).unwrap(), b.greet(&a.id(), t).unwrap());
    let to_a = reply(b.handle(&from_a, t));
    let to_b = reply(a.handle(&from_b, t));
    let proof_a = confirm(&mut a, &to_a, t);
    let proof_b = confirm(&mut b, &to_b, t);
    message(a.handle(&proof_b, t));
    message(b.handle(&proof_a, t));
    // Keep talking for ten minutes, so that anything a cleanup would drop is dropped.
    for s in 0..600 {
        let now = t + secs(s);
        assert_talks(&mut a, &mut b, now);
        assert_talks(&mut b, &mut a, now);
        a.tick(now, NOW);
        b.tick(now, NOW);
        assert!(a.greet(&b.id(), now).is_none(), "no need to greet again");
    }
}

#[test]
fn a_replayed_old_hello_disturbs_nothing() {
    let (fleet, mut a, mut b) = two();
    let t = Instant::now();
    // Hellos recorded from many earlier runs of `a`, which `b` has no memory of.
    let recorded: Vec<_> = (0..12)
        .map(|_| fleet.start(0).greet(&b.id(), t).unwrap())
        .collect();
    connect(&mut a, &mut b, t);

    // A live session survives them.
    for (i, hello) in recorded.iter().enumerate() {
        let _ = b.handle(hello, t + secs(i as u64));
        assert!(b.peers[&a.id()].unproven.len() <= MAX_UNPROVEN);
        assert_talks(&mut b, &mut a, t);
        assert_talks(&mut a, &mut b, t);
    }

    // So does a handshake that `b` itself has under way.
    let mut a = fleet.start(0);
    let mut b = fleet.start(1);
    let hello = b.greet(&a.id(), t).unwrap();
    let answer = reply(a.handle(&hello, t));
    for old in &recorded {
        let _ = b.handle(old, t);
    }
    let proof = confirm(&mut b, &answer, t);
    message(a.handle(&proof, t));
    assert_talks(&mut b, &mut a, t);
}

#[test]
fn hellos_from_before_a_restart_are_refused_outright() {
    let (fleet, mut a, mut b) = two();
    let t = Instant::now();
    let hello = a.greet(&b.id(), t).unwrap();
    let answer = reply(b.handle(&hello, t));
    // The same hello, over a second link, gets the same answer.
    assert_eq!(reply(b.handle(&hello, t)), answer);
    let proof = confirm(&mut a, &answer, t);
    message(b.handle(&proof, t));
    assert!(b.handle(&hello, t).is_none(), "session already live");

    // Let that session die, so only the hello number can give the replay away.
    b.peers.get_mut(&a.id()).unwrap().sessions.clear();
    assert!(b.handle(&hello, t).is_none(), "hello number already used");

    let mut a2 = fleet.start(0);
    connect(&mut a2, &mut b, t + secs(1));
    assert!(b.handle(&hello, t).is_none(), "from an earlier run");
    assert_talks(&mut a2, &mut b, t + secs(1));
}

#[test]
fn a_forged_reply_does_not_use_up_the_handshake() {
    let (_, mut a, mut b) = two();
    let t = Instant::now();
    let hello = a.greet(&b.id(), t).unwrap();
    let real = reply(b.handle(&hello, t));
    for fill in 0..5u8 {
        let mut forged = real.clone();
        forged[HEADER_BYTES..].fill(fill.wrapping_mul(37));
        assert!(a.handle(&forged, t).is_none());
    }
    // A forgery that starts with the real ephemeral key gets further before it fails.
    let mut forged = real.clone();
    *forged.last_mut().unwrap() ^= 1;
    assert!(a.handle(&forged, t).is_none());

    let proof = confirm(&mut a, &real, t);
    message(b.handle(&proof, t));
    assert_talks(&mut a, &mut b, t);
}

#[test]
fn a_silent_peer_is_greeted_again() {
    let (fleet, mut a, mut b) = two();
    let t = Instant::now();
    connect(&mut a, &mut b, t);
    assert!(a.greet(&b.id(), t + ms(4_900)).is_none());

    // `b` restarts and cannot read what `a` sends.
    let mut b = fleet.start(1);
    let lost = a.seal(&b.id(), false, 0, b"lost", t).unwrap();
    assert!(b.handle(&lost, t).is_none());

    let later = t + secs(5);
    let hello = a.greet(&b.id(), later).expect("silence is noticed");
    let answer = reply(b.handle(&hello, later));
    let proof = confirm(&mut a, &answer, later);
    message(b.handle(&proof, later));
    assert_talks(&mut a, &mut b, later);
    assert_talks(&mut b, &mut a, later);
    assert_eq!(a.peers[&b.id()].sessions.len(), 1, "the dead one is gone");
}

#[test]
fn an_unanswered_hello_is_repeated_less_and_less_often() {
    let (_, mut a, b) = two();
    let t = Instant::now();
    let mut sent = Vec::new();
    for s in 0..100 {
        a.tick(t + secs(s), NOW);
        if let Some(hello) = a.greet(&b.id(), t + secs(s)) {
            sent.push((s, hello));
        }
    }
    let times: Vec<_> = sent.iter().map(|s| s.0).collect();
    assert_eq!(times, [0, 1, 3, 7, 15, 31, 61, 91]);
    assert_eq!(sent[0].1, sent[4].1, "the same hello while it is fresh");
    assert_ne!(sent[4].1, sent[5].1);
}

#[test]
fn relaying_is_limited_per_pair() {
    let fleet = Fleet::new(&["a", "b", "c", "relay"]);
    let t = Instant::now();
    let mut relay = fleet.start(3);
    let id = |i: usize| fleet.devices[i].1.id();
    let junk = |from: DeviceId, to: DeviceId, n: u64| {
        let header = Header {
            kind: Kind::Message,
            hops: HOP_LIMIT,
            source: from,
            destination: to,
            session: 7,
            counter: n,
        };
        let mut frame = header.encode().to_vec();
        frame.extend([0; 40]);
        frame
    };
    let forwarded = (0..10_000)
        .filter(|n| relay.handle(&junk(id(0), id(1), *n), t).is_some())
        .count();
    assert_eq!(forwarded, 100, "two seconds' worth");
    // Another pair is not affected, nor is the way back.
    assert!(relay.handle(&junk(id(0), id(2), 0), t).is_some());
    assert!(relay.handle(&junk(id(1), id(0), 0), t).is_some());
    // The limit is on bytes too.
    let big = (0..100)
        .filter(|n| {
            let mut frame = junk(id(2), id(0), *n);
            frame.resize(MAX_FRAME_BYTES, 0);
            relay.handle(&frame, t).is_some()
        })
        .count();
    assert_eq!(big, 16);
    // Idle pairs are forgotten.
    assert_eq!(relay.pairs.len(), 4);
    relay.tick(t + secs(3), NOW);
    assert!(relay.pairs.is_empty());
}

/// Each device decides from its own list. This is a limit to know about, not a wish: a removal
/// has to reach every device, and until then the certificate's expiry is the only backstop.
#[test]
fn devices_with_different_lists_disagree_until_both_are_updated() {
    let fleet = Fleet::new(&["a", "b", "lost", "relay"]);
    let t = Instant::now();
    let (mut a, mut b) = (fleet.start(0), fleet.start(1));
    let (mut lost, mut relay) = (fleet.start(2), fleet.start(3));
    connect(&mut lost, &mut a, t);
    connect(&mut lost, &mut b, t);
    a.revoke(&lost.id());
    assert!(a
        .handle(&lost.seal(&a.id(), false, 0, b"", t).unwrap(), t)
        .is_none());
    assert_talks(&mut lost, &mut b, t);
    // A relay goes by its own list as well.
    let to_b = lost.seal(&b.id(), false, HOP_LIMIT, b"1", t).unwrap();
    assert!(relay.handle(&to_b, t).is_some());
    relay.revoke(&lost.id());
    let to_b = lost.seal(&b.id(), false, HOP_LIMIT, b"2", t).unwrap();
    assert!(relay.handle(&to_b, t).is_none());
    // Without an update, `b` stops only when the certificate expires.
    b.tick(t, FAR - 1);
    assert_talks(&mut lost, &mut b, t);
    b.tick(t, FAR);
    assert!(b.handle(&to_b, t).is_none());
}

// ---- Relaying -----------------------------------------------------------------------------

#[test]
fn a_relay_forwards_what_it_cannot_read() {
    let fleet = Fleet::new(&["a", "b", "relay"]);
    let t = Instant::now();
    let (mut a, mut b, mut relay) = (fleet.start(0), fleet.start(1), fleet.start(2));
    let mut via = |frame: &[u8]| match relay.handle(frame, t) {
        Some(Event::Forward { frame: out, .. }) => {
            assert_eq!(out[2], frame[2] - 1);
            out
        }
        _ => panic!("expected it to be forwarded"),
    };
    let hello = a.greet(&b.id(), t).unwrap();
    let answer = reply(b.handle(&via(&hello), t));
    let proof = confirm(&mut a, &via(&answer), t);
    message(b.handle(&via(&proof), t));
    let sealed = a.seal(&b.id(), true, HOP_LIMIT, b"secret", t).unwrap();
    let got = message(b.handle(&via(&sealed), t));
    assert_eq!(got.body, b"secret");
    assert_eq!(got.hops, HOP_LIMIT - 1);
}

#[test]
fn a_relay_forwards_once_within_limits_and_only_between_enrolled_devices() {
    let fleet = Fleet::new(&["a", "b", "relay", "gone"]);
    let t = Instant::now();
    let (mut a, mut b, mut relay) = (fleet.start(0), fleet.start(1), fleet.start(2));
    connect(&mut a, &mut b, t);
    let to = b.id();
    let mut frame = |hops| a.seal(&to, false, hops, b"x", t).unwrap();

    let once = frame(HOP_LIMIT);
    assert!(relay.handle(&once, t).is_some());
    assert!(relay.handle(&once, t).is_none());
    assert!(relay.handle(&with_hops(&once, 2), t).is_none());
    // A forgery with the same header does not stand in for the real frame.
    let real = frame(HOP_LIMIT);
    let mut forged = real.clone();
    *forged.last_mut().unwrap() ^= 1;
    assert!(relay.handle(&forged, t).is_some());
    assert!(relay.handle(&real, t).is_some());

    assert!(relay.handle(&frame(0), t).is_none(), "no hops left");
    // A frame that ran out of hops does not block the same frame with hops left.
    let spent = frame(HOP_LIMIT);
    assert!(relay.handle(&with_hops(&spent, 0), t).is_none());
    assert!(relay.handle(&spent, t).is_some());

    let too_far = with_hops(&frame(0), HOP_LIMIT + 1);
    assert!(relay.handle(&too_far, t).is_none());
    let mut cut_hello = b.greet(&relay.id(), t).unwrap();
    cut_hello[11..19].copy_from_slice(&fleet.devices[0].1.id().0);
    cut_hello.pop();
    assert!(relay.handle(&cut_hello, t).is_none(), "not a real hello");

    relay.relay.enabled = false;
    assert!(relay.handle(&frame(HOP_LIMIT), t).is_none());
    relay.relay.enabled = true;
    relay.revoke(&fleet.devices[1].1.id());
    assert!(relay.handle(&frame(HOP_LIMIT), t).is_none());
}

#[test]
fn the_memory_of_forwarded_frames_is_bounded() {
    let (fleet, mut a, mut b) = two();
    let t = Instant::now();
    connect(&mut a, &mut b, t);
    let watcher = DeviceKey::generate();
    let mut relay = Node::new(watcher);
    for i in 0..2 {
        relay
            .enroll(fleet.cert(i, FAR), &fleet.key.public(), NOW)
            .unwrap();
    }
    relay.relay.frames_per_second = 1_000_000;
    relay.relay.bytes_per_second = 1_000_000_000;
    for _ in 0..MAX_FORWARDED + 10 {
        let frame = a.seal(&b.id(), false, 1, b"", t).unwrap();
        assert!(relay.handle(&frame, t).is_some());
    }
    assert_eq!(relay.forwarded.len(), MAX_FORWARDED);
    assert_eq!(relay.forwarded_order.len(), MAX_FORWARDED);
}

// ---- Replacing sessions -------------------------------------------------------------------

#[test]
fn keys_are_replaced_after_a_time_without_losing_messages() {
    let (_, mut a, mut b) = two();
    let t = Instant::now();
    connect(&mut a, &mut b, t);
    let hour = t + secs(3_600);
    // Heard from just now, so only the session's age can be the reason to greet.
    let word = b.seal(&a.id(), false, 0, b"", hour).unwrap();
    message(a.handle(&word, hour));
    let in_flight = a.seal(&b.id(), false, 0, b"in flight", hour).unwrap();
    let old = a.peers[&b.id()].sessions[0].id;

    connect(&mut a, &mut b, hour);
    let next = a.seal(&b.id(), false, 0, b"new", hour).unwrap();
    assert_ne!(next[19..23], old.to_be_bytes(), "sent on the new session");
    message(b.handle(&next, hour));
    // The replaced session still receives what was on its way, then goes.
    assert_eq!(message(b.handle(&in_flight, hour)).body, b"in flight");
    b.tick(hour + secs(31), NOW);
    assert_eq!(b.peers[&a.id()].sessions.len(), 1);
}

#[test]
fn keys_are_replaced_after_a_number_of_messages() {
    let (_, mut a, mut b) = two();
    a.limits.rekey_messages = 50;
    a.limits.extra_messages = 10;
    let t = Instant::now();
    connect(&mut a, &mut b, t);
    assert!(a.greet(&b.id(), t).is_none());
    while a.peers[&b.id()].sessions[0].sent < 50 {
        a.seal(&b.id(), false, 0, b"", t).unwrap();
    }
    assert!(a.greet(&b.id(), t).is_some());
    // If no new session comes about, sending stops soon after.
    let more = (0..100)
        .filter(|_| a.seal(&b.id(), false, 0, b"", t).is_some())
        .count();
    assert_eq!(more, 10);
}

#[test]
fn a_session_that_cannot_be_replaced_ends() {
    let (_, mut a, mut b) = two();
    let t = Instant::now();
    connect(&mut a, &mut b, t);
    let last = t + secs(3_899);
    let sealed = a.seal(&b.id(), false, 0, b"last", last).unwrap();
    assert!(a.seal(&b.id(), false, 0, b"", t + secs(3_900)).is_none());
    b.tick(t + secs(4_199), NOW);
    message(b.handle(&sealed, t + secs(4_199)));
    b.tick(t + secs(4_200), NOW);
    assert!(b.peers[&a.id()].sessions.is_empty());
}

#[test]
fn a_lost_confirmation_does_not_interrupt_a_working_session() {
    let (_, mut a, mut b) = two();
    let t = Instant::now();
    connect(&mut a, &mut b, t);
    let hour = t + secs(3_600);
    let hello = a.greet(&b.id(), hour).unwrap();
    let answer = reply(b.handle(&hello, hour));
    let _lost = confirm(&mut a, &answer, hour);
    // `a` has a new session but does not know that `b` can use it, so it stays on the old one.
    assert_talks(&mut a, &mut b, hour);
    assert_eq!(b.peers[&a.id()].unproven.len(), 1);
    // It tries again later.
    connect(&mut a, &mut b, hour + secs(2));
    assert_talks(&mut a, &mut b, hour + secs(2));
}

#[test]
fn handshakes_that_cost_work_are_limited() {
    let (_, mut a, mut b) = two();
    let t = Instant::now();
    let hello = a.greet(&b.id(), t).unwrap();
    // Forged hellos are refused, and only the first few are even looked at.
    for n in 0..1_000u32 {
        let mut forged = hello.clone();
        forged[19..23].copy_from_slice(&n.to_be_bytes());
        assert!(b.handle(&forged, t).is_none());
    }
    assert!(!b.peers.get_mut(&a.id()).unwrap().hellos.take(1, t));
    assert!(b.hellos.take(ALL_HELLO_BURST - HELLO_BURST, t));
    // They do not touch a session that is already there, and the limit passes.
    let later = t + secs(1);
    connect(&mut a, &mut b, later + secs(1));
    assert_talks(&mut a, &mut b, later + secs(1));
}

#[test]
fn a_restarted_peer_starts_with_a_clean_record_of_deliveries() {
    let (fleet, mut a, mut b) = two();
    let t = Instant::now();
    connect(&mut a, &mut b, t);
    let from = a.id();
    assert_eq!(b.delivery(&from, 7), Delivery::New);
    b.mark_delivered(&from, 7);
    assert_eq!(b.delivery(&from, 7), Delivery::Repeat);
    b.mark_delivered(&from, 7 + 8_192);
    assert_eq!(b.delivery(&from, 7), Delivery::TooOld);
    assert_eq!(b.delivery(&DeviceId([0; 8]), 7), Delivery::TooOld);

    // A new session with the same run keeps the record; a restart clears it.
    connect(&mut a, &mut b, t + secs(3_600));
    assert_eq!(b.delivery(&from, 7 + 8_192), Delivery::Repeat);
    let mut a = fleet.start(0);
    connect(&mut a, &mut b, t + secs(3_601));
    assert_eq!(b.delivery(&from, 7), Delivery::New);
}

#[test]
fn random_frames_are_ignored() {
    let (_, mut a, mut b) = two();
    let t = Instant::now();
    connect(&mut a, &mut b, t);
    let sealed = a.seal(&b.id(), false, 0, b"abc", t).unwrap();
    for n in 0..5_000usize {
        let mut noise = random_bytes(n % 200);
        // Half of them with a believable header.
        if n % 2 == 0 && noise.len() > HEADER_BYTES {
            noise[..HEADER_BYTES].copy_from_slice(&sealed[..HEADER_BYTES]);
            noise[1] = 1 + (n % 4) as u8;
        }
        assert!(b.handle(&noise, t + ms(n as u64)).is_none());
    }
    message(b.handle(&sealed, t));
}

// ---- Found in review -----------------------------------------------------------------------

#[test]
fn a_late_reply_from_before_a_restart_does_not_undo_the_restart() {
    let (fleet, mut a, mut b1) = two();
    let t = Instant::now();
    // `a` greets the first run of `b`. The attacker holds the answer back.
    let hello = a.greet(&b1.id(), t).unwrap();
    let held = reply(b1.handle(&hello, t));
    // `b` restarts and connects.
    let mut b2 = fleet.start(1);
    connect(&mut b2, &mut a, t + secs(5));
    a.mark_delivered(&b2.id(), 7);
    let _ = a.handle(&held, t + secs(6));
    let mut wrong = Vec::new();
    if a.delivery(&b2.id(), 7) != Delivery::Repeat {
        wrong.push("the record of deliveries was wiped, so a repeat is delivered twice");
    }
    let frame = b2.seal(&a.id(), false, 0, b"hi", t + secs(6)).unwrap();
    if a.handle(&frame, t + secs(6)).is_none() {
        wrong.push("the live session with the current run was dropped");
    }
    // Recover, then see whether `b`'s present run may still start a handshake.
    connect(&mut a, &mut b2, t + secs(40));
    b2.peers.get_mut(&a.id()).unwrap().sessions.clear();
    let hello = b2.greet(&a.id(), t + secs(80)).unwrap();
    if a.handle(&hello, t + secs(80)).is_none() {
        wrong.push("the current run counts as retired: its hellos are refused from now on");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_late_confirmation_from_before_a_restart_does_not_undo_the_restart() {
    let (fleet, mut a1, mut b) = two();
    let t = Instant::now();
    let hello = a1.greet(&b.id(), t).unwrap();
    let answer = reply(b.handle(&hello, t));
    let held = confirm(&mut a1, &answer, t);
    let mut a2 = fleet.start(0);
    connect(&mut a2, &mut b, t + secs(5));
    b.mark_delivered(&a2.id(), 7);
    let _ = b.handle(&held, t + secs(6));
    let mut wrong = Vec::new();
    if b.delivery(&a2.id(), 7) != Delivery::Repeat {
        wrong.push("the record of deliveries was wiped, so a repeat is delivered twice");
    }
    let frame = a2.seal(&b.id(), false, 0, b"hi", t + secs(6)).unwrap();
    if b.handle(&frame, t + secs(6)).is_none() {
        wrong.push("the live session with the current run was dropped");
    }
    let later = t + secs(80);
    a2.peers.get_mut(&b.id()).unwrap().sessions.clear();
    let hello = a2.greet(&b.id(), later).unwrap();
    if b.handle(&hello, later).is_none() {
        wrong.push("the current run counts as retired: its hellos are refused from now on");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_pause_after_a_simultaneous_start_leaves_a_common_session() {
    let (_, mut a, mut b) = two();
    let t = Instant::now();
    let (ha, hb) = (a.greet(&b.id(), t).unwrap(), b.greet(&a.id(), t).unwrap());
    let (ra, rb) = (
        reply(a.handle(&hb, t + ms(10))),
        reply(b.handle(&ha, t + ms(10))),
    );
    let (pa, pb) = (
        confirm(&mut a, &rb, t + ms(20)),
        confirm(&mut b, &ra, t + ms(20)),
    );
    message(a.handle(&pb, t + ms(30)));
    message(b.handle(&pa, t + ms(30)));
    // Both send at once, as the runtime's probes do.
    for s in [40, 60] {
        let x = a.seal(&b.id(), true, 0, b"p", t + ms(s)).unwrap();
        let y = b.seal(&a.id(), true, 0, b"p", t + ms(s)).unwrap();
        message(b.handle(&x, t + ms(s + 10)));
        message(a.handle(&y, t + ms(s + 10)));
    }
    // Out of range for 31 seconds.
    let back = t + secs(31);
    a.tick(back, NOW);
    b.tick(back, NOW);
    let x = a.seal(&b.id(), false, 0, b"hi", back).unwrap();
    let y = b.seal(&a.id(), false, 0, b"hi", back).unwrap();
    let ab = b.handle(&x, back).is_some();
    let ba = a.handle(&y, back).is_some();
    assert!(ab && ba, "a reaches b: {ab}, b reaches a: {ba}");
}

#[test]
fn removal_and_return_does_not_forget_deliveries() {
    let (fleet, mut a, mut b) = two();
    let t = Instant::now();
    connect(&mut a, &mut b, t);
    b.mark_delivered(&a.id(), 7);
    b.revoke(&a.id());
    b.reinstate(&a.id());
    b.enroll(fleet.cert(0, FAR), &fleet.key.public(), NOW)
        .unwrap();
    // The sender never noticed, and still repeats message 7.
    connect(&mut b, &mut a, t + secs(1));
    assert_eq!(b.delivery(&a.id(), 7), Delivery::Repeat);
}

#[test]
fn a_name_means_one_device_after_the_clock_is_put_right() {
    let fleet = Fleet::new(&["a", "b"]);
    let mut a = fleet.start(0);
    // The clock is fast, so `b` looks expired and its name is given to another device.
    let other = DeviceKey::generate();
    let cert = fleet.key.issue("b", Role::Vehicle, other.public(), FAR * 3);
    a.enroll(cert, &fleet.key.public(), FAR).unwrap();
    a.tick(Instant::now(), NOW);
    let named: Vec<_> = a
        .peer_ids()
        .into_iter()
        .filter(|id| a.may_talk(id) && a.certificate(id).unwrap().name == "b")
        .collect();
    assert_eq!(named.len(), 1);
}

/// Bring two connected devices past the time for new keys, while `attack` gets to act on the
/// one that has just answered a hello. Returns whether both can still talk afterwards.
fn renew_under(fleet: &Fleet, mut attack: impl FnMut(&mut Node, Instant)) -> bool {
    let (mut a, mut b) = (fleet.start(0), fleet.start(1));
    let t = Instant::now();
    connect(&mut a, &mut b, t);
    for s in 3_590..3_905 {
        let now = t + secs(s);
        a.tick(now, NOW);
        b.tick(now, NOW);
        for from_a in [true, false] {
            let (x, y) = if from_a {
                (&mut a, &mut b)
            } else {
                (&mut b, &mut a)
            };
            attack(x, now);
            attack(y, now);
            if let Some(frame) = x.seal(&y.id(), false, 0, b"", now) {
                let _ = y.handle(&frame, now);
            }
            let private = x.greets_privately(&y.id(), now);
            let Some(hello) = x.greet(&y.id(), now) else {
                continue;
            };
            let (from, to) = (x.id(), y.id());
            let answer = if private {
                y.handle_private(&from, &hello, now)
            } else {
                y.handle(&hello, now)
            };
            attack(y, now);
            attack(x, now);
            let Some(Event::Reply(answer)) = answer else {
                continue;
            };
            let done = if private {
                x.handle_private(&to, &answer, now)
            } else {
                x.handle(&answer, now)
            };
            if let Some(Event::Confirm { peer, session }) = done {
                let proof = x.confirm(&peer, session).unwrap();
                let _ = y.handle(&proof, now);
            }
        }
    }
    let end = t + secs(3_905);
    let mut reaches = |x: usize| {
        let (from, to) = if x == 0 {
            (&mut a, &mut b)
        } else {
            (&mut b, &mut a)
        };
        let frame = from.seal(&to.id(), false, 0, b"hi", end);
        frame.is_some_and(|f| to.handle(&f, end).is_some())
    };
    reaches(0) && reaches(1)
}

#[test]
fn recorded_hellos_do_not_stop_the_renewal_of_a_session() {
    let fleet = Fleet::new(&["a", "b"]);
    let ids = [fleet.devices[0].1.id(), fleet.devices[1].1.id()];
    let recorded: Vec<_> = (0..12)
        .map(|i| {
            fleet
                .start(i % 2)
                .greet(&ids[1 - i % 2], Instant::now())
                .unwrap()
        })
        .collect();
    assert!(renew_under(&fleet, |node, now| {
        for hello in &recorded {
            let _ = node.handle(hello, now);
        }
    }));
}

#[test]
fn forged_handshakes_do_not_stop_the_renewal_of_a_session() {
    let fleet = Fleet::new(&["a", "b"]);
    let ids = [fleet.devices[0].1.id(), fleet.devices[1].1.id()];
    assert!(renew_under(&fleet, |node, now| {
        for n in 0..100u32 {
            for (kind, body) in [(Kind::Hello, HELLO_BODY), (Kind::Reply, REPLY_BODY)] {
                // The session number of a handshake that is under way is visible to anyone only
                // if it travels in the open; assume the worst.
                let peer = node.peers.values().next().unwrap();
                let session = peer.pending.as_ref().map_or(n, |p| p.session);
                let header = Header {
                    kind,
                    hops: 0,
                    source: if node.id() == ids[0] { ids[1] } else { ids[0] },
                    destination: node.id(),
                    session: if kind == Kind::Reply { session } else { n },
                    counter: 0,
                };
                let mut frame = header.encode().to_vec();
                frame.resize(HEADER_BYTES + body, n as u8);
                assert!(node.handle(&frame, now).is_none());
            }
        }
    }));
}

#[test]
fn a_private_handshake_counts_only_for_its_sender() {
    let fleet = Fleet::new(&["a", "b", "c"]);
    let t = Instant::now();
    let (mut a, mut b, c) = (fleet.start(0), fleet.start(1), fleet.start(2));
    let hello = a.greet(&b.id(), t).unwrap();
    assert!(b.handle_private(&c.id(), &hello, t).is_none());
    let elsewhere = a.greet(&c.id(), t).unwrap();
    assert!(b.handle_private(&a.id(), &elsewhere, t).is_none());
    assert!(b.handle_private(&a.id(), &hello, t).is_some());
}
