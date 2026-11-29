use std::{
    fs::File,
    io::{self, BufWriter, Write},
    path::PathBuf,
    time::{Duration, Instant},
};

use mythraan_render::FrameTiming;

use crate::{FrameStats, FrameSummary};

const WARMUP: Duration = Duration::from_secs(20);
const SAMPLE: Duration = Duration::from_secs(15);

#[derive(Clone, Copy)]
pub(super) struct ReloadTiming {
    pub(super) duration: Duration,
    pub(super) applied: bool,
}

pub(super) struct Timing {
    interval_start: Instant,
    interval: CpuStats,
    pub(super) total_frames: u64,
    benchmark: Option<Benchmark>,
}

impl Timing {
    pub(super) fn new(benchmark: bool, trace: Option<PathBuf>) -> Self {
        Self::with_timing(benchmark, trace, WARMUP, SAMPLE)
    }

    pub(super) fn with_timing(
        benchmark: bool,
        trace: Option<PathBuf>,
        warmup: Duration,
        sample: Duration,
    ) -> Self {
        let now = Instant::now();
        Self {
            interval_start: now,
            interval: CpuStats::default(),
            total_frames: 0,
            benchmark: benchmark.then(|| Benchmark::new(now, trace, warmup, sample)),
        }
    }

    pub(super) fn presented(
        &mut self,
        finished: Instant,
        duration: Duration,
        phases: FrameTiming,
        reload: Option<ReloadTiming>,
    ) -> io::Result<bool> {
        self.total_frames += 1;
        self.interval.record(duration, phases);
        if finished.duration_since(self.interval_start) >= Duration::from_secs(1) {
            if let Some(summary) = self.interval.take_summary() {
                eprintln!(
                    "frames={} total={} fps={:.1} {}",
                    summary.count,
                    self.total_frames,
                    summary.count as f64
                        / finished.duration_since(self.interval_start).as_secs_f64(),
                    summary.metrics,
                );
            }
            self.interval_start = finished;
        }
        if let Some(benchmark) = &mut self.benchmark {
            benchmark.presented(finished, duration, phases, reload)
        } else {
            Ok(false)
        }
    }
}

struct Benchmark {
    start: Instant,
    last: Option<Instant>,
    sample_duration: Duration,
    cpu: CpuStats,
    intervals: FrameStats,
    trace: Option<Trace>,
}

impl Benchmark {
    fn new(now: Instant, trace: Option<PathBuf>, warmup: Duration, sample: Duration) -> Self {
        Self {
            start: now + warmup,
            last: None,
            sample_duration: sample,
            cpu: CpuStats::default(),
            intervals: FrameStats::default(),
            trace: trace.map(|path| Trace {
                path,
                rows: Vec::with_capacity(16_384),
            }),
        }
    }

    fn presented(
        &mut self,
        finished: Instant,
        duration: Duration,
        phases: FrameTiming,
        reload: Option<ReloadTiming>,
    ) -> io::Result<bool> {
        if finished < self.start {
            return Ok(false);
        }
        self.cpu.record(duration, phases);
        if let Some(last) = self.last.replace(finished) {
            self.intervals.record(finished.duration_since(last));
        }
        let elapsed = finished.duration_since(self.start);
        if let Some(trace) = &mut self.trace {
            trace.rows.push(TraceRow {
                elapsed,
                duration,
                phases,
                reload,
            });
        }
        if elapsed < self.sample_duration {
            return Ok(false);
        }
        if let (Some(cpu), Some((interval, interval_max))) = (
            self.cpu.take_summary(),
            self.intervals.take_summary_with_max(),
        ) {
            eprintln!(
                "benchmark seconds={:.3} frames={} fps={:.1} {} interval_ms={} interval_max_ms={:.4}",
                elapsed.as_secs_f64(),
                cpu.count,
                cpu.count as f64 / elapsed.as_secs_f64(),
                cpu.metrics,
                triplet(&interval),
                interval_max.as_secs_f64() * 1_000.0,
            );
        }
        if let Some(trace) = &self.trace {
            trace.write()?;
        }
        Ok(true)
    }
}

struct Trace {
    path: PathBuf,
    rows: Vec<TraceRow>,
}

struct TraceRow {
    elapsed: Duration,
    duration: Duration,
    phases: FrameTiming,
    reload: Option<ReloadTiming>,
}

impl Trace {
    fn write(&self) -> io::Result<()> {
        let mut output = BufWriter::new(File::create(&self.path)?);
        self.write_to(&mut output)?;
        output.flush()
    }

    fn write_to(&self, mut output: impl Write) -> io::Result<()> {
        writeln!(
            output,
            "elapsed_ns,cpu_ns,drawable_wait_ns,prepare_ns,submit_present_ns,gpu_completion_ns,shader_reload_ns,shader_reload_status"
        )?;
        for row in &self.rows {
            let (reload_ns, reload_status) = row.reload.map_or_else(
                || (String::new(), ""),
                |reload| {
                    (
                        reload.duration.as_nanos().to_string(),
                        if reload.applied { "ok" } else { "rejected" },
                    )
                },
            );
            writeln!(
                output,
                "{},{},{},{},{},{},{},{}",
                row.elapsed.as_nanos(),
                row.duration.as_nanos(),
                row.phases.drawable_wait.as_nanos(),
                row.phases.command_preparation.as_nanos(),
                row.phases.submit_present.as_nanos(),
                row.phases
                    .gpu_completion
                    .map_or_else(String::new, |time| time.as_nanos().to_string()),
                reload_ns,
                reload_status,
            )?;
        }
        Ok(())
    }
}

#[derive(Default)]
struct CpuStats {
    total: FrameStats,
    drawable_wait: FrameStats,
    command_preparation: FrameStats,
    submit_present: FrameStats,
    gpu_completion: Option<FrameStats>,
}

struct CpuSummary {
    count: usize,
    metrics: String,
}

impl CpuStats {
    fn record(&mut self, total: Duration, phases: FrameTiming) {
        self.total.record(total);
        self.drawable_wait.record(phases.drawable_wait);
        self.command_preparation.record(phases.command_preparation);
        self.submit_present.record(phases.submit_present);
        if let Some(completion) = phases.gpu_completion {
            self.gpu_completion
                .get_or_insert_with(FrameStats::default)
                .record(completion);
        }
    }

    fn take_summary(&mut self) -> Option<CpuSummary> {
        let (total, total_max) = self.total.take_summary_with_max()?;
        let drawable_wait = self.drawable_wait.take_summary()?;
        let command_preparation = self.command_preparation.take_summary()?;
        let submit_present = self.submit_present.take_summary()?;
        let mut metrics = format!(
            "cpu_ms={} cpu_max_ms={:.4} drawable_wait_ms={} prepare_ms={} submit_present_ms={}",
            triplet(&total),
            total_max.as_secs_f64() * 1_000.0,
            triplet(&drawable_wait),
            triplet(&command_preparation),
            triplet(&submit_present),
        );
        if let Some(summary) = self
            .gpu_completion
            .as_mut()
            .and_then(FrameStats::take_summary)
        {
            use std::fmt::Write;
            let _ = write!(metrics, " gpu_completion_ms={}", triplet(&summary));
        }
        Some(CpuSummary {
            count: total.count,
            metrics,
        })
    }
}

fn triplet(summary: &FrameSummary) -> String {
    format!(
        "{:.4}/{:.4}/{:.4}",
        summary.mean.as_secs_f64() * 1_000.0,
        summary.p95.as_secs_f64() * 1_000.0,
        summary.p99.as_secs_f64() * 1_000.0
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn trace_attaches_reload_duration_and_status_only_to_its_frame() {
        use super::*;

        let mut benchmark = Benchmark::new(Instant::now(), Some(PathBuf::new()), WARMUP, SAMPLE);
        let phases = FrameTiming {
            drawable_wait: Duration::from_nanos(1),
            command_preparation: Duration::from_nanos(2),
            submit_present: Duration::from_nanos(3),
            gpu_completion: None,
        };
        let applied = ReloadTiming {
            duration: Duration::from_nanos(7),
            applied: true,
        };
        let rejected = ReloadTiming {
            duration: Duration::from_nanos(11),
            applied: false,
        };
        assert!(
            !benchmark
                .presented(
                    benchmark.start - Duration::from_nanos(1),
                    Duration::from_nanos(13),
                    phases,
                    Some(applied),
                )
                .unwrap()
        );
        for (elapsed, reload) in [
            (1, None),
            (2, Some(applied)),
            (3, Some(rejected)),
            (4, None),
        ] {
            assert!(
                !benchmark
                    .presented(
                        benchmark.start + Duration::from_nanos(elapsed),
                        Duration::from_nanos(13),
                        phases,
                        reload,
                    )
                    .unwrap()
            );
        }

        let mut csv = Vec::new();
        benchmark.trace.unwrap().write_to(&mut csv).unwrap();
        assert_eq!(
            String::from_utf8(csv).unwrap(),
            concat!(
                "elapsed_ns,cpu_ns,drawable_wait_ns,prepare_ns,submit_present_ns,gpu_completion_ns,shader_reload_ns,shader_reload_status\n",
                "1,13,1,2,3,,,\n",
                "2,13,1,2,3,,7,ok\n",
                "3,13,1,2,3,,11,rejected\n",
                "4,13,1,2,3,,,\n",
            ),
        );
    }
}
