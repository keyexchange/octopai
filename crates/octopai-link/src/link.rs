//! What the runtime needs from a radio or network, and how to describe one.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::time::Duration;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A packet that arrived on a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    /// Whatever the link knows about where the packet came from, such as a socket address. It is
    /// used only to keep the pieces of different senders apart, never to decide who sent
    /// something. Empty if the link cannot tell.
    pub address: Vec<u8>,
    pub data: Vec<u8>,
}

/// How the runtime should use a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkProfile {
    /// Shown in status reports. Give each link of a device its own name.
    pub name: String,
    /// Links with a lower cost are preferred while they work.
    pub cost: u32,
    /// How often to check each peer over this link. The link counts as down for a peer after
    /// three times this long without an answer. Also the shortest time between two hellos to
    /// the same peer.
    pub probe_every: Duration,
    /// How often to repeat a reliable message over this link until it is acknowledged.
    pub retry_every: Duration,
    /// Most bytes to send per second, averaged over each packet. Use it to stay within a
    /// duty-cycle rule and to leave room for others on a shared channel. `None` sends as fast as
    /// the link accepts. Probes alone need about 10 bytes per second for each peer at the
    /// intervals of [`LinkProfile::slow`]; with less, links do not come up.
    pub bytes_per_second: Option<u32>,
}

impl LinkProfile {
    /// For Wi-Fi, Ethernet and other links with plenty of room.
    pub fn fast(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            cost: 10,
            probe_every: Duration::from_secs(1),
            retry_every: Duration::from_millis(250),
            bytes_per_second: None,
        }
    }

    /// For links with little room, such as LoRa. Checks peers every 30 seconds, so a link that
    /// fails is noticed after 90 seconds.
    pub fn slow(name: impl Into<String>, bytes_per_second: u32) -> Self {
        Self {
            name: name.into(),
            cost: 100,
            probe_every: Duration::from_secs(30),
            retry_every: Duration::from_secs(2),
            bytes_per_second: Some(bytes_per_second),
        }
    }

    /// Silence after which the link counts as down for a peer.
    pub fn down_after(&self) -> Duration {
        self.probe_every * 3
    }
}

/// A way to send packets to, and receive packets from, whichever devices are in reach.
///
/// Implement this to add a driver. Links are not trusted: packets may be lost, repeated,
/// reordered, damaged or forged. They need not know who is at the other end; every packet goes
/// to every device in reach, and the devices sort out what is meant for them.
pub trait Link: Send + Sync + 'static {
    fn profile(&self) -> LinkProfile;

    /// Largest packet that can be sent now, in bytes. At least 20. It may change, for example
    /// when a Bluetooth connection negotiates another MTU.
    fn packet_bytes(&self) -> usize;

    /// Send one packet. An error means that the packet was lost; the runtime carries on.
    fn send<'a>(&'a self, packet: &'a [u8]) -> BoxFuture<'a, io::Result<()>>;

    /// Wait for the next packet. Dropping the future must not lose a packet. After an error the
    /// runtime waits briefly and calls again, so a driver should reconnect by itself.
    fn recv(&self) -> BoxFuture<'_, io::Result<Packet>>;

    /// Put the link into a box, as [`Mesh::start`](crate::Mesh::start) expects.
    fn boxed(self) -> Box<dyn Link>
    where
        Self: Sized,
    {
        Box::new(self)
    }
}
