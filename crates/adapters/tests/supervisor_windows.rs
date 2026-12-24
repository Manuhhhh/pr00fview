#![cfg(windows)]
//! The same promises as `supervisor.rs`, with what Windows has at hand.

use std::{
    fs, io,
    os::windows::process::CommandExt,
    path::Path,
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use verify_core::supervisor::{OUTPUT_LIMIT, Termination, run};

const TEST_TIMEOUT: Duration = Duration::from_secs(20);
const CMD: &str = r"C:\Windows\System32\cmd.exe";

fn fake(dir: &Path, line: &str) -> Command {
    let mut cmd = Command::new(CMD);
    cmd.current_dir(dir).raw_arg(format!("/d /c {line}"));
    cmd
}

/// Writes `survived` two seconds later, from a program whose parent is gone.
const ORPHAN: &str =
    "start /b cmd /d /c \"echo x> ready& ping -n 3 127.0.0.1 >nul& echo x> survived\"";

#[test]
fn provides_stdin_and_cwd_and_preserves_status_and_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("fixture"), b"").unwrap();
    let cmd = fake(
        dir.path(),
        "if not exist fixture (exit 2) else findstr x& echo diagnostic>&2& exit 7",
    );
    let never = AtomicBool::new(false);
    let output = run(cmd, b"x with spaces\r\n", &never, TEST_TIMEOUT).unwrap();
    assert_eq!(output.termination, Termination::Exited);
    assert_eq!(output.status.unwrap().code(), Some(7));
    assert_eq!(output.stdout.bytes, b"x with spaces\r\n");
    assert_eq!(output.stderr.bytes, b"diagnostic\r\n");
    assert!(!output.stdout.truncated && !output.stderr.truncated);
}

#[test]
fn bounds_each_stream_and_distinguishes_exact_limit_from_truncation() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("exact"), vec![b'0'; OUTPUT_LIMIT]).unwrap();
    fs::write(dir.path().join("more"), vec![b'0'; OUTPUT_LIMIT + 5]).unwrap();
    // The one tool of the system that copies a long line to its output untouched.
    let cmd = fake(
        dir.path(),
        "curl -s file:///%CD:\\=/%/exact& curl -s file:///%CD:\\=/%/more >&2",
    );
    let output = run(cmd, b"", &AtomicBool::new(false), TEST_TIMEOUT).unwrap();
    assert_eq!(output.termination, Termination::Exited);
    assert!(output.status.unwrap().success());
    let expected = vec![b'0'; OUTPUT_LIMIT];
    assert!(output.stdout.bytes == expected && output.stderr.bytes == expected);
    assert!(!output.stdout.truncated);
    assert!(output.stderr.truncated);
}

#[test]
fn cancellation_and_deadline_before_launch_do_not_start_the_command() {
    let dir = tempfile::tempdir().unwrap();
    for (cancel, deadline, expected) in [
        (true, TEST_TIMEOUT, Termination::Cancelled),
        (false, Duration::ZERO, Termination::TimedOut),
    ] {
        let cmd = fake(dir.path(), "echo x> launched");
        let output = run(cmd, b"", &AtomicBool::new(cancel), deadline).unwrap();
        assert_eq!(output.termination, expected);
        assert!(output.status.is_none());
        assert!(output.stdout.bytes.is_empty() && output.stderr.bytes.is_empty());
        assert!(!dir.path().join("launched").exists());
    }
}

#[test]
fn deadline_preserves_diagnostics_and_handles_unread_input() {
    let dir = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let output = run(
        fake(
            dir.path(),
            "echo started& echo warning>&2& ping -n 10 127.0.0.1 >nul",
        ),
        &vec![b'x'; OUTPUT_LIMIT],
        &AtomicBool::new(false),
        Duration::from_secs(2),
    )
    .unwrap();
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(output.termination, Termination::TimedOut);
    assert!(!output.status.unwrap().success());
    assert_eq!(output.stdout.bytes, b"started\r\n");
    assert_eq!(output.stderr.bytes, b"warning\r\n");
}

#[test]
fn cancellation_kills_everything_the_tool_started() {
    let dir = tempfile::tempdir().unwrap();
    let cancelled = AtomicBool::new(false);
    let ready = dir.path().join("ready");
    let output = thread::scope(|scope| {
        scope.spawn(|| {
            let start = Instant::now();
            while !ready.exists() && start.elapsed() < TEST_TIMEOUT {
                thread::sleep(Duration::from_millis(5));
            }
            cancelled.store(true, Ordering::Release);
        });
        let line = format!("echo running& {ORPHAN}& ping -n 30 127.0.0.1 >nul");
        run(fake(dir.path(), &line), b"", &cancelled, TEST_TIMEOUT).unwrap()
    });
    assert!(ready.exists());
    assert_eq!(output.termination, Termination::Cancelled);
    assert!(!output.status.unwrap().success());
    assert_eq!(output.stdout.bytes, b"running\r\n");
    thread::sleep(Duration::from_secs(3));
    assert!(!dir.path().join("survived").exists());
}

#[test]
fn normal_exit_does_not_wait_for_descendants_and_kills_them() {
    let dir = tempfile::tempdir().unwrap();
    let start = Instant::now();
    // The orphan keeps the output open.
    let line = format!("{ORPHAN}& echo complete");
    let output = run(
        fake(dir.path(), &line),
        b"",
        &AtomicBool::new(false),
        TEST_TIMEOUT,
    )
    .unwrap();
    assert!(start.elapsed() < Duration::from_millis(1800));
    assert_eq!(output.termination, Termination::Exited);
    assert!(output.status.unwrap().success());
    assert_eq!(output.stdout.bytes, b"complete\r\n");
    thread::sleep(Duration::from_secs(3));
    assert!(!dir.path().join("survived").exists());
}

#[test]
fn rejects_implicit_or_relative_launch_paths_and_preserves_spawn_errors() {
    let dir = tempfile::tempdir().unwrap();
    let mut relative = Command::new("cmd.exe");
    relative.current_dir(dir.path());
    let mut relative_cwd = Command::new(CMD);
    relative_cwd.current_dir(".");
    let mut missing = Command::new(dir.path().join("missing.exe"));
    missing.current_dir(dir.path());
    for (cmd, kind) in [
        (relative, io::ErrorKind::InvalidInput),
        (relative_cwd, io::ErrorKind::InvalidInput),
        (Command::new(CMD), io::ErrorKind::InvalidInput),
        (missing, io::ErrorKind::NotFound),
    ] {
        let err = run(cmd, b"", &AtomicBool::new(false), TEST_TIMEOUT).unwrap_err();
        assert_eq!(err.kind(), kind);
    }
}
