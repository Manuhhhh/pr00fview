//! Filesystem adapters for the file port.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

use proofview_core::ports::files::FileReader;

/// Reads paths exactly as given, such as CLI inputs.
#[derive(Debug, Clone, Copy, Default)]
pub struct FsFiles;

impl FileReader for FsFiles {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        fs::read(path)
    }
}

/// Reads paths relative to a project root.
#[derive(Debug, Clone)]
pub struct ProjectFiles {
    root: PathBuf,
}

impl ProjectFiles {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl FileReader for ProjectFiles {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        fs::read(self.root.join(path))
    }
}
