use std::{
    fs, io,
    os::unix::process::ExitStatusExt,
    path::Path,
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use verify_core::supervisor::{OUTPUT_LIMIT, Termination, run};

const TEST_TIMEOUT: Duration = Duration::from_secs(10);

fn fake(dir: &Path, script: &str) -> Command {
    let mut cmd = Command::new("/bin/sh");
    cmd.current_dir(dir).args(["-c", script]);
    cmd
}

#[test]
fn provides_stdin_and_cwd_and_preserves_nonzero_status_and_raw_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("fixture"), b"").unwrap();
    let cmd = fake(
        dir.path(),
        "test -f fixture && IFS= read -r line || exit 2; \
         if IFS= read -r extra; then exit 3; fi; \
         printf '%s\\000' \"$line\"; printf '\\377diagnostic' >&2; exit 7",
    );
    let output = run(
        cmd,
        b"hello with spaces\n",
        &AtomicBool::new(false),
        TEST_TIMEOUT,
    )
    .unwrap();

    assert_eq!(output.termination, Termination::Exited);
    assert_eq!(output.status.unwrap().code(), Some(7));
    assert_eq!(output.stdout.bytes, b"hello with spaces\0");
    assert_eq!(output.stderr.bytes, b"\xffdiagnostic");
    assert!(!output.stdout.truncated && !output.stderr.truncated);
}

#[test]
fn bounds_each_stream_and_distinguishes_exact_limit_from_truncation() {
    let dir = tempfile::tempdir().unwrap();
    let cmd = fake(
        dir.path(),
        &format!("printf '%0{OUTPUT_LIMIT}d' 0; printf '%0{OUTPUT_LIMIT}dextra' 0 >&2"),
    );
    let output = run(cmd, b"", &AtomicBool::new(false), TEST_TIMEOUT).unwrap();

    assert_eq!(output.termination, Termination::Exited);
    assert!(output.status.unwrap().success());
    let expected = vec![b'0'; OUTPUT_LIMIT];
    assert_eq!(output.stdout.bytes, expected);
    assert_eq!(output.stderr.bytes, expected);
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
        let output = run(
            fake(dir.path(), "printf launched > launched"),
            b"",
            &AtomicBool::new(cancel),
            deadline,
        )
        .unwrap();
        assert_eq!(output.termination, expected);
        assert!(output.status.is_none());
        assert!(output.stdout.bytes.is_empty() && output.stderr.bytes.is_empty());
        assert!(!output.stdout.truncated && !output.stderr.truncated);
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
            "printf started; printf warning >&2; /bin/sleep 10",
        ),
        &vec![b'x'; OUTPUT_LIMIT],
        &AtomicBool::new(false),
        Duration::from_secs(1),
    )
    .unwrap();

    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(output.termination, Termination::TimedOut);
    assert_eq!(output.status.unwrap().signal(), Some(libc::SIGKILL));
    assert_eq!(output.stdout.bytes, b"started");
    assert_eq!(output.stderr.bytes, b"warning");
    assert!(!output.stdout.truncated && !output.stderr.truncated);
}

#[test]
fn in_flight_cancellation_preserves_diagnostics_and_kills_the_group() {
    let dir = tempfile::tempdir().unwrap();
    let cancelled = AtomicBool::new(false);
    let ready = dir.path().join("ready");
    let output = thread::scope(|scope| {
        let release = scope.spawn(|| {
            let start = Instant::now();
            while !ready.exists() && start.elapsed() < Duration::from_secs(4) {
                thread::sleep(Duration::from_millis(5));
            }
            assert!(ready.exists(), "fake did not start");
            cancelled.store(true, Ordering::Release);
        });
        let output = run(
            fake(
                dir.path(),
                "( /bin/sleep 1; printf survived > survived ) & \
                 printf running; printf notice >&2; : > ready; wait",
            ),
            b"",
            &cancelled,
            TEST_TIMEOUT,
        )
        .unwrap();
        release.join().unwrap();
        output
    });

    assert_eq!(output.termination, Termination::Cancelled);
    assert_eq!(output.status.unwrap().signal(), Some(libc::SIGKILL));
    assert_eq!(output.stdout.bytes, b"running");
    assert_eq!(output.stderr.bytes, b"notice");
    assert!(!output.stdout.truncated && !output.stderr.truncated);
    thread::sleep(Duration::from_millis(1200));
    assert!(!dir.path().join("survived").exists());
}

#[test]
fn normal_exit_does_not_wait_for_descendant_pipes_and_cleans_up_group() {
    let dir = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let output = run(
        fake(
            dir.path(),
            "( : > ready; /bin/sleep 2; printf survived > survived ) & \
             while test ! -f ready; do :; done; printf complete; exit 0",
        ),
        b"",
        &AtomicBool::new(false),
        TEST_TIMEOUT,
    )
    .unwrap();

    assert!(start.elapsed() < Duration::from_secs(1));
    assert_eq!(output.termination, Termination::Exited);
    assert!(output.status.unwrap().success());
    assert_eq!(output.stdout.bytes, b"complete");
    assert!(output.stderr.bytes.is_empty());
    assert!(!output.stdout.truncated && !output.stderr.truncated);
    thread::sleep(Duration::from_millis(2200));
    assert!(!dir.path().join("survived").exists());
}

#[test]
fn rejects_implicit_or_relative_launch_paths() {
    let dir = tempfile::tempdir().unwrap();
    let mut relative = Command::new("sh");
    relative.current_dir(dir.path());
    let mut relative_cwd = Command::new("/bin/sh");
    relative_cwd.current_dir(".");
    for cmd in [relative, relative_cwd, Command::new("/bin/sh")] {
        let err = run(cmd, b"", &AtomicBool::new(false), TEST_TIMEOUT).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }
}

#[test]
fn preserves_spawn_errors() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = Command::new(dir.path().join("missing"));
    cmd.current_dir(dir.path());
    let err = run(cmd, b"", &AtomicBool::new(false), TEST_TIMEOUT).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
}
