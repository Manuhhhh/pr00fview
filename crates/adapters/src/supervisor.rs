//! One-shot supervision for locally trusted tools. The caller owns authorization,
//! tool selection, and interpretation of evidence. A process group is not a sandbox.

use std::{
    io::{self, PipeReader, Read, Seek, Write, pipe},
    mem::MaybeUninit,
    os::{fd::AsRawFd, unix::process::CommandExt},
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
/// waiting for EOF. Cancellation or timeout does not wait for a stalled launch;
/// after launch it waits at most 100 ms for cleanup before returning.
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

    command
        .process_group(0)
        .stdin(input)
        .stdout(out_writer)
        .stderr(err_writer);
    let (launch, launched) = mpsc::sync_channel(0);
    let (cleanup, pending) = mpsc::sync_channel(1);
    let (report, reaped) = mpsc::sync_channel(1);
    thread::Builder::new().spawn(move || {
        let result = command.spawn();
        drop(command); // Close the worker's copies of the child's stdio descriptors.
        let child = match launch.send(result) {
            // Only a rendezvous transfers ownership. Otherwise this worker
            // still owns a late child and must clean it up.
            Err(mpsc::SendError(Ok(child))) => child,
            Err(_) => return,
            Ok(()) => match pending.recv() {
                Ok(child) => child,
                Err(_) => return,
            },
        };
        let _ = report.send(kill_and_reap(child));
    })?;
    let child = loop {
        if let Some(termination) = stop() {
            return Ok(not_started(termination));
        }
        match launched.recv_timeout(POLL_INTERVAL.min(deadline.saturating_sub(start.elapsed()))) {
            Ok(result) => break result?,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(io::Error::other("process launch worker disconnected"));
            }
        }
    };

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
        Some(kill_and_reap(child)?)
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
        // PID. WNOWAIT keeps the leader waitable and reserves its PID as PGID.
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

fn kill_and_reap(mut child: Child) -> io::Result<ExitStatus> {
    // Never signal a bare PGID after reaping the leader, as its PID could be
    // reused. Also fail without signaling if the OS says it is not our child.
    leader_exited(&child)?;
    let pgid = child.id() as libc::pid_t;
    // SAFETY: the positive PID identifies the still-unreaped leader of the
    // dedicated group. Negating it targets that group rather than one process.
    if unsafe { libc::kill(-pgid, libc::SIGKILL) } == -1 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::ESRCH) {
            child.kill()?;
            child.wait()?;
            return Err(err);
        }
    }
    child.wait()
}
