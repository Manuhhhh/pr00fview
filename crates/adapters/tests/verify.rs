#![cfg(unix)]

use std::{
    fs,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

use tempfile::TempDir;
use verify_core::verify::{self, Status};

const RUST: &str = "pub fn cell_index(x: i32, y: i32, cols: i32) -> i32 {\n    y * cols + x\n}\n";
const LEAN: &str =
    "import GridIndex\n\ntheorem grid_index.cell_index_bounds (x : I32) : True := by\n  trivial\n";
const NAME: &str = "grid_index.cell_index_bounds";
const STANDARD: &str = "[propext, Classical.choice, Quot.sound]";

fn put(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// A fake liquid-sim checkout. Its `check.sh` body is supplied by the test.
struct Fixture {
    dir: TempDir,
}

impl Fixture {
    fn with(lean: &str, check: &str) -> Self {
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        put(root, verify::RUST_SOURCE, RUST);
        put(root, verify::LEAN_SPEC, lean);
        put(
            root,
            verify::EXTRACT_SCRIPT,
            "#!/usr/bin/env bash\nexit 0\n",
        );
        put(
            root,
            verify::CHECK_SCRIPT,
            &format!("#!/usr/bin/env bash\n{check}"),
        );
        // Stand-in for the trusted, preinstalled toolchain directory.
        fs::create_dir(root.join(".aeneas")).unwrap();
        Self { dir }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }
}

/// A `check.sh` that proves the staged `#print` line exists, that no earlier
/// `target/` leaked in, and that staged scripts are executable. It then prints
/// `evidence` (a Lean `#print axioms` line) and exits with `code`.
fn passing_script(evidence: &str, code: i32) -> String {
    format!(
        "set -euo pipefail\n\
         test ! -e target || {{ echo 'target leaked' >&2; exit 4; }}\n\
         test -x verification/extract.sh || {{ echo 'extract not executable' >&2; exit 6; }}\n\
         grep -qx '#print axioms {NAME}' verification/GridBounds.lean || {{ echo 'no #print line' >&2; exit 3; }}\n\
         echo \"{evidence}\"\n\
         exit {code}\n"
    )
}

fn passing(evidence: &str) -> Fixture {
    Fixture::with(LEAN, &passing_script(evidence, 0))
}

fn depends(axioms: &str) -> String {
    format!("'{NAME}' depends on axioms: {axioms}")
}

#[test]
fn standard_axioms_are_proved() {
    let fx = passing(&depends(STANDARD));
    let run = verify::check_blocking(fx.root());
    assert_eq!(run.diagnostics.error, None);
    assert_eq!(run.diagnostics.exit_code, Some(0));
    assert_eq!(run.verdicts.len(), 1);
    let v = &run.verdicts[0];
    assert_eq!((v.theorem(), v.status()), (NAME, Status::Proved));
    assert_eq!(v.axioms(), ["propext", "Classical.choice", "Quot.sound"]);
}

#[test]
fn axiom_free_theorem_is_proved() {
    let fx = passing(&format!("'{NAME}' does not depend on any axioms"));
    let run = verify::check_blocking(fx.root());
    assert_eq!(
        (run.verdicts[0].status(), run.verdicts[0].axioms().len()),
        (Status::Proved, 0)
    );
}

#[test]
fn sorry_in_dependencies_is_has_sorry() {
    let fx = passing(&depends("[propext, sorryAx]"));
    let run = verify::check_blocking(fx.root());
    assert_eq!(run.verdicts[0].status(), Status::HasSorry);
}

#[test]
fn foreign_axiom_fails_the_theorem() {
    let fx = passing(&depends("[propext, myAxiom]"));
    let run = verify::check_blocking(fx.root());
    assert_eq!(run.verdicts[0].status(), Status::Failed);
    assert!(
        run.verdicts[0].detail().contains("myAxiom"),
        "{:?}",
        run.verdicts[0]
    );
}

#[test]
fn missing_evidence_fails_the_theorem() {
    let fx = passing("");
    let run = verify::check_blocking(fx.root());
    assert_eq!(run.verdicts[0].status(), Status::Failed);
    assert!(
        run.verdicts[0]
            .detail()
            .contains("no #print axioms evidence"),
        "{:?}",
        run.verdicts[0]
    );
}

/// Evidence that is contradictory, duplicated, or not Lean's exact format must
/// fail the theorem, never grade it.
fn assert_not_graded(evidence: &str) {
    let fx = passing(evidence);
    let run = verify::check_blocking(fx.root());
    assert_eq!(
        run.verdicts[0].status(),
        Status::Failed,
        "evidence {evidence:?} gave {:?}",
        run.verdicts[0]
    );
}

#[test]
fn conflicting_evidence_fails_closed() {
    let allowed = depends(STANDARD);
    let sorry = depends("[propext, sorryAx]");
    let absent = format!("'{NAME}' does not depend on any axioms");
    assert_not_graded(&format!("{allowed}\n{sorry}"));
    assert_not_graded(&format!("{sorry}\n{allowed}"));
    assert_not_graded(&format!("{allowed}\n{allowed}"));
    assert_not_graded(&format!("{absent}\n{allowed}"));
}

#[test]
fn malformed_axiom_lists_fail_closed() {
    for list in [
        "[,]",
        "[]",
        "[propext, , Quot.sound]",
        "[propext,Classical.choice, Quot.sound]",
        "[propext, Classical.choice, Quot.sound,]",
    ] {
        assert_not_graded(&depends(list));
    }
}

#[test]
fn evidence_must_be_the_whole_line() {
    assert_not_graded(&format!("info: {}", depends(STANDARD)));
    assert_not_graded(&format!("{} (extra)", depends(STANDARD)));
}

#[test]
fn nonzero_exit_fails_every_theorem_and_keeps_stderr() {
    let fx = Fixture::with(LEAN, "echo boom >&2\nexit 1\n");
    let run = verify::check_blocking(fx.root());
    assert_eq!(run.diagnostics.exit_code, Some(1));
    assert!(
        run.diagnostics.stderr.contains("boom"),
        "{:?}",
        run.diagnostics
    );
    assert_eq!(run.verdicts[0].status(), Status::Failed);
    assert_eq!(run.verdicts[0].detail(), "check.sh exited with 1");
}

#[test]
fn killed_check_reports_the_signal_message() {
    let fx = Fixture::with(LEAN, "kill -9 $$\n");
    let run = verify::check_blocking(fx.root());
    assert_eq!(run.diagnostics.exit_code, None);
    assert_eq!(
        run.verdicts[0].detail(),
        "check.sh was terminated by a signal"
    );
}

#[test]
fn invalid_theorem_name_is_failed_and_never_appended() {
    let lean = "theorem bad:=name (x : Nat) : True := trivial\n";
    let fx = Fixture::with(
        lean,
        "set -euo pipefail\n! grep -q '^#print axioms bad' verification/GridBounds.lean\necho ok\n",
    );
    let run = verify::check_blocking(fx.root());
    assert_eq!(run.verdicts[0].theorem(), "bad:=name");
    assert_eq!(run.verdicts[0].status(), Status::Failed);
    assert!(
        run.verdicts[0].detail().contains("invalid theorem name"),
        "{:?}",
        run.verdicts[0]
    );
}

#[test]
fn stale_target_artifacts_are_not_reused() {
    let fx = passing(&depends(STANDARD));
    put(fx.root(), "target/aeneas/grid/GridIndex.olean", "old");
    let run = verify::check_blocking(fx.root());
    assert_eq!(
        run.verdicts[0].status(),
        Status::Proved,
        "{:?}",
        run.diagnostics
    );
}

#[test]
fn source_is_untouched_by_the_staged_evidence_lines() {
    let fx = passing(&depends(STANDARD));
    let run = verify::check_blocking(fx.root());
    assert_eq!(
        fs::read_to_string(fx.root().join(verify::LEAN_SPEC)).unwrap(),
        LEAN
    );
    // Cleanup removes the staging symlink, never the trusted toolchain it points to.
    assert!(fx.root().join(".aeneas").is_dir());
    assert_eq!(run.verdicts_at(fx.root())[0].status(), Status::Proved);
}

#[test]
fn verdict_turns_stale_when_an_input_changes() {
    let fx = passing(&depends(STANDARD));
    let run = verify::check_blocking(fx.root());
    assert_eq!(run.verdicts_at(fx.root())[0].status(), Status::Proved);
    put(fx.root(), verify::LEAN_SPEC, "-- edited\n");
    let now = run.verdicts_at(fx.root());
    assert_eq!(now[0].status(), Status::Stale);
    assert!(now[0].detail().contains(verify::LEAN_SPEC), "{:?}", now[0]);
    assert_eq!(
        run.verdicts[0].status(),
        Status::Proved,
        "snapshot verdict must not change"
    );
}

#[test]
fn verdict_turns_stale_when_an_input_is_removed() {
    let fx = passing(&depends(STANDARD));
    let run = verify::check_blocking(fx.root());
    fs::remove_file(fx.root().join(verify::RUST_SOURCE)).unwrap();
    assert_eq!(run.verdicts_at(fx.root())[0].status(), Status::Stale);
}

#[test]
fn missing_trusted_aeneas_fails_without_running_check() {
    let fx = passing(&depends(STANDARD));
    fs::remove_dir(fx.root().join(".aeneas")).unwrap();
    let run = verify::check_blocking(fx.root());
    assert!(run.diagnostics.error.is_some(), "{:?}", run.diagnostics);
    assert_eq!(run.diagnostics.exit_code, None);
    assert_eq!(run.verdicts[0].status(), Status::Failed);
}

#[test]
fn unreadable_input_reports_an_error_and_no_verdicts() {
    let fx = passing(&depends(STANDARD));
    fs::remove_file(fx.root().join(verify::CHECK_SCRIPT)).unwrap();
    let run = verify::check_blocking(fx.root());
    assert!(run.verdicts.is_empty(), "{:?}", run.verdicts);
    let error = run.diagnostics.error.expect("snapshot failure is reported");
    assert!(
        error.contains("cannot read verification/check.sh"),
        "{error}"
    );
    assert_eq!(run.diagnostics.exit_code, None);
}

#[test]
fn non_utf8_spec_reports_an_error_and_no_verdicts() {
    let fx = passing(&depends(STANDARD));
    fs::write(fx.root().join(verify::LEAN_SPEC), [0xff, 0xfe]).unwrap();
    let run = verify::check_blocking(fx.root());
    assert!(run.verdicts.is_empty(), "{:?}", run.verdicts);
    let error = run.diagnostics.error.expect("snapshot failure is reported");
    assert!(error.contains("is not UTF-8"), "{error}");
}

fn alive(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[test]
fn hung_check_times_out_fails_every_theorem_and_kills_its_children() {
    let pids = TempDir::new().unwrap();
    let pidfile = pids.path().join("grandchild.pid");
    let fx = Fixture::with(
        LEAN,
        &format!("sleep 60 &\necho $! > '{}'\nwait\n", pidfile.display()),
    );
    let started = Instant::now();
    let run = verify::check_blocking_with(fx.root(), Some(Duration::from_millis(500)));
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(run.verdicts[0].status(), Status::Failed);
    let error = run.diagnostics.error.expect("timeout is reported");
    assert!(error.contains("timed out after"), "{error}");
    let pid = fs::read_to_string(&pidfile).unwrap();
    let killed = Instant::now() + Duration::from_secs(5);
    while alive(pid.trim()) && Instant::now() < killed {
        std::thread::yield_now();
    }
    assert!(!alive(pid.trim()), "grandchild {pid} survived the timeout");
}

#[test]
fn a_program_left_holding_the_output_neither_hangs_the_run_nor_proves_anything() {
    let evidence = depends(STANDARD);
    for (left, limit, said) in [
        // Within the limit of the run.
        ("sleep 60 &", Some(Duration::from_millis(500)), "timed out"),
        // Without one, and also out of the reach of its group.
        ("setsid sleep 15 &", None, "holding its output"),
    ] {
        let fx = Fixture::with(LEAN, &format!("{left}\n{evidence}"));
        let started = Instant::now();
        let run = verify::check_blocking_with(fx.root(), limit);
        assert!(started.elapsed() < Duration::from_secs(20), "{left}");
        assert_eq!(run.verdicts[0].status(), Status::Failed, "{left}");
        let error = run.diagnostics.error.unwrap();
        assert!(error.contains(said), "{error}");
    }
}

#[test]
fn output_over_the_limit_is_an_error_and_never_proves_anything() {
    let limit = verify_core::supervisor::OUTPUT_LIMIT;
    let evidence = depends(STANDARD);
    for body in [
        // The evidence comes first, so a truncated output would still hold it.
        format!("echo \"{evidence}\"\nhead -c {limit} /dev/zero\n"),
        format!("echo \"{evidence}\"\nhead -c {} /dev/zero >&2\n", limit + 1),
        // Never ends, and does not die when nothing reads it.
        format!("trap '' PIPE\necho \"{evidence}\"\nwhile :; do echo more 2>/dev/null; done\n"),
    ] {
        let fx = Fixture::with(LEAN, &body);
        let started = Instant::now();
        let run = verify::check_blocking_with(fx.root(), Some(Duration::from_secs(8)));
        assert!(started.elapsed() < Duration::from_secs(6), "{body}");
        assert_eq!(run.verdicts[0].status(), Status::Failed, "{body}");
        let error = run.diagnostics.error.expect("truncation is reported");
        assert!(error.contains("more output than"), "{error}");
    }
}

#[test]
fn output_at_the_limit_is_kept_whole() {
    let limit = verify_core::supervisor::OUTPUT_LIMIT;
    let evidence = depends(STANDARD);
    let rest = limit - evidence.len() - 1;
    let fx = Fixture::with(
        LEAN,
        &format!("echo \"{evidence}\"\nhead -c {rest} /dev/zero\n"),
    );
    let run = verify::check_blocking(fx.root());
    assert_eq!(run.diagnostics.error, None);
    assert_eq!(run.diagnostics.stdout.len(), limit);
    assert_eq!(run.verdicts[0].status(), Status::Proved);
}

#[test]
fn generous_timeout_does_not_change_a_passing_run() {
    let fx = passing(&depends(STANDARD));
    let run = verify::check_blocking_with(fx.root(), Some(Duration::from_secs(60)));
    assert_eq!(run.diagnostics.error, None, "{:?}", run.diagnostics);
    assert_eq!(run.verdicts[0].status(), Status::Proved);
}

#[test]
fn concurrent_runs_do_not_fail_with_text_file_busy() {
    let fx = passing(&depends(STANDARD));
    let root = fx.root();
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..8)
            .map(|_| s.spawn(|| verify::check_blocking(root)))
            .collect();
        for handle in handles {
            let run = handle.join().unwrap();
            assert_eq!(run.diagnostics.error, None, "{:?}", run.diagnostics);
            assert_eq!(
                run.verdicts[0].status(),
                Status::Proved,
                "{:?}",
                run.diagnostics
            );
        }
    });
}

#[test]
fn async_check_matches_blocking_run() {
    let fx = passing(&depends(STANDARD));
    let from_async = smol::block_on(verify::check(fx.root().to_path_buf()));
    assert_eq!(
        from_async.verdicts,
        verify::check_blocking(fx.root()).verdicts
    );
}

/// Opt-in: runs the real liquid-sim checkout (Aeneas + Lean). Never runs by default.
/// `PR00FVIEW_FIXTURE_ROOT=../bevy cargo test -p verify-core --test verify -- --ignored`
#[test]
#[ignore = "needs PR00FVIEW_FIXTURE_ROOT pointing at the liquid-sim checkout"]
fn liquid_sim_fixture_proves_cell_index_bounds() {
    let root = std::env::var_os("PR00FVIEW_FIXTURE_ROOT")
        .expect("set PR00FVIEW_FIXTURE_ROOT to the liquid-sim checkout");
    let run = verify::check_blocking(Path::new(&root));
    assert_eq!(run.diagnostics.error, None, "{:?}", run.diagnostics);
    assert_eq!(run.diagnostics.exit_code, Some(0), "{:?}", run.diagnostics);
    let names: Vec<_> = run
        .verdicts
        .iter()
        .map(|v| (v.theorem(), v.status()))
        .collect();
    assert!(names.contains(&(NAME, Status::Proved)), "{names:?}");
}
