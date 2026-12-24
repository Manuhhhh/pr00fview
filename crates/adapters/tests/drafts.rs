use pr00fview_core::ports::drafts::{Drafts, Unsaved};
use std::path::Path;
use verify_core::drafts::UserDrafts;

#[test]
fn drafts_come_back_per_workspace_privately_and_none_removes_the_file() {
    let folder = tempfile::tempdir().unwrap();
    let store = UserDrafts::in_folder(folder.path());
    let root = Path::new("/w/one");
    let kept = vec![Unsaved {
        path: "/w/one/a.rs".into(),
        baseline: "old\n".into(),
        text: "new \"text\" é\n".into(),
    }];
    store.save(root, &kept).unwrap();
    assert_eq!(store.load(root).unwrap(), kept);
    assert_eq!(store.load(Path::new("/w/two")).unwrap(), []);
    let file = std::fs::read_dir(folder.path()).unwrap().next().unwrap();
    let _meta = file.unwrap().metadata().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(_meta.permissions().mode() & 0o077, 0);
    }

    store.save(root, &[]).unwrap();
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
}

#[test]
fn damaged_drafts_are_set_aside_instead_of_overwritten() {
    let folder = tempfile::tempdir().unwrap();
    let store = UserDrafts::in_folder(folder.path());
    let root = Path::new("/w/one");
    let kept = [Unsaved {
        path: "/w/one/a.rs".into(),
        baseline: String::new(),
        text: "x".into(),
    }];
    store.save(root, &kept).unwrap();
    let file = std::fs::read_dir(folder.path()).unwrap().next().unwrap();
    std::fs::write(file.unwrap().path(), "not json").unwrap();

    assert!(store.load(root).is_err());
    store.save(root, &kept).unwrap();
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 2);
}
