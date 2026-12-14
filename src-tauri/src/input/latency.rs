use std::sync::atomic::{AtomicU64, Ordering};

/// Zero-allocation latency histogram and fast-path drop counter for input hook callbacks.
pub struct LatencyTracker {
    events_accepted: AtomicU64,
    idle_moves_dropped: AtomicU64,
    ring_overflows: AtomicU64,
    hook_reinstalls: AtomicU64,
    power_resumes: AtomicU64,
    last_ns: AtomicU64,
    max_ns: AtomicU64,
    total_ns: AtomicU64,
    /// Buckets: <1us, <10us, <100us, <500us, <1000us, >=1000us
    buckets: [AtomicU64; 6],
}

#[derive(Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LatencySnapshot {
    pub events_accepted: u64,
    pub idle_moves_dropped: u64,
    pub ring_overflows: u64,
    pub hook_reinstalls: u64,
    pub power_resumes: u64,
    pub last_ns: u64,
    pub avg_ns: u64,
    pub max_ns: u64,
    pub p99_upper_us: u64,
    pub over_1ms_count: u64,
}

impl LatencyTracker {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            events_accepted: AtomicU64::new(0),
            idle_moves_dropped: AtomicU64::new(0),
            ring_overflows: AtomicU64::new(0),
            hook_reinstalls: AtomicU64::new(0),
            power_resumes: AtomicU64::new(0),
            last_ns: AtomicU64::new(0),
            max_ns: AtomicU64::new(0),
            total_ns: AtomicU64::new(0),
            buckets: [const { AtomicU64::new(0) }; 6],
        }
    }

    pub fn reset(&self) {
        self.events_accepted.store(0, Ordering::Relaxed);
        self.idle_moves_dropped.store(0, Ordering::Relaxed);
        self.ring_overflows.store(0, Ordering::Relaxed);
        self.hook_reinstalls.store(0, Ordering::Relaxed);
        self.power_resumes.store(0, Ordering::Relaxed);
        self.last_ns.store(0, Ordering::Relaxed);
        self.max_ns.store(0, Ordering::Relaxed);
        self.total_ns.store(0, Ordering::Relaxed);
        for bucket in &self.buckets {
            bucket.store(0, Ordering::Relaxed);
        }
    }

    #[inline]
    pub fn record_idle_move_drop(&self) {
        self.idle_moves_dropped.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_ring_overflow(&self) {
        self.ring_overflows.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_hook_reinstall(&self) {
        self.hook_reinstalls.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_power_resume(&self) {
        self.power_resumes.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_callback_ns(&self, ns: u64) {
        self.events_accepted.fetch_add(1, Ordering::Relaxed);
        self.last_ns.store(ns, Ordering::Relaxed);
        self.total_ns.fetch_add(ns, Ordering::Relaxed);
        let _ = self.max_ns.fetch_max(ns, Ordering::Relaxed);

        let idx = match ns {
            0..=999 => 0,
            1_000..=9_999 => 1,
            10_000..=99_999 => 2,
            100_000..=499_999 => 3,
            500_000..=999_999 => 4,
            _ => 5,
        };
        self.buckets[idx].fetch_add(1, Ordering::Relaxed);
    }

    #[must_use]
    pub fn snapshot(&self) -> LatencySnapshot {
        let count = self.events_accepted.load(Ordering::Relaxed);
        let total = self.total_ns.load(Ordering::Relaxed);
        let max_ns = self.max_ns.load(Ordering::Relaxed);
        let avg_ns = total.checked_div(count).unwrap_or(0);

        let counts: [u64; 6] = [
            self.buckets[0].load(Ordering::Relaxed),
            self.buckets[1].load(Ordering::Relaxed),
            self.buckets[2].load(Ordering::Relaxed),
            self.buckets[3].load(Ordering::Relaxed),
            self.buckets[4].load(Ordering::Relaxed),
            self.buckets[5].load(Ordering::Relaxed),
        ];

        let p99_upper_us = estimate_p99_upper_us(count, max_ns, &counts);

        LatencySnapshot {
            events_accepted: count,
            idle_moves_dropped: self.idle_moves_dropped.load(Ordering::Relaxed),
            ring_overflows: self.ring_overflows.load(Ordering::Relaxed),
            hook_reinstalls: self.hook_reinstalls.load(Ordering::Relaxed),
            power_resumes: self.power_resumes.load(Ordering::Relaxed),
            last_ns: self.last_ns.load(Ordering::Relaxed),
            avg_ns,
            max_ns,
            p99_upper_us,
            over_1ms_count: counts[5],
        }
    }
}

impl Default for LatencyTracker {
    fn default() -> Self {
        Self::new()
    }
}

const fn estimate_p99_upper_us(total: u64, max_ns: u64, counts: &[u64; 6]) -> u64 {
    if total == 0 {
        return 0;
    }
    let threshold = (total * 99).div_ceil(100);
    let bounds: [u64; 5] = [1, 10, 100, 500, 1_000];
    let mut cumulative = 0u64;
    let mut i = 0;
    while i < 5 {
        cumulative += counts[i];
        if cumulative >= threshold {
            return bounds[i];
        }
        i += 1;
    }
    let outlier_us = max_ns.div_ceil(1_000);
    if outlier_us < 1_000 {
        1_000
    } else {
        outlier_us
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracker_computes_p99_reports_over_1ms_honestly_and_resets() {
        let tracker = LatencyTracker::new();
        for _ in 0..99 {
            tracker.record_callback_ns(400);
        }
        tracker.record_callback_ns(25_000);
        tracker.record_idle_move_drop();

        let snap = tracker.snapshot();
        assert_eq!(snap.events_accepted, 100);
        assert_eq!(snap.idle_moves_dropped, 1);
        assert_eq!(snap.max_ns, 25_000);
        assert_eq!(snap.p99_upper_us, 1);
        assert_eq!(snap.over_1ms_count, 0);

        // Outlier > 1ms hitting the 99th percentile reports real max_ns ceil in µs, never capped to 2000
        tracker.record_callback_ns(12_500_000);
        tracker.record_callback_ns(12_500_000);
        let slow = tracker.snapshot();
        assert_eq!(slow.over_1ms_count, 2);
        assert_eq!(slow.p99_upper_us, 12_500);

        tracker.reset();
        let zeroed = tracker.snapshot();
        assert_eq!(zeroed.events_accepted, 0);
        assert_eq!(zeroed.idle_moves_dropped, 0);
        assert_eq!(zeroed.max_ns, 0);
        assert_eq!(zeroed.p99_upper_us, 0);
        assert_eq!(zeroed.over_1ms_count, 0);
    }
}
