//! Verifies the liquid-sim contracts with the pinned Aeneas/Lean toolchain.
//!
//! A run copies the trusted inputs into memory, stages them in a fresh temporary
//! directory next to a symlink to the trusted `.aeneas` toolchain, and runs
//! `verification/check.sh` there. Earlier runs and the project's `target/`
//! directory are never visible to it.

use std::{
    fs,
    io::{self, Write},
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Mutex, PoisonError},
};

use tempfile::TempDir;

use crate::lean;

pub const RUST_SOURCE: &str = "src/sim/grid_index.rs";
pub const LEAN_SPEC: &str = "verification/GridBounds.lean";
pub const CHECK_SCRIPT: &str = "verification/check.sh";
pub const EXTRACT_SCRIPT: &str = "verification/extract.sh";

/// Every file the check reads; changing any of them makes a run stale.
const INPUTS: [&str; 4] = [RUST_SOURCE, LEAN_SPEC, CHECK_SCRIPT, EXTRACT_SCRIPT];
/// Axioms the kernel relies on; any other axiom fails the theorem.
const ADMITTED_AXIOMS: [&str; 3] = ["propext", "Classical.choice", "Quot.sound"];
/// Held while staged files are open for writing and while the child starts.
/// A child forked by another run in that window would inherit the open write
/// descriptor, and `exec` of the staged script would fail with ETXTBSY.
static SPAWN_LOCK: Mutex<()> = Mutex::new(());

type Snapshot = Vec<(&'static str, Vec<u8>)>;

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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Diagnostics {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    /// Run-level failure: the snapshot, staging, or process start failed.
    pub error: Option<String>,
}

impl Diagnostics {
    fn error(message: String) -> Self {
        Self {
            error: Some(message),
            ..Self::default()
        }
    }
}

#[derive(Debug)]
pub struct Run {
    pub verdicts: Vec<Verdict>,
    pub diagnostics: Diagnostics,
    inputs: Snapshot,
}

impl Run {
    /// Verdicts as observed now. Every verdict becomes `Stale` when any snapshotted
    /// input is missing or differs from `project`.
    pub fn verdicts_at(&self, project: &Path) -> Vec<Verdict> {
        let Some(changed) = self
            .inputs
            .iter()
            .find(|(rel, bytes)| !fs::read(project.join(rel)).is_ok_and(|now| now == *bytes))
        else {
            return self.verdicts.clone();
        };
        self.verdicts
            .iter()
            .map(|v| Verdict {
                status: Status::Stale,
                detail: format!("input changed since snapshot: {}", changed.0),
                ..v.clone()
            })
            .collect()
    }
}

/// Runs the check off the calling thread, so the consumer never blocks.
pub async fn check(project: PathBuf) -> Run {
    smol::unblock(move || check_blocking(&project)).await
}

/// Snapshots `project`, runs `check.sh` in a fresh staging directory, and grades
/// every theorem named in the Lean spec.
pub fn check_blocking(project: &Path) -> Run {
    let (inputs, names) = match snapshot(project) {
        Ok(read) => read,
        Err(error) => {
            return Run {
                verdicts: Vec::new(),
                diagnostics: Diagnostics::error(error),
                inputs: Vec::new(),
            };
        }
    };
    let (verdicts, diagnostics) = match run_staged(project, &inputs, &names) {
        Ok(diagnostics) => (classify(&names, &diagnostics), diagnostics),
        Err(error) => (
            names.iter().map(|n| failed(n, error.clone())).collect(),
            Diagnostics::error(error),
        ),
    };
    Run {
        verdicts,
        diagnostics,
        inputs,
    }
}

fn snapshot(project: &Path) -> Result<(Snapshot, Vec<String>), String> {
    let inputs: Snapshot = INPUTS
        .iter()
        .map(|&rel| {
            fs::read(project.join(rel))
                .map(|bytes| (rel, bytes))
                .map_err(|e| format!("cannot read {rel}: {e}"))
        })
        .collect::<Result<_, _>>()?;
    let (_, spec) = inputs
        .iter()
        .find(|(rel, _)| *rel == LEAN_SPEC)
        .expect("LEAN_SPEC is listed in INPUTS");
    let text = std::str::from_utf8(spec).map_err(|e| format!("{LEAN_SPEC} is not UTF-8: {e}"))?;
    // Only the names are reused from the scanner; statements and proofs are not.
    let names = lean::parse_theorems(text)
        .into_iter()
        .map(|t| t.name)
        .collect();
    Ok((inputs, names))
}

fn run_staged(project: &Path, inputs: &Snapshot, names: &[String]) -> Result<Diagnostics, String> {
    let aeneas = fs::canonicalize(project.join(".aeneas"))
        .map_err(|e| format!("trusted .aeneas unavailable: {e}"))?;
    if !aeneas.is_dir() {
        return Err(format!(
            "trusted .aeneas is not a directory: {}",
            aeneas.display()
        ));
    }
    let (staging, child) = start_check(inputs, names, &aeneas)?;
    let output = child
        .wait_with_output()
        .map_err(|e| format!("waiting for {CHECK_SCRIPT} failed: {e}"))?;
    drop(staging);
    Ok(Diagnostics {
        exit_code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        error: None,
    })
}

/// Stages the snapshot and spawns the check. The staging directory must outlive
/// the child, so it is returned alongside it.
fn start_check(
    inputs: &Snapshot,
    names: &[String],
    aeneas: &Path,
) -> Result<(TempDir, Child), String> {
    let _spawn = SPAWN_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let staging = stage(inputs, names, aeneas).map_err(|e| format!("staging failed: {e}"))?;
    let child = Command::new(staging.path().join(CHECK_SCRIPT))
        .current_dir(staging.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not start {CHECK_SCRIPT}: {e}"))?;
    Ok((staging, child))
}

/// Writes the snapshot into a fresh directory. The only change to the Lean spec is
/// appended `#print axioms` lines, and only in this copy.
fn stage(inputs: &Snapshot, names: &[String], aeneas: &Path) -> io::Result<TempDir> {
    let dir = tempfile::Builder::new()
        .prefix("proofview-verify-")
        .tempdir()?;
    let root = dir.path();
    let evidence: String = names
        .iter()
        .filter(|n| is_simple_name(n))
        .map(|n| format!("#print axioms {n}\n"))
        .collect();
    for (rel, bytes) in inputs {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap_or(root))?;
        fs::write(&path, bytes)?;
        if *rel == LEAN_SPEC {
            let mut file = fs::OpenOptions::new().append(true).open(&path)?;
            if !bytes.is_empty() && !bytes.ends_with(b"\n") {
                file.write_all(b"\n")?;
            }
            file.write_all(evidence.as_bytes())?;
        }
        if rel.ends_with(".sh") {
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        }
    }
    symlink(aeneas, root.join(".aeneas"))?;
    Ok(dir)
}

fn classify(names: &[String], diagnostics: &Diagnostics) -> Vec<Verdict> {
    let output = format!("{}\n{}", diagnostics.stdout, diagnostics.stderr);
    let process_detail = match diagnostics.exit_code {
        Some(0) => None,
        Some(code) => Some(format!("check.sh exited with {code}")),
        None => Some("check.sh was terminated by a signal".to_string()),
    };
    names
        .iter()
        .map(|name| {
            if !is_simple_name(name) {
                return failed(name, "invalid theorem name; not checked");
            }
            if let Some(detail) = &process_detail {
                return failed(name, detail.as_str());
            }
            match evidence_of(&output, name) {
                Ok(None) => failed(name, "no #print axioms evidence in Lean output"),
                Ok(Some(axioms)) => grade(name, axioms),
                Err(detail) => failed(name, detail),
            }
        })
        .collect()
}

/// Evidence for `name`: `Ok(None)` when no line mentions it, `Err` when the
/// evidence is ambiguous (several mentions) or not Lean's exact line format.
fn evidence_of(output: &str, name: &str) -> Result<Option<Vec<String>>, &'static str> {
    let marker = format!("'{name}' ");
    let mut mentions = output.lines().filter(|line| line.contains(&marker));
    let Some(line) = mentions.next() else {
        return Ok(None);
    };
    if mentions.next().is_some() {
        return Err("conflicting #print axioms evidence");
    }
    exact_evidence(line.trim_end(), name)
        .map(Some)
        .ok_or("malformed #print axioms evidence")
}

/// Parses a whole line that is exactly one of Lean's two `#print axioms` forms.
fn exact_evidence(line: &str, name: &str) -> Option<Vec<String>> {
    let rest = line.strip_prefix(&format!("'{name}' "))?;
    if rest == "does not depend on any axioms" {
        return Some(Vec::new());
    }
    let list = rest
        .strip_prefix("depends on axioms: [")?
        .strip_suffix(']')?;
    let axioms: Vec<String> = list.split(", ").map(String::from).collect();
    axioms.iter().all(|a| is_axiom_name(a)).then_some(axioms)
}

fn is_axiom_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '\''))
}

fn grade(name: &str, axioms: Vec<String>) -> Verdict {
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

fn failed(theorem: &str, detail: impl Into<String>) -> Verdict {
    Verdict {
        theorem: theorem.to_string(),
        status: Status::Failed,
        detail: detail.into(),
        axioms: Vec::new(),
    }
}

/// Dotted Lean identifiers only, so a name can never inject Lean syntax.
fn is_simple_name(name: &str) -> bool {
    !name.is_empty()
        && name.split('.').all(|seg| {
            let mut chars = seg.chars();
            chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
                && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '\'')
        })
}
