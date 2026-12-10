use std::{
    fs::File,
    io::{self, BufWriter, Write},
    path::PathBuf,
    time::{Duration, Instant},
};

use mythraan_render::{FrameTiming, scene::SceneFrameStats};

use super::test_scene::MotionStats;

#[derive(Clone, Copy)]
pub(crate) struct SceneTrace {
    pub(super) stats: SceneFrameStats,
    pub(super) motion: MotionStats,
}

impl SceneTrace {
    pub(crate) fn static_scene(stats: SceneFrameStats) -> Self {
        Self {
            stats,
            motion: MotionStats::default(),
        }
    }
}

use crate::{FrameStats, FrameSummary};

const WARMUP: Duration = Duration::from_secs(20);
const SAMPLE: Duration = Duration::from_secs(15);

#[derive(Clone, Copy)]
pub(crate) struct ReloadTiming {
    pub(super) duration: Duration,
    pub(super) applied: bool,
}

pub(crate) struct Timing {
    interval_start: Instant,
    interval: CpuStats,
    pub(super) total_frames: u64,
    benchmark: Option<Benchmark>,
}

impl Timing {
    pub(crate) fn new(benchmark: bool, trace: Option<PathBuf>) -> Self {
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

    pub(crate) fn presented(
        &mut self,
        finished: Instant,
        duration: Duration,
        phases: FrameTiming,
        reload: Option<ReloadTiming>,
        scene: Option<SceneTrace>,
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
            benchmark.presented(finished, duration, phases, reload, scene)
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
        scene: Option<SceneTrace>,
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
                scene,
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
    scene: Option<SceneTrace>,
}

const SCENE_CSV_COLUMNS: [&str; 33] = [
    "ecs_extract_ns",
    "ecs_update_ns",
    "changed_scan_ns",
    "changed",
    "collect_ns",
    "sort_ns",
    "encode_ns",
    "upload_ns",
    "objects",
    "visible",
    "batches",
    "instance_upload_bytes",
    "plan_rebuilt",
    "resources_created",
    "render_setup_event",
    "bounds_ns",
    "cull_ns",
    "normal_ns",
    "pack_ns",
    "system_ns",
    "propagate_ns",
    "shadow_collect_ns",
    "shadow_encode_ns",
    "shadow_casters",
    "shadow_draws",
    "empty_completion_ns",
    "shadow_completion_ns",
    "near_shadow_encode_ns",
    "far_shadow_encode_ns",
    "near_shadow_casters",
    "far_shadow_casters",
    "near_shadow_instance_bytes",
    "far_shadow_instance_bytes",
];

impl Trace {
    fn write(&self) -> io::Result<()> {
        let mut output = BufWriter::new(File::create(&self.path)?);
        self.write_to(&mut output)?;
        output.flush()
    }

    fn write_to(&self, mut output: impl Write) -> io::Result<()> {
        write!(
            output,
            "elapsed_ns,cpu_ns,drawable_wait_ns,prepare_ns,submit_present_ns,gpu_completion_ns,shader_reload_ns,shader_reload_status"
        )?;
        for column in SCENE_CSV_COLUMNS {
            write!(output, ",{column}")?;
        }
        writeln!(output)?;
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
            write!(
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
            if let Some(scene) = row.scene {
                let stats = scene.stats;
                let extraction = stats.extraction;
                let values: [u128; SCENE_CSV_COLUMNS.len()] = [
                    extraction.ecs.as_nanos(),
                    scene.motion.update.as_nanos(),
                    scene.motion.changed_scan.as_nanos(),
                    scene.motion.changed as u128,
                    extraction.collect.as_nanos(),
                    extraction.sort.as_nanos(),
                    stats.encode.as_nanos(),
                    stats.upload.as_nanos(),
                    extraction.objects as u128,
                    extraction.visible as u128,
                    stats.batches as u128,
                    stats.instance_upload_bytes as u128,
                    u128::from(stats.plan_rebuilt),
                    u128::from(stats.resources_created),
                    u128::from(stats.plan_rebuilt || stats.resources_created),
                    extraction.bounds.as_nanos(),
                    extraction.cull.as_nanos(),
                    extraction.normal.as_nanos(),
                    extraction.pack.as_nanos(),
                    scene.motion.system.as_nanos(),
                    scene.motion.propagate.as_nanos(),
                    extraction.shadow_collect.as_nanos(),
                    stats.shadow_encode.as_nanos(),
                    extraction.casters as u128,
                    stats.shadow_draws as u128,
                    stats
                        .shadow_completion
                        .map_or(0, |times| times[0].as_nanos()),
                    stats
                        .shadow_completion
                        .map_or(0, |times| times[1].as_nanos()),
                    stats
                        .shadow_encode
                        .saturating_sub(stats.far_shadow_encode)
                        .as_nanos(),
                    stats.far_shadow_encode.as_nanos(),
                    extraction.cascade_casters[0] as u128,
                    extraction.cascade_casters[1] as u128,
                    extraction.cascade_casters[0] as u128
                        * mythraan_render::scene::INSTANCE_BYTES as u128,
                    extraction.cascade_casters[1] as u128
                        * mythraan_render::scene::INSTANCE_BYTES as u128,
                ];
                for value in values {
                    write!(output, ",{value}")?;
                }
            } else {
                for _ in SCENE_CSV_COLUMNS {
                    write!(output, ",")?;
                }
            }
            writeln!(output)?;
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
    use super::*;
    #[test]
    fn trace_attaches_reload_duration_and_status_only_to_its_frame() {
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
                    None,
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
                        None,
                    )
                    .unwrap()
            );
        }

        let mut csv = Vec::new();
        benchmark.trace.unwrap().write_to(&mut csv).unwrap();
        assert_eq!(
            String::from_utf8(csv).unwrap(),
            concat!(
                "elapsed_ns,cpu_ns,drawable_wait_ns,prepare_ns,submit_present_ns,gpu_completion_ns,shader_reload_ns,shader_reload_status,ecs_extract_ns,ecs_update_ns,changed_scan_ns,changed,collect_ns,sort_ns,encode_ns,upload_ns,objects,visible,batches,instance_upload_bytes,plan_rebuilt,resources_created,render_setup_event,bounds_ns,cull_ns,normal_ns,pack_ns,system_ns,propagate_ns,shadow_collect_ns,shadow_encode_ns,shadow_casters,shadow_draws,empty_completion_ns,shadow_completion_ns,near_shadow_encode_ns,far_shadow_encode_ns,near_shadow_casters,far_shadow_casters,near_shadow_instance_bytes,far_shadow_instance_bytes\n",
                "1,13,1,2,3,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,\n",
                "2,13,1,2,3,,7,ok,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,\n",
                "3,13,1,2,3,,11,rejected,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,\n",
                "4,13,1,2,3,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,\n",
            ),
        );
    }

    #[test]
    fn scene_csv_reports_phase_times_only_on_their_presented_frame() {
        let mut benchmark = Benchmark::new(Instant::now(), Some(PathBuf::new()), WARMUP, SAMPLE);
        let scene = SceneTrace {
            stats: SceneFrameStats {
                extraction: mythraan_render::scene::ExtractionStats {
                    ecs: Duration::from_nanos(5),
                    collect: Duration::from_nanos(17),
                    sort: Duration::from_nanos(7),
                    bounds: Duration::from_nanos(21),
                    cull: Duration::from_nanos(22),
                    normal: Duration::from_nanos(23),
                    pack: Duration::from_nanos(24),
                    shadow_collect: Duration::from_nanos(31),
                    casters: 9,
                    cascade_casters: [6, 3],
                    objects: 10,
                    visible: 8,
                    ..Default::default()
                },
                upload: Duration::from_nanos(9),
                encode: Duration::from_nanos(11),
                instance_upload_bytes: 112,
                batches: 2,
                shadow_encode: Duration::from_nanos(32),
                far_shadow_encode: Duration::from_nanos(12),
                shadow_draws: 3,
                shadow_completion: Some([Duration::from_nanos(4), Duration::from_nanos(8)]),
                plan_rebuilt: true,
                resources_created: false,
            },
            motion: MotionStats {
                update: Duration::from_nanos(13),
                system: Duration::from_nanos(3),
                propagate: Duration::from_nanos(8),
                changed_scan: Duration::from_nanos(19),
                changed: 1,
            },
        };
        let phases = FrameTiming {
            drawable_wait: Duration::from_nanos(3),
            command_preparation: Duration::from_nanos(2),
            submit_present: Duration::from_nanos(1),
            gpu_completion: None,
        };
        for (finished, timing) in [
            (benchmark.start - Duration::from_nanos(1), Some(scene)),
            (benchmark.start, Some(scene)),
            (
                benchmark.start + Duration::from_nanos(1),
                Some(SceneTrace {
                    motion: MotionStats::default(),
                    stats: SceneFrameStats::default(),
                }),
            ),
            (benchmark.start + Duration::from_nanos(2), None),
        ] {
            assert!(
                !benchmark
                    .presented(finished, Duration::from_nanos(44), phases, None, timing)
                    .unwrap()
            );
        }
        let mut csv = Vec::new();
        benchmark.trace.unwrap().write_to(&mut csv).unwrap();
        let csv = String::from_utf8(csv).unwrap();
        let mut lines = csv.lines();
        let columns: Vec<_> = lines.next().unwrap().split(',').collect();
        assert_eq!(columns.len(), 41);
        assert_eq!(
            &columns[23..29],
            [
                "bounds_ns",
                "cull_ns",
                "normal_ns",
                "pack_ns",
                "system_ns",
                "propagate_ns"
            ]
        );
        assert_eq!(
            lines.next(),
            Some(
                "0,44,3,2,1,,,,5,13,19,1,17,7,11,9,10,8,2,112,1,0,1,21,22,23,24,3,8,31,32,9,3,4,8,20,12,6,3,672,336"
            )
        );
        let inactive = lines.next().unwrap().split(',').collect::<Vec<_>>();
        assert_eq!(inactive[0], "1");
        assert_eq!(&inactive[23..], &["0"; 18]);
        let non_scene = lines.next().unwrap().split(',').collect::<Vec<_>>();
        assert_eq!(non_scene[0], "2");
        assert_eq!(non_scene.len(), 41);
        assert_eq!(&non_scene[23..], &[""; 18]);
        assert!(lines.next().is_none());
    }
}
