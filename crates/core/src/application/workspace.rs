//! Use case: find the Rust files of a workspace and the Lean specs that may state their contracts.
use std::{
    io,
    path::{Path, PathBuf},
};

use crate::ports::files::FileLister;

/// One Rust file to review, with the Lean files searched for its contracts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub rust: PathBuf,
    pub lean: Vec<PathBuf>,
    /// Aeneas module that qualifies the file's function names in Lean.
    pub module: String,
}

/// Convention: Rust files live in `<root>/src/**/*.rs`, Lean specs directly in
/// `<root>/verification/*.lean`. Every Rust file is a target and searches all specs.
/// A folder without Rust files in `src` still opens as a plain code workspace: every Rust
/// file below it (but not in hidden or `target` directories) is a target. Verification
/// inputs are optional; their absence only disables verification, not browsing or editing.
/// The module is the file stem, or the directory name for `mod.rs`.
pub fn discover(lister: &dyn FileLister, root: &Path) -> io::Result<Vec<Target>> {
    let mut rust = list_or_empty(lister, &root.join("src"), "rs", true)?;
    if rust.is_empty() {
        rust = lister.list_project(root, "rs")?;
    }
    if rust.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no Rust files under {}", root.display()),
        ));
    }
    let lean = list_or_empty(lister, &root.join("verification"), "lean", false)?;
    Ok(rust
        .into_iter()
        .map(|rust| Target {
            module: module_name(&rust),
            lean: lean.clone(),
            rust,
        })
        .collect())
}

fn list_or_empty(
    lister: &dyn FileLister,
    dir: &Path,
    extension: &str,
    recursive: bool,
) -> io::Result<Vec<PathBuf>> {
    match lister.list(dir, extension, recursive) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        other => other,
    }
}

fn module_name(rust: &Path) -> String {
    let stem = rust.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let named = if stem == "mod" {
        rust.parent()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            .unwrap_or(stem)
    } else {
        stem
    };
    named.to_owned()
}
