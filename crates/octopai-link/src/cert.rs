//! Device keys, the fleet key, and the certificates that enrol a device.

use octopai_crypto::{
    blake3_bytes, random_bytes, verify_hybrid_strict, HybridIdentity, HybridSignature,
};
use serde::{Deserialize, Serialize};
use snow::params::DHChoice;
use snow::resolvers::{CryptoResolver, DefaultResolver};
use std::fmt;
use std::str::FromStr;
use thiserror::Error;
use zeroize::Zeroizing;

/// Longest device name, in bytes.
pub const MAX_NAME_BYTES: usize = 64;

/// Seconds since 1 January 1970 UTC. Used only for certificate expiry; every timeout and age in
/// this crate uses a monotonic clock.
pub type UnixSeconds = u64;

/// The first 8 bytes of the BLAKE3 hash of a device's key-exchange public key.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId(pub [u8; 8]);

impl DeviceId {
    pub fn of(public: &DevicePublic) -> Self {
        let hash = blake3_bytes(&public.0);
        let mut id = [0u8; 8];
        id.copy_from_slice(&hash[..8]);
        Self(id)
    }
}

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

impl fmt::Debug for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DeviceId({self})")
    }
}

impl FromStr for DeviceId {
    type Err = KeyError;

    fn from_str(s: &str) -> Result<Self, KeyError> {
        parse_hex(s).map(Self)
    }
}

/// A device's X25519 public key.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct DevicePublic(pub [u8; 32]);

impl DevicePublic {
    pub fn id(&self) -> DeviceId {
        DeviceId::of(self)
    }
}

impl fmt::Display for DevicePublic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

impl fmt::Debug for DevicePublic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DevicePublic({self})")
    }
}

impl FromStr for DevicePublic {
    type Err = KeyError;

    fn from_str(s: &str) -> Result<Self, KeyError> {
        parse_hex(s).map(Self)
    }
}

impl Serialize for DevicePublic {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for DevicePublic {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

fn parse_hex<const N: usize>(s: &str) -> Result<[u8; N], KeyError> {
    let s = s.trim().as_bytes();
    if s.len() != N * 2 {
        return Err(KeyError::Length);
    }
    let digit = |b: u8| (b as char).to_digit(16).ok_or(KeyError::Hex);
    let mut out = [0u8; N];
    for (byte, pair) in out.iter_mut().zip(s.as_chunks::<2>().0) {
        *byte = (digit(pair[0])? * 16 + digit(pair[1])?) as u8;
    }
    Ok(out)
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum KeyError {
    #[error("wrong length for this kind of key")]
    Length,
    #[error("not a hexadecimal string")]
    Hex,
    #[error("the stored key is not usable: {0}")]
    Unusable(String),
}

/// A device's X25519 key pair. Keep it on the device; only [`DeviceKey::public`] leaves it.
#[derive(Clone)]
pub struct DeviceKey {
    secret: Zeroizing<[u8; 32]>,
    public: DevicePublic,
}

impl DeviceKey {
    pub fn generate() -> Self {
        let mut secret = Zeroizing::new([0u8; 32]);
        secret.copy_from_slice(&Zeroizing::new(random_bytes(32)));
        Self::from_secret(secret)
    }

    /// Load a key stored with [`DeviceKey::secret_bytes`].
    pub fn from_secret_bytes(secret: &[u8; 32]) -> Self {
        Self::from_secret(Zeroizing::new(*secret))
    }

    fn from_secret(secret: Zeroizing<[u8; 32]>) -> Self {
        let mut dh = DefaultResolver
            .resolve_dh(&DHChoice::Curve25519)
            .expect("snow is built with Curve25519");
        dh.set(secret.as_ref());
        let mut public = [0u8; 32];
        public.copy_from_slice(dh.pubkey());
        Self {
            secret,
            public: DevicePublic(public),
        }
    }

    pub fn secret_bytes(&self) -> Zeroizing<[u8; 32]> {
        self.secret.clone()
    }

    pub fn public(&self) -> DevicePublic {
        self.public
    }

    pub fn id(&self) -> DeviceId {
        self.public.id()
    }
}

impl fmt::Debug for DeviceKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceKey")
            .field("public", &self.public)
            .finish_non_exhaustive()
    }
}

/// What a device is. Carried in the certificate for the application to use; the link layer
/// treats every role alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// A fixed or portable station that people operate.
    Ground,
    /// A drone or other vehicle.
    Vehicle,
    /// A device worn by a person.
    Wearable,
    /// An OctopAI node.
    Node,
    /// A device whose main job is to forward traffic.
    Relay,
    /// A sensor or other small device.
    Sensor,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ground => "ground",
            Self::Vehicle => "vehicle",
            Self::Wearable => "wearable",
            Self::Node => "node",
            Self::Relay => "relay",
            Self::Sensor => "sensor",
        }
    }
}

/// The two public keys that verify a fleet's certificates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetPublic {
    pub ed25519_hex: String,
    pub ml_dsa_65_b64: String,
}

/// The key that enrols devices. It is needed only to issue certificates, so keep it offline.
pub struct FleetKey {
    identity: HybridIdentity,
}

impl FleetKey {
    /// # Panics
    /// If the operating system cannot supply random bytes.
    pub fn generate() -> Self {
        Self {
            identity: HybridIdentity::generate().expect("operating system random source failed"),
        }
    }

    pub fn public(&self) -> FleetPublic {
        FleetPublic {
            ed25519_hex: self.identity.ed25519.public_key_hex(),
            ml_dsa_65_b64: self.identity.pq_public_key_b64(),
        }
    }

    /// Sign a certificate for a device.
    ///
    /// The name is checked by [`check_name`] when the certificate is enrolled, so a certificate
    /// with an unusable name is refused by every device.
    ///
    /// # Panics
    /// If the operating system cannot supply random bytes.
    pub fn issue(
        &self,
        name: &str,
        role: Role,
        device: DevicePublic,
        expires: UnixSeconds,
    ) -> Certificate {
        let signature = self
            .identity
            .sign(&signed_bytes(name, role, &device, expires))
            .expect("operating system random source failed");
        Certificate {
            name: name.to_string(),
            role,
            device,
            expires,
            signature,
        }
    }

    /// Everything needed to load this key again. Store it encrypted, or offline.
    pub fn secret_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::new());
        out.extend_from_slice(self.identity.ed25519.seed_bytes().as_ref());
        out.extend_from_slice(&self.identity.pq_public_key_bytes());
        out.extend_from_slice(&self.identity.pq_secret_key_bytes());
        out
    }

    /// Load a key stored with [`FleetKey::secret_bytes`].
    pub fn from_secret_bytes(raw: &[u8]) -> Result<Self, KeyError> {
        const PQ_PUBLIC: usize = 1952;
        const PQ_SECRET: usize = 4032;
        if raw.len() != 32 + PQ_PUBLIC + PQ_SECRET {
            return Err(KeyError::Length);
        }
        let mut seed = Zeroizing::new([0u8; 32]);
        seed.copy_from_slice(&raw[..32]);
        HybridIdentity::from_parts(&seed, &raw[32..32 + PQ_PUBLIC], &raw[32 + PQ_PUBLIC..])
            .map(|identity| Self { identity })
            .map_err(|e| KeyError::Unusable(e.to_string()))
    }
}

impl fmt::Debug for FleetKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FleetKey")
            .field("ed25519", &self.identity.ed25519.public_key_hex())
            .finish_non_exhaustive()
    }
}

/// Proof that the fleet key enrolled a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Certificate {
    pub name: String,
    pub role: Role,
    pub device: DevicePublic,
    pub expires: UnixSeconds,
    pub signature: HybridSignature,
}

impl Certificate {
    pub fn id(&self) -> DeviceId {
        self.device.id()
    }

    pub fn is_expired(&self, now: UnixSeconds) -> bool {
        now >= self.expires
    }

    /// Check the name, both signatures and the expiry.
    pub fn verify(&self, fleet: &FleetPublic, now: UnixSeconds) -> Result<(), EnrolError> {
        check_name(&self.name)?;
        verify_hybrid_strict(
            &fleet.ed25519_hex,
            &fleet.ml_dsa_65_b64,
            &signed_bytes(&self.name, self.role, &self.device, self.expires),
            &self.signature,
        )
        .map_err(|_| EnrolError::Signature)?;
        if self.is_expired(now) {
            return Err(EnrolError::Expired);
        }
        Ok(())
    }
}

/// A name is 1 to 64 bytes of ASCII letters, digits, `-`, `_` and `.`.
pub fn check_name(name: &str) -> Result<(), EnrolError> {
    let ok = !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if ok {
        Ok(())
    } else {
        Err(EnrolError::Name)
    }
}

/// The bytes a fleet key signs. The name is length-prefixed so that no two certificates share
/// an encoding.
fn signed_bytes(name: &str, role: Role, device: &DevicePublic, expires: UnixSeconds) -> Vec<u8> {
    let mut out = b"octopai-link certificate v1\0".to_vec();
    for part in [name.as_bytes(), role.as_str().as_bytes()] {
        out.extend_from_slice(&(part.len() as u64).to_be_bytes());
        out.extend_from_slice(part);
    }
    out.extend_from_slice(&device.0);
    out.extend_from_slice(&expires.to_be_bytes());
    out
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum EnrolError {
    #[error("the device name must be 1 to 64 ASCII letters, digits, '-', '_' or '.'")]
    Name,
    #[error("the certificate was not signed by this fleet key")]
    Signature,
    #[error("the certificate has expired")]
    Expired,
    #[error("the device was removed; reinstate it before enrolling it again")]
    Removed,
    #[error("a certificate with a later expiry is already enrolled for this device")]
    Older,
    #[error("another enrolled device already uses this name")]
    NameTaken,
    #[error("another enrolled device has the same ID")]
    IdTaken,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_certificate_verifies_only_as_issued() {
        let fleet = FleetKey::generate();
        let public = fleet.public();
        let device = DeviceKey::generate();
        let cert = fleet.issue("raider-1", Role::Vehicle, device.public(), 1_000);
        assert_eq!(cert.verify(&public, 999), Ok(()));
        assert_eq!(cert.verify(&public, 1_000), Err(EnrolError::Expired));

        let other_fleet = FleetKey::generate().public();
        assert_eq!(cert.verify(&other_fleet, 1), Err(EnrolError::Signature));
        // Both halves of the signature must verify.
        let half = FleetPublic {
            ed25519_hex: public.ed25519_hex.clone(),
            ..other_fleet
        };
        assert_eq!(cert.verify(&half, 1), Err(EnrolError::Signature));

        let changes: [fn(&mut Certificate); 4] = [
            |c| c.name = "raider-2".into(),
            |c| c.role = Role::Ground,
            |c| c.device = DeviceKey::generate().public(),
            |c| c.expires = 2_000,
        ];
        for change in changes {
            let mut forged = cert.clone();
            change(&mut forged);
            assert_eq!(forged.verify(&public, 1), Err(EnrolError::Signature));
        }
    }

    #[test]
    fn names_are_checked() {
        let fleet = FleetKey::generate();
        let device = DeviceKey::generate().public();
        for bad in ["", "two words", "naïve", "a/b", &"x".repeat(65)] {
            let cert = fleet.issue(bad, Role::Sensor, device, 10);
            assert_eq!(cert.verify(&fleet.public(), 1), Err(EnrolError::Name));
        }
        assert!(check_name(&"x".repeat(64)).is_ok());
    }

    #[test]
    fn keys_and_certificates_survive_storage() {
        let fleet = FleetKey::generate();
        let loaded = FleetKey::from_secret_bytes(&fleet.secret_bytes()).unwrap();
        assert_eq!(loaded.public(), fleet.public());
        assert!(matches!(
            FleetKey::from_secret_bytes(&[0; 10]),
            Err(KeyError::Length)
        ));
        let mut damaged = fleet.secret_bytes();
        damaged[40] ^= 1;
        assert!(matches!(
            FleetKey::from_secret_bytes(&damaged),
            Err(KeyError::Unusable(_))
        ));

        let device = DeviceKey::generate();
        let again = DeviceKey::from_secret_bytes(&device.secret_bytes());
        assert_eq!(again.public(), device.public());
        assert_eq!(device.id().to_string().parse(), Ok(device.id()));
        assert_eq!("zz".parse::<DeviceId>(), Err(KeyError::Length));
        assert_eq!("zz".repeat(8).parse::<DeviceId>(), Err(KeyError::Hex));

        let cert = loaded.issue("a", Role::Node, device.public(), 5);
        let json = serde_json::to_string(&cert).unwrap();
        let back: Certificate = serde_json::from_str(&json).unwrap();
        assert_eq!(back, cert);
        assert_eq!(back.verify(&fleet.public(), 1), Ok(()));
    }

    #[test]
    fn secrets_are_not_printed() {
        let device = DeviceKey::generate();
        let secret: String = device
            .secret_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert!(!format!("{device:?}").contains(&secret));
        let fleet = format!("{:?}", FleetKey::generate());
        assert!(fleet.starts_with("FleetKey { ed25519: ") && fleet.ends_with(".. }"));
    }

    #[test]
    fn the_public_key_matches_rfc_7748() {
        let secret = parse_hex::<32>(concat!(
            "77076d0a7318a57d3c16c17251b26645",
            "df4c2f87ebc0992ab177fba51db92c2a"
        ))
        .unwrap();
        assert_eq!(
            DeviceKey::from_secret_bytes(&secret).public().to_string(),
            "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a"
        );
    }
}
