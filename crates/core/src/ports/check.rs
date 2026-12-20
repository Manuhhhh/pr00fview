//! Verification ports: run a proof check, and read its per-theorem evidence.
use crate::domain::{freshness::Snapshot, verdict::Diagnostics};

pub trait CheckBackend {
    /// Runs the check over an immutable snapshot. `Err` means the check could not run at all.
    fn check(&self, snapshot: &Snapshot, names: &[String]) -> Result<Diagnostics, String>;
}

pub trait EvidenceReader {
    /// Axiom evidence for `theorem` in the check's output. `Ok(None)` when no line names it;
    /// `Err` when the evidence is ambiguous or not in the expected format.
    fn evidence(&self, output: &str, theorem: &str) -> Result<Option<Vec<String>>, String>;
}
