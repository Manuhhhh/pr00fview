//! The explorer's file operations. Paths are relative to the project root; no operation
//! follows a symbolic link, overwrites an entry or removes anything permanently. Blocking.
use std::path::{Path, PathBuf};

use crate::domain::explorer::Done;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Something already has that name.
    Taken,
    Missing,
    /// The path leaves the project or goes through a symbolic link.
    Outside,
    IntoItself,
    /// The content is not what the operation left.
    Changed,
    /// The trash refused; nothing was deleted.
    NoTrash(String),
    /// The exact trash entry of a deletion cannot be identified.
    NoEntry,
    Io(String),
}

pub trait Explorer: Send + Sync {
    /// Folders without any file below them, which a file list cannot show.
    fn empty_folders(&self, root: &Path) -> Vec<PathBuf>;
    /// The absolute path of the real folder `path`, or of the root when it is empty.
    fn folder(&self, root: &Path, path: &Path) -> Result<PathBuf, Failure>;
    /// A new empty file or folder.
    fn create(&self, root: &Path, path: &Path, folder: bool) -> Result<Done, Failure>;
    /// Renames or moves `from` to exactly `to`.
    fn relocate(&self, root: &Path, from: &Path, to: &Path) -> Result<Done, Failure>;
    /// Moves `from` into the folder `into`, under a free name.
    fn move_into(&self, root: &Path, from: &Path, into: &Path) -> Result<Done, Failure>;
    /// Copies `source` into the folder `into`, under a free name.
    fn copy(&self, root: &Path, source: &Path, into: &Path) -> Result<Done, Failure>;
    /// Sends `path` to the system trash.
    fn trash(&self, root: &Path, path: &Path) -> Result<Done, Failure>;
    /// Takes a finished operation back.
    fn undo(&self, root: &Path, done: &Done) -> Result<(), Failure>;
}
