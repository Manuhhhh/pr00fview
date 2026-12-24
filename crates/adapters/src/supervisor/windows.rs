//! Supervision through a job object, which the tool enters before its first instruction.
use std::{
    io::{self, PipeReader, Read},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use windows::Win32::{
    Foundation::{ERROR_BROKEN_PIPE, HANDLE},
    System::Pipes::{CreatePipe, PeekNamedPipe},
};

use super::{
    Capture, IO_BATCH, POLL_INTERVAL, ProcessOutput, REAP_GRACE, Termination, check_paths,
    not_started, private_input,
};
use crate::platform::{Leader, kill_group, system_error};

/// Runs a command with an explicit absolute executable and working directory,
/// replacing its standard I/O and its creation flags. The time budget starts at
/// entry; zero budget or pre-existing cancellation skips launch. An observed exit
/// wins over concurrent stop requests.
///
/// Everything the tool starts belongs to its job and is killed with it, even on
/// normal exit, so descendants cannot hold the run open. What the tool asks another
/// program to start (a service, a scheduled task) is not contained. Final capture
/// reads only available bytes, without waiting for EOF. A stop during a stalled
/// launch returns at once, and the tool never runs; after launch it waits at most
/// 100 ms for cleanup.
pub fn run(
    mut command: Command,
    stdin: &[u8],
    cancelled: &AtomicBool,
    deadline: Duration,
) -> io::Result<ProcessOutput> {
    let start = Instant::now();
    check_paths(&command)?;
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
    let input = match private_input(stdin, stop)? {
        Ok(input) => input,
        Err(termination) => return Ok(not_started(termination)),
    };
    let (stdout, out_writer) = pipe()?;
    let (stderr, err_writer) = pipe()?;
    let mut stdout = Capture::new(stdout)?;
    let mut stderr = Capture::new(stderr)?;
    command.stdin(input).stdout(out_writer).stderr(err_writer);

    let (launch, launched) = mpsc::sync_channel(0);
    thread::Builder::new().spawn(move || {
        let leader = Leader::suspended(&mut command);
        drop(command); // Close the worker's copies of the child's stdio handles.
        // Only a rendezvous transfers ownership. Otherwise the leader is dropped here,
        // still suspended, and its job kills it.
        let _ = launch.send(leader);
    })?;
    let remaining = || POLL_INTERVAL.min(deadline.saturating_sub(start.elapsed()));
    let mut leader = loop {
        if let Some(termination) = stop() {
            return Ok(not_started(termination));
        }
        match launched.recv_timeout(remaining()) {
            Ok(result) => break result?,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(io::Error::other("process launch worker disconnected"));
            }
        }
    };
    if let Some(termination) = stop() {
        return Ok(not_started(termination));
    }
    // From here on, leaving on an error drops the leader, whose job kills everything.
    leader.resume()?;

    let mut status = None;
    let termination = loop {
        status = leader.try_wait()?.or(status);
        if status.is_some() {
            break Termination::Exited;
        }
        if let Some(termination) = stop() {
            break termination;
        }
        let busy_stdout = stdout.pump(IO_BATCH)?;
        let busy_stderr = stderr.pump(IO_BATCH)?;
        if !busy_stdout && !busy_stderr {
            thread::sleep(remaining());
        }
    };
    kill_group(&leader);
    let killed = Instant::now();
    while status.is_none() && killed.elapsed() < REAP_GRACE {
        status = leader.try_wait()?;
        if status.is_none() {
            thread::sleep(POLL_INTERVAL);
        }
    }
    Ok(ProcessOutput {
        termination,
        status,
        stdout: stdout.finish()?,
        stderr: stderr.finish()?,
    })
}

/// A pipe that holds as much as one of Linux: the default of Windows is a page, and the tool
/// would stop at each one until the next look.
fn pipe() -> io::Result<(PipeReader, OwnedHandle)> {
    let (mut reader, mut writer) = (HANDLE::default(), HANDLE::default());
    // SAFETY: both are written when the call succeeds, and nobody else owns them. They are not
    // inherited: the launch duplicates the end the tool gets.
    unsafe {
        CreatePipe(&mut reader, &mut writer, None, IO_BATCH as u32).map_err(system_error)?;
        Ok((
            OwnedHandle::from_raw_handle(reader.0).into(),
            OwnedHandle::from_raw_handle(writer.0),
        ))
    }
}

/// Each read looks first, in `read_ready`.
pub(super) fn never_wait(_: &PipeReader) -> io::Result<()> {
    Ok(())
}

/// Reads what is there, or fails with `WouldBlock`.
pub(super) fn read_ready(pipe: &mut PipeReader, buffer: &mut [u8]) -> io::Result<usize> {
    let mut ready = 0;
    // SAFETY: `pipe` owns the handle and `ready` outlives the call. Only this thread reads it,
    // so what is counted is still there afterwards.
    match unsafe {
        PeekNamedPipe(
            HANDLE(pipe.as_raw_handle()),
            None,
            0,
            None,
            Some(&mut ready),
            None,
        )
    } {
        Ok(()) if ready == 0 => Err(io::ErrorKind::WouldBlock.into()),
        Ok(()) => {
            let amount = buffer.len().min(ready as usize);
            pipe.read(&mut buffer[..amount])
        }
        Err(e) if e.code() == ERROR_BROKEN_PIPE.to_hresult() => Ok(0),
        Err(e) => Err(system_error(e)),
    }
}
