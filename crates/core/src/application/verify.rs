//! Use case: snapshot the contract inputs, run the proof check once, and grade every theorem.
use std::{path::Path, str};

use crate::{
    domain::{
        freshness::{Freshness, Snapshot},
        verdict::{Diagnostics, Verdict, classify, failed},
    },
    ports::{
        analysis::TheoremScanner,
        check::{CheckBackend, EvidenceReader},
        files::FileReader,
    },
};

/// What a check reads. The adapter that knows the project layout supplies it.
pub struct ContractSpec<'a> {
    /// Project-relative paths snapshotted on every run.
    pub inputs: &'a [&'a str],
    /// The Lean spec, one of `inputs`. Its theorem names are the ones graded.
    pub lean_spec: &'a str,
    /// Name of the check script, used in failure details.
    pub check_script: &'a str,
}

pub struct CheckPorts<'a> {
    pub files: &'a dyn FileReader,
    pub scanner: &'a dyn TheoremScanner,
    pub backend: &'a dyn CheckBackend,
    pub evidence: &'a dyn EvidenceReader,
}

#[derive(Debug)]
pub struct Run {
    /// Verdicts as observed when the check ran.
    pub verdicts: Vec<Verdict>,
    pub diagnostics: Diagnostics,
    freshness: Freshness,
}

impl Run {
    /// Verdicts as observed now. Each becomes `Stale` when a snapshotted input is missing or
    /// changed; the snapshot verdicts in `self.verdicts` never change.
    pub fn verdicts_against(&self, observe: impl Fn(&str) -> Option<Vec<u8>>) -> Vec<Verdict> {
        self.freshness.verdicts_against(&self.verdicts, observe)
    }

    /// Splits the run into owned parts, each stored once. The freshness part stays opaque.
    pub fn into_parts(self) -> (Vec<Verdict>, Diagnostics, Freshness) {
        (self.verdicts, self.diagnostics, self.freshness)
    }
}

pub fn check_contracts(ports: &CheckPorts, spec: &ContractSpec) -> Run {
    let (snapshot, names) = match read_snapshot(ports, spec) {
        Ok(read) => read,
        Err(error) => {
            return Run {
                verdicts: Vec::new(),
                diagnostics: Diagnostics::error(error),
                freshness: Freshness::new(Vec::new()),
            };
        }
    };
    let (verdicts, diagnostics) = match ports.backend.check(&snapshot, &names) {
        Ok(diagnostics) => {
            let output = format!("{}\n{}", diagnostics.stdout, diagnostics.stderr);
            let verdicts = classify(&names, diagnostics.exit_code, spec.check_script, |name| {
                ports.evidence.evidence(&output, name)
            });
            (verdicts, diagnostics)
        }
        Err(error) => (
            names.iter().map(|n| failed(n, error.clone())).collect(),
            Diagnostics::error(error),
        ),
    };
    Run {
        verdicts,
        diagnostics,
        freshness: Freshness::new(snapshot),
    }
}

fn read_snapshot(
    ports: &CheckPorts,
    spec: &ContractSpec,
) -> Result<(Snapshot, Vec<String>), String> {
    let snapshot: Snapshot = spec
        .inputs
        .iter()
        .map(|&rel| {
            ports
                .files
                .read(Path::new(rel))
                .map(|bytes| (rel.to_string(), bytes))
                .map_err(|e| format!("cannot read {rel}: {e}"))
        })
        .collect::<Result<_, _>>()?;
    let spec_bytes = snapshot
        .iter()
        .find(|(rel, _)| rel.as_str() == spec.lean_spec)
        .map(|(_, bytes)| bytes.as_slice())
        .ok_or_else(|| format!("{} is not a snapshot input", spec.lean_spec))?;
    let text =
        str::from_utf8(spec_bytes).map_err(|e| format!("{} is not UTF-8: {e}", spec.lean_spec))?;
    let names = ports
        .scanner
        .theorems(text)
        .into_iter()
        .map(|t| t.name)
        .collect();
    Ok((snapshot, names))
}
