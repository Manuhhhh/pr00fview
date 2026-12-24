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
use verify_core::{execution::LocalExecution, files::ProjectFiles, tla::TlaTs};

const PASS: &str = include_str!("fixtures/typescript-t0/captured/tla-pass.txt");
const VIOLATION: &str = include_str!("fixtures/typescript-t0/captured/tla-invariant-violated.txt");
const INCONCLUSIVE: &str = include_str!("fixtures/typescript-t0/captured/tla-inconclusive.txt");
const ERROR: &str = include_str!("fixtures/typescript-t0/captured/tla-tool-error.txt");

fn request(workspace: &Path, root: &str, path: &str) -> RunRequest {
    let detection = Detection {
        root: root.into(),
        reason: "fixture".into(),
        files: vec![Path::new(root).join(path)],
    };
    RunRequest {
        workspace: workspace.into(),
        file: Identity {
            provider: "tla-ts".into(),
            root: root.into(),
            path: path.into(),
            key: "ignored".into(),
        },
        rows: TlaTs
            .discover(
                &detection,
                &detection.files[0],
                &ProjectFiles::new(workspace),
            )
            .unwrap()
            .declarations,
    }
}

struct Fake {
    _dir: tempfile::TempDir,
    package: PathBuf,
    request: RunRequest,
}

impl Fake {
    fn new(path: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().canonicalize().unwrap();
        let root = "packages/my package";
        let package = workspace.join(root);
        fs::create_dir_all(package.join("src")).unwrap();
        fs::create_dir_all(package.join("node_modules/.bin")).unwrap();
        fs::create_dir_all(workspace.join("shared")).unwrap();
        fs::write(workspace.join("shared/helper.ts"), "export const limit = 3").unwrap();
        symlink(workspace.join("shared"), package.join("linked")).unwrap();
        let source = match path {
            "src/ok.tla.ts" => include_str!("fixtures/typescript-t0/project/src/ok.tla.ts"),
            "src/two.tla.ts" => include_str!("fixtures/typescript-t0/project/src/two.tla.ts"),
            "src/unbounded.tla.ts" => {
                include_str!("fixtures/typescript-t0/project/src/unbounded.tla.ts")
            }
            "src/bad.tla.ts" => include_str!("fixtures/typescript-t0/project/src/bad.tla.ts"),
            _ => unreachable!(),
        };
        fs::write(
            package.join(path),
            format!("import '../../../shared/helper'\n{source}"),
        )
        .unwrap();
        let request = request(&workspace, root, path);
        Self {
            _dir: dir,
            package,
            request,
        }
    }

    fn install(&self, script: &str) {
        self.launcher(&format!("#!/bin/sh\n{script}\n"));
    }

    fn launcher(&self, contents: &str) {
        let tool = self.package.join("node_modules/tla-cli");
        fs::write(&tool, contents).unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        let launcher = self.package.join("node_modules/.bin/tla");
        if !launcher.exists() {
            symlink("../tla-cli", launcher).unwrap();
        }
    }

    // A native stand-in for a workspace-pinned Node. The launcher contains
    // the captured TLC output beneath its shebang.
    fn pinned(&self, output: &str) {
        let node = self.request.workspace.join("node");
        if !node.exists() {
            let source = self.request.workspace.join("node.rs");
            fs::write(
                &source,
                r#"
use std::{env, fs};
fn main() {
    let script = fs::read_to_string(env::args().nth(1).unwrap()).unwrap();
    let (_, output) = script.split_once('\n').unwrap();
    fs::write("src/Program_TTrace_1.tla", "").unwrap();
    fs::write("src/Program_TTrace_1.bin", "").unwrap();
    print!("{}", output.replace("<project>", env::current_dir().unwrap().to_str().unwrap()));
}
"#,
            )
            .unwrap();
            assert!(
                std::process::Command::new("rustc")
                    .arg(source)
                    .arg("-o")
                    .arg(&node)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        self.launcher(&format!("#!{}\n{output}", node.display()));
    }

    fn output(&self, stdout: &str, stderr: &str, code: i32) {
        let stdout = stdout.replace("<project>", "$PWD");
        self.install(&format!(
            "test \"$PWD\" != '{}' && test \"$#\" -eq 1 && test \"$1\" = '{}' && \
             test -f \"$1\" && test -f ../../shared/helper.ts && test -f linked/helper.ts || exit 99\n\
             test -L linked && test \"$(cd linked && pwd -P)\" != '{}/shared' || exit 98\n\
             : > src/Program_TTrace_1.tla; : > src/Program_TTrace_1.bin\n\
             /bin/cat <<TLC\n{stdout}TLC\n\
             /bin/cat >&2 <<'ERROR'\n{stderr}ERROR\nexit {code}",
            self.package.display(), self.request.file.path.display(), self.request.workspace.display(),
        ));
    }

    fn run(&self) -> RunReport {
        LocalExecution
            .run(&self.request, &AtomicBool::new(false))
            .unwrap()
    }
}

#[test]
fn shell_launcher_cannot_pin_an_external_runtime() {
    let fake = Fake::new("src/two.tla.ts");
    fake.output(VIOLATION, "", 12);
    let external = tempfile::tempdir().unwrap();
    let node = external.path().join("node");
    fs::rename(fake.package.join("node_modules/tla-cli"), &node).unwrap();
    fake.install(&format!("exec '{}' \"$@\"", node.display()));

    let report = fake.run();
    assert_eq!(report.summary, "TLA-ts invariant violated");
    assert_eq!(report.rows.len(), 1);
    assert_eq!(report.rows[0].outcome.trace.len(), 2);
    assert!(report.fingerprint.is_none());
    assert!(report.diagnostics[1].contains("runtime or dependency closure is not pinned"));
    fs::write(node, "#!/bin/sh\nexit 99\n").unwrap();
    assert!(LocalExecution.fingerprint(&fake.request).is_err());
}

#[test]
fn workspace_copy_is_private_even_when_source_files_are_readable() {
    let fake = Fake::new("src/ok.tla.ts");
    fs::set_permissions(&fake.request.workspace, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(
        fake.package.join("src/ok.tla.ts"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    // The package is two levels below the temporary workspace root.
    fake.install("LC_ALL=C /bin/ls -ld ../..; exit 75");
    let report = fake.run();
    assert_eq!(report.summary, "TLA-ts inconclusive");
    assert!(
        report.diagnostics[0].starts_with("stdout: drwx------"),
        "{report:?}"
    );
}

#[test]
fn initial_states_cannot_outnumber_all_distinct_states() {
    for (path, output, code) in [
        ("src/ok.tla.ts", PASS, 0),
        ("src/two.tla.ts", VIOLATION, 12),
    ] {
        let fake = Fake::new(path);
        let contradictory =
            output.replace("1 distinct state generated", "9 distinct states generated");
        fake.output(&contradictory, "", code);
        let report = fake.run();
        assert_eq!(report.summary, "TLA-ts evidence unavailable");
        assert!(report.rows.is_empty());
        assert!(report.fingerprint.is_none());
        assert!(report.diagnostics[0].contains("9 distinct states generated"));
    }
}

#[test]
fn complete_exploration_is_model_only_and_tied_to_saved_inputs() {
    let fake = Fake::new("src/ok.tla.ts");
    fake.pinned(PASS);
    let report = fake.run();
    assert_eq!(report.summary, "TLA-ts model exploration completed");
    assert!(report.rows.is_empty());
    assert_eq!(report.diagnostics.len(), 1);
    assert!(report.diagnostics[0].starts_with("stdout: TLC2 Version"));
    let current = LocalExecution.fingerprint(&fake.request).unwrap();
    assert!(report.is_current(Some(&current), false));
    assert!(!report.is_current(Some(&current), true));
    fs::write(
        fake.request.workspace.join("shared/helper.ts"),
        "export const limit = 4",
    )
    .unwrap();
    let changed = LocalExecution.fingerprint(&fake.request).unwrap();
    assert!(!report.is_current(Some(&changed), false));
    fake.pinned("different tool");
    assert_ne!(changed, LocalExecution.fingerprint(&fake.request).unwrap());
    fs::write(fake.request.workspace.join("node"), "#!/bin/sh\nexit 99\n").unwrap();
    assert!(LocalExecution.fingerprint(&fake.request).is_err());
    assert!(!fake.package.join("src/Program_TTrace_1.tla").exists());
    assert!(!fake.package.join("src/Program_TTrace_1.bin").exists());

    fake.output(PASS, "", 0);
    let tool = fake.package.join("node_modules/tla-cli");
    let script = fs::read_to_string(&tool).unwrap();
    fs::write(&tool, script.replacen("#!/bin/sh", "#!/bin/sh -e", 1)).unwrap();
    let unpinned = fake.run();
    assert_eq!(unpinned.summary, report.summary);
    assert!(unpinned.rows.is_empty());
    assert_eq!(unpinned.fingerprint, None);
    assert!(unpinned.diagnostics[1].contains("runtime or dependency closure is not pinned"));
    assert!(LocalExecution.fingerprint(&fake.request).is_err());
}

#[test]
fn oversized_and_unconfined_installed_dependencies_do_not_enter_the_copy() {
    let fake = Fake::new("src/ok.tla.ts");
    fake.output(PASS, "", 0);
    let modules = fake.package.join("node_modules");
    let launcher = modules.join("tla-cli");
    let script = fs::read_to_string(&launcher).unwrap().replacen(
        "#!/bin/sh\n",
        "#!/bin/sh\ntest -L node_modules && test ! -L linked-dependency || exit 96\n",
        1,
    );
    fs::write(&launcher, script).unwrap();
    fs::File::create(modules.join("large-asset"))
        .unwrap()
        .set_len(128 * 1024 * 1024 + 1)
        .unwrap();
    symlink(
        modules.join("large-asset"),
        fake.package.join("linked-dependency"),
    )
    .unwrap();
    let outside = tempfile::tempdir().unwrap();
    symlink(outside.path(), modules.join("outside")).unwrap();

    let report = fake.run();
    assert_eq!(
        report.summary, "TLA-ts model exploration completed",
        "{report:#?}"
    );
    assert!(report.rows.is_empty());
    assert_eq!(report.fingerprint, None);
    // Check the dependency bound independently of the shell launcher.
    fake.pinned(PASS);
    assert!(LocalExecution.fingerprint(&fake.request).is_err());
    assert!(!fake.package.join("src/Program_TTrace_1.tla").exists());
    assert!(!fake.package.join("src/Program_TTrace_1.bin").exists());
}

#[test]
fn only_the_unique_named_violation_gets_its_ordered_trace() {
    let mut fake = Fake::new("src/two.tla.ts");
    fake.output(VIOLATION, "", 12);
    assert_eq!(fake.request.rows.len(), 3);
    let report = fake.run();
    assert_eq!(report.summary, "TLA-ts invariant violated");
    assert_eq!(report.rows.len(), 1);
    assert_eq!(report.rows[0].identity, fake.request.rows[2].identity);
    let outcome = &report.rows[0].outcome;
    assert_eq!(outcome.status, Status::Counterexample);
    assert_eq!(outcome.detail, "Error: Invariant tiny is violated.");
    assert_eq!(
        outcome.trace,
        [
            "State 1: <Initial predicate>\ncount = 0",
            "State 2: <increment line 800, col 14 to line 800, col 55 of module ProgramCode>\ncount = 1",
        ]
    );
    let mut unrelated = fake.request.rows[2].clone();
    unrelated.identity.path = "src/other.tla.ts".into();
    fake.request.rows.push(unrelated);
    assert_eq!(fake.run().rows, report.rows);
    fake.request.rows.push(fake.request.rows[2].clone());
    let ambiguous = fake.run();
    assert_eq!(ambiguous.summary, report.summary);
    assert!(ambiguous.rows.is_empty());
    assert!(
        ambiguous
            .diagnostics
            .iter()
            .any(|line| line.contains("left unassigned"))
    );
    fake.request.rows.retain(|row| row.identity.key != "tiny");
    assert!(fake.run().rows.is_empty());
}

#[test]
fn partial_error_and_malformed_output_preserve_diagnostics_without_attribution() {
    let partial = Fake::new("src/unbounded.tla.ts");
    partial.output(INCONCLUSIVE, "", 75);
    let report = partial.run();
    assert_eq!(report.summary, "TLA-ts inconclusive");
    assert!(report.rows.is_empty());
    assert!(report.diagnostics[0].contains("within 20 steps"));

    let broken = Fake::new("src/bad.tla.ts");
    broken.output("", ERROR, 255);
    let report = broken.run();
    assert_eq!(report.summary, "TLA-ts tool error");
    assert!(report.rows.is_empty());
    assert_eq!(report.diagnostics[0], format!("stderr: {ERROR}"));

    let fake = Fake::new("src/ok.tla.ts");
    for (stdout, code) in [
        (
            "Model checking completed. No error has been found.\n".into(),
            0,
        ),
        (
            PASS.replace("0 states left on queue", "1 states left on queue"),
            0,
        ),
        (
            PASS.replace("1 distinct state generated", "0 distinct states generated"),
            0,
        ),
        (PASS.replace("src/ok.tla.ts", "src/other.tla.ts"), 0),
        (
            PASS.replace("Finished in 00s at (2026-12-21 hh:mm:ss)\n", ""),
            0,
        ),
        (format!("{PASS}Error: contradictory output\n"), 0),
        (PASS.to_owned(), 12),
    ] {
        fake.output(&stdout, "", code);
        let report = fake.run();
        assert_eq!(report.summary, "TLA-ts evidence unavailable", "{stdout}");
        assert!(report.rows.is_empty());
        assert!(report.fingerprint.is_none());
        assert!(report.diagnostics[0].starts_with("stdout: "));
    }
    fake.output(PASS, "Error: contradictory stderr\n", 0);
    let report = fake.run();
    assert_eq!(report.summary, "TLA-ts evidence unavailable");
    assert!(report.rows.is_empty());
    assert_eq!(
        report.diagnostics[1],
        "stderr: Error: contradictory stderr\n"
    );
    let fake = Fake::new("src/two.tla.ts");
    for stdout in [
        VIOLATION.replace("State 2:", "State 3:"),
        VIOLATION.replace("count = 1\n", ""),
        VIOLATION.replace("State 1:", "Error: Invariant small is violated.\nState 1:"),
    ] {
        fake.output(&stdout, "", 12);
        let report = fake.run();
        assert_eq!(report.summary, "TLA-ts evidence unavailable");
        assert!(report.rows.is_empty());
    }
    fake.install("printf '%02000000d' 0; printf warning >&2; exit 12");
    let report = fake.run();
    assert_eq!(report.summary, "TLA-ts evidence unavailable");
    assert!(report.rows.is_empty());
    assert_eq!(
        &report.diagnostics[1..3],
        ["stdout: output truncated", "stderr: warning"]
    );
}

#[test]
fn escaping_links_are_rejected_and_cancellation_does_not_launch() {
    let fake = Fake::new("src/ok.tla.ts");
    let outside = tempfile::tempdir().unwrap();
    let marker = outside.path().join("launched");
    fake.install(&format!(": > '{}'", marker.display()));
    symlink(outside.path(), fake.package.join("src/escape")).unwrap();
    let result = LocalExecution.run(&fake.request, &AtomicBool::new(false));
    assert!(result.unwrap_err().contains("outside the workspace"));
    assert!(LocalExecution.fingerprint(&fake.request).is_err());
    let report = LocalExecution
        .run(&fake.request, &AtomicBool::new(true))
        .unwrap();
    assert_eq!(report.summary, "TLA-ts cancelled");
    assert!(
        report.rows.is_empty() && report.diagnostics.is_empty() && report.fingerprint.is_none()
    );
    assert!(!marker.exists());
}

#[test]
fn cancelling_a_running_copy_keeps_capture_but_not_evidence() {
    let fake = Fake::new("src/ok.tla.ts");
    let observer = tempfile::tempdir().unwrap();
    let ready = observer.path().join("ready");
    fake.install(&format!(
        "printf started; printf warning >&2; : > '{}'; /bin/sleep 6",
        ready.display()
    ));
    let cancel = AtomicBool::new(false);
    let report = thread::scope(|scope| {
        let release = scope.spawn(|| {
            let start = Instant::now();
            while !ready.exists() && start.elapsed() < Duration::from_secs(4) {
                thread::sleep(Duration::from_millis(5));
            }
            cancel.store(true, Ordering::Release);
        });
        let report = LocalExecution.run(&fake.request, &cancel);
        release.join().unwrap();
        report.unwrap()
    });
    assert!(ready.exists());
    assert_eq!(report.summary, "TLA-ts cancelled");
    assert_eq!(report.diagnostics, ["stdout: started", "stderr: warning"]);
    assert!(report.rows.is_empty() && report.fingerprint.is_none());
}

#[test]
#[ignore = "executes the trusted T0 workspace and its installed local TLA-ts"]
fn trusted_t0_tla() {
    let root =
        PathBuf::from(std::env::var_os("PR00FVIEW_T0_ROOT").expect("trusted T0 workspace path"));
    let trace_paths = || {
        [root.clone(), root.join("src")]
            .into_iter()
            .flat_map(|dir| fs::read_dir(dir).unwrap())
            .map(|entry| entry.unwrap())
            .filter(|entry| {
                entry
                    .file_name()
                    .as_encoded_bytes()
                    .starts_with(b"Program_TTrace_")
            })
            .map(|entry| entry.path())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let traces_before = trace_paths();
    for (file, summary, rows) in [
        ("src/ok.tla.ts", "TLA-ts model exploration completed", 0),
        ("src/two.tla.ts", "TLA-ts invariant violated", 1),
        ("src/unbounded.tla.ts", "TLA-ts inconclusive", 0),
        ("src/bad.tla.ts", "TLA-ts tool error", 0),
    ] {
        let report = LocalExecution
            .run(&request(&root, "", file), &AtomicBool::new(false))
            .unwrap();
        assert_eq!(report.summary, summary, "{report:#?}");
        assert_eq!(report.rows.len(), rows, "{report:#?}");
        assert_eq!(report.fingerprint, None, "stock Node runtime is not pinned");
        assert_eq!(
            trace_paths(),
            traces_before,
            "trace escaped the copy for {file}"
        );
        if rows == 1 {
            assert_eq!(report.rows[0].identity.key, "tiny");
            assert_eq!(report.rows[0].outcome.trace.len(), 2);
        }
    }
}

#[test]
fn success_with_an_actual_fingerprint_estimate_is_evidence() {
    let fake = Fake::new("src/ok.tla.ts");
    let marker = "  calculated (optimistic):";
    assert!(PASS.contains(marker));
    let output: String = PASS
        .lines()
        .map(|line| {
            if line.starts_with(marker) {
                format!("{line}\n  based on the actual fingerprints:  val = 1.7E-12\n")
            } else {
                format!("{line}\n")
            }
        })
        .collect();
    fake.output(&output, "", 0);
    assert_eq!(fake.run().summary, "TLA-ts model exploration completed");
}

#[test]
fn initial_state_violation_keeps_its_counterexample() {
    let fake = Fake::new("src/two.tla.ts");
    let head: String = VIOLATION
        .lines()
        .take_while(|line| !line.starts_with("Error: "))
        .filter(|line| !line.starts_with("Finished computing"))
        .map(|line| format!("{line}\n"))
        .collect();
    let output = format!(
        "{head}Error: Invariant tiny is violated by the initial state:\ncount = 5\n\n\
         Finished in 00s at (2026-12-21 19:14:24)\n"
    );
    fake.output(&output, "", 12);
    let report = fake.run();
    assert_eq!(report.summary, "TLA-ts invariant violated");
    assert_eq!(report.rows.len(), 1);
    assert_eq!(report.rows[0].identity.key, "tiny");
    assert_eq!(report.rows[0].outcome.status, Status::Counterexample);
    assert_eq!(report.rows[0].outcome.trace, ["count = 5"]);
}

fn guarded(fake: &Fake, check: &str) {
    let launcher = fake.package.join("node_modules/tla-cli");
    let script = fs::read_to_string(&launcher).unwrap().replacen(
        "#!/bin/sh\n",
        &format!("#!/bin/sh\n{check} || exit 96\n"),
        1,
    );
    fs::write(launcher, script).unwrap();
}

#[test]
fn private_files_and_build_output_are_left_out_of_the_copy() {
    let fake = Fake::new("src/ok.tla.ts");
    fake.output(PASS, "", 0);
    guarded(
        &fake,
        "test ! -e ../../.env && test ! -L env-link && test ! -e ../../target && \
         test ! -e dist && test -f src/target/kept.ts",
    );
    let workspace = &fake.request.workspace;
    fs::write(workspace.join(".env"), "SECRET=1").unwrap();
    symlink(workspace.join(".env"), fake.package.join("env-link")).unwrap();
    fs::write(workspace.join("Cargo.toml"), "[workspace]").unwrap();
    fs::create_dir(workspace.join("target")).unwrap();
    fs::File::create(workspace.join("target/blob"))
        .unwrap()
        .set_len(128 * 1024 * 1024 + 1)
        .unwrap();
    fs::write(fake.package.join("package.json"), "{}").unwrap();
    fs::create_dir(fake.package.join("dist")).unwrap();
    // Without a sibling manifest the name alone does not mean build output.
    fs::create_dir(fake.package.join("src/target")).unwrap();
    fs::write(fake.package.join("src/target/kept.ts"), "").unwrap();

    let report = fake.run();
    assert_eq!(
        report.summary, "TLA-ts model exploration completed",
        "{report:#?}"
    );
}

#[test]
fn installed_packages_are_linked_into_the_copy() {
    let fake = Fake::new("src/ok.tla.ts");
    fake.output(PASS, "", 0);
    guarded(
        &fake,
        "test -L node_modules && test -L ../../node_modules && \
         test -f node_modules/limits/index.js && test -f ../../node_modules/hoisted.js",
    );
    let workspace = &fake.request.workspace;
    fs::create_dir(fake.package.join("node_modules/limits")).unwrap();
    fs::write(fake.package.join("node_modules/limits/index.js"), "").unwrap();
    fs::create_dir(workspace.join("node_modules")).unwrap();
    fs::write(workspace.join("node_modules/hoisted.js"), "").unwrap();

    let report = fake.run();
    assert_eq!(
        report.summary, "TLA-ts model exploration completed",
        "{report:#?}"
    );
}
