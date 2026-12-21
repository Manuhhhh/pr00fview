//! What a review extension offers the panel. Reading only: running tools is a separate port.
use std::path::{Path, PathBuf};

use crate::{
    domain::panel::{Category, Declaration},
    ports::files::FileReader,
};

/// A provider failed to read; the message is shown as is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderError(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Discovery {
    pub declarations: Vec<Declaration>,
    /// Partial reading: dynamic cases, unsupported syntax.
    pub warnings: Vec<String>,
}

/// Workspace files known without reading any of them. `files` are relative to `root`.
#[derive(Debug, Clone, Copy)]
pub struct Inventory<'a> {
    pub root: &'a Path,
    pub files: &'a [PathBuf],
}

/// Where a provider applies: a package root and why it was detected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detection {
    /// Package root, relative to the workspace.
    pub root: PathBuf,
    /// Shown to the user: the signal that matched, or why it was added by hand.
    pub reason: String,
    /// Files the provider will read, relative to the workspace. May be empty.
    pub files: Vec<PathBuf>,
}

pub trait Provider: Send + Sync {
    fn id(&self) -> &str;
    fn category(&self) -> Category;
    /// Applicable package roots, found from the inventory's file names. It may read small
    /// manifests below `inventory.root` (such as `package.json`) but never starts a process or
    /// walks the project. Callers run it off the UI thread.
    fn detect(&self, inventory: &Inventory) -> Result<Vec<Detection>, ProviderError>;
    /// Declarations for the open `file` (relative to the workspace) within one detection.
    /// `reader` gives saved text.
    fn discover(
        &self,
        detection: &Detection,
        file: &Path,
        reader: &dyn FileReader,
    ) -> Result<Discovery, ProviderError>;
}
