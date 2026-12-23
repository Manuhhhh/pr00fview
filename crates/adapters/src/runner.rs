//! Aeneas/Lean check runner. Stages a snapshot in a fresh directory next to a symlink to
//! the trusted toolchain, then runs the check script there. Process and filesystem only;
//! grading happens in pr00fview-core.

use std::{
    fs,
    io::{self, Read, Write},
    os::unix::{
        fs::{PermissionsExt, symlink},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use pr00fview_core::{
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
    timeout: Option<Duration>,
}

impl AeneasRunner {
    pub fn new(project: impl Into<PathBuf>) -> Self {
        Self {
            project: project.into(),
            timeout: None,
        }
    }

    /// Kills the check, and every process it started, once it has run for `timeout`.
    /// Without it a hung check runs until it ends on its own.
    pub fn with_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.timeout = timeout;
        self
    }
}

impl CheckBackend for AeneasRunner {
    fn check(&self, snapshot: &Snapshot, names: &[String]) -> Result<Diagnostics, String> {
        run_staged(&self.project, snapshot, names, self.timeout)
    }
}

fn run_staged(
    project: &Path,
    inputs: &Snapshot,
    names: &[String],
    timeout: Option<Duration>,
) -> Result<Diagnostics, String> {
    let aeneas = fs::canonicalize(project.join(".aeneas"))
        .map_err(|e| format!("trusted .aeneas unavailable: {e}"))?;
    if !aeneas.is_dir() {
        return Err(format!(
            "trusted .aeneas is not a directory: {}",
            aeneas.display()
        ));
    }
    let (staging, mut child) = start_check(inputs, names, &aeneas)?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let ended = wait(&mut child, timeout, &[&stdout, &stderr])
        .map_err(|e| format!("waiting for {CHECK_SCRIPT} failed: {e}"))?;
    if let Ended::Held = ended {
        drop(staging);
        return Err(format!(
            "{CHECK_SCRIPT} ended but left a program holding its output, which is incomplete"
        ));
    }
    let Ended::Exited(status) = ended else {
        // The pipes may still be held open by a process that escaped the group, so the
        // readers are left to finish on their own rather than joined.
        drop(staging);
        let secs = timeout.map_or(0.0, |t| t.as_secs_f64());
        return Err(format!(
            "{CHECK_SCRIPT} timed out after {secs}s and was killed"
        ));
    };
    let stdout = stdout.join().unwrap_or_default();
    let stderr = stderr.join().unwrap_or_default();
    drop(staging);
    Ok(Diagnostics {
        exit_code: status.code(),
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
        error: None,
    })
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        bytes
    })
}

/// How long the output may stay open once the script itself has ended.
const OUTPUT_GRACE: Duration = Duration::from_secs(5);

enum Ended {
    /// The script ended and all of its output was read.
    Exited(ExitStatus),
    /// The deadline passed and its whole process group was killed.
    TimedOut,
    /// The script ended, but something it started kept its output open. It was killed.
    Held,
}

/// Waits for the child and for `readers` to reach the end of its output.
fn wait(
    child: &mut Child,
    timeout: Option<Duration>,
    readers: &[&thread::JoinHandle<Vec<u8>>],
) -> io::Result<Ended> {
    let deadline = timeout.map(|t| Instant::now() + t);
    let mut held_until = None;
    loop {
        // Not reaped until the end: its group id stays its own while it may be killed.
        if held_until.is_none() && exited(child)? {
            held_until = Some(Instant::now() + OUTPUT_GRACE);
        }
        if held_until.is_some() && readers.iter().all(|r| r.is_finished()) {
            return child.wait().map(Ended::Exited);
        }
        let now = Instant::now();
        let held = held_until.is_some_and(|at| now >= at);
        if held || deadline.is_some_and(|at| now >= at) {
            kill_group(child);
            child.wait()?;
            return Ok(if held { Ended::Held } else { Ended::TimedOut });
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// Whether the child ended, leaving it unreaped.
fn exited(child: &Child) -> io::Result<bool> {
    // SAFETY: an all-zero `siginfo_t` is valid, and `waitid` only writes to it.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: `info` outlives the call and the id is a child not reaped yet.
    while unsafe { libc::waitid(libc::P_PID, child.id(), &mut info, flags) } == -1 {
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
    // SAFETY: `waitid` filled `info`, or left it zeroed when nothing ended.
    Ok(unsafe { info.si_pid() } != 0)
}

/// The child leads its own process group (see `start_check`), so one signal reaches
/// Lake, Lean and anything else the script started.
fn kill_group(child: &mut Child) {
    let group = format!("-{}", child.id());
    let signalled = Command::new("kill")
        .args(["-KILL", "--", &group])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !signalled {
        let _ = child.kill();
    }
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
        .process_group(0)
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
        .prefix("pr00fview-verify-")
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
