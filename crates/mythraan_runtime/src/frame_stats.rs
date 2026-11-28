use std::time::Duration;

/// Frame timings for a completed sampling interval.
#[derive(Debug, PartialEq)]
pub struct FrameSummary {
    /// Number of frames sampled.
    pub count: usize,
    /// Arithmetic mean of the sampled time.
    pub mean: Duration,
    /// Nearest-rank 95th percentile.
    pub p95: Duration,
    /// Nearest-rank 99th percentile.
    pub p99: Duration,
}

/// Collects frame timings for a sampling interval.
#[derive(Default)]
pub struct FrameStats {
    samples: Vec<Duration>,
}

impl FrameStats {
    /// Records a frame timing.
    pub fn record(&mut self, duration: Duration) {
        self.samples.push(duration);
    }

    /// Summarizes the pending durations and starts a fresh interval.
    pub fn take_summary(&mut self) -> Option<FrameSummary> {
        let count = self.samples.len();
        if count == 0 {
            return None;
        }

        self.samples.sort_unstable();
        let sum_seconds = self.samples.iter().map(Duration::as_secs_f64).sum::<f64>();
        let percentile = |p: usize| {
            let rank = (count / 100) * p + ((count % 100) * p).div_ceil(100);
            self.samples.get(rank - 1).copied()
        };
        let summary = FrameSummary {
            count,
            mean: Duration::try_from_secs_f64(sum_seconds / count as f64).unwrap_or(Duration::MAX),
            p95: percentile(95)?,
            p99: percentile(99)?,
        };
        self.samples.clear();
        Some(summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_window_has_no_summary() {
        assert_eq!(FrameStats::default().take_summary(), None);
    }

    #[test]
    fn reports_mean_and_nearest_rank_percentiles_then_resets() {
        let mut stats = FrameStats::default();
        for value in (1..=100).rev() {
            stats.record(Duration::from_micros(value));
        }
        assert_eq!(
            stats.take_summary(),
            Some(FrameSummary {
                count: 100,
                mean: Duration::from_nanos(50_500),
                p95: Duration::from_micros(95),
                p99: Duration::from_micros(99),
            })
        );
        assert_eq!(stats.take_summary(), None);
        stats.record(Duration::from_millis(2));
        let summary = stats.take_summary().unwrap();
        assert_eq!(summary.mean, summary.p95);
        assert_eq!(summary.p95, summary.p99);
    }
}
