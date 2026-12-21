//! The on-disk statement baseline, through `FsBaseline`.
use std::{
    fs,
    path::{Path, PathBuf},
};

use proofview_core::ports::statements::StatementBaseline;
use tempfile::TempDir;
use verify_core::{baseline::FsBaseline, sha256::sha256_hex};

const KEY: &str = "src/grid.rs";

fn entries() -> Vec<(String, String)> {
    vec![
        ("grid.one".into(), "(x : Nat) : x = x".into()),
        ("grid.two".into(), "∀ y, y ≤ y + 1".into()),
    ]
}

fn file(root: &Path, key: &str) -> PathBuf {
    root.join(format!(
        ".proofview/baseline/{}.txt",
        sha256_hex(key.as_bytes())
    ))
}

fn prev(root: &Path, key: &str) -> PathBuf {
    root.join(format!(
        ".proofview/baseline/{}.prev.txt",
        sha256_hex(key.as_bytes())
    ))
}

fn one(name: &str) -> Vec<(String, String)> {
    vec![(name.to_string(), "True".to_string())]
}

fn saved() -> (TempDir, FsBaseline, Vec<u8>) {
    let dir = TempDir::new().unwrap();
    let store = FsBaseline::new(dir.path());
    store.save(Path::new(KEY), &entries()).unwrap();
    let bytes = fs::read(file(dir.path(), KEY)).unwrap();
    (dir, store, bytes)
}

fn files_below(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            files_below(&p, out);
        } else {
            out.push(p);
        }
    }
}

#[test]
fn saved_entries_load_back_unchanged() {
    let (_dir, store, _) = saved();
    assert_eq!(store.load(Path::new(KEY)), Ok(Some(entries())));
}

#[test]
fn an_empty_baseline_roundtrips_and_is_not_missing() {
    let dir = TempDir::new().unwrap();
    let store = FsBaseline::new(dir.path());
    store.save(Path::new(KEY), &[]).unwrap();
    assert_eq!(store.load(Path::new(KEY)), Ok(Some(Vec::new())));
}

#[test]
fn a_second_save_replaces_the_first() {
    let (_dir, store, _) = saved();
    let one = vec![("only".to_string(), "True".to_string())];
    store.save(Path::new(KEY), &one).unwrap();
    assert_eq!(store.load(Path::new(KEY)), Ok(Some(one)));
}

#[test]
fn a_target_never_saved_loads_as_none() {
    let dir = TempDir::new().unwrap();
    assert_eq!(FsBaseline::new(dir.path()).load(Path::new(KEY)), Ok(None));
    let (_d, store, _) = saved();
    assert_eq!(store.load(Path::new("src/other.rs")), Ok(None));
}

#[test]
fn the_file_has_the_documented_format() {
    let (_dir, _, bytes) = saved();
    let text = String::from_utf8(bytes).unwrap();
    let body = "proofview-baseline v1\nsrc/grid.rs\ngrid.one\t(x : Nat) : x = x\ngrid.two\t∀ y, y ≤ y + 1\n";
    assert_eq!(
        text,
        format!("{body}sha256 {}\n", sha256_hex(body.as_bytes()))
    );
}

#[test]
fn every_truncation_is_rejected() {
    let (dir, store, bytes) = saved();
    for n in 0..bytes.len() {
        fs::write(file(dir.path(), KEY), &bytes[..n]).unwrap();
        assert!(
            store.load(Path::new(KEY)).is_err(),
            "prefix of {n} bytes accepted"
        );
    }
}

#[test]
fn every_flipped_byte_is_rejected() {
    let (dir, store, bytes) = saved();
    for i in 0..bytes.len() {
        let mut bad = bytes.clone();
        bad[i] ^= 0x01;
        fs::write(file(dir.path(), KEY), &bad).unwrap();
        assert!(store.load(Path::new(KEY)).is_err(), "flip at {i} accepted");
    }
}

#[test]
fn trailing_bytes_are_rejected() {
    let (dir, store, mut bytes) = saved();
    bytes.extend_from_slice(b"extra\n");
    fs::write(file(dir.path(), KEY), &bytes).unwrap();
    assert!(store.load(Path::new(KEY)).is_err());
}

#[test]
fn non_utf8_content_is_rejected() {
    let (dir, store, _) = saved();
    fs::write(file(dir.path(), KEY), [0xff, 0xfe, 0x00]).unwrap();
    assert!(store.load(Path::new(KEY)).is_err());
}

/// Rebuilds a valid checksum so only the tampered part can be the reason.
fn sealed(body: &str) -> String {
    format!("{body}sha256 {}\n", sha256_hex(body.as_bytes()))
}

#[test]
fn another_version_with_a_valid_checksum_is_rejected_with_a_reason() {
    let (dir, store, _) = saved();
    let body = "proofview-baseline v2\nsrc/grid.rs\na\tb\n";
    fs::write(file(dir.path(), KEY), sealed(body)).unwrap();
    let err = store.load(Path::new(KEY)).unwrap_err();
    assert!(err.contains("version"), "{err}");
}

#[test]
fn a_baseline_stored_for_another_key_is_rejected() {
    let (dir, store, _) = saved();
    let body = "proofview-baseline v1\nsrc/other.rs\na\tb\n";
    fs::write(file(dir.path(), KEY), sealed(body)).unwrap();
    let err = store.load(Path::new(KEY)).unwrap_err();
    assert!(err.contains("src/other.rs") || err.contains("key"), "{err}");
}

#[test]
fn a_line_without_a_tab_is_rejected() {
    let (dir, store, _) = saved();
    let body = "proofview-baseline v1\nsrc/grid.rs\nno tab here\n";
    fs::write(file(dir.path(), KEY), sealed(body)).unwrap();
    assert!(store.load(Path::new(KEY)).is_err());
}

#[test]
fn a_directory_in_place_of_the_file_is_an_error_not_none() {
    let dir = TempDir::new().unwrap();
    fs::create_dir_all(file(dir.path(), KEY)).unwrap();
    assert!(FsBaseline::new(dir.path()).load(Path::new(KEY)).is_err());
}

#[test]
fn entries_that_cannot_be_stored_faithfully_are_refused_and_leave_the_old_baseline() {
    let (dir, store, before) = saved();
    let bad = [
        ("a\nb", "s"),
        ("a\rb", "s"),
        ("a\tb", "s"),
        ("a", "s\nt"),
        ("a", "s\rt"),
    ];
    for (name, statement) in bad {
        let r = store.save(Path::new(KEY), &[(name.to_string(), statement.to_string())]);
        assert!(r.is_err(), "{name:?} {statement:?} accepted");
        assert_eq!(fs::read(file(dir.path(), KEY)).unwrap(), before);
    }
}

#[test]
fn a_tab_in_a_statement_roundtrips() {
    let dir = TempDir::new().unwrap();
    let store = FsBaseline::new(dir.path());
    let e = vec![("a".to_string(), "x\ty".to_string())];
    store.save(Path::new(KEY), &e).unwrap();
    assert_eq!(store.load(Path::new(KEY)), Ok(Some(e)));
}

#[test]
fn a_key_with_a_line_break_is_refused() {
    let dir = TempDir::new().unwrap();
    let store = FsBaseline::new(dir.path());
    assert!(store.save(Path::new("a\nb.rs"), &entries()).is_err());
}

#[test]
fn only_files_below_proofview_baseline_are_written_even_for_hostile_keys() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("ws");
    fs::create_dir(&root).unwrap();
    let store = FsBaseline::new(&root);
    for key in [
        "src/grid.rs",
        "../../escape.rs",
        "/abs/path.rs",
        "a/../../b.rs",
    ] {
        store.save(Path::new(key), &entries()).unwrap();
        assert_eq!(store.load(Path::new(key)), Ok(Some(entries())));
    }
    let mut found = Vec::new();
    files_below(dir.path(), &mut found);
    // Each key leaves its baseline and the `.prev` marker of "nothing before".
    assert_eq!(found.len(), 8);
    let allowed = root.join(".proofview/baseline");
    assert!(found.iter().all(|p| p.starts_with(&allowed)), "{found:?}");
    assert!(
        found
            .iter()
            .all(|p| p.extension().is_some_and(|e| e == "txt"))
    );
}

#[test]
fn roundtrips_trailing_space_empty_name_and_empty_statement() {
    let dir = TempDir::new().unwrap();
    let store = FsBaseline::new(dir.path());
    let odd: Vec<(String, String)> = vec![
        ("a ".into(), "x".into()),
        ("".into(), "y".into()),
        ("b".into(), "".into()),
    ];
    store.save(Path::new(KEY), &odd).unwrap();
    assert_eq!(store.load(Path::new(KEY)).unwrap(), Some(odd));
}

#[cfg(unix)]
#[test]
fn a_symlink_in_place_of_the_baseline_file_is_an_error_and_save_replaces_it() {
    let (dir, store, valid) = saved();
    let path = file(dir.path(), KEY);
    let target = dir.path().join("elsewhere.txt");
    fs::write(&target, &valid).unwrap();
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert!(store.load(Path::new(KEY)).is_err());

    let fresh = vec![("only".to_string(), "p".to_string())];
    store.save(Path::new(KEY), &fresh).unwrap();
    assert!(
        !fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read(&target).unwrap(),
        valid,
        "the target was not touched"
    );
    assert_eq!(store.load(Path::new(KEY)).unwrap(), Some(fresh));
}

const NONE_MARKER: &[u8] = b"proofview-baseline none\n";

#[test]
fn nothing_is_undoable_before_any_save() {
    let dir = TempDir::new().unwrap();
    let store = FsBaseline::new(dir.path());
    assert_eq!(store.has_previous(Path::new(KEY)), Ok(false));
    let err = store.undo(Path::new(KEY)).unwrap_err();
    assert!(err.contains("nothing to undo"), "{err}");
}

#[test]
fn the_first_save_keeps_a_none_marker_as_previous() {
    let (dir, store, _) = saved();
    assert_eq!(fs::read(prev(dir.path(), KEY)).unwrap(), NONE_MARKER);
    assert_eq!(store.has_previous(Path::new(KEY)), Ok(true));
}

#[test]
fn a_second_save_keeps_the_exact_bytes_of_the_first_as_previous() {
    let (dir, store, first) = saved();
    store.save(Path::new(KEY), &one("later")).unwrap();
    assert_eq!(fs::read(prev(dir.path(), KEY)).unwrap(), first);
    assert_eq!(store.has_previous(Path::new(KEY)), Ok(true));
}

#[test]
fn undo_after_two_accepts_restores_the_first_and_forgets_the_previous() {
    let (dir, store, first) = saved();
    store.save(Path::new(KEY), &one("later")).unwrap();
    // A new store on the same folder: the previous lives on disk, not in memory.
    let reopened = FsBaseline::new(dir.path());
    reopened.undo(Path::new(KEY)).unwrap();
    assert_eq!(fs::read(file(dir.path(), KEY)).unwrap(), first);
    assert_eq!(reopened.load(Path::new(KEY)), Ok(Some(entries())));
    assert!(!prev(dir.path(), KEY).exists());
    assert_eq!(reopened.has_previous(Path::new(KEY)), Ok(false));
}

#[test]
fn undoing_the_first_accept_returns_to_no_baseline() {
    let (dir, store, _) = saved();
    store.undo(Path::new(KEY)).unwrap();
    assert_eq!(store.load(Path::new(KEY)), Ok(None));
    assert!(!file(dir.path(), KEY).exists());
    assert!(!prev(dir.path(), KEY).exists());
    assert_eq!(store.has_previous(Path::new(KEY)), Ok(false));
}

#[test]
fn only_one_level_can_be_undone() {
    let (dir, store, _) = saved();
    store.save(Path::new(KEY), &one("later")).unwrap();
    store.undo(Path::new(KEY)).unwrap();
    let current = fs::read(file(dir.path(), KEY)).unwrap();
    let err = store.undo(Path::new(KEY)).unwrap_err();
    assert!(err.contains("nothing to undo"), "{err}");
    assert_eq!(fs::read(file(dir.path(), KEY)).unwrap(), current);
}

#[test]
fn a_corrupt_previous_is_an_error_and_undo_leaves_the_current_untouched() {
    let (dir, store, _) = saved();
    store.save(Path::new(KEY), &one("later")).unwrap();
    let current = fs::read(file(dir.path(), KEY)).unwrap();
    for bad in [
        b"garbage".to_vec(),
        Vec::new(),
        b"proofview-baseline none".to_vec(),
        b"proofview-baseline none\nextra".to_vec(),
        vec![0xff, 0xfe],
    ] {
        fs::write(prev(dir.path(), KEY), &bad).unwrap();
        assert!(store.has_previous(Path::new(KEY)).is_err(), "{bad:?}");
        assert!(store.undo(Path::new(KEY)).is_err(), "{bad:?}");
        assert_eq!(fs::read(file(dir.path(), KEY)).unwrap(), current);
        assert_eq!(fs::read(prev(dir.path(), KEY)).unwrap(), bad);
    }
}

#[test]
fn a_previous_stored_for_another_key_is_rejected() {
    let (dir, store, _) = saved();
    let body = "proofview-baseline v1\nsrc/other.rs\na\tb\n";
    fs::write(prev(dir.path(), KEY), sealed(body)).unwrap();
    assert!(store.has_previous(Path::new(KEY)).is_err());
    assert!(store.undo(Path::new(KEY)).is_err());
}

#[test]
fn a_refused_save_keeps_the_current_and_the_previous_byte_identical() {
    let (dir, store, _) = saved();
    store.save(Path::new(KEY), &one("later")).unwrap();
    let (current, before) = (
        fs::read(file(dir.path(), KEY)).unwrap(),
        fs::read(prev(dir.path(), KEY)).unwrap(),
    );
    assert!(
        store
            .save(Path::new(KEY), &[("a\nb".into(), "s".into())])
            .is_err()
    );
    assert!(store.save(Path::new("a\nb.rs"), &entries()).is_err());
    assert_eq!(fs::read(file(dir.path(), KEY)).unwrap(), current);
    assert_eq!(fs::read(prev(dir.path(), KEY)).unwrap(), before);
}

#[test]
fn saving_over_a_corrupt_current_works_and_leaves_nothing_to_undo() {
    let (dir, store, _) = saved();
    store.save(Path::new(KEY), &one("later")).unwrap();
    fs::write(file(dir.path(), KEY), b"corrupt").unwrap();
    store.save(Path::new(KEY), &one("recovered")).unwrap();
    assert_eq!(store.load(Path::new(KEY)), Ok(Some(one("recovered"))));
    assert!(
        !prev(dir.path(), KEY).exists(),
        "the old previous is dropped"
    );
    assert_eq!(store.has_previous(Path::new(KEY)), Ok(false));
}

#[test]
fn hostile_keys_keep_their_previous_below_the_baseline_folder_and_undo_there() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("ws");
    fs::create_dir(&root).unwrap();
    let store = FsBaseline::new(&root);
    for key in ["../../escape.rs", "/abs/path.rs", "a/../../b.rs"] {
        store.save(Path::new(key), &entries()).unwrap();
        store.save(Path::new(key), &one("later")).unwrap();
        assert_eq!(store.has_previous(Path::new(key)), Ok(true));
        store.undo(Path::new(key)).unwrap();
        assert_eq!(store.load(Path::new(key)), Ok(Some(entries())));
    }
    let mut found = Vec::new();
    files_below(dir.path(), &mut found);
    let allowed = root.join(".proofview/baseline");
    assert_eq!(found.len(), 3);
    assert!(found.iter().all(|p| p.starts_with(&allowed)), "{found:?}");
}

#[cfg(unix)]
#[test]
fn a_symlink_in_place_of_the_previous_is_an_error_and_nothing_is_followed() {
    let (dir, store, _) = saved();
    store.save(Path::new(KEY), &one("later")).unwrap();
    let current = fs::read(file(dir.path(), KEY)).unwrap();
    let path = prev(dir.path(), KEY);
    let target = dir.path().join("elsewhere.txt");
    fs::write(&target, NONE_MARKER).unwrap();
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert!(store.has_previous(Path::new(KEY)).is_err());
    assert!(store.undo(Path::new(KEY)).is_err());
    assert_eq!(fs::read(file(dir.path(), KEY)).unwrap(), current);
    assert_eq!(fs::read(&target).unwrap(), NONE_MARKER);
}

#[cfg(unix)]
#[test]
fn a_symlinked_baseline_folder_refuses_has_previous_and_undo() {
    let (dir, store, _) = saved();
    let real = dir.path().join(".proofview/baseline-real");
    fs::rename(dir.path().join(".proofview/baseline"), &real).unwrap();
    std::os::unix::fs::symlink(&real, dir.path().join(".proofview/baseline")).unwrap();
    assert!(store.has_previous(Path::new(KEY)).is_err());
    assert!(store.undo(Path::new(KEY)).is_err());
}

#[test]
fn clearing_leaves_no_baseline_and_undo_restores_the_exact_bytes() {
    let (dir, store, bytes) = saved();
    store.clear(Path::new(KEY)).unwrap();
    assert_eq!(store.load(Path::new(KEY)), Ok(None));
    assert!(!file(dir.path(), KEY).exists());
    assert_eq!(fs::read(prev(dir.path(), KEY)).unwrap(), bytes);
    assert_eq!(store.has_previous(Path::new(KEY)), Ok(true));
    store.undo(Path::new(KEY)).unwrap();
    assert_eq!(fs::read(file(dir.path(), KEY)).unwrap(), bytes);
    assert_eq!(store.load(Path::new(KEY)), Ok(Some(entries())));
    assert_eq!(store.has_previous(Path::new(KEY)), Ok(false));
}

#[test]
fn clearing_replaces_an_older_previous_with_what_it_removes() {
    let (dir, store, _) = saved();
    store.save(Path::new(KEY), &one("later")).unwrap();
    let current = fs::read(file(dir.path(), KEY)).unwrap();
    store.clear(Path::new(KEY)).unwrap();
    assert_eq!(fs::read(prev(dir.path(), KEY)).unwrap(), current);
    store.undo(Path::new(KEY)).unwrap();
    assert_eq!(store.load(Path::new(KEY)), Ok(Some(one("later"))));
}

#[test]
fn clearing_with_no_baseline_is_an_error_and_writes_nothing() {
    let dir = TempDir::new().unwrap();
    let store = FsBaseline::new(dir.path());
    let err = store.clear(Path::new(KEY)).unwrap_err();
    assert!(err.contains("nothing to clear"), "{err}");
    assert!(!dir.path().join(".proofview").exists());
    // Also when the folder exists but this key has no file.
    store.save(Path::new("other.rs"), &entries()).unwrap();
    let mut before = Vec::new();
    files_below(dir.path(), &mut before);
    assert!(store.clear(Path::new(KEY)).is_err());
    let mut after = Vec::new();
    files_below(dir.path(), &mut after);
    assert_eq!(before, after);
    assert!(!prev(dir.path(), KEY).exists());
}

#[test]
fn clearing_over_a_corrupt_current_works_and_leaves_nothing_to_undo() {
    let (dir, store, _) = saved();
    store.save(Path::new(KEY), &one("later")).unwrap();
    fs::write(file(dir.path(), KEY), b"corrupt").unwrap();
    store.clear(Path::new(KEY)).unwrap();
    assert_eq!(store.load(Path::new(KEY)), Ok(None));
    assert!(!prev(dir.path(), KEY).exists(), "no previous is kept");
    assert_eq!(store.has_previous(Path::new(KEY)), Ok(false));
}

#[test]
fn a_refused_clear_keeps_the_current_and_the_previous_byte_identical() {
    let (dir, store, _) = saved();
    store.save(Path::new(KEY), &one("later")).unwrap();
    let (current, before) = (
        fs::read(file(dir.path(), KEY)).unwrap(),
        fs::read(prev(dir.path(), KEY)).unwrap(),
    );
    assert!(store.clear(Path::new("a\nb.rs")).is_err());
    assert_eq!(fs::read(file(dir.path(), KEY)).unwrap(), current);
    assert_eq!(fs::read(prev(dir.path(), KEY)).unwrap(), before);
}

#[test]
fn hostile_keys_clear_and_undo_below_the_baseline_folder() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("ws");
    fs::create_dir(&root).unwrap();
    let store = FsBaseline::new(&root);
    for key in ["../../escape.rs", "/abs/path.rs", "a/../../b.rs"] {
        store.save(Path::new(key), &entries()).unwrap();
        store.clear(Path::new(key)).unwrap();
        assert_eq!(store.load(Path::new(key)), Ok(None));
        store.undo(Path::new(key)).unwrap();
        assert_eq!(store.load(Path::new(key)), Ok(Some(entries())));
    }
    let mut found = Vec::new();
    files_below(dir.path(), &mut found);
    let allowed = root.join(".proofview/baseline");
    assert_eq!(found.len(), 3);
    assert!(found.iter().all(|p| p.starts_with(&allowed)), "{found:?}");
}

#[cfg(unix)]
#[test]
fn a_symlink_in_place_of_the_previous_is_replaced_not_followed_by_clear() {
    let (dir, store, bytes) = saved();
    store.save(Path::new(KEY), &one("later")).unwrap();
    let current = fs::read(file(dir.path(), KEY)).unwrap();
    let path = prev(dir.path(), KEY);
    let target = dir.path().join("elsewhere.txt");
    fs::write(&target, NONE_MARKER).unwrap();
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    store.clear(Path::new(KEY)).unwrap();
    assert_eq!(fs::read(&target).unwrap(), NONE_MARKER);
    assert!(
        !fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(&path).unwrap(), current);
    assert_ne!(current, bytes);
}

#[cfg(unix)]
#[test]
fn a_symlinked_baseline_folder_refuses_clear() {
    let (dir, store, _) = saved();
    let real = dir.path().join(".proofview/baseline-real");
    fs::rename(dir.path().join(".proofview/baseline"), &real).unwrap();
    std::os::unix::fs::symlink(&real, dir.path().join(".proofview/baseline")).unwrap();
    let count = fs::read_dir(&real).unwrap().count();
    assert!(store.clear(Path::new(KEY)).is_err());
    assert_eq!(fs::read_dir(&real).unwrap().count(), count);
    assert!(
        real.join(file(dir.path(), KEY).file_name().unwrap())
            .exists()
    );
}

#[cfg(unix)]
#[test]
fn a_symlink_in_place_of_the_baseline_file_is_removed_by_clear_without_following_it() {
    let (dir, store, _) = saved();
    let target = dir.path().join("elsewhere.txt");
    fs::write(&target, b"keep me").unwrap();
    let path = file(dir.path(), KEY);
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    store.clear(Path::new(KEY)).unwrap();
    assert!(fs::symlink_metadata(&path).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"keep me");
    assert!(!prev(dir.path(), KEY).exists());
}

#[test]
fn a_directory_in_place_of_the_file_makes_clear_fail_and_stay_put() {
    let (dir, store, _) = saved();
    let path = file(dir.path(), KEY);
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(store.clear(Path::new(KEY)).is_err());
    assert!(path.is_dir());
}
