//! Explicit, local execution of non-proof providers. Callers own trust and consent;
//! these adapters run trusted project code, not sandboxed code.
mod fingerprint;
mod vitest;

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use proofview_core::{
    domain::execution::{RunReport, RunRequest},
    ports::execution::Execution,
};

/// The built-in local execution providers, separate from passive discovery.
#[derive(Debug, Default, Clone, Copy)]
pub struct LocalExecution;

impl Execution for LocalExecution {
    fn run(&self, request: &RunRequest, cancel: &AtomicBool) -> Result<RunReport, String> {
        match request.file.provider.as_str() {
            vitest::ID => vitest::run(request, cancel),
            provider => Err(format!("no local execution provider for {provider}")),
        }
    }

    fn fingerprint(&self, request: &RunRequest) -> Result<String, String> {
        match request.file.provider.as_str() {
            vitest::ID => vitest::fingerprint(&Target::resolve(request, vitest::ID)?),
            provider => Err(format!("no local execution provider for {provider}")),
        }
    }
}

struct Target {
    workspace: PathBuf,
    package: PathBuf,
    file: PathBuf,
    launcher: PathBuf,
    executable: PathBuf,
}

impl Target {
    fn resolve(request: &RunRequest, tool: &str) -> Result<Self, String> {
        if !request.workspace.is_absolute()
            || !relative(&request.file.root)
            || !relative(&request.file.path)
            || request.file.path.as_os_str().is_empty()
        {
            return Err("expected an absolute workspace and relative package/file paths".into());
        }
        let workspace = resolve(&request.workspace)?;
        let package = workspace.join(&request.file.root);
        if !package.is_dir() || resolve(&package)? != package {
            return Err("package is not a directory confined to the workspace".into());
        }
        let file = package.join(&request.file.path);
        if resolve(&file)? != file || !file.is_file() {
            return Err("selected file is not a regular file confined to the package".into());
        }
        let bin = package.join("node_modules/.bin");
        let launcher = bin.join(tool);
        if !bin.is_dir() || resolve(&bin)? != bin {
            return Err(format!(
                "missing or unconfined local tool: {}",
                launcher.display()
            ));
        }
        let executable = resolve(&launcher)?;
        if !executable.starts_with(&workspace)
            || !fs::metadata(&executable)
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        {
            return Err(format!(
                "not a confined local executable: {}",
                launcher.display()
            ));
        }
        Ok(Self {
            workspace,
            package,
            file,
            launcher,
            executable,
        })
    }
}

fn resolve(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize()
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn relative(path: &Path) -> bool {
    path.components().all(|c| matches!(c, Component::Normal(_)))
        && path.components().collect::<PathBuf>().as_os_str() == path.as_os_str()
}

fn cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Acquire)
}

fn report(summary: &str, diagnostics: Vec<String>) -> RunReport {
    RunReport {
        summary: summary.into(),
        diagnostics,
        rows: Vec::new(),
        fingerprint: None,
    }
}
