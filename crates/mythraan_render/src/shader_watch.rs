use std::{io, path::Path, time::Duration};

use mythraan_core::{
    vfs::{DirVfs, Vfs},
    watcher::{FileChangeKind, FileWatcher, WatchError},
};

mod source;

const SHADER_FILE: &str = "triangle.wgsl";

pub(crate) struct ShaderWatch {
    files: FileWatcher,
    vfs: DirVfs,
    last_candidate: Option<String>,
    initial_read: bool,
}

impl ShaderWatch {
    pub(crate) fn new(directory: &Path) -> io::Result<Self> {
        Ok(Self {
            files: FileWatcher::watch(directory, Duration::from_millis(60))
                .map_err(io::Error::other)?,
            vfs: DirVfs::new(directory)?,
            last_candidate: None,
            initial_read: true,
        })
    }

    pub(crate) fn clear_attempt(&mut self) {
        self.last_candidate = None;
    }

    pub(crate) fn poll(&mut self, active_source: &str) -> io::Result<Option<String>> {
        let changed = match self.files.poll() {
            Ok(events) => {
                let mut changed = false;
                for event in events
                    .iter()
                    .filter(|event| event.path == Path::new(SHADER_FILE))
                {
                    changed = true;
                    if event.kind == FileChangeKind::Removed {
                        self.clear_attempt();
                    }
                }
                changed
            }
            Err(WatchError::RescanRequired) => true,
            Err(error) => return Err(io::Error::other(error)),
        };
        if !std::mem::take(&mut self.initial_read) && !changed {
            return Ok(None);
        }
        source::read_candidate(
            &mut self.last_candidate,
            active_source,
            self.vfs.read(SHADER_FILE),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::PathBuf,
        thread,
        time::{Instant, SystemTime},
    };

    use super::*;

    #[test]
    #[ignore = "requires native filesystem watcher events"]
    fn restored_file_offers_the_same_unapplied_candidate() -> io::Result<()> {
        check_restored_candidate(true)
    }

    #[test]
    #[ignore = "requires native filesystem watcher events"]
    fn restored_file_between_polls_offers_the_same_unapplied_candidate() -> io::Result<()> {
        check_restored_candidate(false)
    }

    fn check_restored_candidate(poll_while_missing: bool) -> io::Result<()> {
        struct TestDir(PathBuf);
        impl Drop for TestDir {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(io::Error::other)?;
        let root = std::env::temp_dir().join(format!(
            "mythraan-shader-restore-{}-{}",
            std::process::id(),
            stamp.as_nanos()
        ));
        fs::create_dir(&root)?;
        let root = TestDir(root);
        let path = root.0.join(SHADER_FILE);
        fs::write(&path, "candidate")?;
        let mut watch = ShaderWatch::new(&root.0)?;
        assert_eq!(watch.poll("active")?.as_deref(), Some("candidate"));

        fs::remove_file(&path)?;
        if poll_while_missing {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match watch.poll("active") {
                    Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                    result => assert_eq!(result?, None),
                }
                assert!(Instant::now() < deadline, "watcher missed the removal");
                thread::sleep(Duration::from_millis(10));
            }
        }

        fs::write(&path, "candidate")?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(source) = watch.poll("active")? {
                assert_eq!(source, "candidate");
                return Ok(());
            }
            assert!(
                Instant::now() < deadline,
                "watcher suppressed the restored file"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}
