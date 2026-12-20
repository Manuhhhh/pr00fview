//! Verifies the liquid-sim contracts with the pinned Aeneas/Lean toolchain.
//!
//! This adapter supplies the fixture layout, the filesystem and the Aeneas/Lean runner.
//! Grading, freshness and the use case live in proofview-core.
//!
//! A run copies the trusted inputs into memory, stages them in a fresh temporary
//! directory next to a symlink to the trusted `.aeneas` toolchain, and runs
//! `verification/check.sh` there. Earlier runs and the project's `target/`
//! directory are never visible to it.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub use proofview_core::domain::verdict::{Diagnostics, Status, Verdict};
use proofview_core::{
    application::verify::{CheckPorts, ContractSpec, check_contracts},
    domain::freshness::Freshness,
    ports::files::FileReader,
};

use crate::{
    files::ProjectFiles,
    lean::{LeanEvidence, LeanScanner},
    runner::AeneasRunner,
};

pub const RUST_SOURCE: &str = "src/sim/grid_index.rs";
pub const LEAN_SPEC: &str = "verification/GridBounds.lean";
pub const CHECK_SCRIPT: &str = "verification/check.sh";
pub const EXTRACT_SCRIPT: &str = "verification/extract.sh";

/// Every file the check reads; changing any of them makes a run stale.
const INPUTS: [&str; 4] = [RUST_SOURCE, LEAN_SPEC, CHECK_SCRIPT, EXTRACT_SCRIPT];

/// A finished run. `verdicts` and `diagnostics` are owned public fields, as before the
/// core split; the freshness snapshot is private and stored once.
#[derive(Debug)]
pub struct Run {
    pub verdicts: Vec<Verdict>,
    pub diagnostics: Diagnostics,
    freshness: Freshness,
}

impl Run {
    /// Verdicts as observed now. Every verdict becomes `Stale` when any snapshotted
    /// input is missing or differs from `project`.
    pub fn verdicts_at(&self, project: &Path) -> Vec<Verdict> {
        let files = ProjectFiles::new(project);
        self.freshness
            .verdicts_against(&self.verdicts, |rel| files.read(Path::new(rel)).ok())
    }
}

/// Runs the check off the calling thread, so the consumer never blocks.
pub async fn check(project: PathBuf) -> Run {
    check_with(project, None).await
}

/// Like [`check`], but kills the check and its child processes after `timeout`.
/// A timed-out run fails every theorem and reports it in `diagnostics.error`.
/// Dropping the future does not stop a running check; only the timeout does.
pub async fn check_with(project: PathBuf, timeout: Option<Duration>) -> Run {
    smol::unblock(move || check_blocking_with(&project, timeout)).await
}

/// Snapshots `project`, runs `check.sh` in a fresh staging directory, and grades
/// every theorem named in the Lean spec.
pub fn check_blocking(project: &Path) -> Run {
    check_blocking_with(project, None)
}

/// Like [`check_blocking`], with an optional time limit on the check script.
///
/// When the snapshot cannot be taken (an unreadable input or a spec that is not UTF-8),
/// `verdicts` is empty and `diagnostics.error` names the cause. Check the error before
/// reading an empty list as "no theorems".
pub fn check_blocking_with(project: &Path, timeout: Option<Duration>) -> Run {
    let files = ProjectFiles::new(project);
    let scanner = LeanScanner;
    let backend = AeneasRunner::new(project).with_timeout(timeout);
    let evidence = LeanEvidence;
    let ports = CheckPorts {
        files: &files,
        scanner: &scanner,
        backend: &backend,
        evidence: &evidence,
    };
    let spec = ContractSpec {
        inputs: &INPUTS,
        lean_spec: LEAN_SPEC,
        // Failure details have always named the bare script, not its path.
        check_script: "check.sh",
    };
    let (verdicts, diagnostics, freshness) = check_contracts(&ports, &spec).into_parts();
    Run {
        verdicts,
        diagnostics,
        freshness,
    }
}
