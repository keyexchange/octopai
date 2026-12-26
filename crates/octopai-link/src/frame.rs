//! The frame header: 31 bytes at the front of everything the link layer sends.
//!
//! ```text
//! version 1 | kind 1 | hops 1 | source 8 | destination 8 | session 4 | counter 8
//! ```
//!
//! Numbers are big-endian. Every byte except `hops` is authenticated: for messages as associated
//! data, for the first handshake message as the Noise prologue, and for the second by comparison
//! with the first. `hops` changes on the way, so nothing may rely on it being honest.

use crate::cert::DeviceId;

pub(crate) const VERSION: u8 = 1;
pub(crate) const HEADER_BYTES: usize = 31;
pub(crate) const TAG_BYTES: usize = 16;
/// Largest frame, header and authentication tag included.
pub const MAX_FRAME_BYTES: usize = 4096;
/// How many times a frame may be forwarded.
pub const HOP_LIMIT: u8 = 4;
const HOPS_AT: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// First handshake message.
    Hello = 1,
    /// Second handshake message.
    Reply = 2,
    Message = 3,
    /// A message that relays should send before others.
    UrgentMessage = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    pub kind: Kind,
    pub hops: u8,
    pub source: DeviceId,
    pub destination: DeviceId,
    pub session: u32,
    pub counter: u64,
}

impl Header {
    pub fn encode(&self) -> [u8; HEADER_BYTES] {
        let mut out = [0u8; HEADER_BYTES];
        out[0] = VERSION;
        out[1] = self.kind as u8;
        out[HOPS_AT] = self.hops;
        out[3..11].copy_from_slice(&self.source.0);
        out[11..19].copy_from_slice(&self.destination.0);
        out[19..23].copy_from_slice(&self.session.to_be_bytes());
        out[23..].copy_from_slice(&self.counter.to_be_bytes());
        out
    }

    /// Split a frame into its header and body, or `None` if it cannot be one of ours.
    pub fn decode(frame: &[u8]) -> Option<(Self, &[u8])> {
        if !(HEADER_BYTES + TAG_BYTES..=MAX_FRAME_BYTES).contains(&frame.len()) {
            return None;
        }
        let (head, body) = frame.split_first_chunk::<HEADER_BYTES>()?;
        let kind = match head[1] {
            1 => Kind::Hello,
            2 => Kind::Reply,
            3 => Kind::Message,
            4 => Kind::UrgentMessage,
            _ => return None,
        };
        if head[0] != VERSION || head[HOPS_AT] > HOP_LIMIT {
            return None;
        }
        let id = |at: usize| {
            let mut id = [0u8; 8];
            id.copy_from_slice(&head[at..at + 8]);
            DeviceId(id)
        };
        let header = Self {
            kind,
            hops: head[HOPS_AT],
            source: id(3),
            destination: id(11),
            session: u32::from_be_bytes([head[19], head[20], head[21], head[22]]),
            counter: head[23..].iter().fold(0, |n, b| n << 8 | u64::from(*b)),
        };
        Some((header, body))
    }

    /// The header bytes that are authenticated: all of them, with `hops` set to zero.
    pub fn protected(&self) -> [u8; HEADER_BYTES] {
        Self { hops: 0, ..*self }.encode()
    }
}

/// The same frame with another hop count.
pub(crate) fn with_hops(frame: &[u8], hops: u8) -> Vec<u8> {
    let mut out = frame.to_vec();
    out[HOPS_AT] = hops;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_round_trips_and_bad_ones_are_refused() {
        let header = Header {
            kind: Kind::UrgentMessage,
            hops: 3,
            source: DeviceId([1; 8]),
            destination: DeviceId([2; 8]),
            session: 0xdead_beef,
            counter: u64::MAX,
        };
        let mut frame = header.encode().to_vec();
        frame.extend([9; TAG_BYTES]);
        assert_eq!(Header::decode(&frame), Some((header, &[9u8; 16][..])));
        assert_eq!(header.protected()[HOPS_AT], 0);
        assert_eq!(with_hops(&frame, 0)[..HEADER_BYTES], header.protected());

        assert_eq!(Header::decode(&frame[..frame.len() - 1]), None);
        for (at, value) in [(0, 2), (1, 0), (1, 5), (HOPS_AT, HOP_LIMIT + 1)] {
            let mut bad = frame.clone();
            bad[at] = value;
            assert_eq!(Header::decode(&bad), None);
        }
        frame.resize(MAX_FRAME_BYTES + 1, 0);
        assert_eq!(Header::decode(&frame), None);
    }
}
