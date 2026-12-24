//! The Rust test runner against the machine's Cargo, on a package written here.
#![cfg(unix)]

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
use verify_core::{execution::LocalExecution, files::ProjectFiles, rust_tests::RustTests};

#[test]
fn the_tests_of_one_file_run_with_cargo_and_report_row_by_row() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"sample\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )
    .unwrap();
    fs::write(root.join("src/lib.rs"), "mod sums;\n").unwrap();
    fs::write(
        root.join("src/sums.rs"),
        "#[cfg(test)]\nmod tests {\n    #[test]\n    fn right() {}\n    #[test]\n    fn wrong() {\n        assert_eq!(1 + 1, 3);\n    }\n}\n",
    )
    .unwrap();
    let detection = Detection {
        root: "".into(),
        reason: String::new(),
        files: vec!["src/sums.rs".into()],
    };
    let rows = RustTests
        .discover(
            &detection,
            "src/sums.rs".as_ref(),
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
            ("tests::right", Status::Passed),
            ("tests::wrong", Status::Failed)
        ],
        "{:?}",
        report.diagnostics
    );
    assert_eq!(report.summary, "cargo test failed");
    assert_eq!(report.fingerprint, None);
}
