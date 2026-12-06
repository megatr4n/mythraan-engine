//! Access to files through virtual paths.

use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(unix)]
use cap_std::fs::OpenOptionsExt;
use cap_std::{
    ambient_authority,
    fs::{Dir, File, OpenOptions},
};

/// Reads files from a source such as a directory or an asset archive.
pub trait Vfs: Send + Sync {
    /// Reads a file at a relative, slash-separated virtual path.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid paths, missing files, or reads that fail.
    fn read(&self, path: &str) -> io::Result<Vec<u8>>;
}

/// A virtual filesystem backed by an open root directory.
///
/// Relative symbolic links may resolve within the root. Absolute links and
/// links that lead outside the root are rejected.
pub struct DirVfs {
    root: Dir,
    next_temporary: AtomicU64,
}

impl DirVfs {
    /// Opens an existing directory as the virtual filesystem root.
    ///
    /// # Errors
    ///
    /// Returns an error if the root does not exist or is not a directory.
    pub fn new(root: impl AsRef<Path>) -> io::Result<Self> {
        let root = Dir::open_ambient_dir(root, ambient_authority())?;
        Ok(Self {
            root,
            next_temporary: AtomicU64::new(0),
        })
    }

    /// Reads at most `max_bytes` of data from a regular file under this root.
    ///
    /// The limit applies to the bytes read, even if the file grows after it is opened.
    ///
    /// # Errors
    /// Returns [`io::ErrorKind::FileTooLarge`] if the file exceeds the limit, or
    /// an I/O error if the path is invalid, inaccessible, or fails to read.
    pub fn read_bounded(&self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        read_up_to(self.open_regular_file(path)?, max_bytes)
    }

    /// Reads exactly the requested prefix of a regular file under this root.
    ///
    /// The caller supplies the length within its resource budget. Bytes beyond
    /// the prefix are left unread.
    ///
    /// # Errors
    /// Returns an I/O error for an invalid or inaccessible path, or
    /// [`io::ErrorKind::UnexpectedEof`] if the file is shorter than the prefix.
    pub fn read_prefix(&self, path: &str, length: usize) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.open_regular_file(path)?
            .take(length as u64)
            .read_to_end(&mut bytes)?;
        if bytes.len() != length {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "file is shorter than the prefix",
            ));
        }
        Ok(bytes)
    }

    /// Lists regular files whose names end in `suffix` in virtual path order.
    ///
    /// Symbolic links and entries without valid UTF-8 virtual names are skipped.
    /// Exclusions are exact virtual directory paths under the mount.
    ///
    /// # Errors
    /// Returns an I/O error if a directory or entry cannot be inspected.
    pub fn files_with_suffix(&self, suffix: &str, excluded: &[&str]) -> io::Result<Vec<String>> {
        let mut directories = vec![String::new()];
        let mut files = Vec::new();
        while let Some(directory) = directories.pop() {
            let entries = if directory.is_empty() {
                self.root.entries()?
            } else {
                self.root.read_dir(&directory)?
            };
            for entry in entries {
                let entry = entry?;
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if !is_virtual_path(&name) {
                    continue;
                }
                let kind = entry.file_type()?;
                if !kind.is_dir() && !(kind.is_file() && name.ends_with(suffix)) {
                    continue;
                }
                let path = if directory.is_empty() {
                    name
                } else {
                    format!("{directory}/{name}")
                };
                if kind.is_file() {
                    files.push(path);
                } else if !excluded.contains(&path.as_str()) {
                    directories.push(path);
                }
            }
        }
        files.sort_unstable();
        Ok(files)
    }

    /// Creates or atomically replaces a regular file under this root.
    ///
    /// The destination directory must already exist. The new contents are synced in a
    /// temporary file in that directory before publication. The directory entry itself
    /// is not synced for power-loss recovery.
    ///
    /// # Errors
    /// Returns an I/O error for an invalid path, a symbolic link at the destination,
    /// or a failed write, sync, or rename. Before publication, the old file remains
    /// intact and the temporary file is removed if the directory permits cleanup.
    pub fn write_atomic(&self, path: &str, bytes: &[u8]) -> io::Result<()> {
        self.write_atomic_with(path, Publish::Replace, |file| file.write_all(bytes))
    }

    /// Atomically publishes a new regular file under this root.
    /// The destination directory must exist and support hard links. The new contents
    /// are synced before publication. An existing destination is left intact.
    ///
    /// # Errors
    /// Returns an I/O error for an invalid path, an existing destination, or a
    /// failure to write, sync, or publish the file.
    pub fn write_new_atomic(&self, path: &str, bytes: &[u8]) -> io::Result<()> {
        self.write_atomic_with(path, Publish::Create, |file| file.write_all(bytes))
    }

    fn write_atomic_with(
        &self,
        path: &str,
        publish: Publish,
        write: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> io::Result<()> {
        require_virtual_path(path)?;
        let (directory, name) = path.rsplit_once('/').unwrap_or((".", path));
        let directory = self.root.open_dir(directory)?;
        if matches!(publish, Publish::Replace) {
            match directory.symlink_metadata(name) {
                Ok(metadata) => require_regular_file(metadata.is_file())?,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }

        let (pending, file) = self.open_temporary(&directory, name)?;
        {
            let mut file = file;
            write(&mut file)?;
            file.sync_all()?;
        }
        match publish {
            Publish::Replace => pending.replace(name),
            Publish::Create => pending.link(name),
        }
    }

    fn open_temporary<'dir>(
        &self,
        directory: &'dir Dir,
        destination: &str,
    ) -> io::Result<(PendingWrite<'dir>, File)> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);

        for _ in 0..64 {
            let sequence = self.next_temporary.fetch_add(1, Ordering::Relaxed);
            let name = format!(".-{}-{sequence}", std::process::id());
            if name == destination {
                continue;
            }
            match directory.open_with(&name, &options) {
                Ok(file) => {
                    let pending = PendingWrite {
                        directory,
                        name,
                        published: false,
                    };
                    return Ok((pending, file));
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not reserve a temporary save file",
        ))
    }

    fn check_file_path(&self, path: &str) -> io::Result<()> {
        require_virtual_path(path)?;
        require_regular_file(self.root.metadata(path)?.is_file())
    }

    fn open_regular_file(&self, path: &str) -> io::Result<File> {
        self.check_file_path(path)?;
        let file = self.root.open(path)?;
        require_regular_file(file.metadata()?.is_file())?;
        Ok(file)
    }
}

enum Publish {
    Replace,
    Create,
}

struct PendingWrite<'dir> {
    directory: &'dir Dir,
    name: String,
    published: bool,
}

impl PendingWrite<'_> {
    fn replace(mut self, destination: &str) -> io::Result<()> {
        self.directory
            .rename(&self.name, self.directory, destination)?;
        self.published = true;
        Ok(())
    }

    fn link(self, destination: &str) -> io::Result<()> {
        // Drop unlinks the temporary name. The destination owns its own link on success.
        self.directory
            .hard_link(&self.name, self.directory, destination)
    }
}

impl Drop for PendingWrite<'_> {
    fn drop(&mut self) {
        if !self.published {
            let _ = self.directory.remove_file(&self.name);
        }
    }
}

impl Vfs for DirVfs {
    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        self.check_file_path(path)?;
        self.root.read(path)
    }
}

fn read_up_to(source: impl Read, max_bytes: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let probe_limit = (max_bytes as u64).saturating_add(1);
    source.take(probe_limit).read_to_end(&mut bytes)?;
    if bytes.len() > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            format!("file exceeds the {max_bytes}-byte limit"),
        ));
    }
    Ok(bytes)
}

fn require_virtual_path(path: &str) -> io::Result<()> {
    if !is_virtual_path(path) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a relative, slash-separated virtual path",
        ));
    }
    Ok(())
}

fn require_regular_file(is_file: bool) -> io::Result<()> {
    if !is_file {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "virtual path does not point to a regular file",
        ));
    }
    Ok(())
}

fn is_virtual_path(path: &str) -> bool {
    path.split('/').all(|component| {
        !component.is_empty()
            && component != "."
            && component != ".."
            && !component.contains(['\\', ':', '\0'])
    })
}

#[cfg(test)]
mod tests;
