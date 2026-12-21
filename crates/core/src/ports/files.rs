//! File port. Adapters decide what a path is relative to.
use std::{
    io,
    path::{Path, PathBuf},
};

pub trait FileReader {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;
}

pub trait FileLister {
    /// Files with `extension` (no dot) below `dir`, sorted. Direct children only unless
    /// `recursive`. Symlinks are not followed. A missing `dir` is a `NotFound` error.
    fn list(&self, dir: &Path, extension: &str, recursive: bool) -> io::Result<Vec<PathBuf>>;

    /// Like a recursive `list`, but skips hidden directories and build output (`target`),
    /// for folders that follow no layout convention. Adapters may prune while walking.
    fn list_project(&self, dir: &Path, extension: &str) -> io::Result<Vec<PathBuf>> {
        let mut found = self.list(dir, extension, true)?;
        found.retain(|path| {
            let inside = path.strip_prefix(dir).unwrap_or(path);
            !inside
                .parent()
                .into_iter()
                .flat_map(Path::components)
                .any(|c| is_skipped_dir(c.as_os_str()))
        });
        Ok(found)
    }
}

/// Directories `list_project` never enters: hidden ones and Cargo build output.
pub fn is_skipped_dir(name: &std::ffi::OsStr) -> bool {
    name == "target" || name.as_encoded_bytes().starts_with(b".")
}

pub trait FileWriter {
    /// Replaces the content of the existing file at `path` with `bytes`. Adapters decide how:
    /// an interrupted write must leave the old content intact. A missing file is an error.
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
}
