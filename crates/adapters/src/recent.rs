//! The recently opened workspaces, kept with the other per-user preferences.
use std::{
    fs, io,
    io::Read,
    path::{Component, Path, PathBuf},
};

use pr00fview_core::{
    domain::recent,
    ports::recent::{Recent, RecentWorkspaces},
};

use crate::{platform, preferences};

/// The list and the manifests are small; anything larger is not one of them.
const MAX_FILE: u64 = 1 << 20;
/// A longer manifest name is cut: it is a label.
const MAX_NAME: usize = 80;

/// The list in the user's configuration directory.
pub struct UserRecent {
    config: Option<PathBuf>,
}

impl UserRecent {
    pub fn for_user() -> Self {
        Self {
            config: preferences::config_dir().ok(),
        }
    }

    /// The list under another configuration directory.
    pub fn in_config(config: &Path) -> Self {
        Self {
            config: Some(config.to_path_buf()),
        }
    }
}

impl UserRecent {
    fn save(&self, list: &[PathBuf]) -> io::Result<()> {
        let path = self
            .file()
            .ok_or_else(|| io::Error::other("No user configuration directory"))?;
        let text = serde_json::to_string(list).map_err(io::Error::other)?;
        preferences::write_atomic(&path, text.as_bytes())
    }

    fn file(&self) -> Option<PathBuf> {
        Some(self.config.as_ref()?.join("pr00fview/workspaces.json"))
    }

    fn last_file(&self) -> Option<PathBuf> {
        Some(self.config.as_ref()?.join("pr00fview/last-workspace.json"))
    }

    fn stored(&self) -> Vec<PathBuf> {
        self.file()
            .and_then(|path| read_small(&path))
            .and_then(|text| serde_json::from_str::<Vec<PathBuf>>(&text).ok())
            .unwrap_or_default()
    }
}

impl RecentWorkspaces for UserRecent {
    fn list(&self, current: Option<&Path>) -> Vec<Recent> {
        self.stored()
            .into_iter()
            .filter(|root| root.is_dir())
            .take(recent::LIMIT)
            .map(|root| Recent {
                name: self.name(&root),
                current: current.is_some_and(|open| holds(&root, open)),
                root,
            })
            .collect()
    }

    fn remember(&self, root: &Path) -> io::Result<()> {
        // `a/../b` is stored as the folder it names; any other spelling stays as given.
        let root = if root.components().any(|c| c == Component::ParentDir) {
            platform::real_path(root)?
        } else {
            root.to_path_buf()
        };
        // A linked worktree of a listed project is opened under it, not as another one.
        let stored = self.stored();
        let own = stored.iter().any(|listed| same_folder(listed, &root));
        if own || !stored.iter().any(|listed| holds(listed, &root)) {
            let list = recent::remember(stored, root.clone(), |a, b| same_folder(a, b));
            self.save(&list)?;
        }
        let text = serde_json::to_string(&root).map_err(io::Error::other)?;
        match self.last_file() {
            Some(path) => preferences::write_atomic(&path, text.as_bytes()),
            None => Ok(()),
        }
    }

    fn last(&self) -> Option<PathBuf> {
        let text = read_small(&self.last_file()?)?;
        let last: PathBuf = serde_json::from_str(&text).ok()?;
        let listed = self.stored().iter().any(|root| holds(root, &last));
        (listed && last.is_dir()).then_some(last)
    }

    fn reorder(&self, moved: &Path, onto: &Path) -> io::Result<()> {
        let (moved, onto) = (moved.to_path_buf(), onto.to_path_buf());
        let list = recent::reorder(self.stored(), &moved, &onto, |a, b| same_folder(a, b));
        self.save(&list)
    }

    fn restore(&self, root: &Path, position: usize) -> io::Result<()> {
        let mut list = self.stored();
        if !root.is_dir() {
            return Err(io::ErrorKind::NotFound.into());
        }
        if !list.iter().any(|entry| same_folder(entry, root)) {
            let at = list
                .iter()
                .enumerate()
                .filter(|(_, path)| path.is_dir())
                .nth(position)
                .map_or(list.len(), |(i, _)| i);
            // Do not evict a different project if another window filled the list.
            if list.len() >= recent::LIMIT {
                return Err(io::ErrorKind::StorageFull.into());
            }
            list.insert(at, root.to_owned());
            self.save(&list)?;
        }
        Ok(())
    }

    fn forget(&self, root: &Path) -> io::Result<()> {
        let mut list = self.stored();
        list.retain(|stored| !holds(stored, root));
        self.save(&list)
    }

    fn name(&self, root: &Path) -> String {
        read_small(&root.join("Cargo.toml"))
            .and_then(|text| cargo_name(&text))
            .and_then(|name| label(&name))
            .or_else(|| {
                let text = read_small(&root.join("package.json"))?;
                let json: serde_json::Value = serde_json::from_str(&text).ok()?;
                label(json.get("name")?.as_str()?)
            })
            .unwrap_or_else(|| {
                root.file_name().map_or_else(
                    || root.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                )
            })
    }
}

fn same_folder(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Whether `folder` is `project` or one of its linked worktrees.
fn holds(project: &Path, folder: &Path) -> bool {
    same_folder(project, folder) || main_of(folder).is_some_and(|main| same_folder(project, &main))
}

/// The main folder of a linked worktree, from its `.git` file. Runs nothing.
fn main_of(folder: &Path) -> Option<PathBuf> {
    let text = read_small(&folder.join(".git"))?;
    let git = folder.join(text.strip_prefix("gitdir:")?.trim());
    let worktrees = git.parent()?;
    let common = worktrees.parent()?;
    let linked = worktrees.file_name()? == "worktrees" && common.file_name()? == ".git";
    linked.then(|| common.parent().map(Path::to_path_buf))?
}

/// The text of a regular file of acceptable size. Never blocks on a pipe or a device.
fn read_small(path: &Path) -> Option<String> {
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    fs::File::open(path)
        .ok()?
        .take(MAX_FILE + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 <= MAX_FILE).then_some(text)
}

/// `name` of the `[package]` table. Only the plain one-line form Cargo projects use.
fn cargo_name(manifest: &str) -> Option<String> {
    let mut package = false;
    for line in manifest.lines().map(str::trim) {
        if let Some(header) = line.strip_prefix('[') {
            package = header
                .split_once(']')
                .is_some_and(|(table, _)| table.trim() == "package");
        } else if package
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "name"
        {
            let value = value.trim();
            let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            return value[1..]
                .split_once(quote)
                .map(|(name, _)| name.to_string());
        }
    }
    None
}

fn label(name: &str) -> Option<String> {
    let name: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect();
    (!name.is_empty()).then_some(name)
}
