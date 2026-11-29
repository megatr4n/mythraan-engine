#![forbid(unsafe_code)]

//! Architectural dependency check for the GPU crate.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn gpu_has_no_engine_or_file_watcher_dependency() {
    let tree = dependency_tree(Path::new(env!("CARGO_MANIFEST_DIR")));
    let disallowed = forbidden_dependencies(&tree);
    assert!(
        disallowed.is_empty(),
        "forbidden GPU dependencies: {disallowed:?}"
    );
}

fn dependency_tree(directory: &Path) -> String {
    let output = Command::new(env!("CARGO"))
        .current_dir(directory)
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
    String::from_utf8(output.stdout).expect("cargo tree should report UTF-8")
}

fn forbidden_dependencies(tree: &str) -> Vec<&str> {
    tree.lines()
        .skip(1)
        .filter_map(|line| line.split_ascii_whitespace().next())
        .filter(|name| name.starts_with("mythraan_") || matches!(*name, "notify" | "cap-std"))
        .collect()
}

#[test]
#[ignore = "run explicitly to reproduce the depth-one check"]
fn detects_a_watcher_behind_an_intermediate_crate() {
    let workspace = TempWorkspace::new();
    fs::write(
        workspace.0.join("Cargo.toml"),
        "[workspace]\nresolver = \"2\"\nmembers = [\"gpu\", \"bridge\", \"watcher\"]",
    )
    .unwrap();
    for (directory, package, dependency) in [
        (
            "gpu",
            "mythraan_gpu",
            "render-bridge = { path = \"../bridge\" }",
        ),
        (
            "bridge",
            "render-bridge",
            "notify = { path = \"../watcher\" }",
        ),
        ("watcher", "notify", ""),
    ] {
        let root = workspace.0.join(directory);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/lib.rs"), "").unwrap();
        fs::write(
            root.join("Cargo.toml"),
            format!("[package]\nname = \"{package}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\n{dependency}\n"),
        ).unwrap();
    }
    let lock = Command::new(env!("CARGO"))
        .current_dir(&workspace.0)
        .args(["generate-lockfile", "--offline"])
        .output()
        .unwrap();
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let tree = dependency_tree(&workspace.0);
    assert_eq!(forbidden_dependencies(&tree), ["notify"], "{tree}");
}

struct TempWorkspace(PathBuf);

impl TempWorkspace {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "mythraan-gpu-deps-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn classifies_forbidden_packages_without_rejecting_the_root() {
    let tree = "mythraan_gpu v0.1.0\nrender-bridge v0.1.0\nnotify v8.0.0\ncap-std v3.4.6 (*)\nmythraan_core v0.1.0\n";
    assert_eq!(
        forbidden_dependencies(tree),
        ["notify", "cap-std", "mythraan_core"]
    );
}
