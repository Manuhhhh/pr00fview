//! Explicit, local execution of non-proof providers. Callers own trust and consent;
//! these adapters run trusted project code, not sandboxed code.
mod blood;
mod bun;
mod fingerprint;
mod rust;
mod tla;
mod vitest;

use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use pr00fview_core::{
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
            tla::ID => tla::run(request, cancel),
            crate::rust_tests::ID => rust::run(request, cancel),
            crate::blood_tests::ID => blood::run(request, cancel),
            crate::bun::ID => bun::run(request, cancel),
            provider => Err(format!("no local execution provider for {provider}")),
        }
    }

    fn fingerprint(&self, request: &RunRequest) -> Result<String, String> {
        match request.file.provider.as_str() {
            vitest::ID => vitest::fingerprint(&Target::resolve(request, vitest::ID)?),
            tla::ID => tla::fingerprint(request),
            crate::rust_tests::ID => Err(rust::UNPINNED.into()),
            crate::blood_tests::ID => Err(blood::UNPINNED.into()),
            crate::bun::ID => Err(bun::UNPINNED.into()),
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
        let launcher = match local_launcher(&package, tool)? {
            Some(path) => Some(path),
            None if package != workspace => local_launcher(&workspace, tool)?,
            None => None,
        }
        .ok_or_else(|| format!("missing local tool: {tool}"))?;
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

// Only an absent entry allows fallback. In particular, a broken launcher
// symlink is present and must be rejected when its target is resolved.
fn local_launcher(root: &Path, tool: &str) -> Result<Option<PathBuf>, String> {
    let mut path = root.to_path_buf();
    for name in ["node_modules", ".bin", tool] {
        path.push(name);
        match fs::symlink_metadata(&path) {
            Ok(meta) if name == tool || meta.is_dir() => {}
            Ok(_) => return Err(format!("unconfined tool directory: {}", path.display())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("{}: {error}", path.display())),
        }
    }
    Ok(Some(path))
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
