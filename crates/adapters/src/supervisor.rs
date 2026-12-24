//! One-shot supervision for locally trusted tools. The caller owns authorization,
//! tool selection, and interpretation of evidence. A process group is not a sandbox.

use std::{
    io::{self, PipeReader, Seek, Write},
    path::Path,
    process::{Command, ExitStatus, Stdio},
    time::Duration,
};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::run;
#[cfg(unix)]
use unix::{never_wait, read_ready};
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::run;
#[cfg(windows)]
use windows::{never_wait, read_ready};

const POLL_INTERVAL: Duration = Duration::from_millis(5);
const REAP_GRACE: Duration = Duration::from_millis(100);
const IO_BATCH: usize = 64 * 1024;

/// Maximum number of bytes retained independently for each output stream.
pub const OUTPUT_LIMIT: usize = 1024 * 1024;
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

fn check_paths(command: &Command) -> io::Result<()> {
    if !Path::new(command.get_program()).is_absolute()
        || !command.get_current_dir().is_some_and(Path::is_absolute)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "process supervisor requires an absolute executable and working directory",
        ));
    }
    Ok(())
}

/// What the tool reads. An anonymous, private file avoids a producer thread or a blocked write
/// if the tool never reads its stdin.
fn private_input(
    stdin: &[u8],
    stop: impl Fn() -> Option<Termination>,
) -> io::Result<Result<Stdio, Termination>> {
    if stdin.is_empty() {
        return Ok(Ok(Stdio::null()));
    }
    let mut input = tempfile::tempfile()?;
    for chunk in stdin.chunks(IO_BATCH) {
        if let Some(termination) = stop() {
            return Ok(Err(termination));
        }
        input.write_all(chunk)?;
    }
    input.rewind()?;
    Ok(Ok(Stdio::from(input)))
}

fn not_started(termination: Termination) -> ProcessOutput {
    ProcessOutput {
        termination,
        status: None,
        stdout: CapturedOutput::default(),
        stderr: CapturedOutput::default(),
    }
}

/// What a stream printed. Reads that never wait avoid both unbounded temporary files and waits
/// for the descendants to close it.
struct Capture {
    pipe: PipeReader,
    output: CapturedOutput,
}

impl Capture {
    fn new(pipe: PipeReader) -> io::Result<Self> {
        never_wait(&pipe)?;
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
            match read_ready(&mut self.pipe, &mut buffer[..amount]) {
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
