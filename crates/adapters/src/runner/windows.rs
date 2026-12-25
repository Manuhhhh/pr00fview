//! The check runs inside Linux through WSL: Aeneas and Charon do not exist for Windows.
//! Grading happens in pr00fview-core, as everywhere.
use std::{
    env,
    path::{Path, PathBuf},
    time::Duration,
};

use pr00fview_core::{
    domain::{freshness::Snapshot, verdict::Diagnostics},
    ports::check::CheckBackend,
};

use crate::{platform, staged, wsl};

/// Runs the check for a project checkout whose `.aeneas` holds the trusted toolchain, which is
/// the one for Linux.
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
    pub fn with_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.timeout = timeout;
        self
    }
}

impl CheckBackend for AeneasRunner {
    fn check(&self, snapshot: &Snapshot, names: &[String]) -> Result<Diagnostics, String> {
        let place = wsl::place(&platform::known_path(&self.project)).ok_or_else(|| {
            "the Lean check needs a project in a drive of this computer or in \\\\wsl$".to_owned()
        })?;
        // By its whole path, so that no other program can take its name.
        let system = env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let mut command = platform::program(Path::new(&system).join(r"System32\wsl.exe"));
        command.env("WSL_UTF8", "1");
        if let Some(distribution) = &place.distribution {
            command.args(["--distribution", distribution]);
        }
        command.args(["--cd", "/", "--exec", "/bin/sh"]);
        let toolchain = format!("{}/.aeneas", place.path.trim_end_matches('/'));
        let files = staged::files(snapshot, names);
        wsl::run(command, &toolchain, &files, self.timeout)
    }
}
