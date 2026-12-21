//! Non-proof execution evidence and pure rules for displaying it.
use std::{collections::HashMap, path::PathBuf};

use super::panel::{Declaration, Identity};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRequest {
    /// Absolute path of the workspace selected by the caller.
    pub workspace: PathBuf,
    /// Provider, workspace-relative package root and package-relative file path.
    /// The local key is ignored: execution targets the whole file or model.
    pub file: Identity,
    /// All discovered declarations in scope, including duplicates and hidden rows.
    pub rows: Vec<Declaration>,
}

/// Evidence from a test or model checker, never a Lean proof verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Passed,
    Failed,
    Skipped,
    Pending,
    Counterexample,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub status: Status,
    pub detail: String,
    /// Ordered counterexample steps, when available.
    pub trace: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowOutcome {
    pub identity: Identity,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReport {
    /// File or model result; never used as evidence for individual rows.
    pub summary: String,
    pub diagnostics: Vec<String>,
    pub rows: Vec<RowOutcome>,
    /// Opaque snapshot of inputs, configuration, provider and toolchain, or
    /// `None` if the adapter cannot establish what was executed.
    pub fingerprint: Option<String>,
}

impl RunReport {
    /// A dirty draft or unknown inputs make a previous report stale without
    /// changing its original evidence. Pass `None` if fingerprinting failed.
    pub fn is_current(&self, current: Option<&str>, dirty: bool) -> bool {
        !dirty
            && current
                .is_some_and(|now| !now.is_empty() && self.fingerprint.as_deref() == Some(now))
    }
}

/// Match outcomes already scoped by the adapter to this exact file. A nonempty
/// local key must appear exactly once on each side. Return rows in declaration
/// order, omitting unmatched or ambiguous results on either side.
pub fn attribute_rows(request: &RunRequest, outcomes: Vec<(String, Outcome)>) -> Vec<RowOutcome> {
    let rows = request.rows.iter().filter(|row| {
        row.identity.provider == request.file.provider
            && row.identity.root == request.file.root
            && row.identity.path == request.file.path
    });
    let mut unique = HashMap::<&str, bool>::new();
    for row in rows.clone() {
        let key = row.identity.key.as_str();
        unique
            .entry(key)
            .and_modify(|one| *one = false)
            .or_insert(true);
        if request.file.provider == "vitest"
            && let Some(base) = vitest_duplicate_base(key, &row.label)
        {
            // Discovery's suffix distinguishes catalog rows, not reporter cases.
            unique.insert(key, false);
            unique.insert(base, false);
        }
    }
    let mut reported = HashMap::new();
    for (key, outcome) in outcomes {
        reported
            .entry(key)
            .and_modify(|one| *one = None)
            .or_insert(Some(outcome));
    }
    rows.filter_map(|row| {
        let key = row.identity.key.as_str();
        if key.is_empty() || unique.get(key) != Some(&true) {
            return None;
        }
        Some(RowOutcome {
            identity: row.identity.clone(),
            outcome: reported.remove(key).flatten()?,
        })
    })
    .collect()
}

fn vitest_duplicate_base<'a>(key: &'a str, label: &str) -> Option<&'a str> {
    let (base, suffix) = key.rsplit_once(" #")?;
    let number = suffix.parse::<usize>().ok()?;
    if number < 2 || number.to_string() != suffix {
        return None;
    }
    // The label is the literal case title, without suite names or synthetic
    // suffixes. Preserve literal titles such as "example #2".
    (base == label
        || base
            .strip_suffix(label)
            .is_some_and(|suite| suite.ends_with(" > ")))
    .then_some(base)
}
