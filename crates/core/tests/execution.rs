use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

use proofview_core::{
    domain::{
        execution::{Outcome, RowOutcome, RunReport, RunRequest, Status, attribute_rows},
        panel::{Declaration, Identity, Relation},
    },
    ports::execution::Execution,
};

fn request(provider: &str) -> RunRequest {
    RunRequest {
        workspace: std::env::temp_dir(),
        file: Identity {
            provider: provider.into(),
            root: PathBuf::from("packages/counter"),
            path: PathBuf::from("src/counter.test.ts"),
            key: String::new(),
        },
        rows: Vec::new(),
    }
}

fn declare(request: &mut RunRequest, key: &str, label: &str) {
    request.rows.push(Declaration {
        identity: Identity {
            key: key.into(),
            ..request.file.clone()
        },
        label: label.into(),
        line: request.rows.len() + 1,
        relation: Relation::Unlinked,
        links: vec![],
    });
}

fn evidence(key: &str, status: Status) -> (String, Outcome) {
    (
        key.into(),
        Outcome {
            status,
            detail: format!("observed {key}"),
            trace: vec![],
        },
    )
}

fn report() -> RunReport {
    RunReport {
        summary: "Model exploration was inconclusive".into(),
        diagnostics: vec!["Reached the step limit".into()],
        rows: vec![],
        fingerprint: Some("inputs-v1".into()),
    }
}

#[test]
fn only_exact_single_keys_in_the_selected_file_get_an_outcome() {
    let mut request = request("vitest");
    request.file.key = "suite > increments".into();
    declare(&mut request, "suite > increments", "increments");
    declare(&mut request, "suite > pending", "pending");
    declare(&mut request, "suite > ambiguous report", "ambiguous report");
    declare(
        &mut request,
        "suite > ambiguous declaration",
        "ambiguous declaration",
    );
    declare(
        &mut request,
        "suite > ambiguous declaration",
        "ambiguous declaration",
    );
    declare(&mut request, "suite > increments", "increments");
    request.rows.last_mut().unwrap().identity.path = "other.test.ts".into();
    declare(&mut request, "suite > increments", "increments");
    request.rows.last_mut().unwrap().identity.root = "packages/other".into();
    declare(&mut request, "suite > increments", "increments");
    request.rows.last_mut().unwrap().identity.provider = "other".into();
    declare(&mut request, "elsewhere", "elsewhere");
    request.rows.last_mut().unwrap().identity.path = "other.test.ts".into();
    declare(&mut request, "", "");
    let passed = evidence("suite > increments", Status::Passed);
    let pending = evidence("suite > pending", Status::Pending);
    assert_eq!(
        attribute_rows(
            &request,
            vec![
                pending.clone(),
                passed.clone(),
                evidence("increments", Status::Failed),
                evidence("suite > ambiguous report", Status::Failed),
                evidence("suite > ambiguous report", Status::Skipped),
                evidence("suite > ambiguous declaration", Status::Passed),
                evidence("elsewhere", Status::Passed),
                evidence("", Status::Failed),
            ]
        ),
        [
            RowOutcome {
                identity: request.rows[0].identity.clone(),
                outcome: passed.1
            },
            RowOutcome {
                identity: request.rows[1].identity.clone(),
                outcome: pending.1
            },
        ]
    );
}

#[test]
fn vitest_duplicate_suffixes_cannot_substitute_for_runner_identity() {
    let mut request = request("vitest");
    for (key, label) in [
        ("suite > same #3", "same"),
        ("suite > same #2", "same"),
        ("suite > same", "same"),
        ("suite > same #2", "same #2"),
        ("suite > literal", "literal"),
        ("suite > literal #2", "literal #2"),
    ] {
        declare(&mut request, key, label);
    }
    let literal = evidence("suite > literal #2", Status::Skipped);
    assert_eq!(
        attribute_rows(
            &request,
            vec![
                evidence("suite > same", Status::Passed),
                evidence("suite > same #2", Status::Failed),
                evidence("suite > same #3", Status::Passed),
                literal.clone(),
            ]
        ),
        [RowOutcome {
            identity: request.rows[5].identity.clone(),
            outcome: literal.1
        }]
    );
}

#[test]
fn scope_summary_does_not_supply_missing_row_evidence() {
    let mut request = request("tla-ts");
    declare(&mut request, "small", "small");
    declare(&mut request, "positive", "positive");
    let mut report = report();
    report.rows = attribute_rows(&request, vec![]);
    assert_eq!(report.summary, "Model exploration was inconclusive");
    assert_eq!(report.diagnostics, ["Reached the step limit"]);
    assert!(report.rows.is_empty());
    let failure = Outcome {
        status: Status::Counterexample,
        detail: "Invariant small is violated".into(),
        trace: vec!["count = 0".into(), "count = 3".into()],
    };
    assert_eq!(
        attribute_rows(&request, vec![("small".into(), failure.clone())]),
        [RowOutcome {
            identity: request.rows[0].identity.clone(),
            outcome: failure
        }]
    );
}

#[test]
fn only_known_matching_saved_inputs_are_current_without_overwriting_evidence() {
    let mut report = report();
    let observed = report.clone();
    assert!(report.is_current(Some("inputs-v1"), false));
    assert!(!report.is_current(Some("inputs-v1"), true));
    assert!(!report.is_current(Some("inputs-v2"), false));
    assert!(!report.is_current(None, false));
    assert_eq!(report, observed);
    report.fingerprint = None;
    assert!(!report.is_current(None, false));
    assert!(!report.is_current(Some("inputs-v1"), false));
    report.fingerprint = Some(String::new());
    assert!(!report.is_current(Some(""), false));
}

#[test]
fn execution_port_supports_separate_fingerprinting_and_cooperative_cancellation() {
    struct Fake;
    impl Execution for Fake {
        fn run(&self, request: &RunRequest, cancel: &AtomicBool) -> Result<RunReport, String> {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            Ok(RunReport {
                fingerprint: Some(self.fingerprint(request)?),
                ..report()
            })
        }

        fn fingerprint(&self, request: &RunRequest) -> Result<String, String> {
            request
                .workspace
                .is_absolute()
                .then(|| "inputs-v1".into())
                .ok_or_else(|| "workspace must be absolute".into())
        }
    }

    let executor: Box<dyn Execution + Send + Sync> = Box::new(Fake);
    let cancel = AtomicBool::new(false);
    let request = request("tla-ts");
    assert_eq!(executor.fingerprint(&request), Ok("inputs-v1".into()));
    assert_eq!(executor.run(&request, &cancel), Ok(report()));
    cancel.store(true, Ordering::Relaxed);
    assert_eq!(executor.run(&request, &cancel), Err("cancelled".into()));
    assert_eq!(executor.fingerprint(&request), Ok("inputs-v1".into()));
}
