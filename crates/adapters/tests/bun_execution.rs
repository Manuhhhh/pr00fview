//! The Bun test runner against an installed `bun`. Opt-in: `--run-ignored all`.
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
use verify_core::{bun::Bun, execution::LocalExecution, files::ProjectFiles};

#[test]
#[ignore = "needs an installed Bun"]
fn the_tests_of_one_file_run_with_bun_and_report_row_by_row() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::write(root.join("package.json"), "{\"name\":\"sample\"}").unwrap();
    fs::write(
        root.join("a.test.ts"),
        "import { describe, expect, it, test } from \"bun:test\";\ndescribe(\"sums\", () => {\n  it(\"right\", () => expect(1).toBe(1));\n  it(\"wrong\", () => expect(1).toBe(2));\n});\ntest.skip(\"later\", () => {});\n",
    )
    .unwrap();
    let detection = Detection {
        root: "".into(),
        reason: String::new(),
        files: vec!["a.test.ts".into()],
    };
    let rows = Bun
        .discover(&detection, "a.test.ts".as_ref(), &ProjectFiles::new(&root))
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
            ("sums > right", Status::Passed),
            ("sums > wrong", Status::Failed),
            ("later", Status::Skipped)
        ],
        "{:?}",
        report.diagnostics
    );
    assert_eq!(report.summary, "bun test failed");
}
