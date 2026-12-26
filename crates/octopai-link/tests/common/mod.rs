//! A radio channel in memory: everyone attached hears everyone else, unless told otherwise.

#![allow(dead_code)] // Each test file uses a part of this.

use octopai_link::{
    BoxFuture, DeviceKey, FleetKey, Link, LinkProfile, Node, Packet, Role, UnixSeconds,
};
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, Mutex as AsyncMutex};

pub const FAR: UnixSeconds = 4_000_000_000;

type Rule = Box<dyn Fn(usize, usize, &[u8]) -> bool + Send + Sync>;

#[derive(Default)]
struct Air {
    antennas: Vec<mpsc::UnboundedSender<Packet>>,
    rule: Option<Rule>,
    recorded: Vec<Vec<u8>>,
}

/// The channel. Clones share it.
#[derive(Clone, Default)]
pub struct Radio {
    air: Arc<Mutex<Air>>,
    pub sent: Arc<AtomicU64>,
}

impl Radio {
    pub fn new() -> Self {
        Self::default()
    }

    /// Decide who hears a packet, by the order in which links were attached.
    pub fn set_rule(&self, rule: impl Fn(usize, usize, &[u8]) -> bool + Send + Sync + 'static) {
        self.air.lock().unwrap().rule = Some(Box::new(rule));
    }

    pub fn silence(&self) {
        self.set_rule(|_, _, _| false);
    }

    pub fn restore(&self) {
        self.air.lock().unwrap().rule = None;
    }

    /// Everything that was sent, as an eavesdropper would have it.
    pub fn recorded(&self) -> Vec<Vec<u8>> {
        self.air.lock().unwrap().recorded.clone()
    }

    /// Put a packet on the air from outside.
    pub fn inject(&self, packet: &[u8]) {
        for antenna in &self.air.lock().unwrap().antennas {
            let _ = antenna.send(Packet {
                address: b"outside".to_vec(),
                data: packet.to_vec(),
            });
        }
    }

    pub fn attach(&self, profile: LinkProfile, packet_bytes: usize) -> Box<dyn Link> {
        let (antenna, heard) = mpsc::unbounded_channel();
        let mut air = self.air.lock().unwrap();
        air.antennas.push(antenna);
        Box::new(RadioLink {
            radio: self.clone(),
            me: air.antennas.len() - 1,
            profile,
            packet_bytes,
            heard: AsyncMutex::new(heard),
        })
    }
}

struct RadioLink {
    radio: Radio,
    me: usize,
    profile: LinkProfile,
    packet_bytes: usize,
    heard: AsyncMutex<mpsc::UnboundedReceiver<Packet>>,
}

impl Link for RadioLink {
    fn profile(&self) -> LinkProfile {
        self.profile.clone()
    }

    fn packet_bytes(&self) -> usize {
        self.packet_bytes
    }

    fn send<'a>(&'a self, packet: &'a [u8]) -> BoxFuture<'a, io::Result<()>> {
        Box::pin(async move {
            assert!(packet.len() <= self.packet_bytes, "packet too large");
            self.radio.sent.fetch_add(1, Ordering::Relaxed);
            let mut air = self.radio.air.lock().unwrap();
            air.recorded.push(packet.to_vec());
            for (to, antenna) in air.antennas.iter().enumerate() {
                let hears = air.rule.as_ref().is_none_or(|r| r(self.me, to, packet));
                if to != self.me && hears {
                    let _ = antenna.send(Packet {
                        address: vec![self.me as u8],
                        data: packet.to_vec(),
                    });
                }
            }
            Ok(())
        })
    }

    fn recv(&self) -> BoxFuture<'_, io::Result<Packet>> {
        Box::pin(async move {
            let packet = self.heard.lock().await.recv().await;
            packet.ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
        })
    }
}

pub struct Fleet {
    pub key: FleetKey,
    pub devices: Vec<(String, DeviceKey)>,
}

impl Fleet {
    pub fn new(names: &[&str]) -> Self {
        Self {
            key: FleetKey::generate(),
            devices: names
                .iter()
                .map(|n| (n.to_string(), DeviceKey::generate()))
                .collect(),
        }
    }

    pub fn certificate(&self, i: usize, expires: UnixSeconds) -> octopai_link::Certificate {
        let (name, key) = &self.devices[i];
        self.key.issue(name, Role::Vehicle, key.public(), expires)
    }

    /// Device `i` with every device enrolled.
    pub fn node(&self, i: usize) -> Node {
        let mut node = Node::new(self.devices[i].1.clone());
        for j in 0..self.devices.len() {
            node.enroll(self.certificate(j, FAR), &self.key.public(), 1)
                .unwrap();
        }
        node
    }
}
