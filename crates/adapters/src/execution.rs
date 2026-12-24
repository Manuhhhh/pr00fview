//! Explicit, local execution of non-proof providers. Callers own trust and consent;
//! these adapters run trusted project code, not sandboxed code.
mod blood;
mod bun;
#[cfg(unix)]
mod fingerprint;
mod rust;
#[cfg(unix)]
mod target;
#[cfg(unix)]
mod tla;
#[cfg(unix)]
mod vitest;

use std::{
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use pr00fview_core::{
    domain::execution::{RunReport, RunRequest},
    ports::execution::Execution,
};

#[cfg(unix)]
use target::Target;

use crate::platform;

/// The tools that npm installs in a project are started on Windows by a script, which neither
/// says exactly what it will run nor can be kept from changing meanwhile.
#[cfg(windows)]
fn unpinnable(provider: &str) -> String {
    format!("running {provider} is not available on Windows")
}

/// The built-in local execution providers, separate from passive discovery.
#[derive(Debug, Default, Clone, Copy)]
pub struct LocalExecution;

impl Execution for LocalExecution {
    fn run(&self, request: &RunRequest, cancel: &AtomicBool) -> Result<RunReport, String> {
        match request.file.provider.as_str() {
            #[cfg(unix)]
            vitest::ID => vitest::run(request, cancel),
            #[cfg(unix)]
            tla::ID => tla::run(request, cancel),
            #[cfg(windows)]
            name @ ("vitest" | crate::tla::ID) => Err(unpinnable(name)),
            crate::rust_tests::ID => rust::run(request, cancel),
            crate::blood_tests::ID => blood::run(request, cancel),
            crate::bun::ID => bun::run(request, cancel),
            provider => Err(format!("no local execution provider for {provider}")),
        }
    }

    fn fingerprint(&self, request: &RunRequest) -> Result<String, String> {
        match request.file.provider.as_str() {
            #[cfg(unix)]
            vitest::ID => vitest::fingerprint(&Target::resolve(request, vitest::ID)?),
            #[cfg(unix)]
            tla::ID => tla::fingerprint(request),
            #[cfg(windows)]
            name @ ("vitest" | crate::tla::ID) => Err(unpinnable(name)),
            crate::rust_tests::ID => Err(rust::UNPINNED.into()),
            crate::blood_tests::ID => Err(blood::UNPINNED.into()),
            crate::bun::ID => Err(bun::UNPINNED.into()),
            provider => Err(format!("no local execution provider for {provider}")),
        }
    }
}

fn resolve(path: &Path) -> Result<PathBuf, String> {
    platform::real_path(path).map_err(|error| format!("{}: {error}", path.display()))
}

pub(crate) fn relative(path: &Path) -> bool {
    // Windows reads both separators and writes its own.
    #[cfg(windows)]
    let path = Path::new(&path.as_os_str().to_string_lossy().replace('/', "\\")).to_owned();
    path.components().all(|c| matches!(c, Component::Normal(_)))
        && path.components().collect::<PathBuf>().as_os_str() == path.as_os_str()
}

pub(crate) fn cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Acquire)
}

pub(crate) fn report(summary: &str, diagnostics: Vec<String>) -> RunReport {
    RunReport {
        summary: summary.into(),
        diagnostics,
        rows: Vec::new(),
        fingerprint: None,
    }
}
