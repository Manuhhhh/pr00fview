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

/// The outcome of one theorem. Built only by the rules of this module, so a status cannot
/// be written by hand:
///
/// ```compile_fail,E0451
/// use pr00fview_core::domain::verdict::{Status, Verdict};
/// let forged = Verdict {
///     theorem: "t".into(),
///     status: Status::Proved,
///     detail: String::new(),
///     axioms: Vec::new(),
/// };
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    theorem: String,
    status: Status,
    /// Cause for `Failed` and `Stale`; empty otherwise.
    detail: String,
    /// Axioms reported by `#print axioms`, transitively.
    axioms: Vec<String>,
}

impl Verdict {
    pub fn theorem(&self) -> &str {
        &self.theorem
    }

    pub fn status(&self) -> Status {
        self.status
    }

    pub fn detail(&self) -> &str {
        &self.detail
    }

    pub fn axioms(&self) -> &[String] {
        &self.axioms
    }

    /// The same evidence, no longer current because of `detail`.
    pub fn stale(&self, detail: impl Into<String>) -> Self {
        Self {
            status: Status::Stale,
            detail: detail.into(),
            ..self.clone()
        }
    }

    /// Rebuilds a stored verdict, only when the grading rule reproduces it from its axioms.
    /// A stale verdict is never restored.
    pub fn restore(
        theorem: String,
        status: Status,
        detail: String,
        axioms: Vec<String>,
    ) -> Result<Self, String> {
        let stored = Self {
            theorem,
            status,
            detail,
            axioms,
        };
        match stored.status {
            Status::Stale => Err("stale verdict".into()),
            Status::Failed if stored.axioms.is_empty() => {
                if stored.detail.is_empty() {
                    Err(format!("{}: failed without a cause", stored.theorem))
                } else {
                    Ok(stored)
                }
            }
            _ => {
                if grade(&stored.theorem, stored.axioms.clone()) == stored {
                    Ok(stored)
                } else {
                    Err(format!("{}: contradicts the grading rule", stored.theorem))
                }
            }
        }
    }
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
