//! Running a program that reaches a server: nothing to prompt on, and a time limit that
//! takes its children with it.
use std::{
    io::{self, Read, Write},
    process::{Command, Output, Stdio},
    sync::{Arc, Mutex, PoisonError, mpsc},
    thread,
    time::{Duration, Instant},
};

fn lock(read: &Mutex<Vec<u8>>) -> std::sync::MutexGuard<'_, Vec<u8>> {
    read.lock().unwrap_or_else(PoisonError::into_inner)
}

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
    let [out, err] = pipes.map(|mut pipe| {
        let (ended, end) = mpsc::channel::<()>();
        let read = Arc::new(Mutex::new(Vec::new()));
        let into = read.clone();
        thread::spawn(move || {
            // Dropped at the end of the output, which is what is waited for.
            let _ended = ended;
            let mut part = [0; 8 * 1024];
            while let Some(pipe) = &mut pipe {
                match pipe.read(&mut part) {
                    Ok(0) => break,
                    Ok(n) => lock(&into).extend_from_slice(&part[..n]),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        });
        (end, read)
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
    // A program left running by a hook keeps the pipes open: it is not waited for, and what
    // was read until then is the answer.
    let taken = |(end, read): (mpsc::Receiver<()>, Arc<Mutex<Vec<u8>>>)| {
        let _ = end.recv_timeout(Duration::from_secs(1));
        std::mem::take(&mut *lock(&read))
    };
    Ok(Some(Output {
        status,
        stdout: taken(out),
        stderr: taken(err),
    }))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn what_was_printed_survives_a_program_that_keeps_the_output_open() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "echo said; echo why >&2; sleep 5 & exit 3"]);
        let started = Instant::now();
        let out = bounded(&mut cmd, None, Duration::from_secs(20))
            .unwrap()
            .unwrap();
        assert_eq!(out.status.code(), Some(3));
        assert_eq!(out.stdout, b"said\n");
        assert_eq!(out.stderr, b"why\n");
        assert!(started.elapsed() < Duration::from_secs(4));
    }
}
