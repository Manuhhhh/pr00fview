//! The Lean check through WSL. Never by default: it needs a distribution, and starts programs
//! in it. `PR00FVIEW_WSL=<distribution> cargo test -p verify-core --test verify_windows -- --ignored`
#![cfg(windows)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use tempfile::TempDir;
use verify_core::verify::{self, CacheOutcome, Run, Status};

const NAME: &str = "grid_index.cell_index_bounds";

/// A stand-in for the checkout, whose check is `body`.
fn project(at: &Path, body: &str) {
    for (path, text) in [
        (verify::RUST_SOURCE, "pub fn cell_index() {}\n".to_owned()),
        (
            verify::LEAN_SPEC,
            format!("theorem {NAME} : True := by\n  trivial"),
        ),
        (verify::EXTRACT_SCRIPT, "#!/bin/sh\n".to_owned()),
        (verify::CHECK_SCRIPT, format!("#!/bin/sh\n{body}\n")),
    ] {
        let path = at.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

/// One at a time: each looks at what is left in the distribution.
fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn distribution() -> String {
    std::env::var("PR00FVIEW_WSL").expect("set PR00FVIEW_WSL to the name of a distribution")
}

fn linux(script: &str) -> String {
    let out = Command::new("wsl.exe")
        .args(["--distribution", &distribution(), "--cd", "/", "--exec"])
        .args(["/bin/sh", "-c", script])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn failed(run: &Run) -> String {
    assert!(run.verdicts.iter().all(|v| v.status() == Status::Failed));
    run.diagnostics.error.clone().unwrap()
}

const PROVES: &str = "set -eu\n\
    test -x verification/extract.sh\n\
    tail -n 1 verification/GridBounds.lean | grep -qx '#print axioms grid_index.cell_index_bounds'\n\
    cat .aeneas/lean\n\
    echo note >&2";

#[test]
#[ignore = "needs PR00FVIEW_WSL with the name of a WSL distribution"]
fn a_project_in_a_drive_or_inside_linux_is_checked() {
    let _alone = alone();
    let evidence = format!("'{NAME}' depends on axioms: [propext, Quot.sound]\n");
    let drive = TempDir::with_prefix("a project ñ ").unwrap();
    let folder = linux("mktemp -d '/tmp/a project ñ XXXXXX'");
    let inside = |server: &str| {
        let path = folder.replace('/', "\\");
        PathBuf::from(format!(r"\\{server}\{}{path}", distribution()))
    };
    for root in [
        drive.path().to_owned(),
        inside("wsl.localhost"),
        inside("wsl$"),
    ] {
        project(&root, PROVES);
        fs::create_dir_all(root.join(".aeneas")).unwrap();
        fs::write(root.join(".aeneas/lean"), &evidence).unwrap();
        let run = verify::check_blocking_cached(&root, Some(Duration::from_secs(60)));
        assert_eq!(run.diagnostics.error, None, "{}", root.display());
        assert_eq!(
            run.verdicts[0].status(),
            Status::Proved,
            "{:?}",
            run.diagnostics
        );
        assert_eq!(run.diagnostics.stdout, evidence);
        assert_eq!(run.diagnostics.stderr, "note\n");
        assert!(matches!(run.cache_outcome(), CacheOutcome::Disabled(_)));
        assert_eq!(run.verdicts_at(&root)[0].status(), Status::Proved);
        assert!(verify::missing(&root).is_none());
    }
    // The toolchain may be a link of Linux, which Windows cannot follow.
    linux(&format!(
        "cd '{folder}' && mv .aeneas shared && ln -s '{folder}/shared' .aeneas"
    ));
    let root = inside("wsl.localhost");
    assert_eq!(verify::missing(&root), None);
    let run = verify::check_blocking_with(&root, Some(Duration::from_secs(60)));
    assert_eq!(
        run.verdicts[0].status(),
        Status::Proved,
        "{:?}",
        run.diagnostics
    );
    linux(&format!("rm -r '{folder}'"));
    assert_eq!(linux("ls -d /tmp/pr00fview-verify-* 2>/dev/null"), "");
}

#[test]
#[ignore = "needs PR00FVIEW_WSL with the name of a WSL distribution"]
fn the_limit_kills_the_check_inside_linux() {
    let _alone = alone();
    // Alone, and with a program out of its reach that holds the output.
    for also in ["", "setsid sleep 12 &\n"] {
        let dir = TempDir::new().unwrap();
        project(dir.path(), &format!("{also}sleep 98765 &\nwait"));
        fs::create_dir(dir.path().join(".aeneas")).unwrap();
        let started = Instant::now();
        let run = verify::check_blocking_with(dir.path(), Some(Duration::from_secs(4)));
        let error = failed(&run);
        assert!(error.contains("timed out after 4s"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(15));
        // Written so that it does not find itself.
        let left = "grep -l '9876[5]' /proc/[0-9]*/cmdline 2>/dev/null | wc -l";
        assert_eq!(linux(left), "0", "the check goes on");
        assert_eq!(linux("ls -d /tmp/pr00fview-verify-* 2>/dev/null"), "");
    }
}

#[test]
#[ignore = "needs PR00FVIEW_WSL with the name of a WSL distribution"]
fn a_program_left_writing_is_told_as_such() {
    let _alone = alone();
    let dir = TempDir::new().unwrap();
    let writes = "setsid timeout 12 sh -c 'while :; do echo more; done' &";
    project(dir.path(), writes);
    fs::create_dir(dir.path().join(".aeneas")).unwrap();
    let error = failed(&verify::check_blocking(dir.path()));
    assert!(error.contains("holding its output"), "{error:.200}");
    assert_eq!(linux("ls -d /tmp/pr00fview-verify-* 2>/dev/null"), "");
}

#[test]
#[ignore = "needs PR00FVIEW_WSL with the name of a WSL distribution"]
fn what_wsl_cannot_check_says_why() {
    let dir = TempDir::new().unwrap();
    project(dir.path(), PROVES);
    let error = failed(&verify::check_blocking(dir.path()));
    assert!(error.contains("trusted .aeneas unavailable"), "{error}");
    assert_eq!(verify::missing(dir.path()).as_deref(), Some(".aeneas"));
    // The same folder, as one of another computer.
    let path = dir.path().canonicalize().unwrap();
    let path = path.to_str().unwrap().trim_start_matches(r"\\?\");
    let shared = format!(r"\\localhost\{}", path.replacen(':', "$", 1));
    let error = failed(&verify::check_blocking(Path::new(&shared)));
    assert!(error.contains(r"\\wsl$"), "{error}");
}
