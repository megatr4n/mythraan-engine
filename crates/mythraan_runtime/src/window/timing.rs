use std::time::{Duration, Instant};

use crate::FrameStats;

const WARMUP: Duration = Duration::from_secs(20);
const SAMPLE: Duration = Duration::from_secs(15);

pub(super) struct Timing {
    interval_start: Instant,
    interval: FrameStats,
    total_frames: u64,
    benchmark: Option<Benchmark>,
}

impl Timing {
    pub(super) fn new(benchmark: bool) -> Self {
        let now = Instant::now();
        Self {
            interval_start: now,
            interval: FrameStats::default(),
            total_frames: 0,
            benchmark: benchmark.then(|| Benchmark::new(now)),
        }
    }

    pub(super) fn presented(&mut self, finished: Instant, duration: Duration) -> bool {
        self.total_frames += 1;
        self.interval.record(duration);
        if finished.duration_since(self.interval_start) >= Duration::from_secs(1) {
            if let Some(summary) = self.interval.take_summary() {
                eprintln!(
                    "frames={} total={} fps={:.1} CPU mean={:.3}ms p95={:.3}ms p99={:.3}ms",
                    summary.count,
                    self.total_frames,
                    summary.count as f64
                        / finished.duration_since(self.interval_start).as_secs_f64(),
                    millis(summary.mean),
                    millis(summary.p95),
                    millis(summary.p99),
                );
            }
            self.interval_start = finished;
        }
        self.benchmark
            .as_mut()
            .is_some_and(|benchmark| benchmark.presented(finished, duration))
    }
}

struct Benchmark {
    start: Instant,
    last: Option<Instant>,
    cpu: FrameStats,
    intervals: FrameStats,
}

impl Benchmark {
    fn new(now: Instant) -> Self {
        Self {
            start: now + WARMUP,
            last: None,
            cpu: FrameStats::default(),
            intervals: FrameStats::default(),
        }
    }

    fn presented(&mut self, finished: Instant, duration: Duration) -> bool {
        if finished < self.start {
            return false;
        }
        self.cpu.record(duration);
        if let Some(last) = self.last.replace(finished) {
            self.intervals.record(finished.duration_since(last));
        }
        let elapsed = finished.duration_since(self.start);
        if elapsed < SAMPLE {
            return false;
        }
        if let (Some(cpu), Some(interval)) =
            (self.cpu.take_summary(), self.intervals.take_summary())
        {
            eprintln!(
                "benchmark seconds={:.3} frames={} fps={:.1} cpu_ms={:.4}/{:.4}/{:.4} interval_ms={:.4}/{:.4}/{:.4}",
                elapsed.as_secs_f64(),
                cpu.count,
                cpu.count as f64 / elapsed.as_secs_f64(),
                millis(cpu.mean),
                millis(cpu.p95),
                millis(cpu.p99),
                millis(interval.mean),
                millis(interval.p95),
                millis(interval.p99),
            );
        }
        true
    }
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}
