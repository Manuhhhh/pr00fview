//! Theorem statements against their accepted baseline.
use pr00fview_core::application::{
    statements::{
        StatementCheck, accept_statement, accept_statements, check_statements, clear_statements,
        revoke_statement, undo_statements,
    },
    workspace::Target,
};
use std::path::{Path, PathBuf};
use verify_core::{baseline::FsBaseline, files::FsFiles, lean::LeanScanner};

/// The baseline key of a target: its Rust path relative to the workspace root.
pub(super) fn baseline_key(root: &Path, target: &Target) -> Result<PathBuf, String> {
    target
        .rust
        .strip_prefix(root)
        .map(Path::to_path_buf)
        .map_err(|_| format!("{} is outside the workspace", target.rust.display()))
}

/// Compares the target's theorem statements with the ones accepted in `root`.
pub(super) fn check_target_statements(
    root: &Path,
    target: &Target,
) -> Result<StatementCheck, String> {
    let key = baseline_key(root, target)?;
    check_statements(&FsFiles, &LeanScanner, &FsBaseline::new(root), target, &key)
}

/// Stores `check`'s snapshot as the accepted statements of the target.
pub(super) fn accept_target_statements(
    root: &Path,
    target: &Target,
    check: &StatementCheck,
) -> Result<(), String> {
    let key = baseline_key(root, target)?;
    accept_statements(&FsBaseline::new(root), &key, check)
}

/// Stores only `name` from `check`, unless the baseline changed since the check.
pub(super) fn accept_target_statement(
    root: &Path,
    target: &Target,
    check: &StatementCheck,
    name: &str,
) -> Result<(), String> {
    let key = baseline_key(root, target)?;
    accept_statement(&FsBaseline::new(root), &key, check, name)
}

/// Takes only `name` out of the accepted statements, unless the baseline changed since the check.
pub(super) fn revoke_target_statement(
    root: &Path,
    target: &Target,
    check: &StatementCheck,
    name: &str,
) -> Result<(), String> {
    let key = baseline_key(root, target)?;
    revoke_statement(&FsBaseline::new(root), &key, check, name)
}

/// Removes every accepted statement of the target, unless the baseline changed since the check.
pub(super) fn clear_target_statements(
    root: &Path,
    target: &Target,
    check: &StatementCheck,
) -> Result<(), String> {
    let key = baseline_key(root, target)?;
    clear_statements(&FsBaseline::new(root), &key, check)
}

/// Restores the statements accepted before the last acceptance of the target (one level).
pub(super) fn undo_target_statements(root: &Path, target: &Target) -> Result<(), String> {
    let key = baseline_key(root, target)?;
    undo_statements(&FsBaseline::new(root), &key)
}
