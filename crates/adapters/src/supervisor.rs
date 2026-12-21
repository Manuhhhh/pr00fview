//! One-shot supervision for locally trusted tools. The caller owns authorization,
//! tool selection, and interpretation of evidence. A process group is not a sandbox.

use std::{
    io::{self, PipeReader, Read, Seek, Write, pipe},
    mem::MaybeUninit,
    net::Shutdown,
    os::{
        fd::AsRawFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

/// Maximum number of bytes retained independently for each output stream.
pub const OUTPUT_LIMIT: usize = 1024 * 1024;
const POLL_INTERVAL: Duration = Duration::from_millis(5);
const REAP_GRACE: Duration = Duration::from_millis(100);
const IO_BATCH: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Termination {
    /// The leader's exit was observed before the supervisor acted on a stop request.
    Exited,
    TimedOut,
    Cancelled,
}

#[derive(Debug, Default)]
pub struct CapturedOutput {
    pub bytes: Vec<u8>,
    /// Bytes beyond the retained prefix were observed and discarded.
    pub truncated: bool,
}

#[derive(Debug)]
pub struct ProcessOutput {
    pub termination: Termination,
    /// The actual wait status, if observed before returning. A cancelled or
    /// timed-out run may still be awaiting launch or reaping in the background.
    pub status: Option<ExitStatus>,
    pub stdout: CapturedOutput,
    pub stderr: CapturedOutput,
}

/// Runs a command with an explicit absolute executable and working directory,
/// replacing its standard I/O and assigning a new Unix process group. The time
/// budget starts at entry; zero budget or pre-existing cancellation skips launch.
/// An observed exit wins over concurrent stop requests.
///
/// The group is killed even on normal exit so descendants cannot hold the run
/// open. This function owns reaping of the leader; descendants that leave the
/// group are not contained. Final capture reads only available bytes, without
/// waiting for EOF. Cancellation or timeout revokes a pending exec permit or
/// signals the permitted group before returning from a stalled launch; after
/// launch it waits at most 100 ms for cleanup.
pub fn run(
    mut command: Command,
    stdin: &[u8],
    cancelled: &AtomicBool,
    deadline: Duration,
) -> io::Result<ProcessOutput> {
    let start = Instant::now();
    if !Path::new(command.get_program()).is_absolute()
        || !command.get_current_dir().is_some_and(Path::is_absolute)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "process supervisor requires an absolute executable and working directory",
        ));
    }
    let stop = || {
        if cancelled.load(Ordering::Acquire) {
            Some(Termination::Cancelled)
        } else if start.elapsed() >= deadline {
            Some(Termination::TimedOut)
        } else {
            None
        }
    };
    if let Some(termination) = stop() {
        return Ok(not_started(termination));
    }

    // An anonymous, private input file avoids a producer thread or a blocked
    // write if the tool never reads its stdin. Nonblocking output pipes avoid
    // both unbounded temporary file growth and waits for descendants' EOF.
    let input = if stdin.is_empty() {
        Stdio::null()
    } else {
        let mut input = tempfile::tempfile()?;
        for chunk in stdin.chunks(IO_BATCH) {
            if let Some(termination) = stop() {
                return Ok(not_started(termination));
            }
            input.write_all(chunk)?;
        }
        input.rewind()?;
        Stdio::from(input)
    };
    let (stdout, out_writer) = pipe()?;
    let (stderr, err_writer) = pipe()?;
    let mut stdout = Capture::new(stdout)?;
    let mut stderr = Capture::new(stderr)?;
    if let Some(termination) = stop() {
        return Ok(not_started(termination));
    }

    command.stdin(input).stdout(out_writer).stderr(err_writer);
    let (gate, mut hook) = LaunchGate::new()?;
    let (reserve, reserved) = mpsc::sync_channel(0);
    let (launch, launched) = mpsc::sync_channel(0);
    let (cleanup, pending) = mpsc::sync_channel(1);
    let (report, reaped) = mpsc::sync_channel(1);
    thread::Builder::new().spawn(move || {
        let anchor = match reserve_group() {
            Ok(anchor) => anchor,
            Err(err) => {
                let _ = reserve.send(Err(err));
                return;
            }
        };
        let pgid = anchor.id() as libc::pid_t;
        if reserve.send(Ok(pgid)).is_ok() {
            command.process_group(pgid);
            // SAFETY: The last hook uses only async-signal-safe socket and
            // process-group syscalls. It runs after cwd and group setup.
            unsafe {
                command.pre_exec(move || hook.await_permit(pgid));
            }
            let result = command.spawn();
            drop(command); // Close the worker's copies of the child's stdio descriptors.
            let child = match launch.send(result) {
                // Only a rendezvous transfers ownership. Otherwise this worker
                // still owns a late child and must clean it up.
                Err(mpsc::SendError(Ok(child))) => Some(child),
                Err(_) => None,
                Ok(()) => pending.recv().ok(),
            };
            if let Some(child) = child {
                let _ = report.send(kill_and_reap(child, pgid));
            }
            // Keep the anchor unreaped until the caller releases its ability
            // to signal the group, even if Command::spawn reaped the tool.
            let _ = pending.recv();
        }
        let _ = kill_and_reap(anchor, pgid);
    })?;
    let remaining = || POLL_INTERVAL.min(deadline.saturating_sub(start.elapsed()));
    let pgid = loop {
        if let Some(termination) = stop() {
            return Ok(not_started(termination));
        }
        match reserved.recv_timeout(remaining()) {
            Ok(result) => break result?,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(io::Error::other(
                    "process group reservation worker disconnected",
                ));
            }
        }
    };
    let mut permitted = false;
    let child = loop {
        if let Some(termination) = stop() {
            if permitted {
                // The tool reached the final hook in this group. Even if its
                // exec call is now stalled, queue SIGKILL while the PGID is reserved.
                signal_group(pgid)?;
            }
            return Ok(not_started(termination));
        }
        if !permitted && gate.ready()? {
            if stop().is_some() {
                continue;
            }
            gate.permit()?;
            permitted = true;
        }
        match launched.recv_timeout(remaining()) {
            Ok(result) => break result?,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(io::Error::other("process launch worker disconnected"));
            }
        }
    };

    drop(gate);
    let outcome: io::Result<_> = (|| loop {
        if leader_exited(&child)? {
            return Ok(Termination::Exited);
        }
        if let Some(termination) = stop() {
            return Ok(termination);
        }
        let busy_stdout = stdout.pump(IO_BATCH)?;
        let busy_stderr = stderr.pump(IO_BATCH)?;
        if !busy_stdout && !busy_stderr {
            thread::sleep(POLL_INTERVAL.min(deadline.saturating_sub(start.elapsed())));
        }
    })();
    // Always clean up after a successful spawn, including on a capture error.
    let status = if matches!(outcome, Ok(Termination::Exited)) {
        // The leader is already waitable (observed with WNOWAIT), so reaping
        // here cannot wait for a live or I/O-stalled process.
        Some(kill_and_reap(child, pgid)?)
    } else {
        cleanup
            .send(child)
            .map_err(|_| io::Error::other("process cleanup worker disconnected"))?;
        match reaped.recv_timeout(REAP_GRACE) {
            Ok(result) => Some(result?),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(io::Error::other("process cleanup worker disconnected"));
            }
        }
    };
    let termination = outcome?;
    Ok(ProcessOutput {
        termination,
        status,
        stdout: stdout.finish()?,
        stderr: stderr.finish()?,
    })
}

// An independently waitable group leader pins the PGID during Command::spawn,
// which can reap the tool itself on exec failure. Use only a fixed system shell
// builtin, with no caller arguments, environment, or workspace access.
fn reserve_group() -> io::Result<Child> {
    Command::new("/bin/sh")
        .args(["-c", "IFS= read -r hold"])
        .env_clear()
        .current_dir("/")
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

struct LaunchGate(UnixStream);
struct LaunchHook(UnixStream);

impl LaunchGate {
    fn new() -> io::Result<(Self, LaunchHook)> {
        let (parent, child) = UnixStream::pair()?;
        parent.set_nonblocking(true)?;
        Ok((Self(parent), LaunchHook(child)))
    }

    fn ready(&self) -> io::Result<bool> {
        let mut ready = [0];
        match (&self.0).read(&mut ready) {
            Ok(0) => Ok(false),
            Ok(_) if ready == [b'?'] => Ok(true),
            Ok(_) => Err(io::Error::other("invalid process launch handshake")),
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(false)
            }
            Err(err) => Err(err),
        }
    }

    fn permit(&self) -> io::Result<()> {
        (&self.0).write_all(b"!")
    }
}

impl Drop for LaunchGate {
    fn drop(&mut self) {
        // Unlike close, shutdown revokes the permit even if the parent end
        // is still inherited by a child that stalled before its exec hook.
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

impl LaunchHook {
    fn await_permit(&mut self, pgid: libc::pid_t) -> io::Result<()> {
        let fd = self.0.as_raw_fd();
        let mut permit = 0u8;
        // SAFETY: The socket and single-byte buffers are valid. These syscalls
        // do not acquire Rust locks. Anything other than an explicit permit
        // fails closed (including interrupted or closed sockets).
        unsafe {
            if libc::getpgrp() == pgid
                && libc::send(fd, b"?".as_ptr().cast(), 1, libc::MSG_NOSIGNAL) == 1
                && libc::read(fd, (&raw mut permit).cast(), 1) == 1
                && permit == b'!'
            {
                return Ok(());
            }
        }
        Err(io::Error::from_raw_os_error(libc::ECANCELED))
    }
}

fn not_started(termination: Termination) -> ProcessOutput {
    ProcessOutput {
        termination,
        status: None,
        stdout: CapturedOutput::default(),
        stderr: CapturedOutput::default(),
    }
}

struct Capture {
    pipe: PipeReader,
    output: CapturedOutput,
}

impl Capture {
    fn new(pipe: PipeReader) -> io::Result<Self> {
        let fd = pipe.as_raw_fd();
        // SAFETY: `pipe` owns this open descriptor for both calls. Set flags
        // only on the read end; the tool still sees a blocking write end.
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if flags == -1 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) == -1 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(Self {
            pipe,
            output: CapturedOutput::default(),
        })
    }

    /// Consume at most `budget` bytes, returning whether more might be ready.
    fn pump(&mut self, mut budget: usize) -> io::Result<bool> {
        let mut buffer = [0; 8192];
        while budget != 0 {
            let amount = budget.min(buffer.len());
            match self.pipe.read(&mut buffer[..amount]) {
                Ok(0) => return Ok(false),
                Ok(read) => {
                    let retain = read.min(OUTPUT_LIMIT - self.output.bytes.len());
                    self.output.bytes.extend_from_slice(&buffer[..retain]);
                    self.output.truncated |= retain != read;
                    budget -= read;
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => return Ok(false),
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            }
        }
        Ok(true)
    }

    fn finish(mut self) -> io::Result<CapturedOutput> {
        if !self.output.truncated {
            // Read only enough to fill the prefix and detect any extra byte.
            self.pump(OUTPUT_LIMIT - self.output.bytes.len() + 1)?;
        }
        Ok(self.output)
    }
}

fn leader_exited(child: &Child) -> io::Result<bool> {
    loop {
        // Zero for platforms that leave siginfo untouched when no child is ready.
        let mut info = MaybeUninit::<libc::siginfo_t>::zeroed();
        // SAFETY: waitid receives valid writable siginfo storage and a child
        // PID. WNOWAIT observes exit without consuming the actual wait status.
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                child.id() as libc::id_t,
                info.as_mut_ptr(),
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if result == 0 {
            // SAFETY: siginfo was zeroed and waitid succeeded. A nonzero PID
            // indicates a child exit; otherwise the status was not available.
            return Ok(unsafe { info.assume_init().si_pid() != 0 });
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
}

fn signal_group(pgid: libc::pid_t) -> io::Result<()> {
    // SAFETY: The worker retains the unreaped anchor for this positive PGID
    // until the caller has returned its lease and stopped signaling it.
    if unsafe { libc::kill(-pgid, libc::SIGKILL) } == -1 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::ESRCH) {
            return Err(err);
        }
    }
    Ok(())
}

fn kill_and_reap(mut child: Child, pgid: libc::pid_t) -> io::Result<ExitStatus> {
    if let Err(err) = signal_group(pgid) {
        child.kill()?;
        child.wait()?;
        return Err(err);
    }
    child.wait()
}
