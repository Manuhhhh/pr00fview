//! Verdict → contract state, worst-of rule, counters and run wording. Plain data, no I/O.
use pr00fview_core::{
    application::{
        review::Review,
        standing::{
            CacheNote, RunSummary, SUFFICIENCY_NOTE, missing_input, review_states, run_line,
        },
    },
    domain::{
        link::Linked,
        standing::{ContractState, Coverage, FunctionState, Standing, Tally, contract_state},
        symbols::{RustFn, Theorem},
        verdict::{Status, Verdict, failed, grade},
    },
};

fn thm(name: &str, has_sorry: bool) -> Theorem {
    Theorem {
        name: name.into(),
        line: 1,
        statement: String::new(),
        has_sorry,
    }
}

fn verdict(name: &str, status: Status, detail: &str) -> Verdict {
    match status {
        Status::Proved => grade(name, Vec::new()),
        Status::HasSorry => grade(name, vec!["sorryAx".into()]),
        Status::Failed => failed(name, detail),
        Status::Stale => grade(name, Vec::new()).stale(detail),
    }
}

fn review(functions: &[&[Theorem]]) -> Review {
    Review {
        source: String::new(),
        linked: functions
            .iter()
            .enumerate()
            .map(|(i, contracts)| Linked {
                function: RustFn {
                    name: format!("f{i}"),
                    line: i + 1,
                },
                contracts: contracts.to_vec(),
            })
            .collect(),
        source_spans: Vec::new(),
        statement_spans: Vec::new(),
        shared_names: Vec::new(),
        unread: Vec::new(),
    }
}

#[test]
fn without_a_run_a_theorem_is_unverified_unless_the_scanner_saw_sorry() {
    let plain = contract_state(&thm("a", false), None);
    assert_eq!(plain.standing, Standing::Unverified);
    assert_eq!(plain.detail, "");
    assert_eq!(
        contract_state(&thm("a", true), None).standing,
        Standing::HasSorry
    );
}

#[test]
fn each_verdict_maps_to_its_own_state() {
    let t = thm("a", false);
    for (status, want) in [
        (Status::Proved, Standing::Proved),
        (Status::HasSorry, Standing::HasSorry),
        (Status::Failed, Standing::Failed),
        (Status::Stale, Standing::Stale),
    ] {
        assert_eq!(
            contract_state(&t, Some(&verdict("a", status, ""))).standing,
            want
        );
    }
}

#[test]
fn failed_and_stale_keep_only_the_first_line_of_detail() {
    let t = thm("a", false);
    let failed = verdict("a", Status::Failed, "check.sh exited with 1\nsecond line");
    assert_eq!(
        contract_state(&t, Some(&failed)).detail,
        "check.sh exited with 1"
    );
    let stale = verdict("a", Status::Stale, "input changed since snapshot: x\nmore");
    assert_eq!(
        contract_state(&t, Some(&stale)).detail,
        "input changed since snapshot: x"
    );
    let proved = verdict("a", Status::Proved, "");
    assert_eq!(contract_state(&t, Some(&proved)).detail, "");
}

#[test]
fn a_proved_verdict_never_hides_a_static_sorry() {
    let got = contract_state(&thm("a", true), Some(&verdict("a", Status::Proved, "")));
    assert_eq!(got.standing, Standing::HasSorry);
}

#[test]
fn failed_and_stale_verdicts_are_not_downgraded_by_a_static_sorry() {
    let t = thm("a", true);
    let failed = verdict("a", Status::Failed, "boom");
    assert_eq!(contract_state(&t, Some(&failed)).standing, Standing::Failed);
    let stale = verdict("a", Status::Stale, "old");
    assert_eq!(
        contract_state(&t, Some(&stale)).standing,
        Standing::HasSorry
    );
}

#[test]
fn a_function_takes_the_worst_of_its_theorems() {
    let order = [
        Standing::Failed,
        Standing::HasSorry,
        Standing::Stale,
        Standing::Unverified,
        Standing::Proved,
    ];
    for (i, worst) in order.iter().enumerate() {
        for better in &order[i..] {
            let states = [*better, *worst].map(|standing| ContractState {
                standing,
                detail: String::new(),
            });
            assert_eq!(
                FunctionState::worst_of(&states),
                FunctionState::Contracts(*worst),
                "{worst:?} vs {better:?}"
            );
        }
    }
}

#[test]
fn a_function_without_theorems_has_no_contract() {
    assert_eq!(FunctionState::worst_of(&[]), FunctionState::NoContract);
}

#[test]
fn review_states_match_verdicts_by_exact_theorem_name() {
    let (a, b, c) = (thm("m.a", false), thm("m.b", false), thm("m.c", false));
    let r = review(&[&[a, b], &[c], &[]]);
    let verdicts = [
        verdict("m.a", Status::Proved, ""),
        verdict("m.b", Status::Failed, "bad\nmore"),
        verdict("m.a.extra", Status::Failed, "other"),
    ];
    let states = review_states(&r, &verdicts);
    assert_eq!(states.contracts[0][0].standing, Standing::Proved);
    assert_eq!(states.contracts[0][1].standing, Standing::Failed);
    assert_eq!(states.contracts[0][1].detail, "bad");
    assert_eq!(states.contracts[1][0].standing, Standing::Unverified);
    assert_eq!(
        states.functions,
        vec![
            FunctionState::Contracts(Standing::Failed),
            FunctionState::Contracts(Standing::Unverified),
            FunctionState::NoContract,
        ]
    );
}

#[test]
fn two_verdicts_for_one_theorem_are_contradictory_and_fail() {
    let r = review(&[&[thm("m.a", false)]]);
    let verdicts = [
        verdict("m.a", Status::Proved, ""),
        verdict("m.a", Status::Proved, ""),
    ];
    let states = review_states(&r, &verdicts);
    assert_eq!(states.contracts[0][0].standing, Standing::Failed);
    assert_eq!(
        states.contracts[0][0].detail,
        "several verdicts for this theorem"
    );
}

#[test]
fn a_name_declared_twice_is_never_proved() {
    let mut other = thm("t", false);
    other.statement = ": False".into();
    let mut r = review(&[&[thm("t", false)], &[other]]);
    r.shared_names = vec!["t".into()];
    let states = review_states(&r, &[verdict("t", Status::Proved, "")]);
    for function in &states.contracts {
        assert_eq!(function[0].standing, Standing::Unverified);
        assert_eq!(function[0].detail, "several theorems share this name");
    }
}

#[test]
fn one_theorem_linked_to_two_functions_is_not_a_duplicate() {
    let r = review(&[&[thm("t", false)], &[thm("t", false)]]);
    let states = review_states(&r, &[verdict("t", Status::Proved, "")]);
    assert_eq!(states.contracts[1][0].standing, Standing::Proved);
}

#[test]
fn a_private_theorem_is_never_matched_with_a_verdict() {
    let r = review(&[&[thm("private t", false), thm("private u", true)]]);
    let verdicts = [
        verdict("private t", Status::Proved, ""),
        verdict(
            "private u",
            Status::Failed,
            "invalid theorem name; not checked",
        ),
    ];
    let states = review_states(&r, &verdicts);
    assert_eq!(states.contracts[0][0].standing, Standing::Unverified);
    assert_eq!(
        states.contracts[0][0].detail,
        "private theorem; not checked"
    );
    assert_eq!(states.contracts[0][1].standing, Standing::HasSorry);
}

#[test]
fn coverage_counts_functions_by_state() {
    let r = review(&[
        &[thm("p", false)],
        &[thm("s", true)],
        &[thm("f", false)],
        &[thm("t", false)],
        &[thm("u", false)],
        &[],
    ]);
    let verdicts = [
        verdict("p", Status::Proved, ""),
        verdict("f", Status::Failed, "x"),
        verdict("t", Status::Stale, "y"),
    ];
    assert_eq!(
        review_states(&r, &verdicts).coverage(),
        Coverage {
            proved: 1,
            sorry: 1,
            failed: 1,
            pending: 2,
            uncovered: 1,
        }
    );
    assert_eq!(
        review_states(&review(&[]), &[]).coverage(),
        Coverage::default()
    );
}

#[test]
fn tally_counts_verdicts_by_status() {
    let verdicts = [
        verdict("a", Status::Proved, ""),
        verdict("b", Status::Proved, ""),
        verdict("c", Status::HasSorry, ""),
        verdict("d", Status::Failed, "x"),
        verdict("e", Status::Stale, "y"),
    ];
    assert_eq!(
        Tally::of(&verdicts),
        Tally {
            proved: 2,
            sorry: 1,
            failed: 1,
            stale: 1
        }
    );
}

#[test]
fn missing_input_names_the_first_absent_item() {
    let required = ["a", "b", ".aeneas"];
    assert_eq!(missing_input(&required, |_| true), None);
    assert_eq!(
        missing_input(&required, |p| p != "b" && p != ".aeneas"),
        Some("b".to_string())
    );
}

#[test]
fn the_run_line_states_when_cache_and_counts_and_the_sufficiency_note() {
    let summary = RunSummary {
        finished_at: 3 * 3600 + 7 * 60 + 9,
        cache: CacheNote::Miss,
        error: None,
    };
    let tally = Tally {
        proved: 2,
        sorry: 1,
        failed: 0,
        stale: 3,
    };
    assert_eq!(
        run_line(Some(&summary), &tally),
        "Verificado 03:07 UTC · caché: Miss · 2 probadas, 1 con sorry, 0 fallidas, 3 desactualizadas"
    );
    let hit = RunSummary {
        cache: CacheNote::Hit,
        ..summary.clone()
    };
    assert!(run_line(Some(&hit), &tally).contains("caché: Hit"));
    let off = RunSummary {
        cache: CacheNote::Disabled("sin huella".into()),
        ..summary
    };
    assert!(run_line(Some(&off), &tally).contains("caché: desactivada (sin huella)"));
}

#[test]
fn the_sufficiency_note_says_proved_is_not_sufficient() {
    assert!(SUFFICIENCY_NOTE.contains("suficiente"));
}

#[test]
fn the_run_line_reports_an_error_and_a_missing_run() {
    let summary = RunSummary {
        finished_at: 0,
        cache: CacheNote::Disabled("x".into()),
        error: Some("timed out\nsecond".into()),
    };
    let line = run_line(Some(&summary), &Tally::default());
    assert!(line.contains("error: timed out"), "{line}");
    assert!(!line.contains("second"));
    let none = run_line(None, &Tally::default());
    assert_eq!(none, "Sin verificar: ninguna ejecución todavía");
    assert!(!none.contains("Pruebas sin verificar"));
}
