//! The Lean check is not run on this system.
use std::{path::PathBuf, time::Duration};

use pr00fview_core::{
    domain::{freshness::Snapshot, verdict::Diagnostics},
    ports::check::CheckBackend,
};

#[derive(Debug, Clone)]
pub struct AeneasRunner;

impl AeneasRunner {
    pub fn new(_: impl Into<PathBuf>) -> Self {
        Self
    }

    pub fn with_timeout(self, _: Option<Duration>) -> Self {
        self
    }
}

impl CheckBackend for AeneasRunner {
    fn check(&self, _: &Snapshot, _: &[String]) -> Result<Diagnostics, String> {
        Err("the Lean check is not available on Windows".into())
    }
}
