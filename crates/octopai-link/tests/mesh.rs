//! Whole devices on simulated radios. Time is simulated too, so minutes pass in an instant.

mod common;

use common::{Fleet, Radio, FAR};
use octopai_link::{
    EnrolError, Inbox, Latest, Link, LinkProfile, Mesh, MeshConfig, Message, Priority, SendError,
    Stopped, StreamLink, MAX_PAYLOAD_BYTES,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{sleep, timeout, Instant};

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn wifi(radio: &Radio) -> Box<dyn Link> {
    radio.attach(LinkProfile::fast("wifi"), 1200)
}

fn backup(radio: &Radio) -> Box<dyn Link> {
    let mut profile = LinkProfile::fast("backup");
    profile.cost = 50;
    radio.attach(profile, 200)
}

/// Wait until `a` reports every link to `name` as `up`.
async fn until_links(mesh: &Mesh, name: &str, up: &[bool]) {
    let wait = async {
        loop {
            let status = mesh.status();
            let peer = status.iter().find(|s| s.name == name).unwrap();
            if peer.links.iter().map(|l| l.up).eq(up.iter().copied()) {
                return;
            }
            sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(secs(60), wait).await.expect("links in that state");
}

async fn payload(inbox: &mut Inbox) -> Vec<u8> {
    timeout(secs(10), inbox.recv())
        .await
        .expect("a message in time")
        .unwrap()
        .payload
}

async fn nothing(inbox: &mut Inbox) {
    assert!(timeout(secs(10), inbox.recv()).await.is_err());
}

#[tokio::test(start_paused = true)]
async fn losing_the_preferred_link_moves_traffic_to_another_and_back() {
    let fleet = Fleet::new(&["ground", "raider-1"]);
    let (fast, slow) = (Radio::new(), Radio::new());
    let (a, _a_in) = Mesh::start(fleet.node(0), vec![wifi(&fast), backup(&slow)]);
    let (_b, mut b_in) = Mesh::start(fleet.node(1), vec![wifi(&fast), backup(&slow)]);
    until_links(&a, "raider-1", &[true, true]).await;

    // Count only packets large enough to hold the message; probes are smaller.
    let count = |radio: &Radio| radio.recorded().iter().filter(|p| p.len() > 150).count();
    let mut send = async |text: &[u8; 100]| {
        let before = (count(&fast), count(&slow));
        a.send("raider-1", text, Priority::Normal).await.unwrap();
        sleep(Duration::from_millis(50)).await;
        let after = (count(&fast), count(&slow));
        let got = timeout(secs(1), b_in.recv()).await;
        (
            (after.0 - before.0, after.1 - before.1),
            got.map(|m| m.unwrap().payload == text).unwrap_or(false),
        )
    };
    assert_eq!(send(&[1; 100]).await, ((1, 0), true), "by the cheaper link");

    fast.silence();
    let lost_at = Instant::now();
    until_links(&a, "raider-1", &[false, true]).await;
    let noticed = lost_at.elapsed();
    assert!(noticed <= Duration::from_millis(3_200), "{noticed:?}");
    assert_eq!(send(&[2; 100]).await, ((0, 1), true), "by the other link");

    fast.restore();
    until_links(&a, "raider-1", &[true, true]).await;
    // The link has to prove itself for a few seconds before it is preferred again.
    sleep(secs(10)).await;
    assert_eq!(send(&[3; 100]).await, ((1, 0), true), "back again");
}

#[tokio::test(start_paused = true)]
async fn reliable_messages_arrive_exactly_once_over_a_poor_link_with_64_byte_packets() {
    let fleet = Fleet::new(&["ground", "raider-1"]);
    let radio = Radio::new();
    let rolls = AtomicU64::new(1);
    radio.set_rule(move |_, _, _| {
        // Three of ten packets are lost, in an order that is random but the same every time.
        let n = rolls.fetch_add(1, Ordering::Relaxed);
        let mixed = (n ^ (n >> 3)).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 40;
        mixed % 10 >= 3
    });
    let config = MeshConfig {
        reliable_for: secs(60),
        ..MeshConfig::default()
    };
    let link = || radio.attach(LinkProfile::fast("radio"), 64);
    let (a, _a_in) = Mesh::start_with(fleet.node(0), vec![link()], config);
    let (_b, mut b_in) = Mesh::start(fleet.node(1), vec![link()]);

    let mut sending = Vec::new();
    for n in 0..100u8 {
        let a = a.clone();
        let text = vec![n; 20 + usize::from(n)];
        sending.push(tokio::spawn(async move {
            a.send_reliable("raider-1", text, Priority::Normal).await
        }));
    }
    for s in sending {
        assert_eq!(s.await.unwrap(), Ok(true));
    }
    let mut got = Vec::new();
    while let Ok(Ok(m)) = timeout(secs(5), b_in.recv()).await {
        assert_eq!(m.payload.len(), 20 + usize::from(m.payload[0]));
        got.push(m.payload[0]);
    }
    got.sort_unstable();
    assert_eq!(got, (0..100).collect::<Vec<u8>>());
}

/// ground — (byte stream) — relay — (byte stream) — far
#[tokio::test(start_paused = true)]
async fn a_third_device_is_reached_through_a_relay_over_serial_streams() {
    let fleet = Fleet::new(&["ground", "relay", "far"]);
    let serial = |name: &str, end| {
        let mut profile = LinkProfile::fast(name);
        profile.bytes_per_second = Some(11_520); // 115,200 baud
        StreamLink::new(profile, 200, end).boxed()
    };
    let (ground_end, relay_end_1) = tokio::io::duplex(512);
    let (relay_end_2, far_end) = tokio::io::duplex(512);
    let (ground, mut ground_in) = Mesh::start(fleet.node(0), vec![serial("serial", ground_end)]);
    let (_relay, mut relay_in) = Mesh::start(
        fleet.node(1),
        vec![serial("one", relay_end_1), serial("two", relay_end_2)],
    );
    let (far, mut far_in) = Mesh::start(fleet.node(2), vec![serial("serial", far_end)]);

    let arrived = ground
        .send_reliable("far", b"over there", Priority::Urgent)
        .await;
    assert_eq!(arrived, Ok(true));
    let Message { from, payload } = far_in.recv().await.unwrap();
    assert_eq!(
        (from.as_str(), &payload[..]),
        ("ground", &b"over there"[..])
    );

    far.send("ground", b"and back", Priority::Normal)
        .await
        .unwrap();
    assert_eq!(self::payload(&mut ground_in).await, b"and back");

    sleep(secs(3)).await;
    let status = ground.status();
    let seen: Vec<_> = status
        .iter()
        .map(|s| (s.name.as_str(), s.links[0].up, s.via_relay))
        .collect();
    assert_eq!(seen, [("far", false, true), ("relay", true, false)]);
    nothing(&mut relay_in).await;
}

#[tokio::test(start_paused = true)]
async fn recorded_and_forged_packets_change_nothing() {
    let fleet = Fleet::new(&["ground", "raider-1"]);
    let radio = Radio::new();
    let (a, _a_in) = Mesh::start(fleet.node(0), vec![wifi(&radio)]);
    let (_b, mut b_in) = Mesh::start(fleet.node(1), vec![wifi(&radio)]);
    let sent = a.send_reliable("raider-1", b"once", Priority::Normal).await;
    assert_eq!(sent, Ok(true));
    assert_eq!(payload(&mut b_in).await, b"once");

    let recorded = radio.recorded();
    assert!(recorded.iter().all(|p| !p.windows(4).any(|w| w == b"once")));
    for packet in &recorded {
        radio.inject(packet);
        for i in 0..packet.len() {
            let mut bad = packet.clone();
            bad[i] ^= 0x10;
            radio.inject(&bad);
        }
    }
    nothing(&mut b_in).await;
    a.send("raider-1", b"still here", Priority::Normal)
        .await
        .unwrap();
    assert_eq!(payload(&mut b_in).await, b"still here");
}

#[tokio::test(start_paused = true)]
async fn removal_and_expiry_take_effect_while_running() {
    let fleet = Fleet::new(&["ground", "raider-1", "raider-2"]);
    let radio = Radio::new();
    let clock = Arc::new(AtomicU64::new(100));
    let config = MeshConfig {
        wall_clock: {
            let clock = clock.clone();
            Arc::new(move || clock.load(Ordering::Relaxed))
        },
        ..MeshConfig::default()
    };
    let (ground, mut inbox) = Mesh::start_with(fleet.node(0), vec![wifi(&radio)], config);
    let (one, _one_in) = Mesh::start(fleet.node(1), vec![wifi(&radio)]);
    let (two, _two_in) = Mesh::start(fleet.node(2), vec![wifi(&radio)]);
    for mesh in [&one, &two] {
        mesh.send("ground", b"hi", Priority::Normal).await.unwrap();
        assert_eq!(payload(&mut inbox).await, b"hi");
    }

    let id = one.id();
    let trying = {
        let ground = ground.clone();
        radio.silence();
        tokio::spawn(async move {
            ground
                .send_reliable("raider-1", b"x", Priority::Normal)
                .await
        })
    };
    sleep(Duration::from_millis(500)).await;
    assert!(ground.revoke(&id));
    assert_eq!(trying.await.unwrap(), Err(SendError::UnknownDevice));
    radio.restore();
    let _ = one.send("ground", b"let me in", Priority::Normal).await;
    nothing(&mut inbox).await;
    assert_eq!(
        ground.send("raider-1", b"x", Priority::Normal).await,
        Err(SendError::UnknownDevice)
    );
    assert_eq!(
        ground.enroll(fleet.certificate(1, FAR), &fleet.key.public()),
        Err(EnrolError::Removed)
    );
    ground.reinstate(&id);
    ground
        .enroll(fleet.certificate(1, FAR), &fleet.key.public())
        .unwrap();
    until_links(&ground, "raider-1", &[true]).await;

    clock.store(FAR, Ordering::Relaxed);
    sleep(secs(1)).await;
    let _ = two.send("ground", b"too late", Priority::Normal).await;
    nothing(&mut inbox).await;
    assert_eq!(
        ground.send("raider-2", b"x", Priority::Normal).await,
        Err(SendError::UnknownDevice)
    );
}

/// The wall clock may be corrected at any time. Only certificates may notice.
#[tokio::test(start_paused = true)]
async fn a_clock_correction_disturbs_no_age_or_timeout() {
    let fleet = Fleet::new(&["ground", "raider-1"]);
    let radio = Radio::new();
    let clock = Arc::new(AtomicU64::new(1_000_000));
    let config = |clock: &Arc<AtomicU64>| {
        let clock = clock.clone();
        MeshConfig {
            wall_clock: Arc::new(move || clock.load(Ordering::Relaxed)),
            ..MeshConfig::default()
        }
    };
    let (a, _a_in) = Mesh::start_with(fleet.node(0), vec![wifi(&radio)], config(&clock));
    let (b, _b_in) = Mesh::start_with(fleet.node(1), vec![wifi(&radio)], config(&clock));
    until_links(&a, "raider-1", &[true]).await;
    sleep(secs(2)).await;

    // Back a year, then forward two. The session goes on and nothing looks old or fresh.
    let hellos = |radio: &Radio| radio.recorded().iter().filter(|p| p[7] == 1).count();
    let before = hellos(&radio);
    for wall in [0, 63_072_000] {
        clock.store(wall, Ordering::Relaxed);
        sleep(secs(2)).await;
        let status = &a.status()[0];
        assert!(status.connected && status.links[0].up);
        assert!(status.last_heard.unwrap() < secs(2));
    }
    assert_eq!(hellos(&radio), before);

    // A device that has gone looks gone, though the wall clock moves back meanwhile.
    drop(b);
    radio.silence();
    clock.store(5, Ordering::Relaxed);
    sleep(secs(10)).await;
    let status = &a.status()[0];
    assert!(!status.links[0].up);
    assert!(status.last_heard.unwrap() >= secs(9));
}

#[tokio::test(start_paused = true)]
async fn a_restarted_device_is_found_again() {
    let fleet = Fleet::new(&["ground", "raider-1"]);
    let radio = Radio::new();
    let (a, mut a_in) = Mesh::start(fleet.node(0), vec![wifi(&radio)]);
    let (b, b_in) = Mesh::start(fleet.node(1), vec![wifi(&radio)]);
    let first = a.send_reliable("raider-1", b"1", Priority::Normal).await;
    assert_eq!(first, Ok(true));
    drop((b, b_in));
    sleep(secs(20)).await;

    let (b, mut b_in) = Mesh::start(fleet.node(1), vec![wifi(&radio)]);
    let started = Instant::now();
    let second = a.send_reliable("raider-1", b"2", Priority::Normal).await;
    assert_eq!(second, Ok(true));
    assert!(started.elapsed() < secs(3), "{:?}", started.elapsed());
    assert_eq!(payload(&mut b_in).await, b"2");
    b.send("ground", b"3", Priority::Normal).await.unwrap();
    assert_eq!(payload(&mut a_in).await, b"3");
}

#[tokio::test(start_paused = true)]
async fn a_late_repeat_can_be_told_from_a_newer_message() {
    let fleet = Fleet::new(&["ground", "raider-1"]);
    let radio = Radio::new();
    let (a, _a_in) = Mesh::start(fleet.node(0), vec![wifi(&radio)]);
    let (_b, mut b_in) = Mesh::start(fleet.node(1), vec![wifi(&radio)]);
    until_links(&a, "raider-1", &[true]).await;

    // "old" is sent into silence and repeated; "new" is sent once the link is back and
    // overtakes it.
    radio.silence();
    let old = {
        let a = a.clone();
        tokio::spawn(async move { a.send_reliable("raider-1", b"old", Priority::Normal).await })
    };
    sleep(Duration::from_millis(600)).await;
    radio.restore();
    a.send("raider-1", b"new", Priority::Normal).await.unwrap();
    assert_eq!(old.await.unwrap(), Ok(true));

    let first = b_in.recv_detailed().await.unwrap();
    let second = b_in.recv_detailed().await.unwrap();
    assert_eq!(
        (&first.payload[..], &second.payload[..]),
        (&b"new"[..], &b"old"[..])
    );
    assert_eq!(second.order.is_after(&first.order), Some(false));

    let mut latest = Latest::new();
    assert!(latest.accept(&first));
    assert!(!latest.accept(&second));
    // After a restart the numbers start again, and the earlier run is out of date.
    let mut restarted = second.clone();
    restarted.order.run = [7; 8];
    restarted.order.number = 1;
    assert!(latest.accept(&restarted));
    assert!(!latest.accept(&restarted));
    assert!(!latest.accept(&first));
}

#[tokio::test(start_paused = true)]
async fn a_slow_reader_loses_no_reliable_message() {
    let fleet = Fleet::new(&["ground", "raider-1"]);
    let radio = Radio::new();
    let small = MeshConfig {
        inbox: 2,
        ..MeshConfig::default()
    };
    let (a, _a_in) = Mesh::start(fleet.node(0), vec![wifi(&radio)]);
    let (b, mut b_in) = Mesh::start_with(fleet.node(1), vec![wifi(&radio)], small);
    let reading = tokio::spawn(async move {
        let mut got = Vec::new();
        for _ in 0..12 {
            sleep(Duration::from_millis(300)).await;
            got.push(b_in.recv().await.unwrap().payload[0]);
        }
        got.sort_unstable();
        got
    });
    let mut sending = Vec::new();
    for n in 0..12u8 {
        let a = a.clone();
        sending.push(tokio::spawn(async move {
            a.send_reliable("raider-1", [n], Priority::Normal).await
        }));
    }
    for s in sending {
        assert_eq!(s.await.unwrap(), Ok(true));
    }
    assert_eq!(reading.await.unwrap(), (0..12).collect::<Vec<u8>>());
    assert!(b.overflowed() > 0, "the queue did fill up");
}

#[tokio::test(start_paused = true)]
async fn a_link_keeps_to_its_byte_rate() {
    let fleet = Fleet::new(&["ground", "raider-1"]);
    let radio = Radio::new();
    let mut profile = LinkProfile::slow("lora", 200);
    profile.probe_every = secs(1_000);
    let link = || radio.attach(profile.clone(), 100);
    let (a, _a_in) = Mesh::start(fleet.node(0), vec![link()]);
    let (_b, mut b_in) = Mesh::start(fleet.node(1), vec![link()]);
    a.send("raider-1", b"warm up", Priority::Normal)
        .await
        .unwrap();
    payload(&mut b_in).await;
    sleep(secs(5)).await;

    let before: usize = radio.recorded().iter().map(|p| p.len() + 10).sum();
    let started = Instant::now();
    for _ in 0..20 {
        a.send("raider-1", [0; 200], Priority::Normal)
            .await
            .unwrap();
    }
    for _ in 0..20 {
        timeout(secs(60), b_in.recv()).await.unwrap().unwrap();
    }
    let bytes: usize = radio.recorded().iter().map(|p| p.len() + 10).sum::<usize>() - before;
    let rate = bytes as f64 / started.elapsed().as_secs_f64();
    // The last packet arrives before its own time on air is over.
    assert!(rate < 210.0 && rate > 180.0, "{rate} bytes per second");
}

#[tokio::test(start_paused = true)]
async fn failures_have_reasons() {
    let fleet = Fleet::new(&["ground", "raider-1"]);
    let radio = Radio::new();
    let (a, mut a_in) = Mesh::start(fleet.node(0), vec![wifi(&radio)]);
    let started = Instant::now();
    assert_eq!(
        a.send("raider-1", b"x", Priority::Normal).await,
        Err(SendError::NotConnected)
    );
    assert_eq!(started.elapsed(), secs(2));
    let reliable = a.send_reliable("raider-1", b"x", Priority::Normal).await;
    assert_eq!(reliable, Ok(false));
    assert_eq!(started.elapsed(), secs(7));
    for name in ["nobody", "ground"] {
        assert_eq!(
            a.send(name, b"x", Priority::Normal).await,
            Err(SendError::UnknownDevice)
        );
    }
    let large = vec![0; MAX_PAYLOAD_BYTES + 1];
    assert_eq!(
        a.send_reliable("raider-1", &large, Priority::Normal).await,
        Err(SendError::TooLarge(MAX_PAYLOAD_BYTES))
    );
    assert_eq!(a.certificates().len(), 2);

    let copy = a.clone();
    drop(a);
    assert_eq!(copy.status().len(), 1, "still running");
    drop(copy);
    assert_eq!(a_in.recv().await, Err(Stopped));
}
