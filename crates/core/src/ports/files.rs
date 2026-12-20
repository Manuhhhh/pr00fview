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
}

pub trait FileWriter {
    /// Replaces the content of the existing file at `path` with `bytes`. Adapters decide how:
    /// an interrupted write must leave the old content intact. A missing file is an error.
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
}
