//! Where the activation is kept: the global list in the user configuration, a project's in
//! its `.pr00fview/extensions.json`.
//!
//! The project file comes with the checkout, so it only says which extensions are on.
//! Permission to run a program is stored in the user configuration and never read from here.
use std::{collections::BTreeSet, fs, io, io::Read, path::Path, path::PathBuf};

use pr00fview_core::domain::activation::{Activation, Scope};
use serde_json::Value;

const FILE: &str = "extensions.json";
const MAX_BYTES: u64 = 64 * 1024;

fn project_file(root: &Path) -> io::Result<PathBuf> {
    let folder = root.join(".pr00fview");
    // A link could lead a write out of the project.
    for path in [&folder, &folder.join(FILE)] {
        if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(io::Error::other(format!("{} is a link", path.display())));
        }
    }
    Ok(folder.join(FILE))
}

fn read(path: &Path) -> io::Result<BTreeSet<String>> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(e) => return Err(e),
    };
    let mut text = String::new();
    file.take(MAX_BYTES).read_to_string(&mut text)?;
    let value: Value = serde_json::from_str(&text).map_err(io::Error::other)?;
    let listed = value["active"]
        .as_array()
        .ok_or_else(|| io::Error::other("no \"active\" list"))?;
    Ok(listed
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect())
}

fn write(path: &Path, ids: &BTreeSet<String>) -> io::Result<()> {
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(folder)?;
    let text = serde_json::to_string_pretty(&serde_json::json!({ "active": ids }))?;
    let mut temporary = tempfile::NamedTempFile::new_in(folder)?;
    io::Write::write_all(&mut temporary, format!("{text}\n").as_bytes())?;
    temporary.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// What is on for `root`, and why part of it could not be read.
pub fn load_in(config: &Path, root: Option<&Path>) -> (Activation, Vec<String>) {
    let mut problems = Vec::new();
    let mut kept = |path: io::Result<PathBuf>| {
        path.and_then(|path| read(&path)).unwrap_or_else(|e| {
            problems.push(e.to_string());
            BTreeSet::new()
        })
    };
    let activation = Activation {
        global: kept(Ok(config.join(FILE))),
        project: root.map_or_else(BTreeSet::new, |root| kept(project_file(root))),
    };
    (activation, problems)
}

/// Puts `ids` in one scope and stores both lists that changed.
pub fn set_in(config: &Path, root: Option<&Path>, ids: &[String], scope: Scope) -> io::Result<()> {
    let global_file = config.join(FILE);
    let project = root.map(project_file).transpose()?;
    let before = Activation {
        global: read(&global_file)?,
        project: match &project {
            Some(path) => read(path)?,
            None => BTreeSet::new(),
        },
    };
    let mut after = before.clone();
    for id in ids {
        after.set(id, scope);
    }
    if after.global != before.global {
        write(&global_file, &after.global)?;
    }
    match project {
        Some(path) if after.project != before.project => write(&path, &after.project),
        None if scope == Scope::Project => Err(io::Error::other("no project is open")),
        _ => Ok(()),
    }
}

pub fn load(root: Option<&Path>) -> (Activation, Vec<String>) {
    match crate::preferences::config_dir() {
        Ok(config) => load_in(&config, root),
        Err(e) => (Activation::default(), vec![e.to_string()]),
    }
}

pub fn set(root: Option<&Path>, ids: &[String], scope: Scope) -> io::Result<()> {
    set_in(&crate::preferences::config_dir()?, root, ids, scope)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_scope_is_kept_apart_and_a_link_is_not_written_through() {
        let tmp = tempfile::tempdir().unwrap();
        let (config, root) = (tmp.path().join("config"), tmp.path().join("project"));
        fs::create_dir_all(&root).unwrap();
        let ids = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        set_in(&config, Some(&root), &ids(&["rust", "bun"]), Scope::Project).unwrap();
        set_in(&config, Some(&root), &ids(&["rust"]), Scope::Global).unwrap();
        let (kept, problems) = load_in(&config, Some(&root));
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(kept.scope("rust"), Scope::Global);
        assert_eq!(kept.scope("bun"), Scope::Project);
        // Another project gets only the global ones.
        let (elsewhere, _) = load_in(&config, Some(tmp.path()));
        assert!(elsewhere.active("rust") && !elsewhere.active("bun"));
        set_in(&config, Some(&root), &ids(&["rust", "bun"]), Scope::Off).unwrap();
        assert_eq!(load_in(&config, Some(&root)).0, Activation::default());

        let other = tmp.path().join("linked");
        fs::create_dir_all(&other).unwrap();
        std::os::unix::fs::symlink(&root, other.join(".pr00fview")).unwrap();
        assert!(set_in(&config, Some(&other), &ids(&["bun"]), Scope::Project).is_err());
    }
}
