//! Grading policy for proof evidence, and classification of every theorem in a run.
use super::symbols::is_simple_name;

/// Axioms the kernel relies on; any other axiom fails the theorem.
pub const ADMITTED_AXIOMS: [&str; 3] = ["propext", "Classical.choice", "Quot.sound"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Proved,
    HasSorry,
    Failed,
    Stale,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub theorem: String,
    pub status: Status,
    /// Cause for `Failed` and `Stale`; empty otherwise.
    pub detail: String,
    /// Axioms reported by `#print axioms`, transitively.
    pub axioms: Vec<String>,
}

/// What a check process reported. Filled by an adapter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Diagnostics {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    /// Run-level failure: the snapshot, staging, or process start failed.
    pub error: Option<String>,
}

impl Diagnostics {
    pub fn error(message: String) -> Self {
        Self {
            error: Some(message),
            ..Self::default()
        }
    }
}

/// Grades every name from a finished check. Checks run in this order: name validity,
/// process outcome, then evidence. `evidence` returns `Ok(None)` when no evidence names
/// the theorem, and `Err` when the evidence is ambiguous or malformed.
pub fn classify(
    names: &[String],
    exit_code: Option<i32>,
    script: &str,
    evidence: impl Fn(&str) -> Result<Option<Vec<String>>, String>,
) -> Vec<Verdict> {
    let process_detail = process_detail(script, exit_code);
    names
        .iter()
        .map(|name| {
            if !is_simple_name(name) {
                return failed(name, "invalid theorem name; not checked");
            }
            if let Some(detail) = &process_detail {
                return failed(name, detail.as_str());
            }
            match evidence(name) {
                Ok(None) => failed(name, "no #print axioms evidence in Lean output"),
                Ok(Some(axioms)) => grade(name, axioms),
                Err(detail) => failed(name, detail),
            }
        })
        .collect()
}

fn process_detail(script: &str, exit_code: Option<i32>) -> Option<String> {
    match exit_code {
        Some(0) => None,
        Some(code) => Some(format!("{script} exited with {code}")),
        None => Some(format!("{script} was terminated by a signal")),
    }
}

/// A theorem is `HasSorry` if `sorryAx` is among its axioms, `Proved` if every
/// axiom is admitted, and `Failed` otherwise.
pub fn grade(name: &str, axioms: Vec<String>) -> Verdict {
    let foreign: Vec<&str> = axioms
        .iter()
        .map(String::as_str)
        .filter(|a| !ADMITTED_AXIOMS.contains(a))
        .collect();
    let (status, detail) = if axioms.iter().any(|a| a == "sorryAx") {
        (Status::HasSorry, String::new())
    } else if foreign.is_empty() {
        (Status::Proved, String::new())
    } else {
        (
            Status::Failed,
            format!("axioms not admitted: {}", foreign.join(", ")),
        )
    };
    Verdict {
        theorem: name.to_string(),
        status,
        detail,
        axioms,
    }
}

pub fn failed(theorem: &str, detail: impl Into<String>) -> Verdict {
    Verdict {
        theorem: theorem.to_string(),
        status: Status::Failed,
        detail: detail.into(),
        axioms: Vec::new(),
    }
}
