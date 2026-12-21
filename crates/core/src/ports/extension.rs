//! What a review extension offers the panel. Reading only: running tools is a separate port.
use std::path::Path;

use crate::domain::panel::{Category, Declaration};

/// A provider failed to read; the message is shown as is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderError(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Discovery {
    pub declarations: Vec<Declaration>,
    /// Partial reading: dynamic cases, unsupported syntax.
    pub warnings: Vec<String>,
}

pub trait Provider: Send + Sync {
    fn id(&self) -> &str;
    fn category(&self) -> Category;
    /// Declarations for the open `file`, relative to the workspace.
    fn discover(&self, file: &Path) -> Result<Discovery, ProviderError>;
}
