#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use pr00fview_core::{
    domain::{
        execution::{RunReport, RunRequest, Status},
        panel::Identity,
    },
    ports::{
        execution::Execution,
        extension::{Detection, Provider},
    },
};
use serde_json::{Value, json};
use verify_core::{execution::LocalExecution, files::ProjectFiles, vitest::Vitest};

const COUNTER: &str = "src/counter.test.ts";
const DUP: &str = "src/dup.test.ts";
const PASS: &str = include_str!("fixtures/typescript-t0/captured/vitest-run-partial-one-file.json");
const FAIL: &str = include_str!("fixtures/typescript-t0/captured/vitest-run-fail.json");
const FILE_ERROR: &str = include_str!("fixtures/typescript-t0/captured/vitest-run-file-error.json");

fn request(workspace: &Path, root: &str, path: &str) -> RunRequest {
    let detection = Detection {
        root: root.into(),
        reason: "fixture".into(),
        files: vec![Path::new(root).join(path)],
    };
    let rows = Vitest
        .discover(
            &detection,
            &detection.files[0],
            &ProjectFiles::new(workspace),
        )
        .unwrap()
        .declarations;
    RunRequest {
        workspace: workspace.into(),
        file: Identity {
            provider: "vitest".into(),
            root: root.into(),
            path: path.into(),
            key: "ignored".into(),
        },
        rows,
    }
}

struct Fake {
    dir: tempfile::TempDir,
    package: PathBuf,
    request: RunRequest,
}

impl Fake {
    fn new(path: &str, source: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = "packages/my package";
        let package = dir.path().canonicalize().unwrap().join(root);
        fs::create_dir_all(package.join("src")).unwrap();
        fs::create_dir_all(package.join("node_modules/.bin")).unwrap();
        fs::write(package.join(path), source).unwrap();
        fs::write(package.join("package.json"), "{}").unwrap();
        let request = request(dir.path(), root, path);
        Self {
            dir,
            package,
            request,
        }
    }

    fn counter() -> Self {
        Self::new(
            COUNTER,
            include_str!("fixtures/typescript-t0/project/src/counter.test.ts"),
        )
    }

    fn tool(&self) -> PathBuf {
        self.package.join("node_modules/.bin/vitest")
    }

    fn install(&self, script: &str) {
        let tool = self.tool();
        fs::write(&tool, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(tool, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn pinned(&self, json: &str, code: i32) {
        let dir = self.dir.path().canonicalize().unwrap();
        let node = dir.join("node");
        if !node.exists() {
            let source = dir.join("node.rs");
            let fake_node = r#"
use std::{env, fs, path::Path};
fn main() {
    let args: Vec<_> = env::args().collect();
    if args.len() != 6 {
        fs::write(env::current_exe().unwrap().with_file_name("launched"), "").unwrap();
        std::process::exit(99);
    }
    let source = fs::read_to_string(&args[1]).unwrap();
    let mut lines = source.splitn(5, '\n').skip(1);
    let code = lines.next().unwrap().parse().unwrap();
    assert_eq!(env::current_dir().unwrap().to_str(), lines.next());
    assert_eq!(Some(args[5].as_str()), lines.next());
    assert_eq!(&args[2..4], ["run", "--reporter=json"]);
    let output = Path::new(args[4].strip_prefix("--outputFile=").unwrap());
    assert!(output.is_absolute() && !output.exists());
    fs::write(output, lines.next().unwrap()).unwrap();
    print!("tool stdout"); eprint!("tool stderr");
    std::process::exit(code);
}
"#;
            fs::write(&source, fake_node).unwrap();
            let status = std::process::Command::new("rustc")
                .arg(&source)
                .arg("-o")
                .arg(&node)
                .status()
                .unwrap();
            assert!(status.success());
        }
        let json = json.replace("<project>", self.package.to_str().unwrap());
        let (node, cwd) = (node.display(), self.package.display());
        let file = self.package.join(&self.request.file.path);
        let launcher = format!("#!{node}\n{code}\n{cwd}\n{}\n{json}", file.display());
        fs::write(self.tool(), launcher).unwrap();
        fs::set_permissions(self.tool(), fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn report(&self, json: &str, code: i32) {
        let json = json.replace(
            "<project>",
            self.package.canonicalize().unwrap().to_str().unwrap(),
        );
        self.install(&format!(
            "test \"$PWD\" = '{}' && test \"$#\" -eq 4 && test \"$1\" = run && \
             test \"$2\" = --reporter=json && test \"$4\" = '{}' || exit 99\n\
             output=${{3#--outputFile=}}\n\
             case \"$output\" in /*) ;; *) exit 98 ;; esac\n\
             test ! -e \"$output\" || exit 97\n\
             /bin/cat > \"$output\" <<'JSON'\n{json}\nJSON\n\
             printf 'tool stdout'; printf 'tool stderr' >&2; exit {code}",
            self.package.canonicalize().unwrap().display(),
            self.package
                .canonicalize()
                .unwrap()
                .join(&self.request.file.path)
                .display(),
        ));
    }

    fn run(&self) -> RunReport {
        LocalExecution
            .run(&self.request, &AtomicBool::new(false))
            .unwrap()
    }
}

fn diagnostics(report: &RunReport) -> String {
    report.diagnostics.join("\n")
}

#[test]
fn t0_report_attributes_literal_pass_skip_todo_in_declaration_order() {
    let fake = Fake::counter();
    fake.pinned(PASS, 0);
    let report = fake.run();
    assert_eq!(report.summary, "Vitest passed");
    assert_eq!(
        report.diagnostics,
        ["stdout: tool stdout", "stderr: tool stderr"]
    );
    assert_eq!(
        report
            .rows
            .iter()
            .map(|row| (&row.identity, row.outcome.status))
            .collect::<Vec<_>>(),
        fake.request
            .rows
            .iter()
            .zip([Status::Passed, Status::Skipped, Status::Pending])
            .map(|(row, status)| (&row.identity, status))
            .collect::<Vec<_>>()
    );
    assert!(report.rows.iter().all(|row| row.outcome.trace.is_empty()));
    assert!(report.is_current(
        LocalExecution.fingerprint(&fake.request).ok().as_deref(),
        false
    ));
    assert!(!report.is_current(report.fingerprint.as_deref(), true));
    fake.install(": > changed_tool_must_not_run");
    assert!(!report.is_current(
        LocalExecution.fingerprint(&fake.request).ok().as_deref(),
        false
    ));
    assert!(!fake.package.join("changed_tool_must_not_run").exists());
}

#[test]
fn duplicates_and_dynamic_results_stay_unassigned_and_keep_failure_text() {
    let fake = Fake::new(
        DUP,
        include_str!("fixtures/typescript-t0/project/src/dup.test.ts"),
    );
    assert_eq!(fake.request.rows.len(), 2);
    let normalized = FAIL
        .replace("0<ms>.", "0.")
        .replace("0<ms>,", "0,")
        .replace("0<ms>", "0.");
    let mut value: Value = serde_json::from_str(&normalized).unwrap();
    value["testResults"].as_array_mut().unwrap().remove(0);
    for (key, value_to_set) in [
        ("numTotalTests", 4),
        ("numPassedTests", 3),
        ("numPendingTests", 0),
        ("numTodoTests", 0),
    ] {
        value[key] = json!(value_to_set);
    }
    fake.report(&value.to_string(), 1);
    let report = fake.run();
    assert_eq!(report.summary, "Vitest failed");
    assert!(report.rows.is_empty());
    assert!(diagnostics(&report).contains("igual: AssertionError: expected 1 to be 2"));
    assert!(diagnostics(&report).contains("4 reported cases left unassigned"));
}

#[test]
fn unique_failed_assertion_retains_its_failure() {
    let fake = Fake::counter();
    let mut value: Value = serde_json::from_str(PASS).unwrap();
    value["success"] = json!(false);
    value["numPassedTests"] = json!(0);
    value["numFailedTests"] = json!(1);
    value["numPassedTestSuites"] = json!(0);
    value["numFailedTestSuites"] = json!(2);
    value["testResults"][0]["status"] = json!("failed");
    value["testResults"][0]["assertionResults"][0]["status"] = json!("failed");
    value["testResults"][0]["assertionResults"][0]["failureMessages"] =
        json!(["expected 0 to equal 1"]);
    fake.pinned(&value.to_string(), 1);
    let report = fake.run();
    assert_eq!(report.summary, "Vitest failed");
    assert_eq!(report.rows.len(), 3);
    assert_eq!(report.rows[0].identity, fake.request.rows[0].identity);
    assert_eq!(report.rows[0].outcome.status, Status::Failed);
    assert_eq!(report.rows[0].outcome.detail, "expected 0 to equal 1");
    assert_eq!(
        &report.diagnostics,
        &[
            "stdout: tool stdout",
            "stderr: tool stderr",
            "counter incrementa de 0 a 1: expected 0 to equal 1"
        ]
    );
}

#[test]
fn file_errors_are_retained_but_never_attributed() {
    let fake = Fake::new("src/bad.test.ts", "it('not run', () => {})\nit(");
    assert_eq!(fake.request.rows.len(), 1);
    fake.report(&FILE_ERROR.replace("0<ms>", "0"), 1);
    let report = fake.run();
    assert_eq!(report.summary, "Vitest failed");
    assert!(report.rows.is_empty());
    assert!(diagnostics(&report).contains("[PARSE_ERROR] Expected `)` but found `EOF`"));
    assert!(diagnostics(&report).contains("1 discovered rows without evidence"));
}

#[test]
fn malformed_conflicting_or_out_of_scope_reports_never_supply_rows() {
    let fake = Fake::counter();
    let same: Value = serde_json::from_str(PASS).unwrap();
    let mut duplicate_file = same.clone();
    duplicate_file["testResults"]
        .as_array_mut()
        .unwrap()
        .push(same["testResults"][0].clone());
    for (text, code) in [
        ("{".to_string(), 0),
        (PASS.to_string(), 1),
        (
            PASS.replace("\"numPassedTests\":1", "\"numPassedTests\":2"),
            0,
        ),
        (
            PASS.replace("\"success\":true", r#""s\u0075ccess":false,"success":true"#),
            0,
        ),
        (PASS.replace("\"skipped\"", "\"unknown\""), 0),
        (PASS.replace("counter.test.ts", "other.test.ts"), 0),
        (PASS.replace("counter omitido", "contradictory name"), 0),
        (duplicate_file.to_string(), 0),
    ] {
        fake.report(&text, code);
        let report = fake.run();
        assert_eq!(report.summary, "Vitest evidence unavailable", "{text}");
        assert!(report.rows.is_empty(), "{text}");
        assert_eq!(
            &report.diagnostics[..2],
            ["stdout: tool stdout", "stderr: tool stderr"]
        );
        assert!(report.diagnostics[2].starts_with("Vitest report: "));
    }
}

#[test]
fn does_not_run_an_absolute_but_ambiguous_vitest_filter() {
    let fake = Fake::counter();
    fake.install(": > launched");
    fs::create_dir(fake.package.join(format!("{COUNTER}.other"))).unwrap();
    assert_eq!(
        LocalExecution.run(&fake.request, &AtomicBool::new(false)),
        Err("selected file would also match another path in Vitest".into())
    );
    assert!(!fake.package.join("launched").exists());
}

#[test]
fn does_not_launch_with_case_folded_sibling_package() {
    let fake = Fake::counter();
    fake.install(": > launched");
    let sibling = fake.dir.path().join("packages/MY PACKAGE");
    if sibling.exists() {
        return; // The fixture requires a case-sensitive filesystem.
    }
    fs::create_dir_all(sibling.join("src")).unwrap();
    fs::write(sibling.join(COUNTER), "").unwrap();
    assert_eq!(
        LocalExecution.run(&fake.request, &AtomicBool::new(false)),
        Err("selected file would also match another path in Vitest".into())
    );
    assert!(!fake.package.join("launched").exists());
}

#[test]
fn hoisted_launcher_runs_in_package_but_does_not_override_local_entries() {
    let fake = Fake::counter();
    fake.pinned(PASS, 0);
    let bin = fake.dir.path().join("node_modules/.bin");
    fs::create_dir_all(&bin).unwrap();
    let executable = bin.with_file_name("vitest");
    fs::rename(fake.tool(), executable).unwrap();
    symlink("../vitest", bin.join("vitest")).unwrap();
    let report = fake.run();
    assert_eq!(report.summary, "Vitest passed");
    assert_eq!(report.rows.len(), 3);
    let current = LocalExecution.fingerprint(&fake.request).unwrap();
    assert!(report.is_current(Some(&current), false));
    fake.install(": > local");
    assert_eq!(fake.run().summary, "Vitest evidence unavailable");
    assert!(fake.package.join("local").exists());
}

#[test]
fn invalid_launcher_never_falls_back() {
    for target_exists in [false, true] {
        let fake = Fake::counter();
        let outside = Fake::counter();
        if target_exists {
            outside.install(": > launched");
        }
        let bin = fake.dir.path().join("node_modules/.bin");
        fs::create_dir_all(&bin).unwrap();
        fake.install(": > launched");
        fs::rename(fake.tool(), bin.join("vitest")).unwrap();
        symlink(outside.tool(), fake.tool()).unwrap();
        let result = LocalExecution.run(&fake.request, &AtomicBool::new(false));
        assert!(result.is_err());
        assert!(!fake.package.join("launched").exists());
    }
}

#[test]
fn global_errors_preserve_diagnostics_without_granting_row_evidence() {
    let fake = Fake::counter();
    let mut value: Value = serde_json::from_str(PASS).unwrap();
    value["unhandledErrors"] = json!([{ "message": "unhandled rejection" }]);
    fake.report(&value.to_string(), 1);
    let report = fake.run();
    assert_eq!(report.summary, "Vitest evidence unavailable");
    assert!(report.rows.is_empty());
    assert!(
        diagnostics(&report)
            .contains("Vitest unhandledErrors: [{\"message\":\"unhandled rejection\"}]")
    );
}

#[test]
fn missing_or_oversized_current_report_cannot_reuse_evidence() {
    let fake = Fake::counter();
    fake.report(PASS, 0);
    assert_eq!(fake.run().rows.len(), 3);
    for script in [
        ":",
        "printf '%05000000d' 0 > \"${3#--outputFile=}\"",
        "/bin/ln -s \"$PWD/package.json\" \"${3#--outputFile=}\"",
        "/bin/ln \"$PWD/package.json\" \"${3#--outputFile=}\"",
    ] {
        fake.install(script);
        let report = fake.run();
        assert_eq!(report.summary, "Vitest evidence unavailable");
        assert!(report.rows.is_empty());
        assert!(diagnostics(&report).contains("Vitest report: "));
    }
}

#[test]
fn fingerprints_tool_contents_project_inputs_and_config_without_running() {
    let fake = Fake::counter();
    fake.pinned(PASS, 0);
    let first = LocalExecution.fingerprint(&fake.request).unwrap();
    fake.pinned(PASS, 1);
    let tool = LocalExecution.fingerprint(&fake.request).unwrap();
    assert_ne!(first, tool);
    fs::write(
        fake.dir.path().join("vitest.workspace.ts"),
        "export default []",
    )
    .unwrap();
    let config = LocalExecution.fingerprint(&fake.request).unwrap();
    assert_ne!(tool, config);
    fs::write(
        fake.package.join("src/counter.ts"),
        "export const count = 1",
    )
    .unwrap();
    assert_ne!(config, LocalExecution.fingerprint(&fake.request).unwrap());
    assert!(!fake.dir.path().join("launched").exists());
}

#[test]
fn shell_wrapper_using_path_has_rows_but_no_freshness() {
    let fake = Fake::counter();
    fake.report(PASS, 0);
    let node = fake.tool().with_file_name("node");
    fs::rename(fake.tool(), node).unwrap();
    fake.install("PATH=\"$PWD/node_modules/.bin\" exec node \"$@\"");
    assert_eq!(
        LocalExecution.fingerprint(&fake.request),
        Err("Vitest runtime or dependency closure is not pinned".into())
    );
    let report = fake.run();
    assert_eq!(report.summary, "Vitest passed");
    assert_eq!(report.rows.len(), 3);
    assert!(report.fingerprint.is_none());
    assert!(!report.is_current(None, false));
}

#[test]
fn unknown_external_dependency_makes_evidence_stale_without_losing_rows() {
    let fake = Fake::counter();
    let external = tempfile::NamedTempFile::new().unwrap();
    symlink(external.path(), fake.package.join("src/dependency.ts")).unwrap();
    fake.pinned(PASS, 0);
    assert!(LocalExecution.fingerprint(&fake.request).is_err());
    let report = fake.run();
    assert_eq!(report.rows.len(), 3);
    assert!(report.fingerprint.is_none());
    assert!(!report.is_current(None, false));
}

#[test]
fn rejects_wrong_provider_and_unconfined_identity_or_tool_before_launch() {
    let mut fake = Fake::counter();
    fake.install(": > launched");
    let good = fake.request.clone();
    for file in [
        Identity {
            provider: "tla-ts".into(),
            ..good.file.clone()
        },
        Identity {
            root: "../escape".into(),
            ..good.file.clone()
        },
        Identity {
            path: "/src/counter.test.ts".into(),
            ..good.file.clone()
        },
        Identity {
            path: "../my package/src/counter.test.ts".into(),
            ..good.file.clone()
        },
    ] {
        fake.request.file = file;
        assert!(
            LocalExecution
                .run(&fake.request, &AtomicBool::new(false))
                .is_err()
        );
    }
    fake.request = good;
    let outside = tempfile::tempdir().unwrap();
    let path = outside.path().join("outside.ts");
    fs::write(&path, "").unwrap();
    symlink(path, fake.package.join("src/other.test.ts")).unwrap();
    let mut escaped = fake.request.clone();
    escaped.file.path = "src/other.test.ts".into();
    assert!(
        LocalExecution
            .run(&escaped, &AtomicBool::new(false))
            .is_err()
    );
    assert!(!fake.package.join("launched").exists());
    let other_bin = fake.package.join("node_modules/.bin/other");
    fs::rename(fake.tool(), &other_bin).unwrap();
    assert!(
        LocalExecution
            .run(&fake.request, &AtomicBool::new(false))
            .is_err()
    );
    let outside_tool = outside.path().join("vitest");
    fs::rename(other_bin, &outside_tool).unwrap();
    symlink(outside_tool, fake.tool()).unwrap();
    assert!(
        LocalExecution
            .run(&fake.request, &AtomicBool::new(false))
            .is_err()
    );
    assert!(!fake.package.join("launched").exists());
}

#[test]
fn cancellation_does_not_launch_or_attribute() {
    let fake = Fake::counter();
    fake.install(": > launched");
    let report = LocalExecution
        .run(&fake.request, &AtomicBool::new(true))
        .unwrap();
    assert_eq!(report.summary, "Vitest cancelled");
    assert!(report.rows.is_empty());
    assert!(report.fingerprint.is_none());
    assert!(report.diagnostics.is_empty());
    assert!(!fake.package.join("launched").exists());
}

#[test]
fn in_flight_cancellation_keeps_diagnostics_without_reading_the_report() {
    let fake = Fake::counter();
    let ready = fake.package.join("ready");
    fake.install("printf started; printf warning >&2; printf '{}' > \"${3#--outputFile=}\"; : > ready; /bin/sleep 6");
    let cancel = AtomicBool::new(false);
    let report = thread::scope(|scope| {
        let release = scope.spawn(|| {
            let start = Instant::now();
            while !ready.exists() && start.elapsed() < Duration::from_secs(4) {
                thread::sleep(Duration::from_millis(5));
            }
            cancel.store(true, Ordering::Release);
            assert!(ready.exists(), "fake did not start");
        });
        let report = LocalExecution.run(&fake.request, &cancel).unwrap();
        release.join().unwrap();
        report
    });
    assert_eq!(report.summary, "Vitest cancelled");
    assert!(report.rows.is_empty());
    assert!(report.fingerprint.is_none());
    assert_eq!(report.diagnostics, ["stdout: started", "stderr: warning"]);
}

#[test]
#[ignore = "executes the trusted T0 workspace and its installed local Vitest"]
fn trusted_t0_vitest() {
    let root =
        PathBuf::from(std::env::var_os("PR00FVIEW_T0_ROOT").expect("trusted T0 workspace path"));
    let counter = request(&root, "", COUNTER);
    let report = LocalExecution
        .run(&counter, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(report.summary, "Vitest passed", "{report:#?}");
    assert_eq!(
        report
            .rows
            .iter()
            .map(|row| row.outcome.status)
            .collect::<Vec<_>>(),
        [Status::Passed, Status::Skipped, Status::Pending],
        "{report:#?}"
    );
    assert!(
        report.fingerprint.is_none(),
        "stock Node runtime is not pinned"
    );

    let duplicates = request(&root, "", DUP);
    assert_eq!(duplicates.rows.len(), 2);
    let report = LocalExecution
        .run(&duplicates, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(report.summary, "Vitest failed", "{report:#?}");
    assert!(report.rows.is_empty(), "{report:#?}");
    assert!(diagnostics(&report).contains("igual: AssertionError"));
    assert!(diagnostics(&report).contains("4 reported cases left unassigned"));
    assert!(report.fingerprint.is_none());
}
