//! UDP, for Wi-Fi and Ethernet.

use crate::link::{BoxFuture, Link, LinkProfile, Packet};
use socket2::{Domain, Protocol, Socket, Type};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::sync::Mutex;

/// Fits into one Ethernet frame with IPv6 and some room for a tunnel.
const PACKET_BYTES: usize = 1200;
/// Larger than any datagram. With less, Windows reports an error for a longer one, and anyone
/// could keep the link busy with errors.
const BUFFER_BYTES: usize = 65_536;
/// Maximum time spent trying to transmit to a single UDP target so one stalled peer cannot
/// consume the caller's entire send budget and starve subsequent targets.
const PER_TARGET_SEND_TIMEOUT: Duration = Duration::from_secs(2);

/// Sends every packet to a fixed set of addresses, and receives from anyone.
///
/// The addresses may be those of single devices, a broadcast address, or a multicast group. With
/// single addresses, each packet is sent once per address, so for more than a few devices on one
/// network broadcast or multicast is better.
///
/// Addresses are not learned from received packets. Those are not authenticated at this level,
/// so learning would let anyone point this device's traffic at someone else.
pub struct UdpLink {
    profile: LinkProfile,
    socket: UdpSocket,
    targets: Vec<SocketAddr>,
    buffer: Mutex<Vec<u8>>,
}

impl UdpLink {
    /// Send to these addresses. A broadcast address, such as `192.168.1.255` or
    /// `255.255.255.255`, works too.
    pub async fn bind(
        name: impl Into<String>,
        local: SocketAddr,
        targets: Vec<SocketAddr>,
    ) -> io::Result<Self> {
        let socket = UdpSocket::bind(local).await?;
        if local.is_ipv4() {
            socket.set_broadcast(true)?;
        }
        Ok(Self::with_socket(name, socket, targets))
    }

    fn with_socket(name: impl Into<String>, socket: UdpSocket, targets: Vec<SocketAddr>) -> Self {
        Self {
            profile: LinkProfile::fast(name),
            socket,
            targets,
            buffer: Mutex::new(vec![0; BUFFER_BYTES]),
        }
    }

    /// Join an IPv4 multicast group on the network with the address `interface`
    /// (`0.0.0.0` lets the system choose) and send to it. Every device uses the same port.
    pub async fn multicast(
        name: impl Into<String>,
        group: Ipv4Addr,
        port: u16,
        interface: Ipv4Addr,
    ) -> io::Result<Self> {
        if !group.is_multicast() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{group} is not a multicast address"),
            ));
        }
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        // Several links may use one port, on different networks.
        socket.set_reuse_address(true)?;
        socket.set_nonblocking(true)?;
        let local = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port);
        socket.bind(&local.into())?;
        socket.join_multicast_v4(&group, &interface)?;
        // Joining decides where to listen. This decides where to send.
        socket.set_multicast_if_v4(&interface)?;
        let socket = UdpSocket::from_std(socket.into())?;
        let port = socket.local_addr()?.port();
        let target = SocketAddr::new(IpAddr::V4(group), port);
        Ok(Self::with_socket(name, socket, vec![target]))
    }

    /// Replace the profile, for example to change the cost.
    pub fn with_profile(mut self, profile: LinkProfile) -> Self {
        self.profile = profile;
        self
    }

    /// The address this link receives on.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// Add an address to send to.
    pub fn add_target(&mut self, target: SocketAddr) {
        self.targets.push(target);
    }
}

impl Link for UdpLink {
    fn profile(&self) -> LinkProfile {
        self.profile.clone()
    }

    fn packet_bytes(&self) -> usize {
        PACKET_BYTES
    }

    fn send<'a>(&'a self, packet: &'a [u8]) -> BoxFuture<'a, io::Result<()>> {
        Box::pin(async move {
            // One unreachable or stalled target must not keep the packet from reaching the others.
            let mut result = Ok(());
            for target in &self.targets {
                match tokio::time::timeout(
                    PER_TARGET_SEND_TIMEOUT,
                    self.socket.send_to(packet, target),
                )
                .await
                {
                    Ok(Ok(_)) => {}
                    Ok(Err(e)) => result = Err(e),
                    Err(_) => {
                        result = Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            format!("UDP send to {target} timed out"),
                        ));
                    }
                }
            }
            result
        })
    }

    fn recv(&self) -> BoxFuture<'_, io::Result<Packet>> {
        Box::pin(async move {
            let mut buffer = self.buffer.lock().await;
            loop {
                match self.socket.recv_from(&mut buffer).await {
                    Ok((n, from)) => {
                        return Ok(Packet {
                            address: from.to_string().into_bytes(),
                            data: buffer[..n].to_vec(),
                        })
                    }
                    // An earlier packet found no one listening. That says nothing about the
                    // others; Windows reports it here.
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionRefused
                        ) => {}
                    Err(e) => return Err(e),
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn send_delivers_to_every_configured_target() {
        let rx1 = UdpLink::bind("rx1", "127.0.0.1:0".parse().unwrap(), vec![])
            .await
            .unwrap();
        let rx2 = UdpLink::bind("rx2", "127.0.0.1:0".parse().unwrap(), vec![])
            .await
            .unwrap();
        let tx = UdpLink::bind(
            "tx",
            "127.0.0.1:0".parse().unwrap(),
            vec![rx1.local_addr().unwrap(), rx2.local_addr().unwrap()],
        )
        .await
        .unwrap();

        tx.send(b"multi-target-ping").await.unwrap();
        let p1 = tokio::time::timeout(Duration::from_secs(1), rx1.recv())
            .await
            .unwrap()
            .unwrap();
        let p2 = tokio::time::timeout(Duration::from_secs(1), rx2.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(p1.data, b"multi-target-ping");
        assert_eq!(p2.data, b"multi-target-ping");
    }
}
