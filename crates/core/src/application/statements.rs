//! Use cases: compare a target's theorem statements with the accepted ones, and accept them.
use std::path::Path;

use super::workspace::Target;

use crate::{
    domain::statement::{
        StatementReport, accept_theorem, compare_statements, revoke_theorem, snapshot,
    },
    ports::{analysis::TheoremScanner, files::FileReader, statements::StatementBaseline},
};

/// What a check found. Holds the snapshot it compared so that accepting stores exactly that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementCheck {
    /// Current theorem names, parallel to `report.theorems`.
    pub names: Vec<String>,
    pub report: StatementReport,
    /// Accepted names not found while a file was read only in part: they may be past the
    /// stop, so they are not reported as removed.
    pub unconfirmed: Vec<String>,
    /// The `(name, normalized statement)` pairs of the current theorems.
    pub snapshot: Vec<(String, String)>,
    /// The baseline that was compared; `None` when nothing was accepted yet. Accepting one
    /// theorem refuses to write when the stored baseline is no longer this.
    pub baseline: Option<Vec<(String, String)>>,
    /// The last acceptance can be undone.
    pub can_undo: bool,
}

/// Compares every theorem in the target's Lean files (linked to a function or not) with the
/// baseline stored under `key`. An unreadable Lean file or baseline is an error with its
/// reason, never an unchanged report.
pub fn check_statements(
    files: &dyn FileReader,
    theorems: &dyn TheoremScanner,
    store: &dyn StatementBaseline,
    target: &Target,
    key: &Path,
) -> Result<StatementCheck, String> {
    let mut found = Vec::new();
    let mut stopped = false;
    for path in &target.lean {
        let bytes = files
            .read(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let text = String::from_utf8(bytes)
            .map_err(|_| format!("{}: stream did not contain valid UTF-8", path.display()))?;
        let scan = theorems.scan(&text);
        stopped |= scan.unsupported.iter().any(|u| u.stops);
        found.extend(scan.theorems);
    }
    let baseline = store.load(key)?;
    let can_undo = store.has_previous(key)?;
    let mut report = compare_statements(baseline.as_deref(), &found);
    let unconfirmed = if stopped {
        std::mem::take(&mut report.removed)
    } else {
        Vec::new()
    };
    Ok(StatementCheck {
        names: found.iter().map(|t| t.name.clone()).collect(),
        report,
        unconfirmed,
        snapshot: snapshot(&found),
        baseline,
        can_undo,
    })
}

/// Stores exactly the snapshot `check` compared; never reads the files again, so what is
/// accepted is what the user saw. Unconfirmed entries were not seen, so they are kept.
pub fn accept_statements(
    store: &dyn StatementBaseline,
    key: &Path,
    check: &StatementCheck,
) -> Result<(), String> {
    let mut entries = check.snapshot.clone();
    entries.extend(
        check
            .baseline
            .iter()
            .flatten()
            .filter(|(name, _)| check.unconfirmed.contains(name))
            .cloned(),
    );
    store.save(key, &entries)
}

/// Accepts only `name`: the stored baseline with that one entry replaced, added or dropped,
/// using the snapshot `check` compared. Reloads the baseline first and refuses, writing
/// nothing, when it is no longer the one `check` compared. Goes through `save`, so the
/// previous baseline is kept and the undo covers it.
pub fn accept_statement(
    store: &dyn StatementBaseline,
    key: &Path,
    check: &StatementCheck,
    name: &str,
) -> Result<(), String> {
    ensure_unchanged(store, key, check)?;
    if check.unconfirmed.iter().any(|n| n == name) {
        return Err(format!(
            "{name} puede estar después de donde paró la lectura; no se puede quitar"
        ));
    }
    let entries = accept_theorem(check.baseline.as_deref(), &check.snapshot, name)?;
    store.save(key, &entries)
}

/// Takes only `name` out of the accepted baseline. Same refusal as `accept_statement` when the
/// stored baseline is no longer the one `check` compared. Goes through `save`, so the previous
/// baseline is kept and the undo covers it.
pub fn revoke_statement(
    store: &dyn StatementBaseline,
    key: &Path,
    check: &StatementCheck,
    name: &str,
) -> Result<(), String> {
    ensure_unchanged(store, key, check)?;
    let entries = revoke_theorem(check.baseline.as_deref(), name)?;
    store.save(key, &entries)
}

/// Removes every acceptance, leaving the target with no baseline. Same refusal as
/// `accept_statement` when the stored baseline changed; an error when there is none to remove.
/// The store keeps what it removed, so the undo covers it.
pub fn clear_statements(
    store: &dyn StatementBaseline,
    key: &Path,
    check: &StatementCheck,
) -> Result<(), String> {
    ensure_unchanged(store, key, check)?;
    if check.baseline.is_none() {
        return Err("no hay aceptaciones que quitar".into());
    }
    store.clear(key)
}

fn ensure_unchanged(
    store: &dyn StatementBaseline,
    key: &Path,
    check: &StatementCheck,
) -> Result<(), String> {
    if store.load(key)? != check.baseline {
        return Err("la base cambió desde la comprobación; vuelve a comprobar".into());
    }
    Ok(())
}

/// Restores the baseline the last acceptance replaced (one level).
pub fn undo_statements(store: &dyn StatementBaseline, key: &Path) -> Result<(), String> {
    store.undo(key)
}
