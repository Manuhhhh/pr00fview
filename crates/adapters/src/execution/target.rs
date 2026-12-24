//! What a tool installed in the project is run on: everything confined to the workspace.
use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use pr00fview_core::domain::execution::RunRequest;

use super::{relative, resolve};

pub(super) struct Target {
    pub(super) workspace: PathBuf,
    pub(super) package: PathBuf,
    pub(super) file: PathBuf,
    pub(super) launcher: PathBuf,
    pub(super) executable: PathBuf,
}

impl Target {
    pub(super) fn resolve(request: &RunRequest, tool: &str) -> Result<Self, String> {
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
