//! Running a program that reaches a server: nothing to prompt on, and a time limit that
//! takes its children with it.
use std::{
    io::{self, Read, Write},
    process::{Command, Output, Stdio},
    sync::{Arc, Mutex, PoisonError, mpsc},
    thread,
    time::{Duration, Instant},
};

#[cfg(unix)]
use crate::platform::Leader;
use crate::platform::kill_group;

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
    let mut child = start(cmd)?;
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
            kill_group(&child);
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
    let (stdout, stderr) = (taken(out), taken(err));
    #[cfg(windows)]
    child.release();
    Ok(Some(Output {
        status,
        stdout,
        stderr,
    }))
}

/// Starts `cmd` at the head of a session of its own, without the terminal of this program.
#[cfg(unix)]
fn start(cmd: &mut Command) -> io::Result<Leader> {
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
    cmd.spawn()
}

#[cfg(windows)]
use crate::platform::spawn_group as start;

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{os::windows::process::CommandExt, path::Path};

    fn cmd(dir: &Path, line: &str) -> Command {
        let mut cmd = Command::new(r"C:\Windows\System32\cmd.exe");
        cmd.current_dir(dir).raw_arg(format!("/d /c {line}"));
        cmd
    }

    #[test]
    fn what_a_program_leaves_running_goes_on_after_it_but_not_after_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let later =
            |name| format!("start /b cmd /d /c \"ping -n 4 127.0.0.1 >nul& echo x> {name}\"");
        let line = format!("{}& echo said& echo why>&2& exit 3", later("kept"));
        let started = Instant::now();
        let out = bounded(&mut cmd(dir.path(), &line), None, Duration::from_secs(20));
        let out = out.unwrap().unwrap();
        assert_eq!(out.status.code(), Some(3));
        assert_eq!(out.stdout, b"said\r\n");
        assert_eq!(out.stderr, b"why\r\n");
        assert!(started.elapsed() < Duration::from_millis(2800));

        let line = format!("{}& ping -n 9 127.0.0.1 >nul", later("late"));
        let out = bounded(
            &mut cmd(dir.path(), &line),
            None,
            Duration::from_millis(500),
        );
        assert!(out.unwrap().is_none());
        thread::sleep(Duration::from_secs(5));
        assert!(dir.path().join("kept").exists() && !dir.path().join("late").exists());
    }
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
