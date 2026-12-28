//! Computing and accepting the statement baseline of a target, with fake files and store.
mod support;

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};

use pr00fview_core::{
    application::{
        statements::{
            StatementCheck, accept_statement, accept_statements, check_statements,
            clear_statements, revoke_statement, undo_statements,
        },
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
    /// What the last save replaced, for the undo of the fake.
    replaced: RefCell<Option<Option<Entries>>>,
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
                let before = self.saved.borrow().clone();
                *self.replaced.borrow_mut() = Some(before);
                *self.saved.borrow_mut() = Some(entries.to_vec());
                Ok(())
            }
        }
    }

    fn clear(&self, key: &Path) -> Result<(), String> {
        self.keys.borrow_mut().push(key.to_path_buf());
        match &self.save_error {
            Some(e) => Err(e.clone()),
            None => {
                let before = self.saved.borrow_mut().take();
                *self.replaced.borrow_mut() = Some(before);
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
            None => {
                if let Some(before) = self.replaced.borrow_mut().take() {
                    *self.saved.borrow_mut() = before;
                }
                Ok(())
            }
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

fn pairs(items: &[(&str, &str)]) -> Entries {
    items
        .iter()
        .map(|(n, s)| (n.to_string(), s.to_string()))
        .collect()
}

fn accept_one(store: &MemStore, check: &StatementCheck, name: &str) -> Result<(), String> {
    accept_statement(store, Path::new("src/grid.rs"), check, name)
}

#[test]
fn a_check_carries_the_baseline_it_compared() {
    let store = MemStore::default();
    assert_eq!(check(&files(A, B), &store).unwrap().baseline, None);
    let saved = pairs(&[("old", "x")]);
    *store.saved.borrow_mut() = Some(saved.clone());
    assert_eq!(check(&files(A, B), &store).unwrap().baseline, Some(saved));
}

#[test]
fn accepting_one_leaves_the_other_entries_untouched() {
    let store = MemStore::default();
    accept_statements(
        &store,
        Path::new("src/grid.rs"),
        &check(&files(A, B), &store).unwrap(),
    )
    .unwrap();
    let before = store.saved.borrow().clone().unwrap();
    let changed = "theorem grid.one (x : Nat) : True := by\n  trivial\n";
    let unrelated2 = "theorem unrelated (y : Nat) : y = y := by\n  rfl\n";
    let c = check(&files(changed, unrelated2), &store).unwrap();
    accept_one(&store, &c, "grid.one").unwrap();
    let after = store.saved.borrow().clone().unwrap();
    assert_eq!(after[0], c.snapshot[0]);
    assert_ne!(after[0], before[0]);
    assert_eq!(after[1], before[1]);
}

#[test]
fn accepting_one_without_a_baseline_stores_only_that_one() {
    let store = MemStore::default();
    let c = check(&files(A, B), &store).unwrap();
    accept_one(&store, &c, "unrelated").unwrap();
    assert_eq!(
        store.saved.borrow().clone().unwrap(),
        vec![c.snapshot[1].clone()]
    );
    let again = check(&files(A, B), &store).unwrap();
    assert_eq!(
        again.report.theorems,
        [StatementState::New, StatementState::Unchanged]
    );
}

#[test]
fn accepting_a_removed_name_drops_it_from_the_baseline() {
    let store = MemStore::default();
    accept_statements(
        &store,
        Path::new("src/grid.rs"),
        &check(&files(A, B), &store).unwrap(),
    )
    .unwrap();
    let c = check(&files(A, ""), &store).unwrap();
    assert_eq!(c.report.removed, ["unrelated"]);
    accept_one(&store, &c, "unrelated").unwrap();
    let names: Vec<String> = store
        .saved
        .borrow()
        .clone()
        .unwrap()
        .into_iter()
        .map(|e| e.0)
        .collect();
    assert_eq!(names, ["grid.one"]);
    assert!(
        check(&files(A, ""), &store)
            .unwrap()
            .report
            .removed
            .is_empty()
    );
}

#[test]
fn an_ambiguous_name_is_refused_and_nothing_is_written() {
    let store = MemStore::default();
    let dup = "theorem t : True := by\n  trivial\n";
    let c = check(&files(dup, dup), &store).unwrap();
    assert_eq!(c.report.theorems, vec![StatementState::NoBaseline; 2]);
    assert!(accept_one(&store, &c, "t").is_err());
    assert!(store.saved.borrow().is_none());
}

#[test]
fn accepting_is_refused_when_the_baseline_changed_since_the_check() {
    let store = MemStore::default();
    let c = check(&files(A, B), &store).unwrap();
    let other = pairs(&[("elsewhere", "z")]);
    *store.saved.borrow_mut() = Some(other.clone());
    assert_eq!(
        accept_one(&store, &c, "grid.one").unwrap_err(),
        "la base cambió desde la comprobación; vuelve a comprobar"
    );
    assert_eq!(store.saved.borrow().clone(), Some(other));
    assert!(store.replaced.borrow().is_none());
}

#[test]
fn a_failing_reload_or_save_is_reported_and_writes_nothing() {
    let store = MemStore::default();
    let c = check(&files(A, B), &store).unwrap();
    let failing = MemStore {
        load_error: Some("baseline has version 9".into()),
        ..MemStore::default()
    };
    assert_eq!(
        accept_one(&failing, &c, "grid.one").unwrap_err(),
        "baseline has version 9"
    );
    let full = MemStore {
        save_error: Some("disk full".into()),
        ..MemStore::default()
    };
    assert_eq!(accept_one(&full, &c, "grid.one").unwrap_err(), "disk full");
}

#[test]
fn undo_after_accepting_one_restores_the_previous_baseline() {
    let store = MemStore::default();
    accept_statements(
        &store,
        Path::new("src/grid.rs"),
        &check(&files(A, B), &store).unwrap(),
    )
    .unwrap();
    let before = store.saved.borrow().clone();
    let changed = "theorem grid.one (x : Nat) : True := by\n  trivial\n";
    let c = check(&files(changed, B), &store).unwrap();
    accept_one(&store, &c, "grid.one").unwrap();
    assert_ne!(*store.saved.borrow(), before);
    undo_statements(&store, Path::new("src/grid.rs")).unwrap();
    assert_eq!(*store.saved.borrow(), before);
}

#[test]
fn the_full_accept_still_stores_the_whole_snapshot() {
    let store = MemStore::default();
    *store.saved.borrow_mut() = Some(pairs(&[("old", "x")]));
    let c = check(&files(A, B), &store).unwrap();
    accept_statements(&store, Path::new("src/grid.rs"), &c).unwrap();
    assert_eq!(store.saved.borrow().as_ref().unwrap(), &c.snapshot);
}

const STALE: &str = "la base cambió desde la comprobación; vuelve a comprobar";

fn accepted(store: &MemStore) -> StatementCheck {
    accept_statements(
        store,
        Path::new("src/grid.rs"),
        &check(&files(A, B), store).unwrap(),
    )
    .unwrap();
    check(&files(A, B), store).unwrap()
}

#[test]
fn revoking_one_removes_only_that_entry_and_undo_restores_it() {
    let store = MemStore::default();
    let c = accepted(&store);
    let before = store.saved.borrow().clone();
    revoke_statement(&store, Path::new("src/grid.rs"), &c, "grid.one").unwrap();
    assert_eq!(
        store.saved.borrow().clone().unwrap(),
        vec![before.clone().unwrap()[1].clone()]
    );
    undo_statements(&store, Path::new("src/grid.rs")).unwrap();
    assert_eq!(*store.saved.borrow(), before);
}

#[test]
fn revoking_a_name_that_is_not_in_the_baseline_is_an_error_and_writes_nothing() {
    let store = MemStore::default();
    let c = accepted(&store);
    let before = store.saved.borrow().clone();
    *store.replaced.borrow_mut() = None;
    assert!(revoke_statement(&store, Path::new("src/grid.rs"), &c, "nope").is_err());
    assert_eq!(*store.saved.borrow(), before);
    assert!(store.replaced.borrow().is_none());
}

#[test]
fn clearing_leaves_no_baseline_and_undo_restores_the_previous_one() {
    let store = MemStore::default();
    let c = accepted(&store);
    let before = store.saved.borrow().clone();
    clear_statements(&store, Path::new("src/grid.rs"), &c).unwrap();
    assert_eq!(store.load(Path::new("src/grid.rs")), Ok(None));
    undo_statements(&store, Path::new("src/grid.rs")).unwrap();
    assert_eq!(*store.saved.borrow(), before);
}

#[test]
fn revoking_or_clearing_is_refused_when_the_baseline_changed_since_the_check() {
    let store = MemStore::default();
    let c = accepted(&store);
    let other = pairs(&[("elsewhere", "z")]);
    *store.saved.borrow_mut() = Some(other.clone());
    *store.replaced.borrow_mut() = None;
    assert_eq!(
        revoke_statement(&store, Path::new("src/grid.rs"), &c, "grid.one").unwrap_err(),
        STALE
    );
    assert_eq!(
        clear_statements(&store, Path::new("src/grid.rs"), &c).unwrap_err(),
        STALE
    );
    assert_eq!(store.saved.borrow().clone(), Some(other));
    assert!(store.replaced.borrow().is_none());
}

#[test]
fn clearing_without_a_baseline_is_an_error_and_writes_nothing() {
    let store = MemStore::default();
    let c = check(&files(A, B), &store).unwrap();
    assert_eq!(
        clear_statements(&store, Path::new("src/grid.rs"), &c).unwrap_err(),
        "no hay aceptaciones que quitar"
    );
    assert!(store.replaced.borrow().is_none());
}

#[test]
fn a_failing_reload_or_clear_is_reported() {
    let c = accepted(&MemStore::default());
    let failing = MemStore {
        load_error: Some("baseline has version 9".into()),
        ..MemStore::default()
    };
    assert_eq!(
        clear_statements(&failing, Path::new("src/grid.rs"), &c).unwrap_err(),
        "baseline has version 9"
    );
    let full = MemStore {
        save_error: Some("disk full".into()),
        saved: RefCell::new(c.baseline.clone()),
        ..MemStore::default()
    };
    assert_eq!(
        clear_statements(&full, Path::new("src/grid.rs"), &c).unwrap_err(),
        "disk full"
    );
}

#[test]
fn a_theorem_past_a_stop_is_unconfirmed_rather_than_removed() {
    let store = MemStore::default();
    accept_statements(
        &store,
        Path::new("src/grid.rs"),
        &check(&files(A, B), &store).unwrap(),
    )
    .unwrap();
    let stopped = files(A, &format!("STOP\n{B}"));
    let c = check(&stopped, &store).unwrap();
    assert!(c.report.removed.is_empty(), "{:?}", c.report.removed);
    assert_eq!(c.unconfirmed, ["unrelated"]);

    // Its acceptance cannot be dropped by hand, nor by accepting everything that was read.
    let key = Path::new("src/grid.rs");
    assert!(accept_statement(&store, key, &c, "unrelated").is_err());
    accept_statements(&store, key, &c).unwrap();
    let after = check(&files(A, B), &store).unwrap();
    assert_eq!(after.report.theorems, vec![StatementState::Unchanged; 2]);
}

#[test]
fn a_skipped_declaration_does_not_hide_a_removal() {
    let store = MemStore::default();
    accept_statements(
        &store,
        Path::new("src/grid.rs"),
        &check(&files(A, B), &store).unwrap(),
    )
    .unwrap();
    let c = check(&files(A, "SKIP\n"), &store).unwrap();
    assert_eq!(c.report.removed, ["unrelated"]);
    assert!(c.unconfirmed.is_empty());
}
