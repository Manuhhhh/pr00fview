use pr00fview_core::{
    domain::note::{Anchor, Note, Side},
    ports::notes::Notes,
};
use std::{fs, path::Path};
use verify_core::notes::UserNotes;

fn note(id: u64, source: Option<&str>, side: Side) -> Note {
    Note {
        id,
        source: source.map(Into::into),
        text: "breaks \"X\"\nsee é".into(),
        sent: id == 2,
        anchor: Anchor {
            file: "src/a.rs".into(),
            side,
            first: 7,
            lines: vec!["a".into(), String::new()],
            // Above what a JSON number holds as a float.
            above: u64::MAX - 1,
            covered: true,
            outdated: id == 2,
        },
    }
}

#[test]
fn notes_come_back_per_folder_privately_and_none_removes_the_file() {
    let folder = tempfile::tempdir().unwrap();
    let store = UserNotes::in_folder(folder.path());
    let root = Path::new("/w/one");
    let kept = [
        note(1, None, Side::New),
        note(2, Some("commit 1a2b"), Side::Old),
    ];
    store.save(root, &kept).unwrap();
    assert_eq!(store.load(root).unwrap(), kept);
    assert_eq!(store.load(Path::new("/w/two")).unwrap(), []);
    let file = fs::read_dir(folder.path()).unwrap().next().unwrap();
    let _meta = file.unwrap().metadata().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(_meta.permissions().mode() & 0o077, 0);
    }

    store.save(root, &[]).unwrap();
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
}

#[test]
fn damaged_notes_are_set_aside_instead_of_overwritten() {
    let folder = tempfile::tempdir().unwrap();
    let store = UserNotes::in_folder(folder.path());
    let root = Path::new("/w/one");
    let kept = [note(1, None, Side::New)];
    store.save(root, &kept).unwrap();
    let file = fs::read_dir(folder.path()).unwrap().next().unwrap();
    fs::write(file.unwrap().path(), r#"[{"id":1}]"#).unwrap();

    assert!(store.load(root).is_err());
    store.save(root, &kept).unwrap();
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 2);
}
