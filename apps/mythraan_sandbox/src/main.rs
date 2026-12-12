#![forbid(unsafe_code)]

//! Studio editor application.

use std::{ffi::OsString, io, path::PathBuf, process::ExitCode};

use mythraan_app::App;
use mythraan_editor::{EditorPlugin, StudioBenchmark, StudioOptions};

#[derive(Default)]
struct Launch {
    demo: Option<PhysicsDemo>,
    directory: Option<PathBuf>,
    scene: Option<String>,
    options: StudioOptions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PhysicsDemo {
    Sphere,
    Capsule,
}

fn parse(args: impl IntoIterator<Item = OsString>) -> io::Result<Launch> {
    let mut launch = Launch::default();
    let mut args = args.into_iter().peekable();
    let demo = match args.peek().and_then(|flag| flag.to_str()) {
        Some("--physics-sphere-demo") => Some(PhysicsDemo::Sphere),
        Some("--physics-capsule-demo") => Some(PhysicsDemo::Capsule),
        _ => None,
    };
    if let Some(demo) = demo {
        let flag = args.next().unwrap_or_default();
        if args.next().is_some() {
            return Err(io::Error::other(format!(
                "{} takes no other options",
                flag.to_string_lossy()
            )));
        }
        launch.demo = Some(demo);
        return Ok(launch);
    }
    let mut hdr = None;
    let mut ibl = None;
    let mut fog = None;
    let mut shadow_mode = None;
    let mut shadow_distance = None;
    let mut immediate = None;
    let mut trace = None;
    let mut completion = false;
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--scene-dir") if launch.directory.is_none() => {
                launch.directory = Some(
                    args.next()
                        .ok_or_else(|| io::Error::other("expected --scene-dir <directory>"))?
                        .into(),
                );
            }
            Some("--open-scene") if launch.scene.is_none() => {
                launch.scene = Some(
                    args.next()
                        .and_then(|path| path.into_string().ok())
                        .ok_or_else(|| {
                            io::Error::other("expected --open-scene <relative .scene.ron>")
                        })?,
                );
            }
            Some("--hdr") if hdr.is_none() => {
                hdr = Some(
                    match args.next().as_deref().and_then(|value| value.to_str()) {
                        Some("on") => true,
                        Some("off") => false,
                        _ => return Err(io::Error::other("expected --hdr off|on")),
                    },
                );
            }
            Some("--ibl") if ibl.is_none() => {
                ibl = Some(
                    match args.next().as_deref().and_then(|value| value.to_str()) {
                        Some("on") => true,
                        Some("off") => false,
                        _ => return Err(io::Error::other("expected --ibl off|on")),
                    },
                );
            }
            Some("--fog") if fog.is_none() => {
                fog = Some(
                    match args.next().as_deref().and_then(|value| value.to_str()) {
                        Some("on") => true,
                        Some("off") => false,
                        _ => return Err(io::Error::other("expected --fog off|on")),
                    },
                );
            }
            Some("--shadow-mode") if shadow_mode.is_none() => {
                shadow_mode = Some(
                    match args.next().as_deref().and_then(|value| value.to_str()) {
                        Some("single") => false,
                        Some("cascaded") => true,
                        _ => {
                            return Err(io::Error::other("expected --shadow-mode single|cascaded"));
                        }
                    },
                );
            }
            Some("--shadow-distance") if shadow_distance.is_none() => {
                shadow_distance = Some(
                    args.next()
                        .as_deref()
                        .and_then(|value| value.to_str())
                        .and_then(|value| value.parse::<f64>().ok())
                        .filter(|value| {
                            value.is_finite() && *value > 0.1 && *value <= f32::MAX as f64
                        })
                        .ok_or_else(|| {
                            io::Error::other(
                                "expected a finite --shadow-distance greater than 0.1 m",
                            )
                        })?,
                );
            }
            Some("--present") if immediate.is_none() => {
                immediate = Some(
                    match args.next().as_deref().and_then(|value| value.to_str()) {
                        Some("immediate") => true,
                        Some("vsync") => false,
                        _ => return Err(io::Error::other("expected --present vsync|immediate")),
                    },
                );
            }
            Some("--benchmark-csv") if trace.is_none() => {
                trace = Some(
                    args.next()
                        .ok_or_else(|| io::Error::other("expected --benchmark-csv <file>"))?
                        .into(),
                );
            }
            Some("--gpu-completion") if !completion => completion = true,
            _ => {
                return Err(io::Error::other(format!(
                    "unknown or repeated Studio option {flag:?}"
                )));
            }
        }
    }
    if trace.is_some() && launch.scene.is_none() {
        return Err(io::Error::other("--benchmark-csv requires --open-scene"));
    }
    if completion && trace.is_none() {
        return Err(io::Error::other(
            "--gpu-completion requires --benchmark-csv",
        ));
    }
    launch.options.hdr = hdr.unwrap_or(launch.options.hdr);
    launch.options.ibl = ibl.unwrap_or(launch.options.ibl);
    launch.options.fog = fog.unwrap_or(launch.options.fog);
    launch.options.cascaded_shadows = shadow_mode.unwrap_or_default();
    launch.options.shadow_distance = shadow_distance;
    if launch.options.cascaded_shadows
        && (launch.options.hdr || shadow_distance.is_some_and(|distance| distance != 30.0))
    {
        return Err(io::Error::other(
            "cascaded shadows require HDR off and a 30 m shadow distance",
        ));
    }
    launch.options.immediate = immediate.unwrap_or_default();
    launch.options.benchmark = trace.map(|trace| StudioBenchmark {
        trace,
        gpu_completion: completion,
    });
    Ok(launch)
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let result = if args == ["--layout-preview"] {
        mythraan_editor::run_layout_preview()
    } else {
        parse(args).map_err(Into::into).and_then(run_editor)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Mythraan Editor: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run_editor(launch: Launch) -> Result<(), Box<dyn std::error::Error>> {
    let mut app = App::new();
    app.add_plugin(EditorPlugin);
    match launch.demo {
        Some(PhysicsDemo::Sphere) => return mythraan_editor::run_sphere_demo(&mut app),
        Some(PhysicsDemo::Capsule) => return mythraan_editor::run_capsule_demo(&mut app),
        None => {}
    }
    let directory = match launch.directory {
        Some(path) => path,
        None => std::env::current_dir()?,
    };
    mythraan_editor::run_with_options(&mut app, &directory, launch.scene, launch.options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capsule_demo_is_an_isolated_launch_mode() {
        let parse_options = |args: &[&str]| parse(args.iter().map(OsString::from));
        assert_eq!(
            parse_options(&["--physics-capsule-demo"]).unwrap().demo,
            Some(PhysicsDemo::Capsule)
        );
        assert!(parse_options(&["--physics-capsule-demo", "--scene-dir", "project"]).is_err());
        assert!(parse_options(&["--physics-capsule-demo", "--physics-sphere-demo"]).is_err());
        assert!(
            parse_options(&["--open-scene", "studio.scene.ron", "--physics-capsule-demo"]).is_err()
        );
    }

    #[test]
    fn sphere_demo_takes_no_project_arguments() {
        let parse_options = |args: &[&str]| parse(args.iter().map(OsString::from));
        assert_eq!(
            parse_options(&["--physics-sphere-demo"]).unwrap().demo,
            Some(PhysicsDemo::Sphere)
        );
        assert!(
            parse_options(&["--open-scene", "studio.scene.ron"])
                .unwrap()
                .demo
                .is_none()
        );
        assert!(
            parse_options(&["--physics-sphere-demo", "--open-scene", "studio.scene.ron"]).is_err()
        );
        assert!(parse_options(&["--physics-sphere-demo", "--physics-sphere-demo"]).is_err());
    }

    #[test]
    fn studio_hdr_is_opt_in_and_keeps_the_relative_scene_path() {
        let parse_options = |args: &[&str]| parse(args.iter().map(OsString::from)).ok();
        assert!(!parse_options(&[]).unwrap().options.hdr);
        let launch = parse_options(&[
            "--hdr",
            "on",
            "--scene-dir",
            "/tmp/model",
            "--open-scene",
            "lantern.scene.ron",
        ])
        .unwrap();
        assert!(launch.options.hdr);
        assert_eq!(launch.scene.as_deref(), Some("lantern.scene.ron"));
        assert!(parse_options(&["--hdr", "auto"]).is_none());
        assert!(parse_options(&["--hdr", "on", "--hdr", "off"]).is_none());
    }
}

#[cfg(test)]
#[test]
fn studio_measurement_requires_a_saved_scene_and_scopes_gpu_completion() {
    let parse_options = |args: &[&str]| parse(args.iter().map(OsString::from)).ok();
    assert!(parse_options(&["--benchmark-csv", "trace.csv"]).is_none());
    assert!(parse_options(&["--gpu-completion"]).is_none());
    let launch = parse_options(&[
        "--hdr",
        "on",
        "--present",
        "immediate",
        "--open-scene",
        "lantern.scene.ron",
        "--benchmark-csv",
        "trace.csv",
        "--gpu-completion",
    ])
    .unwrap();
    assert!(launch.options.immediate);
    let benchmark = launch.options.benchmark.unwrap();
    assert_eq!(benchmark.trace, PathBuf::from("trace.csv"));
    assert!(benchmark.gpu_completion);
}

#[cfg(test)]
#[test]
fn studio_ibl_defaults_to_on_and_can_be_disabled_independently_of_hdr() {
    let parse_options = |args: &[&str]| parse(args.iter().map(OsString::from)).ok();
    let default = parse_options(&[]).unwrap();
    assert!(default.options.ibl);
    assert!(!default.options.hdr);
    let launch = parse_options(&["--open-scene", "lantern.scene.ron", "--ibl", "on"]).unwrap();
    assert!(launch.options.ibl);
    assert!(!launch.options.hdr);
    assert_eq!(launch.scene.as_deref(), Some("lantern.scene.ron"));
    let off = parse_options(&["--ibl", "off"]).unwrap();
    assert!(!off.options.ibl);
    assert!(!off.options.hdr);
    let hdr = parse_options(&["--hdr", "on", "--ibl", "off"]).unwrap();
    assert!(hdr.options.hdr);
    assert!(!hdr.options.ibl);
    assert!(
        parse_options(&["--hdr", "on", "--ibl", "on"])
            .unwrap()
            .options
            .ibl
    );
    assert!(parse_options(&["--ibl", "auto"]).is_none());
    assert!(parse_options(&["--ibl"]).is_none());
    assert!(parse_options(&["--ibl", "on", "--ibl", "off"]).is_none());
}

#[cfg(test)]
#[test]
fn studio_fog_is_opt_in_and_independent_of_ibl_and_hdr() {
    let parse_options = |args: &[&str]| parse(args.iter().map(OsString::from)).ok();
    let default = parse_options(&[]).unwrap();
    assert!(!default.options.fog);
    assert!(default.options.ibl);
    assert!(!default.options.hdr);

    let on = parse_options(&[
        "--open-scene",
        "fog.scene.ron",
        "--fog",
        "on",
        "--ibl",
        "on",
        "--hdr",
        "off",
    ])
    .unwrap();
    assert!(on.options.fog && on.options.ibl && !on.options.hdr);
    assert_eq!(on.scene.as_deref(), Some("fog.scene.ron"));

    let off = parse_options(&["--hdr", "on", "--ibl", "off", "--fog", "off"]).unwrap();
    assert!(!off.options.fog && !off.options.ibl && off.options.hdr);
    assert!(parse_options(&["--fog"]).is_none());
    assert!(parse_options(&["--fog", "auto"]).is_none());
    assert!(parse_options(&["--fog", "on", "--fog", "off"]).is_none());
}

#[cfg(test)]
#[test]
fn studio_shadow_modes_are_explicit_and_cascades_use_the_fixed_range() {
    let parse_options = |args: &[&str]| parse(args.iter().map(OsString::from)).ok();
    let defaults = parse_options(&[]).unwrap().options;
    assert!(!defaults.cascaded_shadows);
    assert_eq!(defaults.shadow_distance, None);
    let launch = parse_options(&["--shadow-distance", "30", "--shadow-mode", "cascaded"]).unwrap();
    assert!(launch.options.cascaded_shadows);
    assert_eq!(launch.options.shadow_distance, Some(30.0));
    assert!(parse_options(&["--shadow-mode", "cascaded", "--shadow-distance", "16"]).is_none());
    assert!(parse_options(&["--shadow-mode", "cascaded", "--hdr", "on"]).is_none());
    assert!(parse_options(&["--shadow-distance", "NaN"]).is_none());
}
