//! Splitting frames into packets, putting them back together, and carrying packets over a byte
//! stream.
//!
//! # Packets
//!
//! ```text
//! sender 2 | frame 2 | index 1 | count 1 | part of the frame
//! ```
//!
//! `sender` is a random tag drawn when a link starts. It keeps devices apart on media that do
//! not say who sent a packet, such as a shared LoRa channel. Nothing here is authenticated: a
//! damaged or forged packet can spoil a frame, and the frame's own tag then fails.
//!
//! # Byte streams
//!
//! ```text
//! 0x00 | COBS( length 2 | packet | CRC-32 4 ) | 0x00
//! ```
//!
//! COBS removes every zero byte from the packet, so a zero always means "a packet starts here".
//! After any amount of noise the reader is back in step at the next zero.

use std::collections::HashMap;
use std::time::{Duration, Instant};

pub(crate) const PACKET_HEADER_BYTES: usize = 6;
/// Smallest packet a link may offer. Bluetooth LE without a larger MTU has exactly this.
pub const MIN_PACKET_BYTES: usize = 20;
/// Largest packet a byte stream may carry.
pub(crate) const MAX_STREAM_PACKET_BYTES: usize = 4096 + PACKET_HEADER_BYTES;
const MAX_FRAGMENTS: usize = 255;

/// Incomplete frames kept per sender and in total, and the bytes they may hold.
const MAX_PARTIAL_PER_SENDER: usize = 8;
const MAX_PARTIAL: usize = 64;
const MAX_PARTIAL_BYTES: usize = 128 * 1024;
/// How long an incomplete frame waits for its next packet, at least.
pub(crate) const PARTIAL_TTL: Duration = Duration::from_secs(30);

/// The most bytes a frame may have to fit through packets of this size.
pub(crate) fn max_frame(packet_bytes: usize) -> usize {
    packet_bytes.saturating_sub(PACKET_HEADER_BYTES) * MAX_FRAGMENTS
}

/// Cuts one frame into packets, one at a time.
pub(crate) struct Fragments {
    head: [u8; 4],
    frame: Vec<u8>,
    part: usize,
    next: usize,
    count: usize,
}

impl Fragments {
    /// `None` when the frame does not fit into 255 packets of this size.
    pub fn new(sender: [u8; 2], number: u16, frame: Vec<u8>, packet_bytes: usize) -> Option<Self> {
        if frame.is_empty() || frame.len() > max_frame(packet_bytes) {
            return None;
        }
        let part = packet_bytes - PACKET_HEADER_BYTES;
        let n = number.to_be_bytes();
        Some(Self {
            head: [sender[0], sender[1], n[0], n[1]],
            count: frame.len().div_ceil(part),
            part,
            frame,
            next: 0,
        })
    }
}

impl Iterator for Fragments {
    type Item = Vec<u8>;

    fn next(&mut self) -> Option<Vec<u8>> {
        let part = self.frame.chunks(self.part).nth(self.next)?;
        let mut packet = Vec::with_capacity(PACKET_HEADER_BYTES + part.len());
        packet.extend_from_slice(&self.head);
        packet.extend_from_slice(&[self.next as u8, self.count as u8]);
        packet.extend_from_slice(part);
        self.next += 1;
        Some(packet)
    }
}

struct Partial {
    parts: Vec<Option<Vec<u8>>>,
    bytes: usize,
    missing: usize,
    /// Order of arrival, for choosing which to drop.
    age: u64,
    last: Instant,
}

/// Puts frames back together. Holds a bounded number of incomplete frames.
pub(crate) struct Reassembly {
    /// Keyed by the link's address for the sender, then the packet's sender tag and frame number.
    partial: HashMap<(Vec<u8>, [u8; 4]), Partial>,
    bytes: usize,
    arrivals: u64,
    max_frame: usize,
    patience: Duration,
}

impl Reassembly {
    pub fn new(max_frame: usize, patience: Duration) -> Self {
        Self {
            partial: HashMap::new(),
            bytes: 0,
            arrivals: 0,
            max_frame,
            patience,
        }
    }

    /// Add a packet that arrived from `address`. Returns a frame when it is complete.
    pub fn add(&mut self, address: &[u8], packet: &[u8], now: Instant) -> Option<Vec<u8>> {
        let (head, part) = packet.split_first_chunk::<PACKET_HEADER_BYTES>()?;
        let [a, b, c, d, index, count] = *head;
        if part.is_empty() || part.len() > self.max_frame || index >= count {
            return None;
        }
        if count == 1 {
            return Some(part.to_vec());
        }
        self.expire(now);
        let key = (address.to_vec(), [a, b, c, d]);
        let (index, count) = (usize::from(index), usize::from(count));
        // A different count means that the number is in use for another frame by now.
        if self
            .partial
            .get(&key)
            .is_some_and(|p| p.parts.len() != count)
        {
            self.drop_partial(&key);
        }
        if !self.partial.contains_key(&key) {
            self.make_room(&key);
            self.arrivals += 1;
            let new = Partial {
                parts: vec![None; count],
                bytes: 0,
                missing: count,
                age: self.arrivals,
                last: now,
            };
            self.partial.insert(key.clone(), new);
        }
        let entry = self.partial.get_mut(&key)?;
        entry.last = now;
        if entry.parts[index].is_some() {
            return None;
        }
        if entry.bytes + part.len() > self.max_frame {
            self.drop_partial(&key);
            return None;
        }
        entry.parts[index] = Some(part.to_vec());
        entry.bytes += part.len();
        entry.missing -= 1;
        let done = entry.missing == 0;
        self.bytes += part.len();
        if done {
            let whole = self.partial.remove(&key)?;
            self.bytes -= whole.bytes;
            return Some(whole.parts.into_iter().flatten().flatten().collect());
        }
        while self.bytes > MAX_PARTIAL_BYTES {
            self.drop_oldest(|k| *k != key);
        }
        None
    }

    fn expire(&mut self, now: Instant) {
        let (bytes, patience) = (&mut self.bytes, self.patience);
        self.partial.retain(|_, p| {
            let keep = now.saturating_duration_since(p.last) < patience;
            if !keep {
                *bytes -= p.bytes;
            }
            keep
        });
    }

    fn make_room(&mut self, key: &(Vec<u8>, [u8; 4])) {
        let same = |k: &(Vec<u8>, [u8; 4])| k.0 == key.0 && k.1[..2] == key.1[..2];
        if self.partial.keys().filter(|k| same(k)).count() >= MAX_PARTIAL_PER_SENDER {
            self.drop_oldest(same);
        } else if self.partial.len() >= MAX_PARTIAL {
            self.drop_oldest(|_| true);
        }
    }

    fn drop_oldest(&mut self, which: impl Fn(&(Vec<u8>, [u8; 4])) -> bool) {
        let oldest = self
            .partial
            .iter()
            .filter(|(k, _)| which(k))
            .min_by_key(|(_, p)| p.age)
            .map(|(k, _)| k.clone());
        if let Some(key) = oldest {
            self.drop_partial(&key);
        }
    }

    fn drop_partial(&mut self, key: &(Vec<u8>, [u8; 4])) {
        if let Some(p) = self.partial.remove(key) {
            self.bytes -= p.bytes;
        }
    }
}

/// CRC-32 as used by Ethernet and zlib.
fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(u32::MAX, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg())
        })
    })
}

/// Wrap a packet for a byte stream.
pub(crate) fn to_stream(packet: &[u8]) -> Vec<u8> {
    let mut plain = (packet.len() as u16).to_be_bytes().to_vec();
    plain.extend_from_slice(packet);
    plain.extend_from_slice(&crc32(&plain).to_be_bytes());

    let mut out = Vec::with_capacity(plain.len() + plain.len() / 254 + 3);
    // The leading zero ends whatever noise came before.
    out.push(0);
    // Each run of up to 254 bytes without a zero is written after its length plus one. A run
    // that is full does not stand for a zero; any other run does, except the last.
    let mut run_at = out.len();
    out.push(1);
    for byte in plain {
        if byte != 0 {
            out.push(byte);
            out[run_at] += 1;
        }
        if byte == 0 || out[run_at] == 0xff {
            run_at = out.len();
            out.push(1);
        }
    }
    out.push(0);
    out
}

/// Finds packets in a byte stream.
pub(crate) struct StreamReader {
    buffer: Vec<u8>,
    limit: usize,
    /// Skip to the next zero, because what came since the last one is too long.
    skipping: bool,
}

impl StreamReader {
    pub fn new() -> Self {
        let plain = MAX_STREAM_PACKET_BYTES + 6;
        Self {
            buffer: Vec::new(),
            limit: plain + plain / 254 + 1,
            skipping: false,
        }
    }

    /// Take in bytes and call `found` for every whole, undamaged packet.
    pub fn feed(&mut self, bytes: &[u8], mut found: impl FnMut(Vec<u8>)) {
        for &byte in bytes {
            if byte == 0 {
                if !self.skipping {
                    if let Some(packet) = from_cobs(&self.buffer) {
                        found(packet);
                    }
                }
                self.skipping = false;
                self.buffer.clear();
            } else if self.buffer.len() >= self.limit {
                self.skipping = true;
                self.buffer.clear();
            } else if !self.skipping {
                self.buffer.push(byte);
            }
        }
    }
}

/// Undo [`to_stream`] for the bytes between two zeros.
fn from_cobs(mut coded: &[u8]) -> Option<Vec<u8>> {
    let mut plain = Vec::with_capacity(coded.len());
    while let Some((&code, rest)) = coded.split_first() {
        let run = usize::from(code) - 1;
        plain.extend_from_slice(rest.get(..run)?);
        coded = &rest[run..];
        if code != 0xff && !coded.is_empty() {
            plain.push(0);
        }
    }
    let (length, rest) = plain.split_first_chunk::<2>()?;
    let (packet, crc) = rest.split_last_chunk::<4>()?;
    let checked = &plain[..plain.len() - 4];
    let good = usize::from(u16::from_be_bytes(*length)) == packet.len()
        && u32::from_be_bytes(*crc) == crc32(checked);
    good.then(|| packet.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use octopai_crypto::random_bytes;

    const FRAME: usize = 4096;

    fn cut(sender: u8, number: u16, frame: &[u8], size: usize) -> Vec<Vec<u8>> {
        Fragments::new([sender, 0], number, frame.to_vec(), size)
            .unwrap()
            .collect()
    }

    #[test]
    fn frames_survive_any_packet_size_and_order() {
        let t = Instant::now();
        for size in [MIN_PACKET_BYTES, 21, 64, 200, 1200, 5000] {
            for len in [1, 13, 14, 15, 100, 3_570] {
                let frame = random_bytes(len);
                let mut packets = cut(1, 9, &frame, size);
                assert!(packets.iter().all(|p| p.len() <= size));
                packets.reverse();
                let mut r = Reassembly::new(FRAME, PARTIAL_TTL);
                let last = packets.pop().unwrap();
                for p in &packets {
                    assert_eq!(r.add(b"x", p, t), None);
                    assert_eq!(r.add(b"x", p, t), None, "a repeat changes nothing");
                }
                assert_eq!(r.add(b"x", &last, t), Some(frame));
                assert_eq!((r.bytes, r.partial.len()), (0, 0));
            }
        }
        assert_eq!(max_frame(MIN_PACKET_BYTES), 3_570);
        assert!(Fragments::new([0; 2], 0, vec![0; 3_571], MIN_PACKET_BYTES).is_none());
        assert!(Fragments::new([0; 2], 0, vec![0; 10], PACKET_HEADER_BYTES).is_none());
        assert!(Fragments::new([0; 2], 0, vec![], 100).is_none());
    }

    #[test]
    fn senders_are_kept_apart() {
        let t = Instant::now();
        let frames: Vec<_> = (0..3).map(|_| random_bytes(100)).collect();
        // Same frame number: two tags on one address, and one tag on another address.
        let senders = [(1, "x"), (2, "x"), (1, "y")];
        let mut r = Reassembly::new(FRAME, PARTIAL_TTL);
        let mut done = Vec::new();
        for i in 0..8 {
            for (frame, (tag, address)) in frames.iter().zip(senders) {
                let packets = cut(tag, 5, frame, 20);
                done.extend(r.add(address.as_bytes(), &packets[i], t));
            }
        }
        assert_eq!(done, frames);
    }

    #[test]
    fn memory_for_incomplete_frames_is_bounded() {
        let t = Instant::now();
        let mut r = Reassembly::new(FRAME, PARTIAL_TTL);
        let big = random_bytes(FRAME);
        // One sender cannot push out another's frame.
        let other = cut(9, 1, &big[..100], 60);
        assert_eq!(r.add(b"x", &other[0], t), None);
        for n in 0..1_000 {
            r.add(b"x", &cut(1, n, &big, 2_100)[0], t);
        }
        assert_eq!(r.partial.len(), MAX_PARTIAL_PER_SENDER + 1);
        assert_eq!(r.add(b"x", &other[1], t).unwrap(), big[..100]);
        // Many made-up senders are held to the totals.
        for n in 0..10_000u32 {
            r.add(&n.to_be_bytes(), &cut(1, 1, &big, 4_050)[0], t);
            assert!(r.partial.len() <= MAX_PARTIAL && r.bytes <= MAX_PARTIAL_BYTES);
        }
        assert_eq!(r.bytes, r.partial.values().map(|p| p.bytes).sum::<usize>());
        // Time clears them.
        r.add(b"x", &other[0], t + PARTIAL_TTL);
        assert_eq!(r.partial.len(), 1);
    }

    #[test]
    fn nonsense_packets_are_refused() {
        let t = Instant::now();
        let mut r = Reassembly::new(100, PARTIAL_TTL);
        for bad in [
            &[][..],
            &[0, 0, 0, 0, 0],
            &[0, 0, 0, 0, 0, 1],    // no content
            &[0, 0, 0, 0, 0, 0, 7], // no packets
            &[0, 0, 0, 0, 2, 2, 7], // index past the end
        ] {
            assert_eq!(r.add(b"", bad, t), None);
        }
        assert!(r.partial.is_empty());
        // Together larger than a frame may be.
        for index in 0..3 {
            let mut packet = vec![0, 0, 0, 1, index, 3];
            packet.extend([1; 40]);
            assert_eq!(r.add(b"", &packet, t), None);
        }
        assert_eq!((r.partial.len(), r.bytes), (0, 0));
        // The number is used again for a frame with another count.
        assert_eq!(r.add(b"", &[0, 0, 0, 2, 0, 3, 1], t), None);
        assert_eq!(r.add(b"", &[0, 0, 0, 2, 0, 2, 5], t), None);
        assert_eq!(r.add(b"", &[0, 0, 0, 2, 1, 2, 6], t), Some(vec![5, 6]));
    }

    fn read_all(reader: &mut StreamReader, bytes: &[u8]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        reader.feed(bytes, |p| out.push(p));
        out
    }

    #[test]
    fn packets_survive_a_byte_stream() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        let mut packets: Vec<_> = [1, 2, 246, 247, 248, 249, 250, 500, 508, 509, 4_102]
            .iter()
            .flat_map(|&n| [vec![0; n], vec![7; n], random_bytes(n)])
            .collect();
        packets.push(vec![]);
        let stream: Vec<u8> = packets.iter().flat_map(|p| to_stream(p)).collect();
        for p in &packets {
            let coded = to_stream(p);
            assert!(coded[1..coded.len() - 1].iter().all(|b| *b != 0));
        }
        assert_eq!(read_all(&mut StreamReader::new(), &stream), packets);
        // However it is cut up on the way.
        let mut reader = StreamReader::new();
        let pieces: Vec<_> = stream
            .chunks(7)
            .flat_map(|c| read_all(&mut reader, c))
            .collect();
        assert_eq!(pieces, packets);
    }

    #[test]
    fn the_stream_recovers_after_noise() {
        let mut reader = StreamReader::new();
        for round in 0..300usize {
            // Any noise, with and without zeros, some of it longer than the buffer.
            let mut noise = random_bytes(if round % 50 == 0 { 20_000 } else { round });
            if round % 2 == 0 {
                noise.iter_mut().for_each(|b| *b |= 1);
            }
            assert!(read_all(&mut reader, &noise).is_empty());
            assert!(reader.buffer.len() <= reader.limit);
            let packet = random_bytes(50);
            assert_eq!(read_all(&mut reader, &to_stream(&packet)), [packet]);
        }
    }

    #[test]
    fn damage_to_a_stream_packet_is_noticed() {
        let packet = random_bytes(60);
        let coded = to_stream(&packet);
        for i in 0..coded.len() {
            for bit in 0..8 {
                let mut bad = coded.clone();
                bad[i] ^= 1 << bit;
                let got = read_all(&mut StreamReader::new(), &bad);
                // Only the leading zero may go without loss of the packet, and never silently
                // changed content.
                assert!(
                    got.is_empty() || got == [packet.clone()],
                    "byte {i} bit {bit}"
                );
            }
            let mut short = coded.clone();
            short.remove(i);
            let got = read_all(&mut StreamReader::new(), &short);
            assert!(
                got.is_empty() || got == [packet.clone()],
                "without byte {i}"
            );
        }
    }
}
