#![forbid(unsafe_code)]

//! Architectural dependency check for the GPU crate.

use std::process::Command;

#[test]
fn gpu_has_no_engine_or_file_watcher_dependency() {
    let output = Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "tree",
            "-p",
            "mythraan_gpu",
            "--locked",
            "--all-features",
            "--target",
            "all",
            "--edges",
            "normal,build,dev",
            "--depth",
            "1",
            "--prefix",
            "none",
        ])
        .output()
        .expect("run cargo tree");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let tree = String::from_utf8(output.stdout).expect("cargo tree should report UTF-8");
    let disallowed: Vec<_> = tree
        .lines()
        .skip(1)
        .filter_map(|line| line.split_ascii_whitespace().next())
        .filter(|name| name.starts_with("mythraan_") || matches!(*name, "notify" | "cap-std"))
        .collect();
    assert!(
        disallowed.is_empty(),
        "forbidden GPU dependencies: {disallowed:?}"
    );
}
