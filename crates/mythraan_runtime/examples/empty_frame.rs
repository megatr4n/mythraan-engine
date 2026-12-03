#![forbid(unsafe_code)]

//! Opens a window and presents a solid color, verification triangle, or indexed cube.

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    use mythraan_render::scene::ShadowMap;
    use std::process::ExitCode;

    let mut settings = mythraan_runtime::WindowSettings::default();
    let mut measurements = mythraan_runtime::MeasurementOptions::default();
    #[cfg(feature = "shader-hot-reload")]
    let mut shader_directory = None;
    let mut triangle = false;
    let mut cube = false;
    let mut cube_debug = false;
    let mut scene = None;
    let mut shadows = None;
    let mut shadow_map = None;
    let mut shadow_replay = false;
    let mut mixed_batches = false;
    let mut motion = false;
    let mut partial_uploads = false;
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            #[cfg(feature = "shader-hot-reload")]
            Some("--watch-shader") => {
                let Some(path) = arguments.next() else {
                    eprintln!("--watch-shader requires a directory");
                    return ExitCode::FAILURE;
                };
                shader_directory = Some(path.into());
            }
            Some("--triangle") => triangle = true,
            Some("--cube") => cube = true,
            Some("--cube-debug") => cube_debug = true,
            Some("--scene") => {
                let Some(count) = arguments
                    .next()
                    .and_then(|value| value.to_str()?.parse::<usize>().ok())
                    .filter(|&count| count != 0)
                else {
                    eprintln!("--scene requires a positive object count");
                    return ExitCode::FAILURE;
                };
                scene = Some(count);
            }
            Some("--shadow-replay") => shadow_replay = true,
            Some("--shadows") => {
                shadow_map = match arguments.next().as_deref().and_then(|s| s.to_str()) {
                    Some("off") => Some(ShadowMap::Off),
                    Some("1024") => Some(ShadowMap::Map1024),
                    Some("2048") => Some(ShadowMap::Map2048),
                    _ => {
                        eprintln!("--shadows requires off, 1024, or 2048");
                        return ExitCode::FAILURE;
                    }
                };
            }
            Some("--scene-shadows") => {
                shadows = match arguments.next().as_deref().and_then(|s| s.to_str()) {
                    Some("hard") => Some(mythraan_render::scene::ShadowFilter::Hard),
                    Some("pcf") => Some(mythraan_render::scene::ShadowFilter::Pcf),
                    _ => {
                        eprintln!("--scene-shadows requires hard or pcf");
                        return ExitCode::FAILURE;
                    }
                };
            }
            Some("--scene-mixed") => mixed_batches = true,
            Some("--scene-motion") => motion = true,
            // Hidden experiment used by the paired motion baseline.
            Some("--partial-uploads") => partial_uploads = true,
            Some("--no-vsync") => settings.no_vsync = true,
            Some("--benchmark") => settings.benchmark = true,
            Some("--gpu-timing") => measurements.gpu_completion = true,
            Some("--trace") => {
                let Some(path) = arguments.next() else {
                    eprintln!("--trace requires a file path");
                    return ExitCode::FAILURE;
                };
                measurements.trace = Some(path.into());
            }
            Some("--help" | "-h") => {
                println!(
                    "Usage: empty_frame [--triangle | --cube | --cube-debug | --scene COUNT [--scene-mixed] [--scene-motion] [--scene-shadows hard|pcf] [--shadows off|1024|2048]] [--no-vsync] [--benchmark [--trace PATH] [--gpu-timing]]"
                );
                #[cfg(feature = "shader-hot-reload")]
                println!(
                    "  --watch-shader DIR  Watch the selected scene shader in DIR (default: triangle)"
                );
                return ExitCode::SUCCESS;
            }
            _ => {
                eprintln!("Unknown argument {argument:?}. Use --help for usage.");
                return ExitCode::FAILURE;
            }
        }
    }
    if [triangle, cube, cube_debug, scene.is_some()]
        .into_iter()
        .filter(|mode| *mode)
        .count()
        > 1
    {
        eprintln!("Choose one of --triangle, --cube, --cube-debug and --scene.");
        return ExitCode::FAILURE;
    }
    #[cfg(feature = "shader-hot-reload")]
    let watched = shader_directory.is_some();
    #[cfg(not(feature = "shader-hot-reload"))]
    let watched = false;
    if shadows.is_some() && shadow_map == Some(ShadowMap::Off) {
        eprintln!("--shadows off conflicts with --scene-shadows");
        return ExitCode::FAILURE;
    }
    if ((mixed_batches || motion || partial_uploads || shadows.is_some() || shadow_map.is_some())
        && scene.is_none())
        || (watched && scene.is_some())
    {
        eprintln!("Grid options require --scene. A shader watcher supports the single-mesh demos.");
        return ExitCode::FAILURE;
    }
    let result = if let Some(objects) = scene {
        mythraan_runtime::run_grid(
            settings,
            measurements,
            mythraan_runtime::GridSettings {
                objects,
                shadows,
                shadow_map,
                shadow_replay,
                automatic_shadows: !settings.benchmark,
                mixed_batches,
                motion,
                partial_uploads,
            },
        )
    } else if cube {
        let launch_lit = || {
            #[cfg(feature = "shader-hot-reload")]
            if let Some(directory) = shader_directory {
                return mythraan_runtime::run_lit_cube_watched(settings, measurements, directory);
            }
            mythraan_runtime::run_lit_cube(settings, measurements)
        };
        launch_lit()
    } else if cube_debug {
        let launch_cube = || {
            #[cfg(feature = "shader-hot-reload")]
            if let Some(directory) = shader_directory {
                return mythraan_runtime::run_cube_watched(settings, measurements, directory);
            }
            mythraan_runtime::run_cube(settings, measurements)
        };
        launch_cube()
    } else if triangle || watched {
        let launch_triangle = || {
            #[cfg(feature = "shader-hot-reload")]
            if let Some(directory) = shader_directory {
                return mythraan_runtime::run_triangle_watched(settings, measurements, directory);
            }
            mythraan_runtime::run_triangle(settings, measurements)
        };
        launch_triangle()
    } else {
        mythraan_runtime::run_measured(settings, measurements)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    eprintln!("The empty-frame example requires macOS with a Metal adapter.");
    std::process::ExitCode::FAILURE
}
