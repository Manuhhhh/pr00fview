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

    command
        .process_group(0)
        .stdin(input)
        .stdout(out_writer)
        .stderr(err_writer);
    let (gate, mut hook) = LaunchGate::new()?;
    let (reserve, reserved) = mpsc::sync_channel(0);
    let (launch, launched) = mpsc::sync_channel(0);
    let (pin, pinned) = mpsc::sync_channel(1);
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
        if reserve.send(Ok(anchor)).is_ok() {
            // SAFETY: The last hook uses only async-signal-safe socket and
            // process-group syscalls. It runs after cwd and group setup.
            unsafe {
                command.pre_exec(move || hook.await_permit());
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
                let _ = report.send(kill_and_reap(child, pinned.try_recv().ok()));
            }
            // Keep the anchor unreaped until the caller releases its ability
            // to signal the group, even if Command::spawn reaped the tool.
            let _ = pending.recv();
        }
        reap_anchor(anchor);
    })?;
    let remaining = || POLL_INTERVAL.min(deadline.saturating_sub(start.elapsed()));
    let anchor = loop {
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
    let mut permitted = None;
    let child = loop {
        if let Some(termination) = stop() {
            if let Some(pgid) = permitted {
                // The anchor pins this PGID even if spawn has reaped the tool.
                signal_group(pgid)?;
            }
            return Ok(not_started(termination));
        }
        if permitted.is_none()
            && let Some(pgid) = gate.ready()?
        {
            if stop().is_some() {
                continue;
            }
            // SAFETY: The tool is blocked in the gate, and the worker owns
            // the unreaped anchor. Both are children in our session.
            if unsafe { libc::setpgid(anchor, pgid) } == -1 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: The anchor is still owned by the worker and cannot be
            // recycled. Never permit exec without a confirmed reservation.
            if unsafe { libc::getpgid(anchor) } != pgid {
                return Err(io::Error::other("cannot pin tool process group"));
            }
            if stop().is_some() {
                continue;
            }
            pin.send(pgid)
                .map_err(|_| io::Error::other("process group reservation worker disconnected"))?;
            gate.permit()?;
            permitted = Some(pgid);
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
        Some(kill_and_reap(child, permitted)?)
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

// Linux can move an unreaped zombie into the tool's group. Darwin needs
// a live anchor, which must drop inherited descriptors before publication.
fn reserve_group() -> io::Result<libc::pid_t> {
    #[cfg(not(target_os = "linux"))]
    let (mut ready, child_ready) = UnixStream::pair()?;
    #[cfg(not(target_os = "linux"))]
    ready.set_read_timeout(Some(Duration::from_secs(1)))?;
    #[cfg(target_os = "macos")]
    // SAFETY: A null buffer requests the list size. Call it before forking
    // so the child need not lazily bind the libproc entry point.
    unsafe {
        libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDLISTFDS,
            0,
            std::ptr::null_mut(),
            0,
        );
    }
    // SAFETY: Mask signals across fork so the anchor runs no inherited signal
    // handlers. The child uses only descriptor/process operations, without
    // Rust allocation or destructors. Restore the parent mask before spawn.
    unsafe {
        let mut mask = MaybeUninit::uninit();
        let mut previous = MaybeUninit::uninit();
        libc::sigfillset(mask.as_mut_ptr());
        let err = libc::pthread_sigmask(libc::SIG_SETMASK, mask.as_ptr(), previous.as_mut_ptr());
        if err != 0 {
            return Err(io::Error::from_raw_os_error(err));
        }
        let pid = libc::fork();
        if pid == 0 {
            #[cfg(target_os = "linux")]
            libc::_exit(0);
            #[cfg(not(target_os = "linux"))]
            park_anchor(child_ready.as_raw_fd());
        }
        let result = if pid < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(pid)
        };
        libc::pthread_sigmask(libc::SIG_SETMASK, previous.as_ptr(), std::ptr::null_mut());
        #[cfg(not(target_os = "linux"))]
        if let Ok(pid) = result {
            drop(child_ready);
            let mut status = [0];
            if ready.read_exact(&mut status).is_err() || status != *b"!" {
                reap_anchor(pid);
                return Err(io::Error::other(
                    "process group anchor could not safely discard inherited descriptors",
                ));
            }
        }
        result
    }
}

#[cfg(not(target_os = "linux"))]
fn park_anchor(ready: libc::c_int) -> ! {
    // SAFETY: This fork child alone owns its FD table and has signals masked.
    // Reserve fd 0 for readiness, then remove every other inherited FD.
    unsafe {
        if libc::dup2(ready, 0) == 0
            && close_anchor_fds()
            && libc::write(0, b"!".as_ptr().cast(), 1) == 1
        {
            libc::close(0);
            loop {
                libc::pause();
            }
        }
        libc::_exit(1);
    }
}

#[cfg(target_os = "macos")]
fn close_anchor_fds() -> bool {
    // Darwin has no closefrom. Drain libproc's FD list in place, querying
    // again after every batch (even a short one). fd 0 is the readiness socket.
    let mut fds = [MaybeUninit::<libc::proc_fdinfo>::uninit(); 4096];
    let capacity = size_of_val(&fds) as libc::c_int;
    let entry = size_of::<libc::proc_fdinfo>() as libc::c_int;
    // SAFETY: The buffer is writable and only complete reported entries
    // are read. There is no other thread to open or reuse these FDs.
    unsafe {
        loop {
            let bytes = libc::proc_pidinfo(
                libc::getpid(),
                libc::PROC_PIDLISTFDS,
                0,
                fds.as_mut_ptr().cast(),
                capacity,
            );
            if bytes <= 0 || bytes > capacity || bytes % entry != 0 {
                return false;
            }
            let mut closed = false;
            for item in &fds[..(bytes / entry) as usize] {
                let fd = item.assume_init_ref().proc_fd;
                if fd != 0 {
                    if libc::close(fd) != 0 {
                        return false;
                    }
                    closed = true;
                }
            }
            // Stop only at the readiness socket. Every other successful
            // pass closes at least one descriptor; the child opens none.
            if !closed {
                return bytes == entry;
            }
        }
    }
}

#[cfg(any(
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "openbsd",
    target_os = "netbsd"
))]
fn close_anchor_fds() -> bool {
    // SAFETY: The fork child owns its FD table; fd 0 is its readiness socket.
    unsafe {
        #[cfg(any(target_os = "openbsd", target_os = "netbsd"))]
        {
            libc::closefrom(1) == 0
        }
        #[cfg(any(target_os = "freebsd", target_os = "dragonfly"))]
        {
            libc::closefrom(1);
            true
        }
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "openbsd",
    target_os = "netbsd"
)))]
fn close_anchor_fds() -> bool {
    false
}

fn reap_anchor(anchor: libc::pid_t) {
    // SAFETY: The worker is the sole owner of this unreaped child PID.
    unsafe {
        #[cfg(not(target_os = "linux"))]
        libc::kill(anchor, libc::SIGKILL);
        while libc::waitpid(anchor, std::ptr::null_mut(), 0) == -1
            && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted
        {}
    }
}

struct LaunchGate(UnixStream);
struct LaunchHook(UnixStream);

impl LaunchGate {
    fn new() -> io::Result<(Self, LaunchHook)> {
        let (parent, child) = UnixStream::pair()?;
        parent.set_nonblocking(true)?;
        Ok((Self(parent), LaunchHook(child)))
    }

    fn ready(&self) -> io::Result<Option<libc::pid_t>> {
        let mut ready = [0; size_of::<libc::pid_t>()];
        // SAFETY: Peek into valid stack storage; partial PID bytes stay queued.
        let n = unsafe {
            libc::recv(
                self.0.as_raw_fd(),
                ready.as_mut_ptr().cast(),
                ready.len(),
                libc::MSG_PEEK,
            )
        };
        if n == ready.len() as isize {
            let pgid = libc::pid_t::from_ne_bytes(ready);
            if pgid <= 0 {
                return Err(io::Error::other("invalid process launch handshake"));
            }
            return Ok(Some(pgid));
        }
        if n < 0 {
            let err = io::Error::last_os_error();
            if !matches!(
                err.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) {
                return Err(err);
            }
        }
        Ok(None)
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
    fn await_permit(&mut self) -> io::Result<()> {
        let fd = self.0.as_raw_fd();
        let mut permit = 0u8;
        // SAFETY: The socket and single-byte buffers are valid. These syscalls
        // do not acquire Rust locks. Anything other than an explicit permit
        // fails closed (including interrupted or closed sockets).
        unsafe {
            let pid = libc::getpid();
            let ready = pid.to_ne_bytes();
            if libc::getpgrp() == pid
                && libc::send(fd, ready.as_ptr().cast(), ready.len(), libc::MSG_NOSIGNAL)
                    == ready.len() as isize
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
    observe_exit(child.id() as libc::id_t, libc::WNOHANG)
}

fn observe_exit(pid: libc::id_t, flags: libc::c_int) -> io::Result<bool> {
    loop {
        // Zero for platforms that leave siginfo untouched when no child is ready.
        let mut info = MaybeUninit::<libc::siginfo_t>::zeroed();
        // SAFETY: waitid receives valid writable siginfo storage and a child
        // PID. WNOWAIT observes exit without consuming the actual wait status.
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                pid,
                info.as_mut_ptr(),
                libc::WEXITED | libc::WNOWAIT | flags,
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
    // SAFETY: The worker keeps the positive PGID pinned by the anchor.
    if unsafe { libc::kill(-pgid, libc::SIGKILL) } == -1 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::ESRCH) {
            return Err(err);
        }
    }
    Ok(())
}

fn kill_and_reap(mut child: Child, pinned: Option<libc::pid_t>) -> io::Result<ExitStatus> {
    // Do not depend on the exit probe for cleanup. Only signal a group with
    // an acknowledged anchor; an unpermitted child cannot reach exec.
    if let Some(pgid) = pinned
        && let Err(err) = signal_group(pgid)
    {
        child.kill()?;
        child.wait()?;
        return Err(err);
    }
    child.wait()
}
