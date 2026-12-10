#![forbid(unsafe_code)]

//! Studio editor application.

use std::{ffi::OsString, io, path::PathBuf, process::ExitCode};

use mythraan_app::App;
use mythraan_editor::{EditorPlugin, StudioOptions};

#[derive(Default)]
struct Launch {
    directory: Option<PathBuf>,
    scene: Option<String>,
    options: StudioOptions,
}

fn parse(args: impl IntoIterator<Item = OsString>) -> io::Result<Launch> {
    let mut launch = Launch::default();
    let mut args = args.into_iter();
    let mut hdr = None;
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
            _ => {
                return Err(io::Error::other(format!(
                    "unknown or repeated Studio option {flag:?}"
                )));
            }
        }
    }
    launch.options.hdr = hdr.unwrap_or_default();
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
