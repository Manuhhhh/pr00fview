//! What the review panel lists: declarations grouped by category. Pure: no I/O.
use std::path::{Path, PathBuf};

/// Kind of content a provider contributes. Declaration order is the tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Category {
    Tests,
    Effects,
    Refinements,
    Properties,
    Theorems,
}

/// How a declaration relates to the file under review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    /// Declared in the open file.
    DeclaredHere,
    /// Linked to the open file by an explicit rule.
    Explicit,
    /// Suggested only by a convention such as a shared file name. Never proof of a link.
    Possible,
    /// No known relation to the open file.
    Unlinked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Local declarations and known relations to the open file.
    File,
    /// Also declarations without a link.
    Project,
}

/// Provider, package root, relative path and local key (such as suite and case). `root` is
/// relative to the workspace and `path` to `root`, so `root.join(path)` is what the editor
/// opens. The line only navigates; it is not part of the identity.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Identity {
    pub provider: String,
    pub root: PathBuf,
    pub path: PathBuf,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declaration {
    pub identity: Identity,
    pub label: String,
    /// 1-based line to navigate to.
    pub line: usize,
    pub relation: Relation,
    /// Explicit source links, relative to the workspace. Empty unless the format declares them.
    pub links: Vec<PathBuf>,
}

impl Declaration {
    pub fn in_scope(&self, scope: Scope) -> bool {
        scope == Scope::Project || self.relation != Relation::Unlinked
    }
}

/// Per-project preference of one integration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Use what detection finds.
    #[default]
    Auto,
    /// Detection plus files the user pointed at.
    On,
    /// Never runs; wins over everything else.
    Off,
}

/// Relation of a declaration at `declaration_path` (workspace-relative) to `open_file`.
/// A shared name only suggests `Possible`; `Explicit` needs the open file in `links`.
pub fn relation(declaration_path: &Path, links: &[PathBuf], open_file: &Path) -> Relation {
    if declaration_path == open_file {
        return Relation::DeclaredHere;
    }
    if links.iter().any(|link| link == open_file) {
        return Relation::Explicit;
    }
    let same_dir = declaration_path.parent() == open_file.parent();
    let in_tests = declaration_path
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .any(|c| c.as_os_str() == "__tests__" || c.as_os_str() == "tests");
    match (base_name(declaration_path), base_name(open_file)) {
        (Some(a), Some(b)) if a == b && (same_dir || in_tests) => Relation::Possible,
        _ => Relation::Unlinked,
    }
}

/// File stem without a trailing `.test`, `.spec` or `.tla`: `counter.test.ts` -> `counter`.
fn base_name(path: &Path) -> Option<&str> {
    let stem = path.file_stem()?.to_str()?;
    let base = [".test", ".spec", ".tla"]
        .iter()
        .find_map(|suffix| stem.strip_suffix(suffix))
        .unwrap_or(stem);
    Some(base)
}
