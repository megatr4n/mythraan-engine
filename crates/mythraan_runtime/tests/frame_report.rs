#![forbid(unsafe_code)]

//! Opt-in real-frame regression. Requires macOS, Metal, and shader-hot-reload.
//! Run with `cargo test -p mythraan_runtime --features shader-hot-reload --test frame_report -- --ignored`.

#[cfg(target_os = "macos")]
#[path = "../src/frame_stats.rs"]
mod frame_stats;
#[cfg(target_os = "macos")]
pub use frame_stats::{FrameStats, FrameSummary};

#[cfg(target_os = "macos")]
/// Uses the runtime's actual window callbacks with a short sample window.
pub mod window {
    include!("../src/window.rs");

    /// Runs the parent test or the native renderer in its child process.
    pub fn probe() -> Result<(), Box<dyn std::error::Error>> {
        use std::{fs, io, process::Command, thread, time::SystemTime};
        use winit::window::WindowLevel;

        struct Run {
            app: WindowApp,
            shader: PathBuf,
            edit: Option<PathBuf>,
        }

        impl ApplicationHandler for Run {
            fn resumed(&mut self, event_loop: &ActiveEventLoop) {
                self.app.resumed(event_loop);
                if let Some(active) = &mut self.app.active {
                    active.window.set_window_level(WindowLevel::AlwaysOnTop);
                    active.timing = Timing::with_timing(
                        true,
                        self.app.measurements.trace.clone(),
                        Duration::ZERO,
                        Duration::from_secs(2),
                    );
                }
            }

            fn window_event(
                &mut self,
                event_loop: &ActiveEventLoop,
                id: WindowId,
                event: WindowEvent,
            ) {
                let redraw = matches!(event, WindowEvent::RedrawRequested);
                self.app.window_event(event_loop, id, event);
                let presented = self
                    .app
                    .active
                    .as_ref()
                    .is_some_and(|active| active.timing.total_frames > 0);
                if redraw
                    && presented
                    && let Some(edit) = self.edit.take()
                    && let Err(error) = fs::rename(edit, &self.shader)
                {
                    self.app.fail(event_loop, error);
                }
            }

            fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
                self.app.about_to_wait(event_loop);
            }

            fn user_event(&mut self, event_loop: &ActiveEventLoop, _: ()) {
                self.app
                    .fail(event_loop, io::Error::other("frame report timed out"));
            }
        }

        let mut args = std::env::args_os().skip(1);
        let flag = args.next();
        if flag.as_deref() == Some("--child".as_ref()) {
            let root = PathBuf::from(
                args.next()
                    .ok_or_else(|| io::Error::other("missing test directory"))?,
            );
            let shaders = root.join("shaders");
            let event_loop = EventLoop::<()>::with_user_event().build()?;
            let wake = event_loop.create_proxy();
            thread::spawn(move || {
                thread::sleep(Duration::from_secs(15));
                let _ = wake.send_event(());
            });
            let mut run = Run {
                app: WindowApp {
                    settings: WindowSettings {
                        benchmark: true,
                        ..Default::default()
                    },
                    measurements: MeasurementOptions {
                        trace: Some(root.join("frames.csv")),
                        ..Default::default()
                    },
                    triangle: true,
                    shader_directory: Some(shaders.clone()),
                    active: None,
                    error: None,
                },
                shader: shaders.join("triangle.wgsl"),
                edit: Some(root.join("reload.wgsl")),
            };
            event_loop.run_app(&mut run)?;
            return run.app.error.map_or(Ok(()), |error| Err(error.into()));
        }
        if !flag.is_some_and(|f| f == "--ignored" || f == "--include-ignored") {
            return Ok(());
        }

        struct TestDir(PathBuf);
        impl Drop for TestDir {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let root = std::env::temp_dir().join(format!(
            "mythraan-frame-report-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)?
                .as_nanos()
        ));
        fs::create_dir(&root)?;
        let root = TestDir(root);
        let shaders = root.0.join("shaders");
        fs::create_dir(&shaders)?;
        let embedded = include_str!("../../mythraan_render/shaders/triangle.wgsl");
        fs::write(shaders.join("triangle.wgsl"), embedded)?;
        // Force a pause while the real redraw callback parses and reloads the WGSL.
        // The large comment keeps the shader's output unchanged.
        fs::write(
            root.0.join("reload.wgsl"),
            format!("{embedded}\n/*{}*/\n", "x".repeat(16 * 1024 * 1024)),
        )?;
        let output = Command::new(std::env::current_exe()?)
            .arg("--child")
            .arg(&root.0)
            .output()?;
        let log = String::from_utf8(output.stderr)?;
        assert!(output.status.success(), "{log}");
        check_report(&log, &fs::read_to_string(root.0.join("frames.csv"))?);
        Ok(())
    }

    fn check_report(log: &str, csv: &str) {
        let report = log
            .lines()
            .find(|line| line.starts_with("benchmark seconds="))
            .expect(log);
        let field = |key| {
            report
                .split_ascii_whitespace()
                .filter_map(|item| item.split_once('='))
                .find_map(|(name, value)| (name == key).then_some(value))
        };
        let mut rows = csv.lines();
        let columns: Vec<_> = rows.next().unwrap().split(',').collect();
        let column = |name| columns.iter().position(|&key| key == name).unwrap();
        let read_ns = |row: &[&str], key| row[column(key)].parse::<u64>().unwrap();

        let rows: Vec<Vec<_>> = rows.map(|line| line.split(',').collect()).collect();
        assert_eq!(
            field("frames").unwrap().parse::<usize>().unwrap(),
            rows.len()
        );
        let cpu: Vec<_> = rows.iter().map(|row| read_ns(row, "cpu_ns")).collect();
        let intervals: Vec<_> = rows
            .windows(2)
            .map(|pair| read_ns(&pair[1], "elapsed_ns") - read_ns(&pair[0], "elapsed_ns"))
            .collect();
        let mut errors = Vec::new();
        for (key, samples) in [("cpu_max_ms", &cpu), ("interval_max_ms", &intervals)] {
            let expected = format!(
                "{:.4}",
                Duration::from_nanos(*samples.iter().max().unwrap()).as_secs_f64() * 1_000.0
            );
            if field(key) != Some(expected.as_str()) {
                errors.push(format!("{key}: expected {expected}, got {:?}", field(key)));
            }
        }
        let reloads: Vec<_> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| !row[column("shader_reload_status")].is_empty())
            .collect();
        if let [(index, row)] = reloads.as_slice() {
            let duration = read_ns(row, "shader_reload_ns");
            assert_eq!(row[column("shader_reload_status")], "ok");
            assert!(
                duration >= 30_000_000,
                "shader pause only took {duration} ns"
            );
            assert!(*index > 0);
            assert!(cpu[*index] >= duration && intervals[*index - 1] >= duration);
            eprintln!(
                "observed reload pause of {:.3} ms",
                duration as f64 / 1_000_000.0
            );
        } else {
            errors.push(format!("expected one reload row, got {}", reloads.len()));
        }
        assert!(errors.is_empty(), "{}\n{report}", errors.join("\n"));
    }
}

#[cfg(target_os = "macos")]
fn main() {
    window::probe().unwrap();
}

#[cfg(not(target_os = "macos"))]
fn main() {}
