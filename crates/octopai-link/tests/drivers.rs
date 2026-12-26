//! The drivers on what can be had without radio hardware: loopback sockets, in-memory streams
//! and pseudo-terminals.

mod common;

use common::Fleet;
use octopai_link::{Link, LinkProfile, Mesh, Message, Priority, StreamLink, UdpLink};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::timeout;

const LOCAL: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

async fn within<T>(work: impl std::future::Future<Output = T>) -> T {
    timeout(Duration::from_secs(20), work)
        .await
        .expect("finished in time")
}

async fn talk(a: Box<dyn Link>, b: Box<dyn Link>) {
    let fleet = Fleet::new(&["ground", "raider-1"]);
    let (ground, mut ground_in) = Mesh::start(fleet.node(0), vec![a]);
    let (raider, mut raider_in) = Mesh::start(fleet.node(1), vec![b]);
    let large: Vec<u8> = (0..4_000).map(|n| n as u8).collect();
    within(async {
        ground
            .send("raider-1", &large, Priority::Normal)
            .await
            .unwrap();
        let Message { from, payload } = raider_in.recv().await.unwrap();
        assert_eq!((from.as_str(), payload), ("ground", large));
        let arrived = raider
            .send_reliable("ground", b"seen", Priority::Urgent)
            .await;
        assert_eq!(arrived, Ok(true));
        assert_eq!(ground_in.recv().await.unwrap().payload, b"seen");
        while !ground.status()[0].links[0].up {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(ground.status()[0].links[0].round_trip.is_some());
    })
    .await;
}

#[tokio::test]
async fn two_devices_over_loopback_udp() {
    let mut a = UdpLink::bind("wifi", LOCAL, vec![]).await.unwrap();
    let b = UdpLink::bind("wifi", LOCAL, vec![a.local_addr().unwrap()])
        .await
        .unwrap();
    a.add_target(b.local_addr().unwrap());
    talk(a.boxed(), b.boxed()).await;
}

#[tokio::test]
async fn udp_goes_on_when_one_target_is_not_there() {
    let gone = UdpLink::bind("x", LOCAL, vec![]).await.unwrap();
    let nobody = gone.local_addr().unwrap();
    drop(gone);
    let mut a = UdpLink::bind("wifi", LOCAL, vec![nobody]).await.unwrap();
    let b = UdpLink::bind("wifi", LOCAL, vec![nobody, a.local_addr().unwrap()])
        .await
        .unwrap();
    a.add_target(b.local_addr().unwrap());
    talk(a.boxed(), b.boxed()).await;
}

#[tokio::test]
async fn udp_multicast_reaches_its_own_group() {
    let wrong = UdpLink::multicast("x", Ipv4Addr::LOCALHOST, 0, Ipv4Addr::LOCALHOST).await;
    assert!(wrong.is_err());

    // One socket hears its own packets through the group, over the loopback interface.
    let group = Ipv4Addr::new(239, 83, 17, 4);
    let join = |port| UdpLink::multicast("wifi", group, port, Ipv4Addr::LOCALHOST);
    let link = join(0).await.unwrap();
    // A second link may use the same port.
    let port = link.local_addr().unwrap().port();
    let _second = join(port).await.unwrap();
    let sent = link.send(b"to all").await;
    let heard = timeout(Duration::from_secs(5), link.recv()).await;
    // Whether the loopback interface carries multicast depends on the system. Linux does.
    if cfg!(target_os = "linux") {
        sent.unwrap();
        assert_eq!(heard.unwrap().unwrap().data, b"to all");
    }
}

#[tokio::test]
async fn two_devices_over_a_byte_stream() {
    let (a, b) = tokio::io::duplex(256);
    let link = |end| StreamLink::new(LinkProfile::fast("serial"), 200, end).boxed();
    talk(link(a), link(b)).await;
}

#[tokio::test]
async fn a_stream_survives_noise_between_packets() {
    let (link_end, mut modem) = tokio::io::duplex(4096);
    let link = StreamLink::new(LinkProfile::fast("serial"), 200, link_end);
    let mut coded = vec![0u8; 64];
    link.send(b"first").await.unwrap();
    let n = modem.read(&mut coded).await.unwrap();
    for noise in [&b"\xff\x00garbage"[..], &[0x55; 300], &[0, 0, 0, 1, 2]] {
        modem.write_all(noise).await.unwrap();
        modem.write_all(&coded[..n]).await.unwrap();
        assert_eq!(within(link.recv()).await.unwrap().data, b"first");
    }
}

#[tokio::test]
async fn a_stream_is_opened_again_after_it_ends() {
    let far_ends = Arc::new(Mutex::new(Vec::new()));
    let opened = far_ends.clone();
    let link = StreamLink::reopening(LinkProfile::fast("serial"), 200, move || {
        let (near, far) = tokio::io::duplex(1024);
        let mut all = opened.lock().unwrap();
        all.push(far);
        // The second attempt fails, as when a port is not back yet.
        let result = if all.len() == 2 {
            Err(std::io::ErrorKind::NotFound.into())
        } else {
            Ok(near)
        };
        async move { result }
    });
    assert!(link.send(b"x").await.is_err(), "not open yet");

    let exchange = async |link: &StreamLink| {
        // Receiving opens the stream.
        let _ = timeout(Duration::from_millis(50), link.recv()).await;
        link.send(b"there").await.unwrap();
        let mut far = far_ends.lock().unwrap().pop().unwrap();
        let mut coded = vec![0u8; 64];
        let n = far.read(&mut coded).await.unwrap();
        far.write_all(&coded[..n]).await.unwrap();
        assert_eq!(within(link.recv()).await.unwrap().data, b"there");
        far
    };
    let far = exchange(&link).await;
    far_ends.lock().unwrap().push(far);
    far_ends.lock().unwrap().clear();
    assert!(within(link.recv()).await.is_err(), "the end is reported");
    far_ends.lock().unwrap().push(tokio::io::duplex(1).0);
    assert!(within(link.recv()).await.is_err(), "not back yet");
    far_ends.lock().unwrap().clear();
    exchange(&link).await;
}

/// A pseudo-terminal is a real serial device to the driver, but there is no radio behind it.
#[cfg(unix)]
#[tokio::test]
async fn two_devices_over_a_pseudo_terminal() {
    let (a, b) = serial2_tokio::SerialPort::pair().unwrap();
    let link = |end| StreamLink::new(LinkProfile::fast("serial"), 200, end).boxed();
    talk(link(a), link(b)).await;
}

#[cfg(feature = "serial-port")]
#[tokio::test]
async fn a_missing_serial_port_is_an_error_not_a_crash() {
    let profile = LinkProfile::slow("lora", 100);
    let link = StreamLink::serial_port(profile, 200, "/dev/no-such-port", 57_600);
    assert!(link.recv().await.is_err());
    assert!(link.send(b"x").await.is_err());
}

/// Windows reports an error for a datagram that is larger than the buffer.
#[tokio::test]
async fn udp_takes_datagrams_of_any_size() {
    let link = UdpLink::bind("wifi", LOCAL, vec![]).await.unwrap();
    let to = link.local_addr().unwrap();
    let anyone = tokio::net::UdpSocket::bind(LOCAL).await.unwrap();
    for size in [0, 3_000, 9_000, 5] {
        anyone.send_to(&vec![1; size], to).await.unwrap();
        assert_eq!(within(link.recv()).await.unwrap().data.len(), size);
    }
}
