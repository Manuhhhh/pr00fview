//! Filesystem adapters for the file port.
use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
};

use proofview_core::ports::files::{FileLister, FileReader, FileWriter};

/// Reads paths exactly as given, such as CLI inputs.
#[derive(Debug, Clone, Copy, Default)]
pub struct FsFiles;

impl FileReader for FsFiles {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        fs::read(path)
    }
}

/// Atomic replacement: the new content goes to a temp file in the same directory, is
/// synced, takes the permissions of the old file and is renamed over it. A failure at any
/// step drops (removes) the temp file and leaves the original untouched. Never creates a
/// file and never writes through a symlink.
impl FileWriter for FsFiles {
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let meta = fs::symlink_metadata(path)?;
        if meta.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("refusing to write through a symlink: {}", path.display()),
            ));
        }
        if !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("not a regular file: {}", path.display()),
            ));
        }
        let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
        let mut temp = tempfile::Builder::new()
            .prefix(".proofview-save-")
            .tempfile_in(dir.unwrap_or_else(|| Path::new(".")))?;
        temp.write_all(bytes)?;
        temp.as_file().set_permissions(meta.permissions())?;
        temp.as_file().sync_all()?;
        // `persist` renames; on failure the temp file is removed when the error drops.
        temp.persist(path).map_err(|e| e.error)?;
        Ok(())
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
