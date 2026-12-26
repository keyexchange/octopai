//! Small bounded structures: a token bucket and a window of counters already seen.

use std::time::{Duration, Instant};

/// A token bucket. Starts full.
#[derive(Debug, Clone)]
pub(crate) struct Bucket {
    level: f64,
    burst: f64,
    per_second: f64,
    updated: Option<Instant>,
}

impl Bucket {
    pub fn new(burst: u32, per_second: u32) -> Self {
        Self {
            level: f64::from(burst),
            burst: f64::from(burst),
            per_second: f64::from(per_second),
            updated: None,
        }
    }

    fn refill(&mut self, now: Instant) {
        let last = self.updated.unwrap_or(now);
        let elapsed = now.saturating_duration_since(last).as_secs_f64();
        self.level = (self.level + elapsed * self.per_second).min(self.burst);
        self.updated = Some(last.max(now));
    }

    /// Take `n` tokens if they are there.
    pub fn take(&mut self, n: u32, now: Instant) -> bool {
        self.refill(now);
        let enough = self.level >= f64::from(n);
        if enough {
            self.level -= f64::from(n);
        }
        enough
    }

    /// Whether the bucket has filled up again, so that forgetting it changes nothing.
    pub fn is_full(&mut self, now: Instant) -> bool {
        self.refill(now);
        self.level >= self.burst
    }
}

/// Remembers which of the last `BITS` counters were seen. Anything older counts as seen.
///
/// Nothing here can overflow, whatever counter is passed in: a forged frame may carry any value.
#[derive(Debug, Clone)]
pub(crate) struct Window<const WORDS: usize> {
    /// One more than the highest counter seen.
    next: u64,
    bits: [u64; WORDS],
}

impl<const WORDS: usize> Window<WORDS> {
    pub const BITS: u64 = WORDS as u64 * 64;

    pub fn new() -> Self {
        Self {
            next: 0,
            bits: [0; WORDS],
        }
    }

    fn slot(n: u64) -> (usize, u64) {
        let bit = n % Self::BITS;
        ((bit / 64) as usize, 1 << (bit % 64))
    }

    pub fn is_new(&self, n: u64) -> bool {
        if n >= self.next {
            return true;
        }
        let (word, mask) = Self::slot(n);
        self.next - n <= Self::BITS && self.bits[word] & mask == 0
    }

    /// Whether this counter is known to have been seen, as opposed to too old to tell.
    pub fn contains(&self, n: u64) -> bool {
        let (word, mask) = Self::slot(n);
        n < self.next && self.next - n <= Self::BITS && self.bits[word] & mask != 0
    }

    /// Record a counter. Call only once the message that carried it has been authenticated.
    pub fn mark(&mut self, n: u64) {
        if !self.is_new(n) {
            return;
        }
        if n >= self.next {
            if n - self.next >= Self::BITS {
                self.bits = [0; WORDS];
            } else {
                for skipped in self.next..n {
                    let (word, mask) = Self::slot(skipped);
                    self.bits[word] &= !mask;
                }
            }
            self.next = n.saturating_add(1);
        }
        let (word, mask) = Self::slot(n);
        self.bits[word] |= mask;
    }
}

/// How long until something that repeats is due, growing from `first` to `max`.
#[derive(Debug, Clone)]
pub(crate) struct Backoff {
    first: Duration,
    max: Duration,
    next: Duration,
    due: Option<Instant>,
}

impl Backoff {
    pub fn new(first: Duration, max: Duration) -> Self {
        Self {
            first,
            max,
            next: first,
            due: None,
        }
    }

    pub fn is_due(&self, now: Instant) -> bool {
        self.due.is_none_or(|due| now >= due)
    }

    pub fn attempted(&mut self, now: Instant) {
        self.due = Some(now + self.next);
        self.next = (self.next * 2).min(self.max);
    }

    pub fn reset(&mut self) {
        self.next = self.first;
        self.due = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_accepts_each_counter_once_and_tolerates_reordering() {
        let mut w = Window::<16>::new();
        for n in [0, 5, 3, 1, 4, 1023, 2] {
            assert!(w.is_new(n));
            w.mark(n);
            assert!(!w.is_new(n));
        }
        assert!(w.is_new(1024));
        w.mark(1024);
        assert!(!w.is_new(0), "older than the window");
        assert!(w.is_new(6));
        w.mark(5_000);
        assert!(!w.is_new(1024));
        assert!(w.is_new(4_999));
        assert!(w.is_new(5_000 - 1_023));
        assert!(!w.is_new(5_000 - 1_024));
    }

    #[test]
    fn window_matches_a_simple_model() {
        let mut w = Window::<1>::new();
        let mut seen = std::collections::HashSet::new();
        let mut highest = 0u64;
        let mut x = 1u64;
        for _ in 0..20_000 {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let n = (highest + (x >> 33) % 90).saturating_sub(70);
            let expected = !seen.contains(&n) && (seen.is_empty() || n + 64 > highest);
            assert_eq!(w.is_new(n), expected, "counter {n}, highest {highest}");
            if expected {
                w.mark(n);
                seen.insert(n);
                highest = highest.max(n);
            }
        }
    }

    #[test]
    fn window_survives_the_largest_counter() {
        let mut w = Window::<16>::new();
        assert!(w.is_new(u64::MAX));
        w.mark(u64::MAX);
        assert!(!w.is_new(0));
        w.mark(u64::MAX);
    }

    #[test]
    fn bucket_refills_and_ignores_time_going_backwards() {
        let t = Instant::now() + Duration::from_secs(100);
        let mut b = Bucket::new(2, 1);
        assert!(b.take(2, t));
        assert!(!b.take(1, t));
        assert!(!b.take(1, t - Duration::from_secs(50)));
        assert!(!b.take(1, t), "going back must not earn tokens");
        assert!(b.take(1, t + Duration::from_secs(1)));
        assert!(!b.is_full(t + Duration::from_secs(1)));
        assert!(b.is_full(t + Duration::from_secs(10)));
    }

    #[test]
    fn backoff_doubles_to_its_limit() {
        let s = Duration::from_secs;
        let t = Instant::now();
        let mut b = Backoff::new(s(1), s(4));
        assert!(b.is_due(t));
        for wait in [1, 2, 4, 4] {
            b.attempted(t);
            assert!(!b.is_due(t + s(wait) - Duration::from_millis(1)));
            assert!(b.is_due(t + s(wait)));
        }
        b.reset();
        assert!(b.is_due(t));
    }
}
