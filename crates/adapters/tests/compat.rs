//! Ownership compatibility for `verify::Run`. Its public fields stay owned and movable,
//! as they were before the core split. A failure here is a breaking API change.
use std::fs;

use tempfile::TempDir;
use verify_core::verify::{self, Diagnostics, Run, Status, Verdict};

/// A checkout with every input but no `.aeneas` toolchain. The run fails before the
/// check starts, so no process is spawned.
fn checkout_without_toolchain() -> TempDir {
    let dir = TempDir::new().unwrap();
    let inputs = [
        (verify::RUST_SOURCE, "pub fn f() {}\n"),
        (
            verify::LEAN_SPEC,
            "theorem grid_index.f_bounds : True := trivial\n",
        ),
        (verify::CHECK_SCRIPT, "#!/usr/bin/env bash\nexit 0\n"),
        (verify::EXTRACT_SCRIPT, "#!/usr/bin/env bash\nexit 0\n"),
    ];
    for (rel, text) in inputs {
        let path = dir.path().join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    dir
}

#[test]
fn run_fields_can_be_destructured_by_move() {
    let dir = checkout_without_toolchain();
    let run = verify::check_blocking(dir.path());
    let Run {
        verdicts,
        diagnostics,
        ..
    } = run;
    assert_eq!(verdicts.len(), 1);
    assert_eq!(verdicts[0].theorem(), "grid_index.f_bounds");
    assert_eq!(verdicts[0].status(), Status::Failed);
    assert!(diagnostics.error.is_some(), "{diagnostics:?}");
}

#[test]
fn run_fields_can_be_moved_out_one_at_a_time() {
    let dir = checkout_without_toolchain();
    let run = verify::check_blocking(dir.path());
    let verdicts: Vec<Verdict> = run.verdicts;
    let diagnostics: Diagnostics = run.diagnostics;
    assert_eq!(verdicts[0].status(), Status::Failed);
    assert_eq!(diagnostics.exit_code, None);
}

#[test]
fn verdicts_at_reads_the_snapshot_the_run_holds() {
    let dir = checkout_without_toolchain();
    let run = verify::check_blocking(dir.path());
    assert_eq!(run.verdicts_at(dir.path()), run.verdicts);
    fs::remove_file(dir.path().join(verify::RUST_SOURCE)).unwrap();
    let now = run.verdicts_at(dir.path());
    assert_eq!(now[0].status(), Status::Stale);
    assert_eq!(
        run.verdicts[0].status(),
        Status::Failed,
        "snapshot verdict must not change"
    );
}

#[test]
fn run_stays_debuggable_and_sendable() {
    fn assert_send<T: Send>() {}
    assert_send::<Run>();
    let dir = checkout_without_toolchain();
    let run = verify::check_blocking(dir.path());
    assert!(format!("{run:?}").contains("grid_index.f_bounds"));
}
