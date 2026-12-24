//! What counts as a change in the folders where extensions live.
use std::{fs, path::PathBuf};

use verify_core::extension_watch::{Stamp, stamp};

/// The folders whose number is another one, by name.
fn changed(before: &Stamp, after: &Stamp) -> Vec<String> {
    let all = before.keys().chain(after.keys());
    let mut names: Vec<_> = all
        .filter(|f| before.get(*f) != after.get(*f))
        .map(|f| f.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names.dedup();
    names
}

#[test]
fn only_the_extension_that_was_touched_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let places: [PathBuf; 2] = ["extensions", "providers"].map(|p| tmp.path().join(p));
    assert!(stamp(&places).is_empty(), "folders that do not exist");

    let (one, two) = (places[0].join("one"), places[1].join("two"));
    fs::create_dir_all(one.join("icons")).unwrap();
    fs::create_dir_all(&two).unwrap();
    fs::write(two.join("run.sh"), "a").unwrap();
    let first = stamp(&places);
    assert_eq!(first.len(), 2);
    assert_eq!(first, stamp(&places), "nothing was touched");

    fs::write(two.join("run.sh"), "longer").unwrap();
    let written = stamp(&places);
    assert_eq!(changed(&first, &written), ["two"]);

    fs::write(one.join("icons/a.svg"), "x").unwrap();
    let nested = stamp(&places);
    assert_eq!(changed(&written, &nested), ["one"]);

    fs::rename(two.join("run.sh"), two.join("go.sh")).unwrap();
    let renamed = stamp(&places);
    assert_eq!(changed(&nested, &renamed), ["two"]);

    fs::remove_dir_all(&two).unwrap();
    fs::create_dir(places[0].join("three")).unwrap();
    assert_eq!(changed(&renamed, &stamp(&places)), ["three", "two"]);
}
