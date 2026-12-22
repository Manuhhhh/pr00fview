//! Running a program that reaches a server: nothing to prompt on, and a time limit that
//! takes its children with it.
use std::{
    io::{self, Read, Write},
    process::{Command, Output, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

/// Runs `cmd` without a terminal to ask on, feeding it `input`, and kills it and its
/// children after `limit`. `None` when it took too long.
pub(crate) fn bounded(
    cmd: &mut Command,
    input: Option<Vec<u8>>,
    limit: Duration,
) -> io::Result<Option<Output>> {
    cmd.stdin(match input {
        Some(_) => Stdio::piped(),
        None => Stdio::null(),
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: `setsid` is async-signal-safe and nothing else runs between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    let mut child = cmd.spawn()?;
    if let (Some(input), Some(mut pipe)) = (input, child.stdin.take()) {
        // Aside, so a program that reads nothing cannot hold this one. Dropping the pipe
        // afterwards ends its input.
        thread::spawn(move || {
            let _ = pipe.write_all(&input);
        });
    }
    let pipes: [Option<Box<dyn Read + Send>>; 2] = [
        child.stdout.take().map(|p| Box::new(p) as _),
        child.stderr.take().map(|p| Box::new(p) as _),
    ];
    let [out, err] = pipes.map(|pipe| {
        let (send, receive) = mpsc::channel();
        thread::spawn(move || {
            let mut all = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut all);
            }
            let _ = send.send(all);
        });
        receive
    });
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            #[cfg(unix)]
            // SAFETY: the child leads its own group, and has not been reaped yet.
            unsafe {
                libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
            }
            let _ = child.kill();
            child.wait()?;
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(20));
    };
    // A program left running by a hook keeps the pipes open: it is not waited for.
    let wait = Duration::from_secs(1);
    Ok(Some(Output {
        status,
        stdout: out.recv_timeout(wait).unwrap_or_default(),
        stderr: err.recv_timeout(wait).unwrap_or_default(),
    }))
}
