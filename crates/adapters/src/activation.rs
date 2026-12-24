//! Where the activation is kept: the global list in the user configuration, a project's in
//! its `.pr00fview/extensions.json`.
//!
//! The project file comes with the checkout, so it only says which extensions are on.
//! Permission to run a program is stored in the user configuration and never read from here.
use std::{collections::BTreeSet, fs, io, io::Read, path::Path, path::PathBuf};

use pr00fview_core::domain::activation::{Activation, Scope};
use serde_json::Value;

use crate::blood_contracts::{EFFECTS_ID, REFINEMENTS_ID};

const FILE: &str = "extensions.json";
const MAX_BYTES: u64 = 64 * 1024;
/// The format written now. A list without it predates the split of the Blood contracts, and
/// one before 3 what is on from the start.
const VERSION: u64 = 3;
/// On for every project until the user says otherwise.
const FROM_THE_START: [&str; 1] = [crate::sql::ID];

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
    let mut ids: BTreeSet<String> = listed
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    // What showed both kinds of clause keeps showing them.
    if value.get("version").is_none() && ids.contains(EFFECTS_ID) {
        ids.insert(REFINEMENTS_ID.to_owned());
    }
    Ok(ids)
}

/// The list for every project, with what the user has not chosen about yet.
fn read_global(path: &Path) -> io::Result<BTreeSet<String>> {
    let mut ids = read(path)?;
    let version = match fs::read(path) {
        Ok(text) => serde_json::from_slice::<Value>(&text)?["version"].as_u64(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    if version.unwrap_or(0) < VERSION {
        ids.extend(FROM_THE_START.map(str::to_owned));
    }
    Ok(ids)
}

fn write(path: &Path, ids: &BTreeSet<String>) -> io::Result<()> {
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(folder)?;
    let text =
        serde_json::to_string_pretty(&serde_json::json!({ "active": ids, "version": VERSION }))?;
    let mut temporary = tempfile::NamedTempFile::new_in(folder)?;
    io::Write::write_all(&mut temporary, format!("{text}\n").as_bytes())?;
    temporary.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// What is on for `root`, and why part of it could not be read.
pub fn load_in(config: &Path, root: Option<&Path>) -> (Activation, Vec<String>) {
    let mut problems = Vec::new();
    let mut kept = |list: io::Result<BTreeSet<String>>| {
        list.unwrap_or_else(|e| {
            problems.push(e.to_string());
            BTreeSet::new()
        })
    };
    let activation = Activation {
        global: kept(read_global(&config.join(FILE))),
        project: root.map_or_else(BTreeSet::new, |root| {
            kept(project_file(root).and_then(|path| read(&path)))
        }),
    };
    (activation, problems)
}

/// Puts `ids` in one scope and stores both lists that changed.
pub fn set_in(config: &Path, root: Option<&Path>, ids: &[String], scope: Scope) -> io::Result<()> {
    let global_file = config.join(FILE);
    let project = root.map(project_file).transpose()?;
    let before = Activation {
        global: read_global(&global_file)?,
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
    fn a_list_from_before_the_blood_split_keeps_its_refinements() {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path();
        fs::write(config.join(FILE), r#"{"active":["blood-contracts"]}"#).unwrap();
        assert!(load_in(config, None).0.active("blood-refinements"));
        // Turned off afterwards, it stays off.
        let off = ["blood-refinements".to_owned()];
        set_in(config, None, &off, Scope::Off).unwrap();
        let (kept, _) = load_in(config, None);
        assert!(kept.active("blood-contracts") && !kept.active("blood-refinements"));
    }

    #[test]
    fn sql_is_on_from_the_start_until_it_is_switched_off() {
        let tmp = tempfile::tempdir().unwrap();
        let (config, root) = (tmp.path().join("config"), tmp.path().join("project"));
        fs::create_dir_all(&root).unwrap();
        let sql = ["sql".to_owned()];
        let scope = || load_in(&config, Some(&root)).0.scope("sql");
        assert_eq!(scope(), Scope::Global);
        // Another choice says nothing about it.
        set_in(&config, Some(&root), &["rust".to_owned()], Scope::Global).unwrap();
        assert_eq!(scope(), Scope::Global);
        set_in(&config, Some(&root), &sql, Scope::Off).unwrap();
        assert_eq!(scope(), Scope::Off);
        set_in(&config, Some(&root), &sql, Scope::Project).unwrap();
        assert_eq!(scope(), Scope::Project);
        assert!(!load_in(&config, None).0.active("sql"));

        // A list from before SQL never chose; one that cannot be read turns nothing on.
        let list = config.join(FILE);
        fs::write(&list, r#"{"active":["bun"],"version":2}"#).unwrap();
        let (kept, _) = load_in(&config, None);
        assert!(kept.active("sql") && kept.active("bun"));
        fs::write(&list, "{").unwrap();
        let (broken, problems) = load_in(&config, None);
        assert!(!broken.active("sql") && problems.len() == 1);
    }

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
        let (none, _) = load_in(&config, Some(&root));
        assert_eq!(none.scope("rust"), Scope::Off);
        assert_eq!(none.scope("bun"), Scope::Off);

        #[cfg(unix)]
        {
            let other = tmp.path().join("linked");
            fs::create_dir_all(&other).unwrap();
            std::os::unix::fs::symlink(&root, other.join(".pr00fview")).unwrap();
            assert!(set_in(&config, Some(&other), &ids(&["bun"]), Scope::Project).is_err());
        }
    }
}
