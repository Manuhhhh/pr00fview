//! A pseudoterminal running the user's shell as the leader of its own session.

use super::super::{
    agents::{Commands, MAX_PROCESSES, Process, TERMINAL_VARIABLE},
    endpoint::{Env, shell_env},
};
use pr00fview_core::domain::agent::{Agent, ProcessFacts, clean, recognize, script_of};
use std::{
    cell::OnceCell,
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

/// The service's side of a terminal.
pub type Master = File;
/// The program whose end is the end of the terminal.
pub type Shell = Child;
/// Names the session of a shell after its handle went to whoever waits for it.
#[derive(Clone)]
pub struct Leader(u32);
/// The process group that has the terminal: what the user is looking at.
pub type Front = libc::pid_t;

pub struct Pty {
    pub master: Master,
    pub child: Shell,
}

pub fn leader(shell: &Shell) -> Leader {
    Leader(shell.id())
}

/// Waits for the shell and gives its exit code.
pub fn wait(mut shell: Shell) -> Option<i32> {
    shell.wait().ok().and_then(|status| status.code())
}

/// What the programs write. It ends with an error once the last one closed its side.
pub fn reader(master: &Master) -> io::Result<File> {
    master.try_clone()
}

/// What the user types.
pub fn writer(master: &Master) -> io::Result<File> {
    master.try_clone()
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

/// Who has the terminal, as the system names it.
pub fn front(master: &Master, _: &Leader) -> Option<Front> {
    foreground(master)
}

fn foreground(master: &Master) -> Option<Front> {
    // SAFETY: `tcgetpgrp` only reads the descriptor, which `master` keeps open.
    let group = unsafe { libc::tcgetpgrp(master.as_raw_fd()) };
    (group > 1).then_some(group)
}

/// Whether the shell waits for a command: nothing it started has the terminal, and it reads
/// key by key, as it does only while a line is edited. While it starts, or runs something of
/// its own such as `read`, the terminal gives whole lines. A shell that edits no line is
/// never told to wait.
pub fn at_prompt(master: &Master, shell: &Leader) -> bool {
    foreground(master).is_some_and(|front| u32::try_from(front) == Ok(shell.0))
        && edits_line(master)
}

fn edits_line(master: &Master) -> bool {
    let mut modes = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: the descriptor is open and `modes` has room for what the call writes.
    if unsafe { libc::tcgetattr(master.as_raw_fd(), modes.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: the call succeeded, so it wrote all of it.
    let modes = unsafe { modes.assume_init() };
    modes.c_lflag & libc::ICANON == 0
}

/// The agent running in front, if there is one, and its process, which tells it apart from a
/// later one of its kind.
pub fn agent(_: &Master, shell: &Leader, front: Front) -> Option<(Front, Agent)> {
    agent_process(shell, front)
}

fn agent_process(shell: &Leader, front: Front) -> Option<(libc::pid_t, Agent)> {
    group_members(shell.0, front)
        .into_iter()
        .find_map(|pid| Some((pid, agent_of(pid)?)))
}

/// The agent a process is, if it is one.
fn agent_of(pid: libc::pid_t) -> Option<Agent> {
    let facts = process_facts(pid);
    let folder = script_of(&facts).is_some_and(|s| is_folder(pid, s));
    (!folder).then(|| recognize(&facts)).flatten()
}

/// What starts this soon after its agent came with it: a tool is run only once the model
/// answered, and MCP servers are started at once.
const WITH_THE_AGENT: Duration = Duration::from_secs(5);
/// Longest command line told, in characters.
const MAX_COMMAND: usize = 120;

/// What `/proc/<pid>/stat` tells of a running process.
#[derive(Clone, Copy)]
struct Stat {
    parent: libc::pid_t,
    /// Processor time of it and of its children that ended, in ticks.
    cpu: u64,
    /// When it started, in ticks since the system did.
    started: u64,
}

fn stat(pid: libc::pid_t) -> Option<Stat> {
    // The system cuts the name at 15 bytes, even in the middle of a letter.
    let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    let stat = String::from_utf8_lossy(&stat);
    // After the name, which may hold spaces: the state is field 3 of `proc(5)`.
    let fields: Vec<&str> = stat.rsplit_once(") ")?.1.split(' ').collect();
    let number = |field: usize| fields.get(field - 3)?.parse::<u64>().ok();
    // One that ended and was not waited for runs nothing.
    (fields.first() != Some(&"Z")).then_some(())?;
    Some(Stat {
        parent: fields.get(1)?.parse().ok()?,
        cpu: (14..=17).filter_map(number).sum(),
        started: number(22)?,
    })
}

/// The processes of the system, read at the first use and kept, so that a question about
/// many terminals reads `/proc` once.
#[derive(Default)]
pub struct Table(OnceCell<Option<BTreeMap<libc::pid_t, Stat>>>);

impl Table {
    fn all(&self) -> Option<&BTreeMap<libc::pid_t, Stat>> {
        let read = || {
            let all = std::fs::read_dir("/proc")
                .ok()?
                .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
                .filter_map(|pid| Some((pid, stat(pid)?)));
            Some(all.collect())
        };
        self.0.get_or_init(read).as_ref()
    }
}

/// The processes below the agent in front, read from `/proc`.
pub fn commands(table: &Table, _: &Master, shell: &Leader, front: Front) -> Commands {
    let Some((agent, _)) = agent_process(shell, front) else {
        return Commands::NoAgent;
    };
    // SAFETY: `sysconf` has no memory preconditions.
    let ticks = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) })
        .ok()
        .filter(|t| *t > 0);
    let uptime = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|u| u.split(' ').next()?.parse::<f64>().ok());
    let (Some(ticks), Some(uptime), Some(all)) = (ticks, uptime, table.all()) else {
        return Commands::Unavailable;
    };
    // One that started after the table was read has nothing below it there.
    let Some(root) = all.get(&agent).copied().or_else(|| stat(agent)) else {
        return Commands::Unavailable;
    };
    let mut children: std::collections::HashMap<libc::pid_t, Vec<libc::pid_t>> = Default::default();
    for (pid, found) in all {
        children.entry(found.parent).or_default().push(*pid);
    }
    for siblings in children.values_mut() {
        siblings.sort_by_key(|pid| (all[pid].started, *pid));
    }
    let tree = Tree {
        all,
        children,
        with_agent: root.started + WITH_THE_AGENT.as_secs() * ticks,
        now: Duration::from_secs_f64(uptime),
        ticks,
    };
    let mut list = Vec::new();
    let mut helpers = 0;
    tree.walk(agent, 0, &mut list, &mut helpers);
    let more = list.len().saturating_sub(MAX_PROCESSES);
    list.truncate(MAX_PROCESSES);
    let list = list
        .into_iter()
        .map(|(depth, pid)| tree.process(depth, pid))
        .collect();
    Commands::Running {
        list,
        helpers,
        more,
    }
}

struct Tree<'a> {
    all: &'a BTreeMap<libc::pid_t, Stat>,
    children: std::collections::HashMap<libc::pid_t, Vec<libc::pid_t>>,
    /// What started before this tick came with the agent.
    with_agent: u64,
    now: Duration,
    ticks: u64,
}

impl Tree<'_> {
    fn time(&self, ticks: u64) -> Duration {
        Duration::from_millis(ticks.saturating_mul(1000) / self.ticks)
    }

    fn cpu(&self, pid: libc::pid_t) -> u64 {
        let below = self.children.get(&pid).into_iter().flatten();
        self.all[&pid].cpu + below.map(|child| self.cpu(*child)).sum::<u64>()
    }

    fn process(&self, depth: usize, pid: libc::pid_t) -> Process {
        Process {
            depth,
            command: command_line(pid),
            elapsed: self.now.saturating_sub(self.time(self.all[&pid].started)),
            cpu: self.time(self.cpu(pid)),
        }
    }

    /// Lists what started after the agent did, at any depth: a helper may run a command long
    /// after it came.
    fn walk(
        &self,
        parent: libc::pid_t,
        depth: usize,
        list: &mut Vec<(usize, libc::pid_t)>,
        helpers: &mut usize,
    ) {
        for &pid in self.children.get(&parent).into_iter().flatten() {
            if self.all[&pid].started < self.with_agent {
                // An agent may run as a launcher and the program it starts, which is no helper.
                *helpers += usize::from(agent_of(pid).is_none());
                self.walk(pid, depth, list, helpers);
            } else {
                list.push((depth, pid));
                self.walk(pid, depth + 1, list, helpers);
            }
        }
    }
}

/// Processor time of a process and of what it started.
pub fn cpu_time(pid: u32) -> Option<Duration> {
    // SAFETY: `sysconf` has no memory preconditions.
    let ticks = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) })
        .ok()
        .filter(|t| *t > 0)?;
    let root = libc::pid_t::try_from(pid).ok()?;
    let table = Table::default();
    let all = table.all()?;
    all.contains_key(&root).then_some(())?;
    let mut children: std::collections::HashMap<libc::pid_t, Vec<libc::pid_t>> = Default::default();
    for (pid, found) in all {
        children.entry(found.parent).or_default().push(*pid);
    }
    let tree = Tree {
        all,
        children,
        with_agent: 0,
        now: Duration::ZERO,
        ticks,
    };
    Some(tree.time(tree.cpu(root)))
}

/// The command line of a process on one line, cut short.
fn command_line(pid: libc::pid_t) -> String {
    let facts = process_facts(pid);
    let line = match facts.argv.is_empty() {
        true => facts.comm,
        false => facts.argv.join(" "),
    };
    let line: String = clean(&line)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    match line.char_indices().nth(MAX_COMMAND) {
        Some((end, _)) => format!("{}...", &line[..end]),
        None => line,
    }
}

/// The folder of the shell itself, which may not be that of what runs in front.
pub fn shell_cwd(shell: &Leader) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{}/cwd", shell.0)).ok()
}

/// The folder of what runs in front.
pub fn cwd(master: &Master) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{}/cwd", foreground(master)?)).ok()
}

/// The processes of the foreground group that may be the agent: its leader, then the other
/// parts of a pipeline, which are children of the shell.
fn group_members(shell: u32, group: libc::pid_t) -> Vec<libc::pid_t> {
    let children =
        std::fs::read_to_string(format!("/proc/{shell}/task/{shell}/children")).unwrap_or_default();
    let piped = children
        .split_whitespace()
        .filter_map(|pid| pid.parse().ok())
        // SAFETY: `getpgid` has no memory preconditions.
        .filter(|pid| *pid != group && unsafe { libc::getpgid(*pid) } == group);
    std::iter::once(group).chain(piped).collect()
}

/// Whether the script a process was given is a folder, seen from its working directory.
fn is_folder(pid: libc::pid_t, script: &str) -> bool {
    Path::new(&format!("/proc/{pid}/cwd")).join(script).is_dir()
}

/// One process, read from `/proc`. Looked at to name the agent, or to tell its command line
/// to the terminal that spawned it, and dropped: arguments are never kept or written anywhere. A program may deny its `exe`.
fn process_facts(pid: libc::pid_t) -> ProcessFacts {
    /// Enough for a program and its script.
    const MAX_READ: u64 = 4096;
    let read = |file: &str| {
        let mut bytes = Vec::new();
        if let Ok(open) = File::open(format!("/proc/{pid}/{file}")) {
            let _ = open.take(MAX_READ).read_to_end(&mut bytes);
        }
        bytes
    };
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    ProcessFacts {
        comm: text(&read("comm")).trim_end().into(),
        argv: read("cmdline")
            .split(|b| *b == 0)
            .filter(|a| !a.is_empty())
            .map(text)
            .collect(),
        exe: std::fs::read_link(format!("/proc/{pid}/exe")).ok(),
    }
}

/// The session of a running process, from `/proc/<pid>/stat`.
fn session_of(pid: libc::pid_t) -> Option<libc::pid_t> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // After the name, which may hold spaces: state, parent, group, session.
    stat.rsplit_once(") ")?.1.split(' ').nth(3)?.parse().ok()
}

/// Asks the session to end.
pub fn hang_up(leader: &Leader) {
    signal_session(leader.0, libc::SIGHUP);
}

/// Ends what is left of the session.
pub fn kill(leader: &Leader) {
    signal_session(leader.0, libc::SIGKILL);
}

/// Signals every process of the session a terminal started. Job control gives each
/// foreground program its own group, so signalling the shell's group would miss it.
fn signal_session(leader: u32, signal: libc::c_int) {
    let Ok(leader) = libc::pid_t::try_from(leader) else {
        return;
    };
    if leader <= 1 {
        return;
    }
    let members = std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .filter(|pid: &libc::pid_t| *pid > 1 && session_of(*pid) == Some(leader));
    for pid in members {
        // SAFETY: `kill` has no memory preconditions.
        unsafe { libc::kill(pid, signal) };
    }
    // Where there is no `/proc`, the shell's own group is still reached.
    // SAFETY: `killpg` has no memory preconditions.
    unsafe { libc::killpg(leader, signal) };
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

/// Starts `$SHELL` in `cwd`. `terminal` tells its programs which terminal they are in.
pub fn spawn(env: &Env, terminal: &str, cwd: &Path, columns: u16, rows: u16) -> io::Result<Pty> {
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
        .env(TERMINAL_VARIABLE, terminal)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_reads_the_processes_once() {
        let table = Table::default();
        assert!(table.all().is_some());
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = libc::pid_t::try_from(child.id()).unwrap();
        let again = table.all().unwrap().contains_key(&pid);
        let fresh = Table::default().all().unwrap().contains_key(&pid);
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!again, "the table was read again");
        assert!(fresh);
    }
}
