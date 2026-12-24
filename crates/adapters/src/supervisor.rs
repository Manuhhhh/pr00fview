//! One-shot supervision for locally trusted tools. The caller owns authorization,
//! tool selection, and interpretation of evidence. A process group is not a sandbox.

use std::process::ExitStatus;
#[cfg(windows)]
use std::{io, process::Command, sync::atomic::AtomicBool, time::Duration};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::run;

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

/// Refused: without a group, what the tool starts could outlive it.
#[cfg(windows)]
pub fn run(_: Command, _: &[u8], _: &AtomicBool, _: Duration) -> io::Result<ProcessOutput> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "running this tool is not available on Windows yet",
    ))
}
