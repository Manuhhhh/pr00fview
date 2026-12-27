//! Use case: contract verification, exercised with fakes only.
mod support;

use pr00fview_core::{
    application::verify::{CheckPorts, ContractSpec, Run, check_contracts},
    domain::verdict::{Diagnostics, Status, Verdict},
};
use support::{FakeBackend, LineEvidence, LineThms, MemFiles, exited};

const RUST: &[u8] = b"fn cell() {}\n";
const LEAN: &str =
    "theorem grid.cell_bounds : True := by\n  trivial\ntheorem grid.other : True := by\n  sorry\n";
const INPUTS: [&str; 2] = ["src/f.rs", "spec.lean"];

fn files() -> MemFiles {
    MemFiles::default()
        .with("src/f.rs", RUST)
        .with("spec.lean", LEAN)
}

fn spec() -> ContractSpec<'static> {
    ContractSpec {
        inputs: &INPUTS,
        lean_spec: "spec.lean",
        check_script: "checker",
    }
}

fn run_with(files: &MemFiles, backend: &FakeBackend, spec: &ContractSpec) -> Run {
    let scanner = LineThms;
    let evidence = LineEvidence;
    let ports = CheckPorts {
        files,
        scanner: &scanner,
        backend,
        evidence: &evidence,
    };
    check_contracts(&ports, spec)
}

fn statuses(run: &Run) -> Vec<Status> {
    status_list(&run.verdicts)
}

fn status_list(verdicts: &[Verdict]) -> Vec<Status> {
    verdicts.iter().map(|v| v.status()).collect()
}

#[test]
fn admitted_axioms_are_proved_and_read_from_the_output() {
    let backend = FakeBackend::replying(exited(
        0,
        "grid.cell_bounds axioms: propext, Classical.choice, Quot.sound\ngrid.other axioms: none",
    ));
    let run = run_with(&files(), &backend, &spec());
    assert_eq!(run.diagnostics.error, None);
    assert_eq!(run.diagnostics.exit_code, Some(0));
    let first = &run.verdicts[0];
    assert_eq!(
        (first.theorem(), first.status()),
        ("grid.cell_bounds", Status::Proved)
    );
    assert_eq!(
        first.axioms(),
        ["propext", "Classical.choice", "Quot.sound"]
    );
    assert_eq!(run.verdicts[1].status(), Status::Proved);
}

#[test]
fn backend_gets_every_input_in_order_and_every_theorem_name() {
    let backend = FakeBackend::replying(exited(0, ""));
    run_with(&files(), &backend, &spec());
    let call = backend.calls.borrow()[0].clone();
    assert_eq!(call.snapshot_paths, ["src/f.rs", "spec.lean"]);
    assert_eq!(call.names, ["grid.cell_bounds", "grid.other"]);
}

#[test]
fn sorry_axiom_grades_has_sorry() {
    let backend = FakeBackend::replying(exited(0, "grid.cell_bounds axioms: propext, sorryAx"));
    let run = run_with(&files(), &backend, &spec());
    assert_eq!(run.verdicts[0].status(), Status::HasSorry);
}

#[test]
fn foreign_axiom_fails_and_its_name_is_in_the_detail() {
    let backend = FakeBackend::replying(exited(0, "grid.cell_bounds axioms: propext, myAxiom"));
    let run = run_with(&files(), &backend, &spec());
    assert_eq!(run.verdicts[0].status(), Status::Failed);
    assert!(
        run.verdicts[0].detail().contains("myAxiom"),
        "{:?}",
        run.verdicts[0]
    );
}

#[test]
fn missing_evidence_after_a_successful_check_fails() {
    let backend = FakeBackend::replying(exited(0, ""));
    let run = run_with(&files(), &backend, &spec());
    assert_eq!(statuses(&run), [Status::Failed, Status::Failed]);
    assert_eq!(
        run.verdicts[0].detail(),
        "no #print axioms evidence in Lean output"
    );
}

#[test]
fn conflicting_evidence_fails_closed() {
    let backend = FakeBackend::replying(exited(
        0,
        "grid.cell_bounds axioms: propext\ngrid.cell_bounds axioms: propext",
    ));
    let run = run_with(&files(), &backend, &spec());
    assert_eq!(run.verdicts[0].status(), Status::Failed);
    assert_eq!(
        run.verdicts[0].detail(),
        "conflicting #print axioms evidence"
    );
}

#[test]
fn nonzero_exit_fails_every_theorem_and_keeps_stderr() {
    let backend = FakeBackend::replying(Ok(Diagnostics {
        exit_code: Some(1),
        stdout: String::new(),
        stderr: "boom".to_string(),
        error: None,
    }));
    let run = run_with(&files(), &backend, &spec());
    assert_eq!(statuses(&run), [Status::Failed, Status::Failed]);
    assert_eq!(run.verdicts[0].detail(), "checker exited with 1");
    assert_eq!(run.diagnostics.stderr, "boom");
}

#[test]
fn signal_termination_fails_every_theorem() {
    let backend = FakeBackend::replying(Ok(Diagnostics::default()));
    let run = run_with(&files(), &backend, &spec());
    assert_eq!(statuses(&run), [Status::Failed, Status::Failed]);
    assert_eq!(
        run.verdicts[0].detail(),
        "checker was terminated by a signal"
    );
}

#[test]
fn invalid_theorem_name_fails_and_is_not_graded() {
    let lean = "theorem bad:=name (x : Nat) : True := trivial\n";
    let files = MemFiles::default()
        .with("src/f.rs", RUST)
        .with("spec.lean", lean);
    let backend = FakeBackend::replying(exited(0, "bad:=name axioms: propext"));
    let run = run_with(&files, &backend, &spec());
    assert_eq!(run.verdicts[0].theorem(), "bad:=name");
    assert_eq!(run.verdicts[0].status(), Status::Failed);
    assert_eq!(
        run.verdicts[0].detail(),
        "invalid theorem name; not checked"
    );
}

#[test]
fn unreadable_input_fails_before_the_check_starts() {
    let files = MemFiles::default().with("spec.lean", LEAN);
    let backend = FakeBackend::replying(exited(0, ""));
    let run = run_with(&files, &backend, &spec());
    assert!(
        run.diagnostics
            .error
            .as_deref()
            .is_some_and(|e| e.starts_with("cannot read src/f.rs")),
        "{:?}",
        run.diagnostics
    );
    assert!(run.verdicts.is_empty());
    assert_eq!(backend.call_count(), 0);
}

#[test]
fn non_utf8_lean_spec_fails_before_the_check_starts() {
    let files = MemFiles::default()
        .with("src/f.rs", RUST)
        .with("spec.lean", vec![0xff, 0xfe]);
    let backend = FakeBackend::replying(exited(0, ""));
    let run = run_with(&files, &backend, &spec());
    assert!(
        run.diagnostics
            .error
            .as_deref()
            .is_some_and(|e| e.starts_with("spec.lean is not UTF-8")),
        "{:?}",
        run.diagnostics
    );
    assert_eq!(backend.call_count(), 0);
}

#[test]
fn run_level_backend_failure_fails_every_theorem_with_its_cause() {
    let backend = FakeBackend::replying(Err("trusted toolchain unavailable".to_string()));
    let run = run_with(&files(), &backend, &spec());
    assert_eq!(statuses(&run), [Status::Failed, Status::Failed]);
    assert_eq!(run.verdicts[1].detail(), "trusted toolchain unavailable");
    assert_eq!(
        run.diagnostics.error.as_deref(),
        Some("trusted toolchain unavailable")
    );
    assert_eq!(run.diagnostics.exit_code, None);
}

#[test]
fn verdicts_stay_proved_while_inputs_match_the_snapshot() {
    let backend = FakeBackend::replying(exited(
        0,
        "grid.cell_bounds axioms: none\ngrid.other axioms: none",
    ));
    let run = run_with(&files(), &backend, &spec());
    let unchanged = |rel: &str| match rel {
        "src/f.rs" => Some(RUST.to_vec()),
        "spec.lean" => Some(LEAN.as_bytes().to_vec()),
        _ => None,
    };
    assert_eq!(
        status_list(&run.verdicts_against(unchanged)),
        [Status::Proved, Status::Proved]
    );
}

#[test]
fn a_changed_input_turns_every_verdict_stale_and_names_it() {
    let backend = FakeBackend::replying(exited(
        0,
        "grid.cell_bounds axioms: none\ngrid.other axioms: none",
    ));
    let run = run_with(&files(), &backend, &spec());
    let edited = |rel: &str| match rel {
        "src/f.rs" => Some(RUST.to_vec()),
        "spec.lean" => Some(b"-- edited\n".to_vec()),
        _ => None,
    };
    let now = run.verdicts_against(edited);
    assert_eq!(status_list(&now), [Status::Stale, Status::Stale]);
    assert!(now[0].detail().contains("spec.lean"), "{:?}", now[0]);
    assert_eq!(
        run.verdicts[0].status(),
        Status::Proved,
        "snapshot verdict must not change"
    );
}

#[test]
fn a_removed_input_turns_every_verdict_stale() {
    let backend = FakeBackend::replying(exited(
        0,
        "grid.cell_bounds axioms: none\ngrid.other axioms: none",
    ));
    let run = run_with(&files(), &backend, &spec());
    let removed = |rel: &str| match rel {
        "spec.lean" => Some(LEAN.as_bytes().to_vec()),
        _ => None,
    };
    assert_eq!(
        status_list(&run.verdicts_against(removed)),
        [Status::Stale, Status::Stale]
    );
}

#[test]
fn a_stored_verdict_is_restored_only_when_the_grading_rule_reproduces_it() {
    let restore = |status, detail: &str, axioms: &[&str]| {
        let axioms = axioms.iter().map(|a| a.to_string()).collect();
        Verdict::restore("t".into(), status, detail.into(), axioms)
    };
    assert!(restore(Status::Proved, "", &["propext"]).is_ok());
    assert!(restore(Status::HasSorry, "", &["sorryAx"]).is_ok());
    assert!(restore(Status::Failed, "boom", &[]).is_ok());
    assert!(restore(Status::Proved, "", &["sorryAx"]).is_err());
    assert!(restore(Status::Proved, "", &["myAxiom"]).is_err());
    assert!(restore(Status::Proved, "because", &[]).is_err());
    assert!(restore(Status::Failed, "", &[]).is_err());
    assert!(restore(Status::Stale, "old", &[]).is_err());
}
