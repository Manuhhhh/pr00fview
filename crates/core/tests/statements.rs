//! Computing and accepting the statement baseline of a target, with fake files and store.
mod support;

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};

use proofview_core::{
    application::{
        statements::{StatementCheck, accept_statements, check_statements, undo_statements},
        workspace::Target,
    },
    domain::statement::StatementState,
    ports::statements::StatementBaseline,
};
use support::{LineThms, MemFiles};

type Entries = Vec<(String, String)>;

#[derive(Default)]
struct MemStore {
    saved: RefCell<Option<Entries>>,
    load_error: Option<String>,
    save_error: Option<String>,
    previous: Option<Result<bool, String>>,
    undo_error: Option<String>,
    undone: RefCell<Vec<PathBuf>>,
    keys: RefCell<Vec<PathBuf>>,
}

impl StatementBaseline for MemStore {
    fn load(&self, key: &Path) -> Result<Option<Entries>, String> {
        self.keys.borrow_mut().push(key.to_path_buf());
        match &self.load_error {
            Some(e) => Err(e.clone()),
            None => Ok(self.saved.borrow().clone()),
        }
    }

    fn save(&self, key: &Path, entries: &[(String, String)]) -> Result<(), String> {
        self.keys.borrow_mut().push(key.to_path_buf());
        match &self.save_error {
            Some(e) => Err(e.clone()),
            None => {
                *self.saved.borrow_mut() = Some(entries.to_vec());
                Ok(())
            }
        }
    }

    fn has_previous(&self, key: &Path) -> Result<bool, String> {
        self.keys.borrow_mut().push(key.to_path_buf());
        self.previous.clone().unwrap_or(Ok(false))
    }

    fn undo(&self, key: &Path) -> Result<(), String> {
        self.keys.borrow_mut().push(key.to_path_buf());
        self.undone.borrow_mut().push(key.to_path_buf());
        match &self.undo_error {
            Some(e) => Err(e.clone()),
            None => Ok(()),
        }
    }
}

fn target() -> Target {
    Target {
        rust: "src/grid.rs".into(),
        lean: vec!["verification/A.lean".into(), "verification/B.lean".into()],
        module: "grid".into(),
    }
}

fn files(a: &str, b: &str) -> MemFiles {
    MemFiles::default()
        .with("verification/A.lean", a)
        .with("verification/B.lean", b)
}

fn check(files: &MemFiles, store: &MemStore) -> Result<StatementCheck, String> {
    check_statements(files, &LineThms, store, &target(), Path::new("src/grid.rs"))
}

const A: &str = "theorem grid.one (x : Nat) : x = x := by\n  rfl\n";
const B: &str = "theorem unrelated (y : Nat) : y + 0 = y := by\n  simp\n";

#[test]
fn without_a_baseline_every_theorem_has_none_and_names_follow_the_files() {
    let c = check(&files(A, B), &MemStore::default()).unwrap();
    assert_eq!(c.names, ["grid.one", "unrelated"]);
    assert_eq!(c.report.theorems, vec![StatementState::NoBaseline; 2]);
    assert_eq!(c.snapshot.len(), 2);
    assert_eq!(c.snapshot[0].0, "grid.one");
}

#[test]
fn accepting_then_checking_reports_unchanged_under_the_same_key() {
    let (f, store) = (files(A, B), MemStore::default());
    accept_statements(
        &store,
        Path::new("src/grid.rs"),
        &check(&f, &store).unwrap(),
    )
    .unwrap();
    let c = check(&f, &store).unwrap();
    assert_eq!(c.report.theorems, vec![StatementState::Unchanged; 2]);
    assert!(c.report.removed.is_empty());
    assert!(
        store
            .keys
            .borrow()
            .iter()
            .all(|k| k == Path::new("src/grid.rs"))
    );
}

#[test]
fn a_changed_statement_is_changed_and_a_dropped_theorem_is_removed() {
    let store = MemStore::default();
    accept_statements(
        &store,
        Path::new("src/grid.rs"),
        &check(&files(A, B), &store).unwrap(),
    )
    .unwrap();
    let weaker = "theorem grid.one (x : Nat) : True := by\n  trivial\n";
    let c = check(&files(weaker, ""), &store).unwrap();
    assert_eq!(c.report.theorems, vec![StatementState::Changed]);
    assert_eq!(c.report.removed, ["unrelated"]);
}

#[test]
fn theorems_that_link_to_no_function_are_still_included() {
    // `unrelated` names no function of the target.
    let c = check(&files("", B), &MemStore::default()).unwrap();
    assert_eq!(c.names, ["unrelated"]);
}

#[test]
fn a_store_error_is_an_error_with_its_reason_never_unchanged() {
    let store = MemStore {
        load_error: Some("baseline has version 9".into()),
        ..MemStore::default()
    };
    assert_eq!(
        check(&files(A, B), &store).unwrap_err(),
        "baseline has version 9"
    );
}

#[test]
fn an_unreadable_lean_file_is_an_error() {
    let f = MemFiles::default().with("verification/A.lean", A);
    let err = check(&f, &MemStore::default()).unwrap_err();
    assert!(err.contains("verification/B.lean"), "{err}");
}

#[test]
fn a_lean_file_that_is_not_utf8_is_an_error() {
    let f = MemFiles::default()
        .with("verification/A.lean", vec![0xff, 0xfe])
        .with("verification/B.lean", B);
    assert!(check(&f, &MemStore::default()).is_err());
}

#[test]
fn accepting_saves_what_was_checked_even_if_the_files_changed_afterwards() {
    let store = MemStore::default();
    let checked = check(&files(A, B), &store).unwrap();
    // The files change after the user saw the check; accept never looks again.
    let _later = files("theorem grid.one : False := by\n  sorry\n", B);
    accept_statements(&store, Path::new("src/grid.rs"), &checked).unwrap();
    assert_eq!(store.saved.borrow().as_ref().unwrap(), &checked.snapshot);
}

#[test]
fn a_failing_save_is_reported_with_its_reason() {
    let store = MemStore {
        save_error: Some("disk full".into()),
        ..MemStore::default()
    };
    let checked = check(&files(A, B), &store).unwrap();
    assert_eq!(
        accept_statements(&store, Path::new("src/grid.rs"), &checked).unwrap_err(),
        "disk full"
    );
}

#[test]
fn a_check_says_whether_there_is_an_acceptance_to_undo() {
    let with = MemStore {
        previous: Some(Ok(true)),
        ..MemStore::default()
    };
    assert!(check(&files(A, B), &with).unwrap().can_undo);
    assert!(!check(&files(A, B), &MemStore::default()).unwrap().can_undo);
}

#[test]
fn a_failing_previous_lookup_is_an_error_with_its_reason() {
    let store = MemStore {
        previous: Some(Err("previous baseline rejected: checksum mismatch".into())),
        ..MemStore::default()
    };
    assert_eq!(
        check(&files(A, B), &store).unwrap_err(),
        "previous baseline rejected: checksum mismatch"
    );
}

#[test]
fn undoing_asks_the_store_under_the_same_key_and_reports_its_reason() {
    let store = MemStore::default();
    undo_statements(&store, Path::new("src/grid.rs")).unwrap();
    assert_eq!(*store.undone.borrow(), [PathBuf::from("src/grid.rs")]);
    let failing = MemStore {
        undo_error: Some("nothing to undo".into()),
        ..MemStore::default()
    };
    assert_eq!(
        undo_statements(&failing, Path::new("src/grid.rs")).unwrap_err(),
        "nothing to undo"
    );
}
