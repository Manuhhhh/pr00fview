//! The Blood test runner against an installed `blood`. Opt-in: `--run-ignored all`.
use std::{fs, sync::atomic::AtomicBool};

use pr00fview_core::{
    domain::{
        execution::{RunRequest, Status},
        panel::Identity,
    },
    ports::{
        execution::Execution,
        extension::{Detection, Provider},
    },
};
use verify_core::{blood_tests::BloodTests, execution::LocalExecution, files::ProjectFiles};

#[test]
#[ignore = "needs an installed Blood toolchain"]
fn the_tests_of_one_file_run_with_blood_and_report_row_by_row() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::write(
        root.join("package.blood"),
        "Package {\n    name: \"sample\"\n    version: \"0.1.0\"\n    entry: \"sample.main\"\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("sample_tests.blood"),
        "test \"right\" {\n    assert 1u64 + 1u64 == 2u64\n}\n\ntest \"wrong \\\"quoted\\\"\" {\n    assert 1u64 + 1u64 == 3u64\n}\n",
    )
    .unwrap();
    let detection = Detection {
        root: "".into(),
        reason: String::new(),
        files: vec!["sample_tests.blood".into()],
    };
    let rows = BloodTests
        .discover(
            &detection,
            "sample_tests.blood".as_ref(),
            &ProjectFiles::new(&root),
        )
        .unwrap()
        .declarations;
    let request = RunRequest {
        workspace: root.clone(),
        file: Identity {
            key: String::new(),
            ..rows[0].identity.clone()
        },
        rows,
    };
    let report = LocalExecution
        .run(&request, &AtomicBool::new(false))
        .unwrap();
    let outcomes: Vec<_> = report
        .rows
        .iter()
        .map(|r| (r.identity.key.as_str(), r.outcome.status))
        .collect();
    assert_eq!(
        outcomes,
        [
            ("right", Status::Passed),
            ("wrong \"quoted\"", Status::Failed)
        ],
        "{:?}",
        report.diagnostics
    );
    assert_eq!(report.summary, "blood test failed");
}
