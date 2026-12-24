//! No provider runs tests on this system yet.
use std::sync::atomic::AtomicBool;

use pr00fview_core::{
    domain::execution::{RunReport, RunRequest},
    ports::execution::Execution,
};

const WHY: &str = "running tests is not available on Windows yet";

#[derive(Debug, Default, Clone, Copy)]
pub struct LocalExecution;

impl Execution for LocalExecution {
    fn run(&self, _: &RunRequest, _: &AtomicBool) -> Result<RunReport, String> {
        Err(WHY.into())
    }

    fn fingerprint(&self, _: &RunRequest) -> Result<String, String> {
        Err(WHY.into())
    }
}
