//! Aeneas/Lean check runner. Stages a snapshot in a fresh directory next to a symlink to
//! the trusted toolchain, then runs the check script there. Process and filesystem only;
//! grading happens in proofview-core.

use std::{
    fs,
    io::{self, Write},
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Mutex, PoisonError},
};

use proofview_core::{
    domain::{freshness::Snapshot, symbols::is_simple_name, verdict::Diagnostics},
    ports::check::CheckBackend,
};
use tempfile::TempDir;

use crate::verify::{CHECK_SCRIPT, LEAN_SPEC};

/// Held while staged files are open for writing and while the child starts.
/// A child forked by another run in that window would inherit the open write
/// descriptor, and `exec` of the staged script would fail with ETXTBSY.
static SPAWN_LOCK: Mutex<()> = Mutex::new(());

/// Runs the check for a project checkout whose `.aeneas` holds the trusted toolchain.
#[derive(Debug, Clone)]
pub struct AeneasRunner {
    project: PathBuf,
}

impl AeneasRunner {
    pub fn new(project: impl Into<PathBuf>) -> Self {
        Self {
            project: project.into(),
        }
    }
}

impl CheckBackend for AeneasRunner {
    fn check(&self, snapshot: &Snapshot, names: &[String]) -> Result<Diagnostics, String> {
        run_staged(&self.project, snapshot, names)
    }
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
        if rel.as_str() == LEAN_SPEC {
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
