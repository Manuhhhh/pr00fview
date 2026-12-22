//! Unsaved edits kept between runs, so closing the window loses nothing. Every method blocks.
use std::{
    io,
    path::{Path, PathBuf},
};

/// An edited file that was not saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsaved {
    pub path: PathBuf,
    /// The text on disk the edit started from: saving still checks against it.
    pub baseline: String,
    pub text: String,
}

pub trait Drafts: Send + Sync {
    /// The drafts kept for the workspace at `root`.
    fn load(&self, root: &Path) -> io::Result<Vec<Unsaved>>;
    /// Replaces what is kept for `root`; no drafts removes it.
    fn save(&self, root: &Path, drafts: &[Unsaved]) -> io::Result<()>;
}
