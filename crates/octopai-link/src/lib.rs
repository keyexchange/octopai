//! Encrypted messages between enrolled devices over several links at once.
//!
//! A *fleet key* signs a certificate for each device. Devices that hold each other's certificates
//! set up encrypted sessions by themselves and use every link they share: UDP over Wi-Fi or
//! Ethernet, serial radios such as LoRa modems, Bluetooth LE, or a driver of your own (see
//! [`Link`]). Losing a link moves traffic to another. A device out of reach is served through
//! enrolled devices in between, which cannot read what they pass on.
//!
//!
//! # What to know before relying on it
//!
//! * Session keys come from X25519 alone. There is no post-quantum key exchange; only the
//!   certificates carry hybrid signatures.
//! * There is no protection against jamming or traffic analysis. Relays and listeners see device
//!   IDs, message sizes and timing.
//! * Relaying is flooding with limits, not routing.
//! * A reliable message can arrive after one that was sent later, because it is repeated until
//!   it gets through. [`Received::order`] tells which was sent first, and [`Latest`] drops what
//!   is out of date.
//! * Each device decides from its own list who is enrolled. Two devices with different lists
//!   disagree: a device removed on one can still talk to the other. Bring every device up to
//!   date when a list changes, relays included.

#![forbid(unsafe_code)]
#![allow(dead_code)] // The drivers that use the rest follow.

mod cert;
mod engine;
mod frame;
mod limits;
mod link;
mod mesh;
mod node;
mod packet;

pub use cert::{
    check_name, Certificate, DeviceId, DeviceKey, DevicePublic, EnrolError, FleetKey, FleetPublic,
    KeyError, Role, UnixSeconds, MAX_NAME_BYTES,
};
pub use engine::{LinkStatus, Order, PeerStatus, Priority, Received, MAX_PAYLOAD_BYTES};
pub use frame::{HOP_LIMIT, MAX_FRAME_BYTES};
pub use link::{BoxFuture, Link, LinkProfile, Packet};
pub use mesh::{system_time, Inbox, Latest, Mesh, MeshConfig, Message, SendError, Stopped};
pub use node::{Node, RelayLimits};
pub use packet::MIN_PACKET_BYTES;
