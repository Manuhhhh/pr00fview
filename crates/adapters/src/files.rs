//! Filesystem adapters for the file port.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

use proofview_core::ports::files::{FileLister, FileReader};

/// Reads paths exactly as given, such as CLI inputs.
#[derive(Debug, Clone, Copy, Default)]
pub struct FsFiles;

impl FileReader for FsFiles {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        fs::read(path)
    }
}

impl FileLister for FsFiles {
    fn list(&self, dir: &Path, extension: &str, recursive: bool) -> io::Result<Vec<PathBuf>> {
        let mut found = Vec::new();
        collect(dir, extension, recursive, &mut found)?;
        found.sort();
        Ok(found)
    }
}

fn collect(dir: &Path, extension: &str, recursive: bool, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        // `DirEntry::file_type` does not follow symlinks, so links are skipped.
        let kind = entry.file_type()?;
        if kind.is_dir() && recursive {
            collect(&path, extension, recursive, out)?;
        } else if kind.is_file() && path.extension().is_some_and(|e| e == extension) {
            out.push(path);
        }
    }
    Ok(())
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
