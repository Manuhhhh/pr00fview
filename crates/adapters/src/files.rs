//! Filesystem adapters for the file port.
use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
};

use proofview_core::{
    application::save::{SaveError, save_file},
    ports::files::{FileLister, FileReader, FileWriter, is_skipped_dir},
};

/// Editor save: require a Rust file, and in workspace mode keep the resolved
/// parent inside the independently selected workspace root. Explicit file mode
/// has no workspace root but still applies the file restrictions.
pub fn save_rust_file(
    workspace: Option<&Path>,
    path: &Path,
    opened: &str,
    edited: &str,
) -> Result<(), SaveError> {
    if path.extension().is_none_or(|ext| ext != "rs") {
        return Err(SaveError::Write(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("refusing to save a non-Rust file: {}", path.display()),
        )));
    }
    save_existing(workspace, path, opened, edited)
}

/// Text documents selected from the explorer use the same atomic compare-before-write
/// as reviewed Rust, but always require a workspace boundary.
pub fn save_workspace_file(
    root: &Path,
    path: &Path,
    opened: &str,
    edited: &str,
) -> Result<(), SaveError> {
    save_existing(Some(root), path, opened, edited)
}

fn save_existing(
    workspace: Option<&Path>,
    path: &Path,
    opened: &str,
    edited: &str,
) -> Result<(), SaveError> {
    let name = path
        .file_name()
        .ok_or_else(|| SaveError::Write(io::Error::other("missing file name")))?;
    let meta = fs::symlink_metadata(path).map_err(SaveError::Unreadable)?;
    require_regular_file(path, &meta).map_err(SaveError::Write)?;

    if let Some(root) = workspace {
        let root = root.canonicalize().map_err(SaveError::Write)?;
        let parent = containing_dir(path)
            .canonicalize()
            .map_err(SaveError::Unreadable)?;
        if !parent.starts_with(&root) {
            return Err(SaveError::Write(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("refusing to save outside the workspace: {}", path.display()),
            )));
        }
        // Use the checked parent for both the comparison and the atomic replacement.
        // Do not resolve the leaf: the atomic writer checks it again before replacing it.
        let resolved = parent.join(name);
        save_file(&FsFiles, &resolved, opened, edited)
    } else {
        save_file(&FsFiles, path, opened, edited)
    }
}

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
        require_regular_file(path, &meta)?;
        let mut temp = tempfile::Builder::new()
            .prefix(".proofview-save-")
            .tempfile_in(containing_dir(path))?;
        temp.write_all(bytes)?;
        temp.as_file().set_permissions(meta.permissions())?;
        temp.as_file().sync_all()?;
        // `persist` renames; on failure the temp file is removed when the error drops.
        temp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }
}

fn require_regular_file(path: &Path, meta: &fs::Metadata) -> io::Result<()> {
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
    Ok(())
}

fn containing_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

impl FileLister for FsFiles {
    fn list(&self, dir: &Path, extension: &str, recursive: bool) -> io::Result<Vec<PathBuf>> {
        let mut found = Vec::new();
        collect(dir, extension, recursive, false, &mut found)?;
        found.sort();
        Ok(found)
    }

    fn list_project(&self, dir: &Path, extension: &str) -> io::Result<Vec<PathBuf>> {
        let mut found = Vec::new();
        collect(dir, extension, true, true, &mut found)?;
        found.sort();
        Ok(found)
    }
}

fn collect(
    dir: &Path,
    extension: &str,
    recursive: bool,
    prune: bool,
    out: &mut Vec<PathBuf>,
) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        // `DirEntry::file_type` does not follow symlinks, so links are skipped.
        let kind = entry.file_type()?;
        if kind.is_dir() && recursive {
            if !(prune && is_skipped_dir(&entry.file_name())) {
                collect(&path, extension, recursive, prune, out)?;
            }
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
