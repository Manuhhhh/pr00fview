//! Optional execution capability, separate from extension discovery.
use std::sync::atomic::AtomicBool;

use crate::domain::execution::{RunReport, RunRequest};

pub trait Execution: Send + Sync {
    /// Call only after an explicit action in a trusted workspace, off the UI
    /// thread. Implementations honor cancellation and report unavailable or
    /// incomplete evidence without inventing row results.
    fn run(&self, request: &RunRequest, cancel: &AtomicBool) -> Result<RunReport, String>;

    /// Observe the current saved inputs, including configuration and toolchain,
    /// without running the tool. Return an error if they cannot be established.
    fn fingerprint(&self, request: &RunRequest) -> Result<String, String>;
}
