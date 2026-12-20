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
