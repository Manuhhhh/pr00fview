#![cfg(unix)]

use std::{
    fs,
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            net::UnixStream,
            process::{CommandExt, ExitStatusExt},
        },
    },
    path::Path,
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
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
fn cancelled_blocked_launch_never_executes() {
    isolated("cancelled_blocked_launch_never_executes", || {
        blocked_launch_never_executes(Termination::Cancelled);
    });
}

#[test]
fn timed_out_blocked_launch_never_executes() {
    isolated("timed_out_blocked_launch_never_executes", || {
        blocked_launch_never_executes(Termination::TimedOut);
    });
}

fn isolated(name: &str, test: impl FnOnce()) {
    // A deliberately stalled fork inherits other tests' close-on-exec spawn
    // descriptors. Give each fault injection its own process and FD table.
    const CASE: &str = "PR00FVIEW_SUPERVISOR_FAULT_TEST";
    if std::env::var_os(CASE).is_some_and(|value| value == name) {
        test();
    } else {
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env(CASE, name)
            .status()
            .unwrap();
        assert!(status.success(), "isolated regression failed: {name}");
    }
}

struct LaunchHook {
    socket: UnixStream,
    cleanup_gate: UnixStream,
}

impl AsRawFd for LaunchHook {
    fn as_raw_fd(&self) -> std::os::fd::RawFd {
        self.socket.as_raw_fd()
    }
}

impl Drop for LaunchHook {
    fn drop(&mut self) {
        // Delay the parent worker after spawn but before late cleanup. This
        // makes an exec-then-kill implementation observably run the fake.
        let _ = self.cleanup_gate.read(&mut [0]);
    }
}

fn blocked_launch_never_executes(expected: Termination) {
    {
        let dir = tempfile::tempdir().unwrap();
        let (gate, socket) = UnixStream::pair().unwrap();
        let (release_cleanup, cleanup_gate) = UnixStream::pair().unwrap();
        cleanup_gate.set_read_timeout(Some(TEST_TIMEOUT)).unwrap();
        let hook = LaunchHook {
            socket,
            cleanup_gate,
        };
        gate.set_read_timeout(Some(TEST_TIMEOUT)).unwrap();
        let mut cmd = fake(dir.path(), "printf executed > executed; exec /bin/sleep 10");
        // SAFETY: Between fork and exec the hook uses only async-signal-safe
        // syscalls, local bytes, and stack storage. The socket is close-on-exec.
        unsafe {
            cmd.pre_exec(move || {
                let fd = hook.as_raw_fd();
                let pid = libc::getpid().to_ne_bytes();
                let mut release = 0u8;
                if libc::write(fd, pid.as_ptr().cast(), pid.len()) != pid.len() as isize
                    || libc::read(fd, (&mut release as *mut u8).cast(), 1) != 1
                {
                    return Err(io::Error::from_raw_os_error(libc::EIO));
                }
                Ok(())
            });
        }
        let cancelled = AtomicBool::new(false);
        let (finished, result) = mpsc::channel();
        let pid = thread::scope(|scope| {
            let mut gate = gate;
            let flag = &cancelled;
            scope.spawn(move || {
                let deadline = if expected == Termination::TimedOut {
                    Duration::from_secs(1)
                } else {
                    TEST_TIMEOUT
                };
                finished.send(run(cmd, b"", flag, deadline)).unwrap();
            });
            let mut pid = [0; size_of::<libc::pid_t>()];
            gate.read_exact(&mut pid).unwrap();
            if expected == Termination::Cancelled {
                cancelled.store(true, Ordering::Release);
            }
            let output = result.recv_timeout(Duration::from_secs(3));
            // Release even on RED so the old synchronous spawn cannot hang the test.
            gate.write_all(b"!").unwrap();
            let output = output.expect("run waited for the blocked launch").unwrap();
            assert_eq!(output.termination, expected);
            assert!(output.status.is_none());
            assert!(output.stdout.bytes.is_empty() && output.stderr.bytes.is_empty());
            assert!(!output.stdout.truncated && !output.stderr.truncated);
            libc::pid_t::from_ne_bytes(pid)
        });

        let marker = dir.path().join("executed");
        let start = Instant::now();
        while !marker.exists() && !pid_gone(pid) && start.elapsed() < Duration::from_secs(3) {
            thread::sleep(Duration::from_millis(5));
        }
        drop(release_cleanup);
        let start = Instant::now();
        while !pid_gone(pid) && start.elapsed() < Duration::from_secs(3) {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(pid_gone(pid), "late child not reaped");
        assert!(
            !marker.exists(),
            "abandoned command executed after {expected:?}"
        );
    }
}

#[test]
fn cancellation_signals_the_permitted_group_before_spawn_handoff() {
    isolated(
        "cancellation_signals_the_permitted_group_before_spawn_handoff",
        signals_permitted_group,
    );
}

#[test]
#[ignore = "subprocess fixture"]
fn setpgid_fake() {
    // SAFETY: Both zero arguments designate this process and its own PID.
    assert_eq!(unsafe { libc::setpgid(0, 0) }, 0);
    fs::write("pid", std::process::id().to_string()).unwrap();
    fs::write("ready", b"").unwrap();
    while !Path::new("release").exists() {
        thread::sleep(Duration::from_millis(5));
    }
    fs::write("survived", b"").unwrap();
    thread::sleep(TEST_TIMEOUT);
}

fn signals_permitted_group() {
    let dir = tempfile::tempdir().unwrap();
    let (_gate, socket) = UnixStream::pair().unwrap();
    let (release_cleanup, cleanup_gate) = UnixStream::pair().unwrap();
    cleanup_gate.set_read_timeout(Some(TEST_TIMEOUT)).unwrap();
    let hook = LaunchHook {
        socket,
        cleanup_gate,
    };
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.current_dir(dir.path())
        .args(["--ignored", "--exact", "setpgid_fake"]);
    // SAFETY: The hook only accesses the stored file descriptor, without I/O.
    unsafe {
        cmd.pre_exec(move || {
            let _ = hook.as_raw_fd();
            Ok(())
        });
    }
    let cancelled = AtomicBool::new(false);
    let pid = thread::scope(|scope| {
        let flag = &cancelled;
        let running = scope.spawn(move || run(cmd, b"", flag, TEST_TIMEOUT));
        let start = Instant::now();
        while !dir.path().join("ready").exists() && start.elapsed() < Duration::from_secs(3) {
            thread::sleep(Duration::from_millis(5));
        }
        cancelled.store(true, Ordering::Release);
        let output = running.join().unwrap().unwrap();
        assert_eq!(output.termination, Termination::Cancelled);
        assert!(output.status.is_none());
        fs::read_to_string(dir.path().join("pid"))
            .unwrap()
            .trim()
            .parse::<libc::pid_t>()
            .unwrap()
    });

    fs::write(dir.path().join("release"), b"").unwrap();
    let start = Instant::now();
    loop {
        let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
        // SAFETY: Observe the fake without reaping it or releasing the worker.
        assert_eq!(
            unsafe {
                libc::waitid(
                    libc::P_PID,
                    pid as libc::id_t,
                    info.as_mut_ptr(),
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                )
            },
            0
        );
        // SAFETY: waitid succeeded on the initialized siginfo storage.
        if unsafe { info.assume_init().si_pid() } == pid {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "caller did not signal the permitted group"
        );
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!dir.path().join("survived").exists());
    drop(release_cleanup);
    let start = Instant::now();
    while !pid_gone(pid) && start.elapsed() < Duration::from_secs(3) {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(pid_gone(pid), "signalled child not reaped");
}

#[cfg(target_os = "linux")]
#[test]
fn unreaped_zombie_pins_group_after_leader_is_reaped() {
    isolated("unreaped_zombie_pins_group_after_leader_is_reaped", || {
        let mut leader = Command::new("/bin/sleep")
            .arg("5")
            .process_group(0)
            .spawn()
            .unwrap();
        let pgid = leader.id() as libc::pid_t;
        // SAFETY: the new child executes no Rust or user-space cleanup after fork.
        let anchor = unsafe {
            let pid = libc::fork();
            if pid == 0 {
                libc::_exit(0);
            }
            assert!(pid > 0);
            pid
        };
        let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
        // SAFETY: both child PIDs are ours; keep the anchor waitable throughout.
        let (observed, joined) = unsafe {
            let observed = libc::waitid(
                libc::P_PID,
                anchor as libc::id_t,
                info.as_mut_ptr(),
                libc::WEXITED | libc::WNOWAIT,
            );
            (observed, libc::setpgid(anchor, pgid))
        };
        leader.kill().unwrap();
        leader.wait().unwrap();
        // SAFETY: read the group without sending a signal, then reap the anchor.
        let (retained, exists, reaped) = unsafe {
            (
                libc::getpgid(anchor),
                libc::kill(-pgid, 0),
                libc::waitpid(anchor, std::ptr::null_mut(), 0),
            )
        };
        assert_eq!(observed, 0);
        assert_eq!(joined, 0);
        assert_eq!(retained, pgid);
        assert_eq!(exists, 0);
        assert_eq!(reaped, anchor);
    });
}

#[cfg(target_os = "linux")]
fn deny_syscall(number: libc::c_long) {
    let instruction = |code, k, jt, jf| libc::sock_filter {
        code: code as u16,
        jt,
        jf,
        k,
    };
    let mut filter = [
        instruction(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, 0),
        instruction(
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
            number as u32,
            0,
            1,
        ),
        instruction(
            libc::BPF_RET | libc::BPF_K,
            libc::SECCOMP_RET_ERRNO | libc::EPERM as u32,
            0,
            0,
        ),
        instruction(libc::BPF_RET | libc::BPF_K, libc::SECCOMP_RET_ALLOW, 0, 0),
    ];
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr(),
    };
    // SAFETY: Apply an additional syscall restriction in the isolated fixture.
    // The kernel copies the filter before prctl returns.
    unsafe {
        assert_eq!(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0), 0);
        assert_eq!(
            libc::prctl(
                libc::PR_SET_SECCOMP,
                libc::SECCOMP_MODE_FILTER,
                &raw const program
            ),
            0
        );
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn wait_for_fake(dir: &Path) {
    let start = Instant::now();
    while !dir.join("ready").exists() {
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "fake did not start"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn exit_probe_error_still_kills_and_reaps() {
    isolated("exit_probe_error_still_kills_and_reaps", || {
        let dir = tempfile::tempdir().unwrap();
        let (_peer, socket) = UnixStream::pair().unwrap();
        let (release_cleanup, cleanup_gate) = UnixStream::pair().unwrap();
        cleanup_gate.set_read_timeout(Some(TEST_TIMEOUT)).unwrap();
        let hook = LaunchHook {
            socket,
            cleanup_gate,
        };
        let mut cmd = fake(
            dir.path(),
            "( /bin/sleep 1; printf escaped > escaped ) & \
             printf '%s\\n' \"$$\" > pid; : > ready; exec /bin/sleep 2",
        );
        // SAFETY: The hook only reads its descriptor. The parent-only Drop
        // holds spawn handoff until the fake has executed.
        unsafe {
            cmd.pre_exec(move || {
                let _ = hook.as_raw_fd();
                Ok(())
            });
        }
        let (pid, result) = thread::scope(|scope| {
            let worker = scope.spawn(move || {
                deny_syscall(libc::SYS_waitid);
                run(cmd, b"", &AtomicBool::new(false), TEST_TIMEOUT)
            });
            wait_for_fake(dir.path());
            let pid = fs::read_to_string(dir.path().join("pid"))
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            drop(release_cleanup);
            (pid, worker.join().unwrap())
        });
        assert_eq!(result.unwrap_err().raw_os_error(), Some(libc::EPERM));
        let start = Instant::now();
        while !pid_gone(pid) && start.elapsed() < Duration::from_millis(500) {
            thread::sleep(Duration::from_millis(5));
        }
        let reaped = pid_gone(pid);
        if !reaped {
            // SAFETY: Reap our bounded fixture on RED, when the supervisor
            // has already returned but left the child waitable.
            unsafe {
                libc::waitpid(pid, std::ptr::null_mut(), 0);
            }
        }
        assert!(reaped, "waitid failure left the leader unreaped");
        thread::sleep(Duration::from_millis(1200));
        assert!(
            !dir.path().join("escaped").exists(),
            "waitid failure left a descendant running"
        );
    });
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn anchor_does_not_hold_cloexec_fd_above_lowered_limit() {
    isolated(
        "anchor_does_not_hold_cloexec_fd_above_lowered_limit",
        || {
            use std::os::fd::{FromRawFd, OwnedFd};

            let dir = tempfile::tempdir().unwrap();
            let (mut reader, writer) = UnixStream::pair().unwrap();
            reader
                .set_read_timeout(Some(Duration::from_millis(300)))
                .unwrap();
            // Keep more descriptors than Darwin's batch capacity, all above
            // the lowered limit so low slots remain available for the launch.
            #[cfg(target_os = "macos")]
            let copies = unsafe {
                // SAFETY: This isolated fixture owns each new descriptor and
                // changes only its own soft limit.
                let mut limits = std::mem::MaybeUninit::<libc::rlimit>::uninit();
                assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, limits.as_mut_ptr()), 0);
                let mut limits = limits.assume_init();
                limits.rlim_cur = limits.rlim_max.min(8192);
                assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limits), 0);
                (0..4096)
                    .map(|_| {
                        let fd = libc::fcntl(writer.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 128);
                        assert!(fd >= 128, "could not prepare a full Darwin FD batch");
                        OwnedFd::from_raw_fd(fd)
                    })
                    .collect::<Vec<_>>()
            };
            // SAFETY: Duplicate a live descriptor above the new soft limit and
            // uniquely own the result. Limit changes apply only to this fixture.
            let high = unsafe {
                let high = libc::fcntl(writer.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 128);
                assert!(high >= 128);
                let mut limits = std::mem::MaybeUninit::<libc::rlimit>::uninit();
                assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, limits.as_mut_ptr()), 0);
                let mut limits = limits.assume_init();
                limits.rlim_cur = 64;
                assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limits), 0);
                OwnedFd::from_raw_fd(high)
            };
            drop(writer);
            let cancelled = AtomicBool::new(false);
            let cmd = fake(dir.path(), ": > ready; exec /bin/sleep 10");
            let (read, output) = thread::scope(|scope| {
                let flag = &cancelled;
                let worker = scope.spawn(move || {
                    #[cfg(target_os = "linux")]
                    deny_syscall(libc::SYS_close_range);
                    run(cmd, b"", flag, TEST_TIMEOUT)
                });
                wait_for_fake(dir.path());
                drop(high);
                #[cfg(target_os = "macos")]
                drop(copies);
                let read = reader.read(&mut [0]);
                cancelled.store(true, Ordering::Release);
                (read, worker.join().unwrap().unwrap())
            });
            assert_eq!(output.termination, Termination::Cancelled);
            assert_eq!(
                read.expect("anchor retained the high CLOEXEC descriptor"),
                0
            );
        },
    );
}

fn pid_gone(pid: libc::pid_t) -> bool {
    // SAFETY: signal 0 is a non-mutating existence check on the reported PID.
    (unsafe { libc::kill(pid, 0) }) == -1
        && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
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
