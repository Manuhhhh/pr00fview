use std::{fs, path::Path};

use pr00fview_core::domain::files::plain;
use pr00fview_core::ports::recent::RecentWorkspaces;
use verify_core::recent::UserRecent;

fn folder(base: &Path, name: &str) -> std::path::PathBuf {
    let path = base.join(name);
    fs::create_dir_all(&path).unwrap();
    path
}

fn roots(store: &UserRecent) -> Vec<std::path::PathBuf> {
    store.list(None).into_iter().map(|r| r.root).collect()
}

#[test]
fn remembered_workspaces_are_listed_newest_first_across_instances() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (folder(tmp.path(), "a"), folder(tmp.path(), "b"));
    let config = tmp.path().join("config");
    let store = UserRecent::in_config(&config);
    store.remember(&a).unwrap();
    store.remember(&b).unwrap();
    assert_eq!(roots(&UserRecent::in_config(&config)), [b, a]);
}

#[test]
fn the_order_of_the_user_survives_opening_and_the_last_one_is_known() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (folder(dir.path(), "a"), folder(dir.path(), "b"));
    let store = UserRecent::in_config(dir.path());
    store.remember(&a).unwrap();
    store.remember(&b).unwrap();
    store.reorder(&a, &b).unwrap();
    assert_eq!(roots(&store), [a.clone(), b.clone()]);
    store.remember(&b).unwrap();
    assert_eq!(roots(&store), [a.clone(), b.clone()]);
    assert_eq!(store.last(), Some(b.clone()));
    store.forget(&b).unwrap();
    assert_eq!(store.last(), None);
}

#[test]
fn a_folder_is_listed_once_however_it_is_spelled() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (folder(tmp.path(), "a"), folder(tmp.path(), "b"));
    let store = UserRecent::in_config(&tmp.path().join("config"));
    store.remember(&a).unwrap();
    store.remember(&b).unwrap();
    store.remember(&b.join("../a")).unwrap();
    assert_eq!(roots(&store), [b, plain(a.canonicalize().unwrap())]);
}

#[test]
fn a_forgotten_folder_leaves_the_list_and_stays_on_disk() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (folder(tmp.path(), "a"), folder(tmp.path(), "b"));
    let store = UserRecent::in_config(&tmp.path().join("config"));
    store.remember(&a).unwrap();
    store.remember(&b).unwrap();
    store.forget(&b.join("../a")).unwrap();
    assert_eq!(roots(&store), std::slice::from_ref(&b));
    assert!(a.is_dir());
}

#[test]
fn a_folder_that_no_longer_exists_is_skipped() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (folder(tmp.path(), "a"), folder(tmp.path(), "b"));
    let store = UserRecent::in_config(&tmp.path().join("config"));
    store.remember(&a).unwrap();
    store.remember(&b).unwrap();
    fs::remove_dir(&b).unwrap();
    assert_eq!(roots(&store), [a]);
}

#[test]
fn a_missing_or_malformed_file_is_an_empty_list_and_is_replaced() {
    let tmp = tempfile::tempdir().unwrap();
    let a = folder(tmp.path(), "a");
    let config = tmp.path().join("config");
    let store = UserRecent::in_config(&config);
    assert_eq!(roots(&store), Vec::<std::path::PathBuf>::new());
    folder(&config, "pr00fview");
    for bad in ["", "{", "{\"a\":1}", "[1,2]"] {
        fs::write(config.join("pr00fview/workspaces.json"), bad).unwrap();
        assert_eq!(roots(&store), Vec::<std::path::PathBuf>::new(), "{bad}");
    }
    store.remember(&a).unwrap();
    assert_eq!(roots(&store), [a]);
}

#[test]
fn only_the_open_folder_is_marked_current() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (folder(tmp.path(), "a"), folder(tmp.path(), "b"));
    let store = UserRecent::in_config(&tmp.path().join("config"));
    store.remember(&a).unwrap();
    store.remember(&b).unwrap();
    let marked: Vec<bool> = store
        .list(Some(&a.join("../a")))
        .iter()
        .map(|r| r.current)
        .collect();
    assert_eq!(marked, [false, true]);
}

fn name_of(files: &[(&str, &str)]) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let root = folder(tmp.path(), "folder-name");
    for (file, text) in files {
        fs::write(root.join(file), text).unwrap();
    }
    UserRecent::in_config(&tmp.path().join("config")).name(&root)
}

#[test]
fn the_cargo_package_name_names_the_workspace() {
    let manifest = "[dependencies]\nname = \"no\"\n\n[package] # the crate\nversion = \"1.0.0\"\nname = \"gridlib\" # shown\n";
    assert_eq!(name_of(&[("Cargo.toml", manifest)]), "gridlib");
    assert_eq!(
        name_of(&[("Cargo.toml", "[package]\nname='single'\n")]),
        "single"
    );
}

#[test]
fn package_json_names_a_project_without_a_cargo_package() {
    let json = ("package.json", r#"{"name": "web-app"}"#);
    assert_eq!(name_of(&[json]), "web-app");
    let virtual_workspace = ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n");
    assert_eq!(name_of(&[virtual_workspace, json]), "web-app");
}

#[test]
fn an_unrecognized_project_takes_the_folder_name() {
    assert_eq!(name_of(&[]), "folder-name");
    assert_eq!(
        name_of(&[("Cargo.toml", "[workspace]\nmembers = []\n")]),
        "folder-name"
    );
    assert_eq!(
        name_of(&[("Cargo.toml", "[package]\nname = \n")]),
        "folder-name"
    );
    assert_eq!(name_of(&[("package.json", "{")]), "folder-name");
    assert_eq!(
        name_of(&[("package.json", r#"{"name": " "}"#)]),
        "folder-name"
    );
}

#[test]
fn listed_entries_carry_the_project_name() {
    let tmp = tempfile::tempdir().unwrap();
    let a = folder(tmp.path(), "a");
    fs::write(a.join("Cargo.toml"), "[package]\nname = \"gridlib\"\n").unwrap();
    let store = UserRecent::in_config(&tmp.path().join("config"));
    store.remember(&a).unwrap();
    assert_eq!(store.list(None)[0].name, "gridlib");
}

#[test]
fn a_linked_worktree_belongs_to_its_listed_project() {
    let tmp = tempfile::tempdir().unwrap();
    let (main, tree) = (folder(tmp.path(), "main"), folder(tmp.path(), "tree"));
    let git = folder(&main, ".git/worktrees/tree");
    fs::write(tree.join(".git"), format!("gitdir: {}\n", git.display())).unwrap();
    let other = folder(tmp.path(), "other");
    let store = UserRecent::in_config(&tmp.path().join("config"));

    // Without its project listed it is a project of its own.
    store.remember(&tree).unwrap();
    assert_eq!(roots(&store), std::slice::from_ref(&tree));
    store.forget(&tree).unwrap();

    store.remember(&other).unwrap();
    store.remember(&main).unwrap();
    store.remember(&tree).unwrap();
    assert_eq!(roots(&store), [main.clone(), other.clone()]);
    assert_eq!(store.last(), Some(tree.clone()));
    let current: Vec<_> = store.list(Some(&tree)).iter().map(|r| r.current).collect();
    assert_eq!(current, [true, false]);
    // Removing the open project takes it off from any of its worktrees.
    store.forget(&tree).unwrap();
    assert_eq!(roots(&store), [other]);
    assert_eq!(store.last(), None);
}

#[test]
fn undo_restores_position_without_changing_the_startup_project() {
    let dir = tempfile::tempdir().unwrap();
    let store = UserRecent::in_config(dir.path());
    let a = folder(dir.path(), "a");
    let b = folder(dir.path(), "b");
    let c = folder(dir.path(), "c");
    for path in [&a, &b, &c] {
        store.remember(path).unwrap();
    }
    store.forget(&b).unwrap();
    store.restore(&b, 1).unwrap();
    assert_eq!(store.last(), Some(c.clone()));
    assert_eq!(roots(&store), [c, b, a]);
}

#[test]
fn undo_does_not_evict_another_project_when_recents_have_filled_up() {
    let dir = tempfile::tempdir().unwrap();
    let store = UserRecent::in_config(dir.path());
    let removed = folder(dir.path(), "removed");
    for index in 0..pr00fview_core::domain::recent::LIMIT {
        store
            .remember(&folder(dir.path(), &index.to_string()))
            .unwrap();
    }
    let before = roots(&store);
    assert!(store.restore(&removed, 0).is_err());
    assert_eq!(roots(&store), before);
}
