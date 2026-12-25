//! Encrypted messages between enrolled devices over several links at once.

#![forbid(unsafe_code)]
#![allow(dead_code)] // The runtime that uses the rest follows.

mod cert;
mod frame;
mod limits;
mod node;

pub use cert::{
    check_name, Certificate, DeviceId, DeviceKey, DevicePublic, EnrolError, FleetKey, FleetPublic,
    KeyError, Role, UnixSeconds, MAX_NAME_BYTES,
};
pub use frame::{HOP_LIMIT, MAX_FRAME_BYTES};
pub use node::{Node, RelayLimits};
