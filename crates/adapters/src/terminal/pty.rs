//! A pseudoterminal running the user's shell as the leader of its own session.

use super::endpoint::{Env, shell_env};
use std::{
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

pub struct Pty {
    pub master: File,
    pub child: Child,
}

fn window(columns: u16, rows: u16) -> libc::winsize {
    libc::winsize {
        ws_row: rows,
        ws_col: columns,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

/// Tells the program the size, which the kernel announces with `SIGWINCH`.
pub fn resize(master: &File, columns: u16, rows: u16) {
    let size = window(columns, rows);
    // SAFETY: the descriptor is open and `size` lives across the call.
    unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ, &size) };
}

/// Signals the whole process group a terminal started.
pub fn signal_group(leader: u32, signal: libc::c_int) {
    if let Ok(leader) = libc::pid_t::try_from(leader)
        && leader > 1
    {
        // SAFETY: `killpg` has no memory preconditions.
        unsafe { libc::killpg(leader, signal) };
    }
}

fn close_on_exec(fd: &OwnedFd) -> io::Result<()> {
    // SAFETY: the descriptor is open for the whole call.
    let done = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
    if done == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn open(columns: u16, rows: u16) -> io::Result<(OwnedFd, OwnedFd)> {
    let (mut master, mut slave) = (-1, -1);
    let size = window(columns, rows);
    // SAFETY: both pointers are valid for writes; name and termios are optional.
    let opened = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null(),
            &size,
        )
    };
    if opened == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `openpty` succeeded, so both descriptors are open and owned by nobody else.
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    // Another terminal's shell must not hold this one open.
    close_on_exec(&master)?;
    close_on_exec(&slave)?;
    Ok((master, slave))
}

/// Starts `$SHELL` in `cwd`.
pub fn spawn(env: &Env, cwd: &Path, columns: u16, rows: u16) -> io::Result<Pty> {
    let (master, slave) = open(columns, rows)?;
    let shell = env
        .get(std::ffi::OsStr::new("SHELL"))
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| "/bin/sh".into());
    let mut command = Command::new(shell);
    command
        .current_dir(cwd)
        .env_clear()
        .envs(shell_env(env))
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave));
    // SAFETY: only async-signal-safe calls run between `fork` and `exec`.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 || libc::ioctl(0, libc::TIOCSCTTY, 0) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(Pty {
        child: command.spawn()?,
        master: File::from(master),
    })
}
