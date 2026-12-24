//! Where the activation is kept: the global list in the user configuration, a project's in
//! its `.pr00fview/extensions.json`.
//!
//! The project file comes with the checkout, so it only says which extensions are on.
//! Permission to run a program is stored in the user configuration and never read from here.
use std::{collections::BTreeSet, fs, io, io::Read, path::Path, path::PathBuf};

use pr00fview_core::domain::activation::{Activation, Scope};
use serde_json::Value;

use crate::{
    blood_contracts::{EFFECTS_ID, REFINEMENTS_ID},
    platform,
};

const FILE: &str = "extensions.json";
const MAX_BYTES: u64 = 64 * 1024;
/// The format written now. A list without it predates the split of the Blood contracts, and
/// one before 3 what is on from the start. Before 4, TypeScript also colored what React does.
const VERSION: u64 = 4;
const SINCE_THE_START: u64 = 3;
const REACT_APART: u64 = 4;
/// On for every project until the user says otherwise.
const FROM_THE_START: [&str; 1] = [crate::sql::ID];

/// The global list. Up to 0.5.0 it was beside the folder of the program instead of inside: it
/// is moved the first time, and used where it is when it cannot be.
fn global_file(config: &Path) -> PathBuf {
    let folder = config.join("pr00fview");
    let (before, now) = (config.join(FILE), folder.join(FILE));
    if fs::symlink_metadata(&now).is_ok() || !is_former_list(&before) {
        return now;
    }
    // Moving a link would leave its file where it is, and a relative one would lead nowhere.
    if fs::symlink_metadata(&before).is_ok_and(|m| m.file_type().is_symlink()) {
        return before;
    }
    let moved = platform::create_user_dirs(&folder)
        .and_then(|()| platform::rename_noreplace(&before, &now));
    // Another window may have moved it meanwhile.
    if moved.is_ok() || fs::symlink_metadata(&now).is_ok() {
        now
    } else {
        before
    }
}

/// Whether `path` is a list this program wrote: its name says too little to take any other.
fn is_former_list(path: &Path) -> bool {
    let plain = fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MAX_BYTES);
    let text = if plain { fs::read(path).ok() } else { None };
    let value = text.and_then(|text| serde_json::from_slice::<Value>(&text).ok());
    value
        .as_ref()
        .and_then(Value::as_object)
        .is_some_and(|all| {
            all.get("active").is_some_and(Value::is_array)
                && all.keys().all(|key| key == "active" || key == "version")
        })
}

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
    Ok(read_both(path)?.0)
}

/// What is on, and which data extensions are not.
fn read_both(path: &Path) -> io::Result<(BTreeSet<String>, BTreeSet<String>)> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(e) => return Err(e),
    };
    let mut text = String::new();
    file.take(MAX_BYTES).read_to_string(&mut text)?;
    let value: Value = serde_json::from_str(&text).map_err(io::Error::other)?;
    let texts = |list: &Vec<Value>| -> BTreeSet<String> {
        let texts = list.iter().filter_map(Value::as_str);
        texts.map(str::to_owned).collect()
    };
    let listed = value["active"].as_array();
    let mut ids = texts(listed.ok_or_else(|| io::Error::other("no \"active\" list"))?);
    // What showed both kinds of clause keeps showing them.
    if value.get("version").is_none() && ids.contains(EFFECTS_ID) {
        ids.insert(REFINEMENTS_ID.to_owned());
    }
    if value["version"].as_u64().unwrap_or(0) < REACT_APART && ids.contains("typescript") {
        ids.insert("react".to_owned());
    }
    let withheld = value["withheld"].as_array().map(texts);
    Ok((ids, withheld.unwrap_or_default()))
}

/// The list for every project, with what the user has not chosen about yet.
fn read_global(path: &Path) -> io::Result<(BTreeSet<String>, BTreeSet<String>)> {
    let (mut ids, withheld) = read_both(path)?;
    let version = match fs::read(path) {
        Ok(text) => serde_json::from_slice::<Value>(&text)?["version"].as_u64(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    if version.unwrap_or(0) < SINCE_THE_START {
        ids.extend(FROM_THE_START.map(str::to_owned));
    }
    Ok((ids, withheld))
}

fn write(path: &Path, ids: &BTreeSet<String>, withheld: &BTreeSet<String>) -> io::Result<()> {
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(folder)?;
    let mut value = serde_json::json!({ "active": ids, "version": VERSION });
    if !withheld.is_empty() {
        value["withheld"] = serde_json::json!(withheld);
    }
    let text = serde_json::to_string_pretty(&value)?;
    let mut temporary = tempfile::NamedTempFile::new_in(folder)?;
    io::Write::write_all(&mut temporary, format!("{text}\n").as_bytes())?;
    temporary.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// What is on for `root`, and why part of it could not be read.
pub fn load_in(config: &Path, root: Option<&Path>) -> (Activation, Vec<String>) {
    let mut problems = Vec::new();
    let mut kept = |lists: io::Result<(BTreeSet<String>, BTreeSet<String>)>| {
        lists.unwrap_or_else(|e| {
            problems.push(e.to_string());
            Default::default()
        })
    };
    let (global, withheld) = kept(read_global(&global_file(config)));
    // Only the user says what is off everywhere else: a checkout does not.
    let (project, _) = root.map_or_else(Default::default, |root| {
        kept(project_file(root).and_then(|path| read_both(&path)))
    });
    let activation = Activation {
        global,
        project,
        withheld,
    };
    (activation, problems)
}

/// Puts `ids` in one scope and stores both lists that changed, or none.
pub fn set_in(config: &Path, root: Option<&Path>, ids: &[String], scope: Scope) -> io::Result<()> {
    if root.is_none() && scope == Scope::Project {
        return Err(io::Error::other("no project is open"));
    }
    let global = global_file(config);
    let project = root.map(project_file).transpose()?;
    let (active, withheld) = read_global(&global)?;
    let before = Activation {
        global: active,
        withheld,
        project: match &project {
            Some(path) => read(path)?,
            None => BTreeSet::new(),
        },
    };
    let mut after = before.clone();
    for id in ids {
        after.set(id, scope);
    }
    let nothing = BTreeSet::new();
    let project = project.filter(|_| after.project != before.project);
    let existed = project.as_ref().is_some_and(|path| path.exists());
    if let Some(path) = &project {
        write(path, &after.project, &nothing)?;
    }
    if (&after.global, &after.withheld) == (&before.global, &before.withheld) {
        return Ok(());
    }
    let folder = global.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let stored = platform::create_user_dirs(folder)
        .and_then(|()| write(&global, &after.global, &after.withheld));
    if let (Err(_), Some(path)) = (&stored, &project) {
        // The first error is the one to tell.
        let _ = match existed {
            true => write(path, &before.project, &nothing),
            false => fs::remove_file(path),
        };
    }
    stored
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
    fn a_list_from_before_react_keeps_coloring_its_files_until_it_is_switched_off() {
        let tmp = tempfile::tempdir().unwrap();
        let (config, react) = (tmp.path(), ["react".to_owned()]);
        let list = config.join("pr00fview").join(FILE);
        fs::create_dir_all(list.parent().unwrap()).unwrap();
        fs::write(&list, r#"{"active":["typescript"],"version":3}"#).unwrap();
        let kept = || load_in(config, None).0;
        // SQL was switched off there, and stays so.
        assert!(kept().active("react") && !kept().active("sql"));
        set_in(config, None, &react, Scope::Off).unwrap();
        assert!(kept().active("typescript") && !kept().active("react"));
        assert!(!kept().active("sql") && !kept().active("angular"));
    }

    #[test]
    fn a_list_beside_the_folder_is_moved_inside_once() {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path();
        let (before, now) = (config.join(FILE), config.join("pr00fview").join(FILE));
        let text = r#"{"active":["rust"],"version":3}"#;
        fs::write(&before, text).unwrap();
        let (kept, problems) = load_in(config, None);
        assert!(kept.active("rust") && !kept.active("sql") && problems.is_empty());
        assert!(!before.exists());
        assert_eq!(fs::read_to_string(&now).unwrap(), text);
        // The one inside wins over whatever is written outside later.
        fs::write(&before, r#"{"active":["bun"],"version":3}"#).unwrap();
        let (kept, _) = load_in(config, None);
        assert!(kept.active("rust") && !kept.active("bun") && before.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_list_that_is_a_link_is_read_where_it_is() {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path();
        let text = r#"{"active":["rust"],"version":3}"#;
        fs::write(config.join("mine.json"), text).unwrap();
        std::os::unix::fs::symlink("mine.json", config.join(FILE)).unwrap();
        for _ in 0..2 {
            assert!(load_in(config, None).0.active("rust"));
        }
        assert_eq!(fs::read_to_string(config.join(FILE)).unwrap(), text);
    }

    #[test]
    fn a_file_of_another_program_is_left_alone() {
        for text in [r#"{"active":["bun"],"theme":"x"}"#, r#"["bun"]"#, "{"] {
            let tmp = tempfile::tempdir().unwrap();
            let config = tmp.path();
            fs::write(config.join(FILE), text).unwrap();
            assert!(!load_in(config, None).0.active("bun"));
            set_in(config, None, &["rust".to_owned()], Scope::Global).unwrap();
            assert!(load_in(config, None).0.active("rust"));
            assert_eq!(fs::read_to_string(config.join(FILE)).unwrap(), text);
        }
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
        let list = config.join("pr00fview").join(FILE);
        fs::write(&list, r#"{"active":["bun"],"version":2}"#).unwrap();
        let (kept, _) = load_in(&config, None);
        assert!(kept.active("sql") && kept.active("bun"));
        fs::write(&list, "{").unwrap();
        let (broken, problems) = load_in(&config, None);
        assert!(!broken.active("sql") && problems.len() == 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_move_that_cannot_be_stored_whole_leaves_both_lists_as_they_were() {
        use pr00fview_core::domain::activation::data_id;
        let tmp = tempfile::tempdir().unwrap();
        let (config, root) = (tmp.path().join("config"), tmp.path().join("root"));
        fs::create_dir_all(&config).unwrap();
        fs::create_dir_all(&root).unwrap();
        let ids = [data_id("dotnet")];
        let list = root.join(".pr00fview").join(FILE);
        // The folder of the global list leads nowhere, so it cannot be written.
        std::os::unix::fs::symlink("nowhere/at/all", config.join("pr00fview")).unwrap();
        set_in(&config, Some(&root), &ids, Scope::Project).unwrap_err();
        assert!(!list.exists(), "no list is left in a project that had none");

        let before = r#"{"active":["rust"],"version":4}"#;
        fs::create_dir_all(list.parent().unwrap()).unwrap();
        fs::write(&list, before).unwrap();
        set_in(&config, Some(&root), &ids, Scope::Project).unwrap_err();
        assert_eq!(read(&list).unwrap(), ["rust".to_owned()].into());

        // And without a project nothing is taken off the others.
        fs::remove_file(config.join("pr00fview")).unwrap();
        set_in(&config, None, &ids, Scope::Project).unwrap_err();
        assert!(load_in(&config, None).0.active(&ids[0]));
        // Nor when it is the project that cannot be written.
        fs::remove_dir_all(list.parent().unwrap()).unwrap();
        fs::remove_dir(&root).unwrap();
        fs::write(&root, "a file").unwrap();
        set_in(&config, Some(&root), &ids, Scope::Project).unwrap_err();
        assert!(load_in(&config, None).0.active(&ids[0]));
    }

    #[test]
    fn a_data_extension_moved_to_a_project_is_off_in_the_others() {
        use pr00fview_core::domain::activation::data_id;
        let tmp = tempfile::tempdir().unwrap();
        let (config, one, two) = (
            tmp.path().join("config"),
            tmp.path().join("one"),
            tmp.path().join("two"),
        );
        fs::create_dir_all(&one).unwrap();
        fs::create_dir_all(&two).unwrap();
        let ids = [data_id("dotnet")];
        let scope = |root: &Path| load_in(&config, Some(root)).0.scope(&ids[0]);
        assert_eq!((scope(&one), scope(&two)), (Scope::Global, Scope::Global));
        set_in(&config, Some(&one), &ids, Scope::Project).unwrap();
        assert_eq!((scope(&one), scope(&two)), (Scope::Project, Scope::Off));
        // The other lists are written without losing it.
        set_in(&config, None, &["rust".to_owned()], Scope::Global).unwrap();
        assert_eq!((scope(&one), scope(&two)), (Scope::Project, Scope::Off));
        // The file of a checkout turns nothing off.
        let theirs = two.join(".pr00fview").join(FILE);
        fs::create_dir_all(theirs.parent().unwrap()).unwrap();
        fs::write(
            theirs,
            r#"{"active":[],"withheld":["data:mine"],"version":3}"#,
        )
        .unwrap();
        assert!(load_in(&config, Some(&two)).0.active("data:mine"));
        set_in(&config, Some(&one), &ids, Scope::Global).unwrap();
        assert_eq!((scope(&one), scope(&two)), (Scope::Global, Scope::Global));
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
