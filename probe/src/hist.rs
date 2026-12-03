//! Latency histogram with 1 µs bins (cyclictest's `-h` resolution) plus
//! exact min/max/mean in nanoseconds.

#[derive(Clone, Debug)]
pub struct Hist {
    /// bins[i] counts wake-ups late by [i, i+1) µs.
    pub bins: Vec<u64>,
    /// Wake-ups later than the last bin.
    pub overflow: u64,
    pub n: u64,
    pub min_ns: u64,
    pub max_ns: u64,
    pub sum_ns: u128,
    /// Deadlines skipped because a wake-up came after the next one was due.
    pub overruns: u64,
}

impl Hist {
    pub fn new(max_us: usize) -> Self {
        Hist {
            bins: vec![0; max_us],
            overflow: 0,
            n: 0,
            min_ns: u64::MAX,
            max_ns: 0,
            sum_ns: 0,
            overruns: 0,
        }
    }

    #[inline]
    pub fn record(&mut self, ns: u64) {
        let us = (ns / 1000) as usize;
        match self.bins.get_mut(us) {
            Some(b) => *b += 1,
            None => self.overflow += 1,
        }
        self.n += 1;
        self.min_ns = self.min_ns.min(ns);
        self.max_ns = self.max_ns.max(ns);
        self.sum_ns += ns as u128;
    }

    pub fn merge(&mut self, o: &Hist) {
        for (a, b) in self.bins.iter_mut().zip(&o.bins) {
            *a += b;
        }
        self.overflow += o.overflow;
        self.n += o.n;
        self.min_ns = self.min_ns.min(o.min_ns);
        self.max_ns = self.max_ns.max(o.max_ns);
        self.sum_ns += o.sum_ns;
        self.overruns += o.overruns;
    }

    pub fn mean_ns(&self) -> f64 {
        if self.n == 0 { 0.0 } else { self.sum_ns as f64 / self.n as f64 }
    }

    /// Smallest whole-µs bin holding the q-quantile (truncated like
    /// cyclictest). Falls back to the exact maximum for quantiles that land
    /// in the overflow.
    pub fn quantile_us(&self, q: f64) -> f64 {
        if self.n == 0 {
            return 0.0;
        }
        let target = ((q * self.n as f64).ceil() as u64).max(1);
        let mut cum = 0;
        for (i, &c) in self.bins.iter().enumerate() {
            cum += c;
            if cum >= target {
                return i as f64;
            }
        }
        (self.max_ns / 1000) as f64
    }

    /// Non-empty bins as (µs, count).
    pub fn sparse(&self) -> Vec<(usize, u64)> {
        self.bins.iter().enumerate().filter(|(_, c)| **c > 0).map(|(i, c)| (i, *c)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantiles_and_overflow() {
        let mut h = Hist::new(100);
        for _ in 0..990 {
            h.record(5_400); // 5 µs bin
        }
        for _ in 0..9 {
            h.record(42_000);
        }
        h.record(250_000); // overflow
        assert_eq!(h.n, 1000);
        assert_eq!(h.quantile_us(0.5), 5.0);
        assert_eq!(h.quantile_us(0.99), 5.0);
        assert_eq!(h.quantile_us(0.999), 42.0);
        assert_eq!(h.quantile_us(0.9999), 250.0);
        assert_eq!(h.overflow, 1);
        assert_eq!(h.max_ns, 250_000);
        assert_eq!(h.sparse(), vec![(5, 990), (42, 9)]);
    }

    #[test]
    fn merge_adds_up() {
        let mut a = Hist::new(10);
        let mut b = Hist::new(10);
        a.record(1_000);
        b.record(3_000);
        b.record(30_000);
        a.merge(&b);
        assert_eq!(a.n, 3);
        assert_eq!(a.min_ns, 1_000);
        assert_eq!(a.max_ns, 30_000);
        assert_eq!(a.overflow, 1);
    }
}
