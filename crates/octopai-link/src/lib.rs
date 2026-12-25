//! Encrypted messages between enrolled devices over several links at once.

#![forbid(unsafe_code)]

mod cert;

pub use cert::{
    check_name, Certificate, DeviceId, DeviceKey, DevicePublic, EnrolError, FleetKey, FleetPublic,
    KeyError, Role, UnixSeconds, MAX_NAME_BYTES,
};
