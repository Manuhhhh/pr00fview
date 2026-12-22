//! Port: check one saved file with a tool.

use std::{path::Path, sync::atomic::AtomicBool};

use super::files::FileReader;
use crate::domain::diagnostic::Diagnostic;

pub trait Linter: Send + Sync {
    fn name(&self) -> &str;

    /// Whether this tool checks files like `file`. Runs nothing.
    fn handles(&self, file: &Path) -> bool;

    /// Call only after an explicit action, off the UI thread. `file` is relative to the
    /// workspace. Either every finding comes back, ordered by line, or an error.
    fn lint(
        &self,
        file: &Path,
        reader: &dyn FileReader,
        cancel: &AtomicBool,
    ) -> Result<Vec<Diagnostic>, String>;
}
