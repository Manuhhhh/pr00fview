//! The real terminal service, in an isolated runtime folder. The test binary plays the
//! service too: [`the_service_of_these_tests`] is what the hosts start.
#![cfg(unix)]

use pr00fview_core::{
    domain::{
        agent::{Activity, Agent, Presence},
        commands::{Kind, Outcome},
        keys::KeyPress,
        screen::Screen,
        session::{Conversation, Entry, Model, Phase, ToolState},
        terminal::TabState,
    },
    ports::terminal::{
        AgentCommand, Command, CommandAction, CommandEntry, Fault, Link, MouseAction, MouseButton,
        Resume, SavedList, SelectPoint, TerminalHost, Unavailable, Undelivered, Update,
    },
};
use std::{
    ffi::OsStr,
    fs,
    io::{Read, Write},
    os::unix::{
        fs::{DirBuilderExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use verify_core::terminal::{
    Config, Env, Host, SERVICE_ARGUMENT,
    agents::{self, Refusal, TERMINAL_VARIABLE},
    serve, start,
};

const SERVICE_FLAG: &str = "PR00FVIEW_TEST_SERVICE";

fn frame(out: &mut UnixStream, message: &str) {
    out.write_all(&(message.len() as u32).to_le_bytes())
        .unwrap();
    out.write_all(message.as_bytes()).unwrap();
}

/// The next message, or nothing when none came in time.
fn read_reply(from: &mut UnixStream) -> String {
    let mut head = [0; 4];
    if from.read_exact(&mut head).is_err() {
        return String::new();
    }
    let mut body = vec![0; u32::from_le_bytes(head) as usize];
    from.read_exact(&mut body).unwrap();
    String::from_utf8(body).unwrap()
}

/// Not a test by itself: the process the other tests start.
#[test]
fn the_service_of_these_tests() {
    if std::env::var_os(SERVICE_FLAG).is_none() {
        return;
    }
    let env: Env = std::env::vars_os().collect();
    serve(env, Duration::from_millis(700)).unwrap();
}

/// A home and a runtime folder of its own; the names stay short for the socket.
struct Sandbox {
    root: tempfile::TempDir,
    env: Env,
}

impl Sandbox {
    fn new() -> Self {
        let root = tempfile::Builder::new().prefix("pv").tempdir().unwrap();
        let mut env = Env::new();
        for (name, folder) in [("HOME", "h"), ("XDG_RUNTIME_DIR", "r"), ("WORK", "w")] {
            let path = root.path().join(folder);
            fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
            env.insert(name.into(), path.into());
        }
        env.insert("PATH".into(), "/usr/bin:/bin".into());
        env.insert("SHELL".into(), "/bin/sh".into());
        env.insert("LANG".into(), "C.UTF-8".into());
        env.insert("HERDR_PANE".into(), "outer".into());
        env.insert(SERVICE_FLAG.into(), "1".into());
        env.insert("PR00FVIEW_PROMPT_QUIET_MS".into(), "1000".into());
        Self { root, env }
    }

    fn work(&self) -> PathBuf {
        self.root.path().join("w")
    }

    fn socket(&self) -> PathBuf {
        self.root.path().join("r/pr00fview/terminals.sock")
    }

    /// A window whose list is stored in `folder`.
    fn window(&self, folder: &str) -> (SavedList, Host) {
        start(self.config(folder))
    }

    fn config(&self, folder: &str) -> Config {
        Config {
            env: self.env.clone(),
            service: vec![
                std::env::current_exe().unwrap().into(),
                "--exact".into(),
                "the_service_of_these_tests".into(),
                "--nocapture".into(),
            ],
            folder: Some(self.root.path().join(folder)),
        }
    }

    /// Service processes of this sandbox, found by their environment.
    fn services(&self) -> Vec<i32> {
        let marker = [
            b"XDG_RUNTIME_DIR=".as_slice(),
            self.root.path().join("r").as_os_str().as_encoded_bytes(),
        ]
        .concat();
        let test = b"the_service_of_these_tests";
        let has = |file: PathBuf, wanted: &[u8]| {
            fs::read(file).is_ok_and(|all| all.split(|b| *b == 0).any(|part| part == wanted))
        };
        fs::read_dir("/proc")
            .unwrap()
            .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<i32>().ok())
            .filter(|pid| {
                let process = PathBuf::from(format!("/proc/{pid}"));
                // The test binary as service, or a built `pr00fview` being measured.
                (has(process.join("cmdline"), test)
                    || has(process.join("cmdline"), SERVICE_ARGUMENT.as_bytes()))
                    && has(process.join("environ"), &marker)
            })
            .collect()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        // Whatever a failed test left running; a passing one has nothing here.
        for pid in self.services() {
            // SAFETY: `kill` has no memory preconditions.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Everything one window has seen.
#[derive(Default)]
struct Seen {
    updates: Vec<Update>,
    screen: Screen,
}

impl Seen {
    fn until(&mut self, host: &Host, what: &str, done: impl Fn(&Seen) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            for update in host.poll() {
                if let Update::Screen(_, screen) = &update {
                    self.screen = (**screen).clone();
                }
                self.updates.push(update);
            }
            if done(self) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}; screen:\n{}\nupdates: {:?}",
                self.screen.text(),
                self.updates
                    .iter()
                    .filter(|u| !matches!(u, Update::Screen(..)))
                    .collect::<Vec<_>>()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn shows(&mut self, host: &Host, text: &str) {
        self.until(host, text, |s| s.screen.text().contains(text));
    }

    fn state(&self, tab: u64) -> Option<TabState> {
        self.updates.iter().rev().find_map(|u| match u {
            Update::State(t, state) if *t == tab => Some(*state),
            Update::Snapshot(records) => records.iter().find(|r| r.0 == tab).map(|r| r.1),
            _ => None,
        })
    }

    /// The number after `marker` on the screen, once it is complete.
    fn number(&mut self, host: &Host, marker: &str) -> i32 {
        let read = |screen: &Screen| {
            screen.text().lines().find_map(|line| {
                let rest = line.strip_prefix(marker)?.strip_suffix(';')?;
                rest.parse::<i32>().ok()
            })
        };
        self.until(host, marker, |s| read(&s.screen).is_some());
        read(&self.screen).expect("number")
    }
}

fn press(host: &Host, key: &str, control: bool) {
    host.send(Command::Key(KeyPress {
        key: key.into(),
        control,
        ..KeyPress::default()
    }));
}

fn run(host: &Host, line: &str) {
    host.send(Command::Paste(line.into()));
    press(host, "enter", false);
}

fn alive(pid: i32) -> bool {
    // A reaped or zombie process no longer runs.
    fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        stat.rsplit_once(") ")
            .is_some_and(|(_, rest)| !rest.starts_with('Z'))
    })
}

fn open(host: &Host, seen: &mut Seen, tab: u64, cwd: &Path) {
    host.send(Command::Resize {
        columns: 100,
        rows: 30,
    });
    host.send(Command::Show(Some(tab)));
    host.send(Command::Launch {
        tab,
        cwd: cwd.into(),
    });
    // Drop what the previous tab drew.
    seen.screen = Screen::default();
    seen.until(host, "a live shell", |s| {
        s.state(tab) == Some(TabState::Live) && s.screen.columns == 100
    });
}

#[test]
fn a_shell_is_told_to_wait_only_while_nothing_runs_in_it() {
    let mut sandbox = Sandbox::new();
    // One that edits its line, and takes its time to be ready for the first.
    sandbox.env.insert("SHELL".into(), "/bin/bash".into());
    fs::write(
        sandbox.root.path().join("h/.bashrc"),
        "sleep 1.5\necho ready\n",
    )
    .unwrap();
    let work = sandbox.work().canonicalize().unwrap();
    let (mut list, host) = sandbox.window("c");
    let id = list.sessions.create(&work);
    let tab = list.sessions.get(id).unwrap().active_tab().id;
    let mut seen = Seen::default();
    let free = |s: &Seen| {
        s.updates.iter().rev().find_map(|u| match u {
            Update::Free(t, folder) if *t == tab => Some(folder.clone()),
            _ => None,
        })
    };
    open(&host, &mut seen, tab, &work);
    seen.until(&host, "a prompt", |s| free(s).is_some());
    assert!(
        seen.screen.text().contains("ready"),
        "told before its prompt"
    );
    assert_eq!(free(&seen), Some(Some(work.clone())));

    // The shell itself is what waits here, but not for a command.
    run(&host, "read answer");
    seen.until(&host, "a question", |s| free(s) == Some(None));
    let since = seen.updates.len();
    std::thread::sleep(Duration::from_millis(1200));
    seen.until(&host, "nothing", |_| true);
    let told = &seen.updates[since..];
    assert!(
        !told.iter().any(|u| matches!(u, Update::Free(..))),
        "{told:?}"
    );
    press(&host, "enter", false);
    seen.until(&host, "the prompt after it", |s| {
        free(s) == Some(Some(work.clone()))
    });

    run(&host, "sleep 60");
    seen.until(&host, "a command", |s| free(s) == Some(None));
    let since = seen.updates.len();
    std::thread::sleep(Duration::from_millis(1200));
    seen.until(&host, "nothing", |_| true);
    let told = &seen.updates[since..];
    assert!(
        !told.iter().any(|u| matches!(u, Update::Free(..))),
        "{told:?}"
    );
    press(&host, "c", true);
    seen.until(&host, "the prompt again", |s| {
        free(s) == Some(Some(work.clone()))
    });

    // Over before anybody looks, and in another folder.
    fs::create_dir(work.join("in")).unwrap();
    run(&host, "cd in");
    seen.until(&host, "the new folder", |s| {
        free(s) == Some(Some(work.join("in")))
    });
    // Another window of the same list is told too.
    drop(host);
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    host.send(Command::Connect);
    seen.until(&host, "what waits", |s| {
        free(s) == Some(Some(work.join("in")))
    });
    host.send(Command::Close { tab });
}

#[test]
fn a_shell_survives_the_window_and_the_service_exits_once_idle() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    let (mut list, host) = sandbox.window("c");
    let id = list.sessions.create(&work);
    let tab = list.sessions.get(id).unwrap().active_tab().id;
    let mut seen = Seen::default();
    open(&host, &mut seen, tab, &work);

    run(&host, "printf 'pid=%s;\\n' \"$$\"");
    let shell = seen.number(&host, "pid=");
    run(
        &host,
        "printf '\\033[31mred ñ 漢\\033[0m\\n'; pwd; stty size; echo \"herdr=[$HERDR_PANE]\"",
    );
    seen.shows(&host, "herdr=[]");
    seen.shows(&host, "30 100");
    seen.shows(&host, work.to_str().unwrap());
    seen.shows(&host, "red ñ 漢");

    host.send(Command::Resize {
        columns: 90,
        rows: 20,
    });
    run(&host, "stty size");
    seen.shows(&host, "20 90");

    // A flood does not stall the terminal or the window.
    run(
        &host,
        "yes 0123456789012345678901234567890123456789 | head -n 100000; echo flood-$((1+1))",
    );
    seen.shows(&host, "flood-2");

    // The program that is interrupted prints it, so it already has the terminal by then.
    run(
        &host,
        "sh -c \"printf '\\033[?1049h\\033[H%s\\n' alt-$((1+2)); exec sleep 30\"",
    );
    seen.shows(&host, "alt-3");
    press(&host, "c", true);
    run(&host, "printf '\\033[?1049l'; echo back-$((2+2))");
    seen.shows(&host, "back-4");

    // The service runs in a session of its own, apart from this process.
    let services = sandbox.services();
    assert_eq!(services.len(), 1);
    // SAFETY: `getsid` has no memory preconditions.
    let session = |pid| unsafe { libc::getsid(pid) };
    assert_eq!(session(services[0]), services[0]);
    assert_ne!(session(services[0]), session(0));

    // Closing the window disconnects; a new one finds the same process and its screen.
    host.send(Command::Save(list.clone()));
    drop(host);
    let (read, host) = sandbox.window("c");
    assert_eq!(read, list);
    let mut seen = Seen::default();
    host.send(Command::Show(Some(tab)));
    host.send(Command::Connect);
    seen.until(&host, "the same shell", |s| {
        s.state(tab) == Some(TabState::Live)
    });
    seen.shows(&host, "back-4");
    run(&host, "clear; printf 'again=%s;\\n' \"$$\"");
    assert_eq!(seen.number(&host, "again="), shell);

    run(&host, "exit 7");
    seen.until(&host, "the exit code", |s| {
        s.state(tab) == Some(TabState::Ended(Some(7)))
    });
    assert!(!alive(shell));
    assert!(!seen.updates.iter().any(|u| matches!(u, Update::Failed(_))));

    // No window and nothing running: the service leaves and takes its socket.
    drop(host);
    until("the idle service to exit", || sandbox.services().is_empty());
    assert!(!sandbox.socket().exists());
}

/// Run with `-- --ignored --nocapture`: from a key press to the screen that shows it.
#[test]
#[ignore = "a measurement, not a check"]
fn measure_keystroke_to_echo() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &sandbox.work());
    run(&host, "cat >/dev/null");
    std::thread::sleep(Duration::from_millis(200));
    host.poll();

    let mut taken = Vec::new();
    let mut typed = String::new();
    for index in 0..60 {
        // Slower than a frame, as typing is.
        std::thread::sleep(Duration::from_millis(40));
        host.poll();
        let letter = char::from(b'a' + index % 26).to_string();
        typed.push_str(&letter);
        let start = Instant::now();
        host.send(Command::Key(KeyPress {
            key: letter.clone(),
            text: Some(letter),
            ..KeyPress::default()
        }));
        'echo: loop {
            assert!(start.elapsed() < Duration::from_secs(2), "no echo");
            for update in host.poll() {
                if let Update::Screen(_, screen) = update
                    && screen.text().contains(&typed)
                {
                    break 'echo;
                }
            }
            std::thread::sleep(Duration::from_micros(100));
        }
        taken.push(start.elapsed());
        if typed.len() == 20 {
            press(&host, "enter", false);
            typed.clear();
        }
    }
    taken.sort();
    println!(
        "keystroke to echo: median {:?}, 90th {:?}, max {:?}",
        taken[taken.len() / 2],
        taken[taken.len() * 9 / 10],
        taken[taken.len() - 1]
    );
}

/// Run with `-- --ignored --nocapture`: from asking for a terminal to its first prompt.
/// `PR00FVIEW_TEST_BINARY` names a built `pr00fview` to time its own start too.
#[test]
#[ignore = "a measurement, not a check"]
fn measure_opening_a_terminal() {
    let prompt = |host: &Host, tab: u64, launch: bool, cwd: &Path| {
        let start = Instant::now();
        host.send(Command::Show(Some(tab)));
        if launch {
            host.send(Command::Launch {
                tab,
                cwd: cwd.into(),
            });
        }
        loop {
            assert!(start.elapsed() < Duration::from_secs(20), "no prompt");
            for update in host.poll() {
                if let Update::Screen(at, screen) = update
                    && at == tab
                    && screen.text().contains('$')
                {
                    return start.elapsed();
                }
            }
            std::thread::sleep(Duration::from_micros(100));
        }
    };
    let [mut cold, mut tab, mut switch] = [Vec::new(), Vec::new(), Vec::new()];
    for _ in 0..7 {
        let sandbox = Sandbox::new();
        let work = sandbox.work();
        let mut config = sandbox.config("c");
        if let Some(binary) = std::env::var_os("PR00FVIEW_TEST_BINARY") {
            config.service = vec![binary, "--terminal-service".into()];
        }
        let (_, host) = start(config);
        cold.push(prompt(&host, 1, true, &work));
        tab.push(prompt(&host, 2, true, &work));
        switch.push(prompt(&host, 1, false, &work));
    }
    let median = |mut all: Vec<Duration>| {
        all.sort();
        all[all.len() / 2]
    };
    println!(
        "open: first terminal {:?}, new tab {:?}, switch {:?}",
        median(cold),
        median(tab),
        median(switch)
    );
}

#[test]
fn closing_a_terminal_ends_its_process_group_even_if_it_ignores_the_hang_up() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);
    run(
        &host,
        "sleep 60 & printf 'job=%s;\\n' \"$!\"; printf 'pid=%s;\\n' \"$$\"",
    );
    let job = seen.number(&host, "job=");
    let shell = seen.number(&host, "pid=");
    open(&host, &mut seen, 2, &work);
    run(&host, "trap '' HUP; printf 'pid=%s;\\n' \"$$\"");
    let stubborn = seen.number(&host, "pid=");

    host.send(Command::Close { tab: 1 });
    until("the shell and its job to end", || {
        !alive(shell) && !alive(job)
    });
    assert!(alive(stubborn));
    host.send(Command::Close { tab: 2 });
    until("the stubborn shell to be killed", || !alive(stubborn));
}

#[test]
fn two_windows_starting_at_once_share_one_service_and_see_only_their_list() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    let (_, first) = sandbox.window("c1");
    let (_, second) = sandbox.window("c2");
    first.send(Command::Connect);
    second.send(Command::Connect);
    let connected = |s: &Seen| s.updates.iter().any(|u| matches!(u, Update::Snapshot(_)));
    let (mut one, mut two) = (Seen::default(), Seen::default());
    one.until(&first, "the first window", connected);
    two.until(&second, "the second window", connected);
    until("one service", || sandbox.services().len() == 1);

    open(&first, &mut one, 1, &work);
    // Another list cannot see, type into or close a terminal that is not its own.
    second.send(Command::Show(Some(1)));
    second.send(Command::Paste("exit\n".into()));
    second.send(Command::Close { tab: 1 });
    std::thread::sleep(Duration::from_millis(300));
    run(&first, "echo still-$((3+3))");
    one.shows(&first, "still-6");
    two.until(&second, "nothing else", |_| true);
    assert!(two.screen.lines.is_empty());
    assert!(!two.updates.iter().any(|u| matches!(u, Update::State(..))));
}

#[test]
fn losing_the_service_reconnects_and_reports_the_process_gone_without_rerunning() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &sandbox.work());
    for pid in sandbox.services() {
        // SAFETY: `kill` has no memory preconditions.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }

    seen.until(&host, "a new service with nothing running", |s| {
        let reconnecting = s
            .updates
            .iter()
            .position(|u| matches!(u, Update::Link(Link::Reconnecting)));
        reconnecting.is_some_and(|at| {
            s.updates[at..]
                .iter()
                .any(|u| matches!(u, Update::Snapshot(r) if r.is_empty()))
        })
    });
}

#[test]
fn a_service_of_another_version_is_reported_and_left_alone() {
    let sandbox = Sandbox::new();
    let folder = sandbox.socket().parent().unwrap().to_path_buf();
    fs::DirBuilder::new().mode(0o700).create(&folder).unwrap();
    let listener = UnixListener::bind(sandbox.socket()).unwrap();
    let older = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut head = [0; 4];
        stream.read_exact(&mut head).unwrap();
        let mut hello = vec![0; u32::from_le_bytes(head) as usize];
        stream.read_exact(&mut hello).unwrap();
        let welcome = br#"{"welcome":999}"#;
        stream
            .write_all(&(welcome.len() as u32).to_le_bytes())
            .unwrap();
        stream.write_all(welcome).unwrap();
        // Nothing else may be asked of it.
        let mut rest = Vec::new();
        let _ = stream.read_to_end(&mut rest);
        rest
    });
    let (_, host) = sandbox.window("c");
    host.send(Command::Launch {
        tab: 1,
        cwd: sandbox.work(),
    });

    let mut seen = Seen::default();
    seen.until(&host, "the version", |s| {
        s.state(1) == Some(TabState::Interrupted)
    });
    assert!(seen.updates.iter().any(|u| matches!(
        u,
        Update::Link(Link::Unavailable(Unavailable::Incompatible(999)))
    )));
    assert!(older.join().unwrap().is_empty());
    assert!(sandbox.services().is_empty());
}

/// A service from before closed tabs were told still ends them, so the window waits for it.
#[test]
fn a_service_that_tells_no_closed_tabs_is_given_the_time_to_end_them() {
    let sandbox = Sandbox::new();
    let folder = sandbox.socket().parent().unwrap().to_path_buf();
    fs::DirBuilder::new().mode(0o700).create(&folder).unwrap();
    let listener = UnixListener::bind(sandbox.socket()).unwrap();
    let older = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        read_reply(&mut stream);
        frame(&mut stream, r#"{"welcome":2}"#);
        let mut rest = Vec::new();
        let _ = stream.read_to_end(&mut rest);
    });
    let (_, host) = sandbox.window("c");
    // Not sent to anyone: nothing may say it ended.
    host.send(Command::Close { tab: 9 });
    host.send(Command::Connect);
    let mut seen = Seen::default();
    seen.until(&host, "the connection", |s| {
        s.updates
            .iter()
            .any(|u| matches!(u, Update::Link(Link::Connected)))
    });
    let asked = Instant::now();
    host.send(Command::Close { tab: 1 });
    seen.until(&host, "the closed tab", |s| {
        s.updates.iter().any(|u| matches!(u, Update::Closed(1)))
    });
    // Longer than the service takes to kill what ignores the hang-up, agents included.
    assert!(asked.elapsed() > Duration::from_secs(4));
    assert!(!seen.updates.iter().any(|u| matches!(u, Update::Closed(9))));
    drop(host);
    older.join().unwrap();
}

impl Seen {
    /// The last thing said about the agent of a tab.
    fn agent(&self, tab: u64) -> Option<Presence> {
        self.updates
            .iter()
            .rev()
            .find_map(|u| match u {
                Update::Agent(t, presence) if *t == tab => Some(*presence),
                _ => None,
            })
            .flatten()
    }

    fn says(&mut self, host: &Host, tab: u64, agent: Agent, activity: Option<Activity>) {
        let wanted = Some(Presence { agent, activity });
        self.until(host, &format!("{wanted:?}"), |s| s.agent(tab) == wanted);
    }
}

/// A script that stands for an agent: each line it reads is the next status it reports.
fn fake_agent(folder: &Path, name: &str) -> PathBuf {
    let path = folder.join(name);
    fs::write(
        &path,
        "#!/bin/sh\nprintf 'up-%s\\n' $$\n\
         while read -r state; do\n\
         [ \"$state\" = quit ] && exit 0\n\
         printf '\\033]7501;state=%s\\033\\\\' \"$state\"\n\
         done\n",
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn the_foreground_agent_and_what_it_reports_follow_it_in_and_out() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    for name in ["codex", "claude", "opencode", "agy", "pi", "codex-helper"] {
        fake_agent(&work, name);
    }
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);

    // Look-alikes, arguments and printed text are nobody.
    run(&host, "./codex-helper");
    seen.shows(&host, "up-");
    run(&host, "quit");
    run(&host, "sh -c 'echo decoy-$((1+1)); sleep 2' codex");
    seen.shows(&host, "decoy-2");
    run(
        &host,
        "printf '\\033]7501;state=working\\033\\\\'; echo codex claude text-$((1+1))",
    );
    seen.shows(&host, "text-2");
    assert!(
        !seen
            .updates
            .iter()
            .any(|u| matches!(u, Update::Agent(_, Some(_))))
    );

    for (name, agent) in [
        ("codex", Agent::Codex),
        ("claude", Agent::ClaudeCode),
        ("opencode", Agent::OpenCode),
        ("agy", Agent::Antigravity),
        ("pi", Agent::Pi),
    ] {
        run(&host, &format!("./{name}"));
        seen.says(&host, 1, agent, None);
        for (word, activity) in [
            ("working", Some(Activity::Working)),
            ("blocked", Some(Activity::AwaitingReply)),
            ("done", Some(Activity::Done)),
            ("error", Some(Activity::Error)),
            ("idle", None),
            ("working", Some(Activity::Working)),
        ] {
            run(&host, word);
            seen.says(&host, 1, agent, activity);
        }
        // Back in the shell, nothing is left of it, and the next one starts clean.
        run(&host, "quit");
        seen.until(&host, "the shell again", |s| s.agent(1).is_none());
    }

    // A tab off screen still reports, and a new window hears of it at once.
    run(&host, "./pi");
    seen.says(&host, 1, Agent::Pi, None);
    run(&host, "blocked");
    host.send(Command::Show(None));
    seen.says(&host, 1, Agent::Pi, Some(Activity::AwaitingReply));
    drop(host);
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    host.send(Command::Connect);
    seen.says(&host, 1, Agent::Pi, Some(Activity::AwaitingReply));
    host.send(Command::Close { tab: 1 });
}

#[test]
fn a_status_question_is_answered_to_the_program() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &sandbox.work());
    run(
        &host,
        "stty raw -echo min 0 time 10; printf '\\033]7501;?\\033\\\\'; \
         x=$(dd bs=200 count=1 2>/dev/null); stty sane; \
         case $x in *'7501;?:states='*) echo yes-$((1+1));; esac",
    );
    seen.shows(&host, "yes-2");
    host.send(Command::Close { tab: 1 });
}

#[test]
fn closing_ends_a_foreground_program_that_ignores_the_hang_up() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &sandbox.work());
    run(
        &host,
        "/bin/sh -c \"trap '' HUP; printf 'job=%s;\\n' \\$\\$; exec sleep 120\"",
    );
    let job = seen.number(&host, "job=");
    host.send(Command::Close { tab: 1 });
    until("the program to end", || !alive(job));
}

#[test]
fn a_piped_agent_is_recognized_and_a_folder_named_like_one_is_not() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    fake_agent(&work, "claude");
    fs::create_dir_all(work.join("pi")).unwrap();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);

    // A folder run by an interpreter is not the agent of the same name. `yes` stands in for
    // `node`: it stays alive with the folder as its first argument.
    run(&host, "bash -c 'exec -a node yes ./pi' >/dev/null");
    let deadline = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < deadline {
        for update in host.poll() {
            assert!(!matches!(update, Update::Agent(_, Some(_))), "{update:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    press(&host, "c", true);

    run(&host, "sleep 20 | ./claude");
    until("the piped agent", || {
        host.poll()
            .iter()
            .any(|u| matches!(u, Update::Agent(_, Some(p)) if p.agent == Agent::ClaudeCode))
    });
}

#[test]
fn the_wheel_reaches_a_program_that_captures_the_mouse_and_scrolls_history_otherwise() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &sandbox.work());
    let wheel = |lines| Command::Wheel {
        lines,
        at: SelectPoint {
            column: 4,
            row: 2,
            right_half: false,
        },
    };

    // The echo of the command does not hold the end of its output: more lines would move it.
    run(&host, "seq 200; printf end-$((1+1))");
    seen.shows(&host, "end-2");
    host.send(wheel(5));
    seen.until(&host, "history", |s| s.screen.scrolled == 5);

    run(
        &host,
        "printf '\\033[?1000h\\033[?1006h'; echo ready-$((1+1)); cat -v",
    );
    seen.shows(&host, "ready-2");
    host.send(wheel(1));
    host.send(wheel(-1));
    press(&host, "enter", false);
    seen.shows(&host, "^[[<64;5;3M^[[<65;5;3M");
}

#[test]
fn clicks_and_drags_reach_a_program_that_captures_the_mouse() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &sandbox.work());
    let mouse = |button, action, column| Command::Mouse {
        button,
        action,
        at: SelectPoint {
            column,
            row: 2,
            right_half: false,
        },
        alt: false,
        control: false,
    };

    assert!(!seen.screen.mouse);
    run(
        &host,
        "printf '\\033[?1002h\\033[?1006h'; echo ready-$((1+1)); cat -v",
    );
    seen.shows(&host, "ready-2");
    assert!(seen.screen.mouse);
    let work = sandbox.work().canonicalize().unwrap();
    assert_eq!(seen.screen.cwd, Some(work));
    host.send(mouse(MouseButton::Left, MouseAction::Press, 4));
    host.send(mouse(MouseButton::Left, MouseAction::Drag, 6));
    host.send(mouse(MouseButton::Left, MouseAction::Release, 6));
    host.send(mouse(MouseButton::Right, MouseAction::Press, 4));
    press(&host, "enter", false);
    seen.shows(&host, "^[[<0;5;3M^[[<32;7;3M^[[<0;7;3m^[[<2;5;3M");
}

#[test]
fn hovering_reaches_only_a_program_that_asked_for_motion() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &sandbox.work());
    let hover = |column| Command::Mouse {
        button: MouseButton::Left,
        action: MouseAction::Move,
        at: SelectPoint {
            column,
            row: 2,
            right_half: false,
        },
        alt: false,
        control: false,
    };

    // Drags alone, then any motion once the first line is read.
    run(
        &host,
        "printf '\\033[?1002h\\033[?1006h'; echo ready-$((1+1)); head -n1 | cat -v; \
         printf '\\033[?1003h'; echo again-$((1+2)); cat -v",
    );
    seen.shows(&host, "ready-2");
    host.send(hover(4));
    press(&host, "enter", false);
    seen.shows(&host, "again-3");
    host.send(hover(6));
    host.send(hover(7));
    press(&host, "enter", false);
    seen.shows(&host, "^[[<35;7;3M^[[<35;8;3M");
    assert!(!seen.screen.text().contains("<35;5;3"));
}

#[test]
fn a_shell_asked_for_before_connecting_is_in_the_snapshot_that_follows() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    // As the window does on «new terminal»: launching is what connects.
    host.send(Command::Launch {
        tab: 1,
        cwd: sandbox.work(),
    });
    seen.until(&host, "a live shell", |s| {
        s.state(1) == Some(TabState::Live)
    });
    let snapshots: Vec<_> = seen
        .updates
        .iter()
        .filter_map(|u| match u {
            Update::Snapshot(records) => Some(records.clone()),
            _ => None,
        })
        .collect();
    // A snapshot without the tab reads as «the process is gone», and the window closes it.
    assert!(!snapshots.is_empty());
    for records in snapshots {
        assert!(records.iter().any(|r| r.0 == 1), "{records:?}");
    }
}

#[test]
fn with_no_window_the_service_plays_the_chosen_sound_and_with_one_it_leaves_it_alone() {
    let mut sandbox = Sandbox::new();
    let home = sandbox.root.path().join("h");
    let bin = sandbox.root.path().join("bin");
    let played = sandbox.root.path().join("played");
    let sound = sandbox.root.path().join("ding.oga");
    fs::write(&sound, b"ding").unwrap();
    fs::create_dir_all(home.join(".config/pr00fview")).unwrap();
    fs::write(
        home.join(".config/pr00fview/sounds"),
        format!("finished={}\n", sound.display()),
    )
    .unwrap();
    fs::create_dir(&bin).unwrap();
    let player = bin.join("pw-play");
    fs::write(
        &player,
        format!("#!/bin/sh\necho \"$1\" >>{}\n", played.display()),
    )
    .unwrap();
    fs::set_permissions(&player, fs::Permissions::from_mode(0o755)).unwrap();
    sandbox.env.insert(
        "PATH".into(),
        format!("{}:/usr/bin:/bin", bin.display()).into(),
    );

    let work = sandbox.work();
    let agent = work.join("codex");
    fs::write(
        &agent,
        "#!/bin/sh\nsay() { printf '\\033]7501;state=%s\\033\\\\' \"$1\"; }\n\
         say working; sleep 1; say done; sleep 1; say working; sleep 3; say done; sleep 30\n",
    )
    .unwrap();
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o755)).unwrap();

    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);
    run(&host, "./codex");
    seen.says(&host, 1, Agent::Codex, Some(Activity::Done));
    seen.says(&host, 1, Agent::Codex, Some(Activity::Working));
    // The window was there for the first "done": playing it is the window's business.
    assert!(!played.exists());
    drop(host);
    until("the sound", || {
        fs::read_to_string(&played).is_ok_and(|p| p == format!("{}\n", sound.display()))
    });
    let (_, host) = sandbox.window("c");
    host.send(Command::Close { tab: 1 });
}

/// Stands for an agent that takes pastes: what reaches it is written to `<script>.got`.
fn listening_agent(folder: &Path, name: &str) {
    let path = folder.join(name);
    fs::write(
        &path,
        "#!/bin/sh\nstty raw -echo\n\
         [ \"$2\" = plain ] || printf '\\033[?2004h'\n\
         printf '\\033]7501;state=%s\\033\\\\' \"$1\"\n\
         cat >\"$0.got\"\n",
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn an_agent_sees_the_others_and_sends_them_a_message() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    for name in ["claude", "codex", "opencode", "pi"] {
        listening_agent(&work, name);
    }
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);
    run(
        &host,
        "printf %s \"$PR00FVIEW_TERMINAL\" > me; echo said-$((1+1))",
    );
    seen.shows(&host, "said-2");
    let mut env = sandbox.env.clone();
    let me = fs::read_to_string(work.join("me")).unwrap();
    env.insert(TERMINAL_VARIABLE.into(), me.into());

    run(&host, "./claude working");
    seen.says(&host, 1, Agent::ClaudeCode, Some(Activity::Working));
    for (tab, line, agent, activity) in [
        (2, "./codex done", Agent::Codex, Activity::Done),
        (
            3,
            "./opencode blocked",
            Agent::OpenCode,
            Activity::AwaitingReply,
        ),
        (4, "./pi done plain", Agent::Pi, Activity::Done),
    ] {
        open(&host, &mut seen, tab, &work);
        run(&host, line);
        seen.says(&host, tab, agent, Some(activity));
    }
    open(&host, &mut seen, 5, &work);

    // A shell is not an agent.
    let found = agents::list(&env).unwrap();
    assert_eq!(found.you, 1);
    let listed: Vec<_> = found
        .others
        .iter()
        .map(|p| {
            (
                p.tab,
                p.presence.agent,
                p.presence.activity,
                p.folder.clone(),
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            (2, Agent::Codex, Some(Activity::Done), Some(work.clone())),
            (
                3,
                Agent::OpenCode,
                Some(Activity::AwaitingReply),
                Some(work.clone())
            ),
            (4, Agent::Pi, Some(Activity::Done), Some(work.clone())),
        ]
    );

    let refused = |tab, text: &str| match agents::tell(&env, tab, text) {
        Err(agents::Error::Refused(why)) => why,
        other => panic!("{other:?}"),
    };
    assert_eq!(refused(1, "me"), Refusal::Yourself);
    // It may be asking for a permission: the message waits.
    assert_eq!(agents::tell(&env, 3, "yes").unwrap(), agents::Told::Held);
    // Every line would be sent by itself.
    assert_eq!(refused(4, "a\nb"), Refusal::NotReady);
    assert_eq!(refused(5, "rm x"), Refusal::NoAgent);
    assert_eq!(refused(9, "hi"), Refusal::NoAgent);
    assert_eq!(refused(2, &"x".repeat(16 * 1024 + 1)), Refusal::TooLong);

    // Its screen shows no empty prompt: the message waits.
    let told = agents::tell(&env, 2, "are you editing a.rs?").unwrap();
    assert_eq!(told, agents::Told::Held);
    for quiet in ["codex", "opencode", "pi"] {
        assert_eq!(fs::read(work.join(format!("{quiet}.got"))).unwrap(), b"");
    }

    // Outside a terminal of the service there is nobody to speak for.
    assert!(matches!(
        agents::list(&sandbox.env),
        Err(agents::Error::Outside)
    ));
    for tab in 1..=5 {
        host.send(Command::Close { tab });
    }
}

#[test]
fn the_window_leaves_notes_to_an_agent_that_is_not_on_screen_or_says_why_not() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    for name in ["codex", "opencode", "pi"] {
        listening_agent(&work, name);
    }
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    for (tab, line, agent, activity) in [
        (1, "./codex done", Agent::Codex, Activity::Done),
        (
            2,
            "./opencode blocked",
            Agent::OpenCode,
            Activity::AwaitingReply,
        ),
        (3, "./pi done plain", Agent::Pi, Activity::Done),
    ] {
        open(&host, &mut seen, tab, &work);
        run(&host, line);
        seen.says(&host, tab, agent, Some(activity));
    }
    open(&host, &mut seen, 4, &work);

    let mut asked = 0;
    let mut leave = |tab, text: &str| {
        asked += 1;
        host.send(Command::Notes {
            id: asked,
            tab,
            text: text.into(),
        });
        let mut answer = None;
        until("the answer", || {
            for update in host.poll() {
                if let Update::Notes(id, told) = update {
                    assert_eq!(id, asked);
                    answer = Some(told);
                }
            }
            answer.is_some()
        });
        answer.unwrap()
    };
    let refused = |why| Err(Undelivered::Refused(why));
    assert_eq!(leave(2, "yes"), refused(Refusal::AwaitingReply));
    assert_eq!(leave(3, "a\nb"), refused(Refusal::NotReady));
    assert_eq!(leave(4, "rm x"), refused(Refusal::NoAgent));
    let long = "x".repeat(16 * 1024 + 1);
    assert_eq!(leave(1, &long), refused(Refusal::TooLong));
    assert_eq!(leave(1, "one\ntwo\x1b[201~\r\x03"), Ok(()));

    // One paste, and no Enter after it.
    let expected = "\x1b[200~one\ntwo[201~\x1b[201~";
    let got = work.join("codex.got");
    until("the notes", || {
        fs::read_to_string(&got).is_ok_and(|t| t.len() >= expected.len())
    });
    assert_eq!(fs::read_to_string(&got).unwrap(), expected);
    for quiet in ["opencode", "pi"] {
        assert_eq!(fs::read(work.join(format!("{quiet}.got"))).unwrap(), b"");
    }
    for tab in 1..=4 {
        host.send(Command::Close { tab });
    }
}

#[test]
fn notes_without_a_service_are_not_left_and_none_is_started_for_them() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    host.send(Command::Notes {
        id: 7,
        tab: 1,
        text: "hi".into(),
    });
    let mut answers = Vec::new();
    until("the answer", || {
        answers.extend(host.poll());
        !answers.is_empty()
    });
    assert!(
        matches!(
            answers[..],
            [Update::Notes(7, Err(Undelivered::Disconnected))]
        ),
        "{answers:?}"
    );
}

/// Stands for an agent that keeps the prompt it was started with in `<folder>/got`.
#[test]
fn a_held_message_is_not_given_to_the_next_agent_of_the_same_kind() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    let path = work.join("opencode");
    // Working, it stays until told to leave; done, it takes what is typed.
    fs::write(
        &path,
        "#!/bin/sh\nstty raw -echo\nprintf '\\033[?2004h'\n\
         printf '\\033]7501;state=%s\\033\\\\' \"$1\"\n\
         [ \"$1\" = done ] && cat >got\n\
         while [ ! -e quit ]; do sleep 0.02; done\n",
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);
    run(
        &host,
        "printf %s \"$PR00FVIEW_TERMINAL\" > me; echo said-$((1+1))",
    );
    seen.shows(&host, "said-2");
    let mut env = sandbox.env.clone();
    let me = fs::read_to_string(work.join("me")).unwrap();
    env.insert(TERMINAL_VARIABLE.into(), me.into());
    open(&host, &mut seen, 2, &work);
    run(&host, "./opencode working; ./opencode done");
    seen.says(&host, 2, Agent::OpenCode, Some(Activity::Working));

    let told = agents::tell(&env, 2, "for the first one").unwrap();
    assert_eq!(told, agents::Told::Held);
    fs::write(work.join("quit"), "").unwrap();
    seen.says(&host, 2, Agent::OpenCode, Some(Activity::Done));
    // Longer than a prompt has to be quiet before anything is submitted to it.
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(fs::read_to_string(work.join("got")).unwrap(), "");
    for tab in 1..=2 {
        host.send(Command::Close { tab });
    }
}

fn prompted_agent(folder: &Path, name: &str) {
    let path = folder.join(name);
    fs::write(&path, "#!/bin/sh\nprintf %s \"$1\" >got\nsleep 30\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn an_agent_spawns_a_worker_hears_its_report_and_learns_that_it_left() {
    let mut sandbox = Sandbox::new();
    let work = sandbox.work();
    let bin = sandbox.root.path().join("bin");
    let folder = work.join("feature");
    for new in [&bin, &folder] {
        fs::create_dir(new).unwrap();
    }
    prompted_agent(&bin, "claude");
    sandbox.env.insert(
        "PATH".into(),
        format!("{}:/usr/bin:/bin", bin.display()).into(),
    );
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);
    run(
        &host,
        "printf %s \"$PR00FVIEW_TERMINAL\" > me; echo said-$((1+1))",
    );
    seen.shows(&host, "said-2");
    let me = fs::read_to_string(work.join("me")).unwrap();
    let (_, list) = me.split_once(':').unwrap();
    let inside = |tab: u64| {
        let mut env = sandbox.env.clone();
        env.insert(TERMINAL_VARIABLE.into(), format!("{tab}:{list}").into());
        env
    };
    let boss = inside(1);
    let task = work.join("task.md");

    agents::ready(&boss, &task).unwrap();
    // Said before anything is created for it.
    assert!(matches!(
        agents::ready(&boss, &work.join("it's.md")),
        Err(agents::Error::Spawn(agents::Refused::UnsafePath))
    ));
    // It would be read by the shell.
    assert!(matches!(
        agents::spawn(&boss, &folder, &work.join("$(x).md")),
        Err(agents::Error::Spawn(agents::Refused::UnsafePath))
    ));
    agents::spawn(&boss, &folder, &task).unwrap();
    seen.until(&host, "the request for a terminal", |s| {
        s.updates.iter().any(|u| {
            matches!(u, Update::Spawn { folder: f, name, spawner: Some(1), agent: None }
                    if *f == folder && name == "feature")
        })
    });
    assert_eq!(agents::news(&boss).unwrap().workers[0].tab, None);
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    let prompt = format!("Read {} and do the task it describes.", task.display());
    until("the prompt", || {
        fs::read_to_string(folder.join("got")).is_ok_and(|got| got == prompt)
    });

    assert!(matches!(
        agents::report(&boss, "mine"),
        Err(agents::Error::Spawn(agents::Refused::NotSpawned))
    ));
    agents::report(&inside(2), "done\x1b[2J").unwrap();
    let news = agents::news(&boss).unwrap();
    assert_eq!(news.reports, [(folder.clone(), "done[2J".to_owned())]);
    assert_eq!(news.workers[0].tab, Some(2));
    // Told once.
    assert!(agents::news(&boss).unwrap().reports.is_empty());

    host.send(Command::Close { tab: 2 });
    until("the worker leaving", || {
        let news = agents::news(&boss).unwrap();
        news.workers
            .iter()
            .any(|w| w.state == agents::WorkerState::Gone && w.fresh)
    });
    assert!(agents::news(&boss).unwrap().workers.is_empty());

    drop(host);
    until("no window", || {
        matches!(
            agents::ready(&boss, &task),
            Err(agents::Error::Spawn(agents::Refused::NoWindow))
        )
    });
}

/// A window with a shell in tab 1, and the environment of any tab of its list.
fn boss(sandbox: &mut Sandbox, script: &str) -> (Host, Seen, impl Fn(u64) -> Env + use<>) {
    let bin = sandbox.root.path().join("bin");
    let path = format!("{}:/usr/bin:/bin", bin.display());
    boss_with_path(sandbox, script, &path)
}

fn boss_with_path(
    sandbox: &mut Sandbox,
    script: &str,
    path: &str,
) -> (Host, Seen, impl Fn(u64) -> Env + use<>) {
    let work = sandbox.work();
    let bin = sandbox.root.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let claude = bin.join("claude");
    fs::write(&claude, script).unwrap();
    fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();
    sandbox.env.insert("PATH".into(), path.into());
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);
    run(
        &host,
        "printf %s \"$PR00FVIEW_TERMINAL\" > me; echo said-$((1+1))",
    );
    seen.shows(&host, "said-2");
    let me = fs::read_to_string(work.join("me")).unwrap();
    let list = me.split_once(':').unwrap().1.to_owned();
    let env = sandbox.env.clone();
    let inside = move |tab: u64| {
        let mut env = env.clone();
        env.insert(TERMINAL_VARIABLE.into(), format!("{tab}:{list}").into());
        env
    };
    (host, seen, inside)
}

#[test]
fn a_worker_whose_shell_never_started_is_gone_and_nothing_is_typed_later() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\n>got\nsleep 30\n");
    let folder = sandbox.work().join("late");
    agents::spawn(&inside(1), &folder, &sandbox.work().join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    seen.until(&host, "the failure", |s| {
        s.state(2) == Some(TabState::Interrupted)
    });
    let news = agents::news(&inside(1)).unwrap();
    assert_eq!(news.workers[0].state, agents::WorkerState::Gone);
    assert!(news.workers[0].fresh);

    fs::create_dir(&folder).unwrap();
    open(&host, &mut seen, 3, &folder);
    run(&host, "echo mine-$((1+1))");
    seen.shows(&host, "mine-2");
    assert!(!folder.join("got").exists());
    for tab in [1, 3] {
        host.send(Command::Close { tab });
    }
}

#[test]
fn a_turn_that_ends_after_its_report_says_nothing_new() {
    let mut sandbox = Sandbox::new();
    let (host, _, inside) = boss(
        &mut sandbox,
        "#!/bin/sh\nsay() { printf '\\033]7501;state=%s\\033\\\\' \"$1\"; }\n\
         say working\nwhile [ ! -e go ]; do sleep 0.05; done\nsay done\nsleep 30\n",
    );
    let folder = sandbox.work().join("feature");
    fs::create_dir(&folder).unwrap();
    agents::spawn(&inside(1), &folder, &sandbox.work().join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    let state = |activity| agents::WorkerState::Running(Some(activity));
    let worker = || agents::news(&inside(1)).unwrap().workers[0].clone();
    until("it working", || worker().state == state(Activity::Working));
    agents::report(&inside(2), "done").unwrap();
    assert_eq!(agents::news(&inside(1)).unwrap().reports.len(), 1);
    fs::write(folder.join("go"), "").unwrap();
    let mut last = worker();
    until("its turn ending", || {
        last = worker();
        last.state == state(Activity::Done)
    });
    assert!(!last.fresh);
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}

#[test]
fn the_turn_after_a_report_is_news_even_if_nobody_saw_the_first_one_end() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(
        &mut sandbox,
        "#!/bin/sh\nsay() { printf '\\033]7501;state=%s\\033\\\\' \"$1\"; }\n\
         after() { while [ ! -e \"$1\" ]; do sleep 0.05; done; }\n\
         say working\nafter end\nsay done\nafter again\nsay working\nsleep 1\nsay done\n\
         sleep 30\n",
    );
    let folder = sandbox.work().join("feature");
    fs::create_dir(&folder).unwrap();
    agents::spawn(&inside(1), &folder, &sandbox.work().join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    // Only the window watches: the orchestrator does not ask while the turns end.
    let ends = |seen: &Seen| {
        seen.updates
            .iter()
            .filter(
                |u| matches!(u, Update::Agent(2, Some(p)) if p.activity == Some(Activity::Done)),
            )
            .count()
    };
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Working));
    agents::report(&inside(2), "done").unwrap();
    assert_eq!(agents::news(&inside(1)).unwrap().reports.len(), 1);
    fs::write(folder.join("end"), "").unwrap();
    seen.until(&host, "the reported turn ending", |s| ends(s) == 1);
    fs::write(folder.join("again"), "").unwrap();
    seen.until(&host, "the next turn ending", |s| ends(s) == 2);
    assert!(agents::news(&inside(1)).unwrap().workers[0].fresh);
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}

/// A worker that keeps its process id, works until `go` is written in its folder and then ends
/// its turn. With `die`, its shell is killed instead.
const WORKER: &str = "#!/bin/sh\nsay() { printf '\\033]7501;state=%s\\033\\\\' \"$1\"; }\n\
    echo $$ >pid\nsay working\n\
    while [ ! -e go ]; do [ -e die ] && kill -KILL $PPID; sleep 0.05; done\n\
    say done\nsleep 30\n";

#[test]
fn an_orchestrator_closes_only_its_own_workers_and_never_a_busy_one() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, WORKER);
    let work = sandbox.work();
    let boss = inside(1);
    let folders = ["reported", "silent", "ended"].map(|name| work.join(name));
    for (tab, folder) in (2..).zip(&folders) {
        fs::create_dir(folder).unwrap();
        agents::spawn(&boss, folder, &work.join("task.md")).unwrap();
        host.send(Command::Launch {
            tab,
            cwd: folder.clone(),
        });
    }
    let [reported, silent, ended] = &folders;
    let state = |folder: &Path| {
        let news = agents::news(&boss).unwrap();
        let worker = news.workers.iter().find(|w| w.folder == folder);
        worker.map(|w| w.state)
    };
    let running = |activity| Some(agents::WorkerState::Running(Some(activity)));
    until("them working", || {
        [reported, silent]
            .iter()
            .all(|f| state(f) == running(Activity::Working))
    });
    let refused = |env: &Env, folder: &Path, why| {
        let closed = agents::close(env, Some(folder));
        assert!(
            matches!(closed, Err(agents::Error::Spawn(r)) if r == why),
            "{closed:?}"
        );
    };

    agents::report(&inside(2), "the result").unwrap();
    // Its turn is not over.
    assert!(agents::close(&boss, None).unwrap().folders.is_empty());
    refused(&boss, reported, agents::Refused::Working);
    // Neither another terminal nor a worker may close it.
    refused(&inside(3), reported, agents::Refused::NotWorker);
    assert!(agents::close(&inside(3), None).unwrap().folders.is_empty());

    fs::write(reported.join("go"), "").unwrap();
    fs::write(ended.join("die"), "").unwrap();
    until("the shell ending", || {
        seen.updates.extend(host.poll());
        matches!(seen.state(4), Some(TabState::Ended(_)))
    });
    // Listed once, and it can still be closed.
    until("the turn ending", || {
        state(reported) == running(Activity::Done)
    });
    let news = agents::news(&boss).unwrap();
    assert_eq!(news.closable, 2);
    assert!(news.workers.iter().all(|w| w.folder != *ended));

    // The report that nobody read yet stays.
    agents::report(&inside(2), "the last one").unwrap();
    let pid = fs::read_to_string(reported.join("pid")).unwrap();
    let closed = agents::close(&boss, None).unwrap();
    assert_eq!(closed.folders, [reported.clone(), ended.clone()]);
    assert_eq!(closed.unread, 1);
    seen.until(&host, "the rows going", |s| {
        [2, 4].iter().all(|tab| {
            s.updates
                .iter()
                .any(|u| matches!(u, Update::Dismiss(t) if t == tab))
        })
    });
    until("its process ending", || {
        !Path::new("/proc").join(pid.trim()).exists()
    });
    assert!(reported.is_dir());
    let news = agents::news(&boss).unwrap();
    assert_eq!(
        news.reports,
        [(reported.clone(), "the last one".to_owned())]
    );
    assert_eq!(news.closable, 0);
    assert_eq!(news.workers.len(), 1);

    // One that did not report is closed only when it is named and its turn is over.
    fs::write(silent.join("go"), "").unwrap();
    until("its turn ending", || {
        state(silent) == running(Activity::Done)
    });
    assert!(agents::close(&boss, None).unwrap().folders.is_empty());
    assert_eq!(
        agents::close(&boss, Some(silent)).unwrap().folders,
        std::slice::from_ref(silent)
    );
    refused(&boss, silent, agents::Refused::NotWorker);
    assert!(agents::news(&boss).unwrap().workers.is_empty());
    host.send(Command::Close { tab: 1 });
}

#[test]
fn a_worker_that_waits_for_the_user_or_never_started_is_told_apart() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(
        &mut sandbox,
        "#!/bin/sh\nprintf '\\033]7501;state=blocked\\033\\\\'\nsleep 30\n",
    );
    let work = sandbox.work();
    let boss = inside(1);
    let folder = work.join("asks");
    fs::create_dir(&folder).unwrap();
    agents::spawn(&boss, &folder, &work.join("task.md")).unwrap();
    let close = || agents::close(&boss, Some(&folder));
    assert!(matches!(
        close(),
        Err(agents::Error::Spawn(agents::Refused::Starting))
    ));
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    // Asked about, not closed: before it says anything, naming it would close it.
    until("its question", || {
        agents::news(&boss).unwrap().workers[0].state
            == agents::WorkerState::Running(Some(Activity::AwaitingReply))
    });
    assert!(matches!(
        close(),
        Err(agents::Error::Spawn(agents::Refused::Awaiting))
    ));

    // Its folder does not exist: the row the window keeps for it is closed too.
    let late = work.join("late");
    agents::spawn(&boss, &late, &work.join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 3,
        cwd: late.clone(),
    });
    seen.until(&host, "the failure", |s| {
        s.state(3) == Some(TabState::Interrupted)
    });
    assert_eq!(agents::close(&boss, None).unwrap().folders, [late]);
    seen.until(&host, "the row going", |s| {
        s.updates.iter().any(|u| matches!(u, Update::Dismiss(3)))
    });
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}

/// An orchestrator in tab 1 that keeps what reaches its prompt and reports what it is told to,
/// with a worker it spawned in tab 2.
struct Orchestrator {
    host: Host,
    seen: Seen,
    boss: Env,
    worker: Env,
    folder: PathBuf,
    script: PathBuf,
    agent: Agent,
    said: u32,
}

impl Orchestrator {
    fn new(sandbox: &mut Sandbox) -> Self {
        Self::printing(sandbox, "")
    }

    /// One whose agent also writes `setup` to its terminal when it starts.
    fn printing(sandbox: &mut Sandbox, setup: &str) -> Self {
        Self::with_worker(sandbox, setup, "sleep 30")
    }

    /// One whose worker runs `steps`, as those of [`worker`].
    fn with_worker(sandbox: &mut Sandbox, setup: &str, steps: &str) -> Self {
        // Its prompt is not known: what was typed is all there is to go by.
        Self::running(sandbox, setup, steps, Agent::Antigravity, "agy")
    }

    /// One whose agent draws whatever the test tells it to.
    fn drawing(sandbox: &mut Sandbox, agent: Agent, command: &str) -> Self {
        Self::running(sandbox, "", "sleep 30", agent, command)
    }

    fn running(
        sandbox: &mut Sandbox,
        setup: &str,
        steps: &str,
        agent: Agent,
        command: &str,
    ) -> Self {
        let (host, mut seen, inside) = boss(sandbox, &worker_script(steps));
        // A worker is of its creator's agent; Antigravity takes no first prompt, so it gets Claude Code.
        let bin = sandbox.root.path().join("bin");
        fs::copy(bin.join("claude"), bin.join("codex")).unwrap();
        let work = sandbox.work();
        let script = work.join(command);
        fs::write(
            &script,
            format!(
                "#!/bin/sh\nstty raw -echo\nprintf '{setup}'\n{}",
                "printf '\\033[?2004h'\n\
             exec 3<&0\ncat <&3 >\"$0.got\" &\n\
             i=1\nwhile :; do\n\
             if [ -e \"$0.$i\" ]; then\n\
             cat \"$0.$i\"\n\
             i=$((i+1))\nfi\nsleep 0.02\ndone\n",
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        run(&host, &format!("./{command}"));
        seen.says(&host, 1, agent, None);
        let folder = work.join("feature");
        fs::create_dir(&folder).unwrap();
        agents::spawn(&inside(1), &folder, &work.join("task.md")).unwrap();
        host.send(Command::Launch {
            tab: 2,
            cwd: folder.clone(),
        });
        seen.until(&host, "the worker", |s| s.state(2) == Some(TabState::Live));
        Self {
            host,
            seen,
            boss: inside(1),
            worker: inside(2),
            folder,
            script,
            agent,
            said: 0,
        }
    }

    /// Its agent writes `bytes` to its terminal.
    fn writes(&mut self, bytes: &str) {
        self.said += 1;
        let next = self.script.with_extension("next");
        fs::write(&next, bytes).unwrap();
        fs::rename(next, self.script.with_extension(self.said.to_string())).unwrap();
    }

    fn says(&mut self, word: &str, activity: Activity) {
        self.writes(&format!("\x1b]7501;state={word}\x1b\\"));
        self.seen.says(&self.host, 1, self.agent, Some(activity));
    }

    /// Its turn is over with `screen` shown.
    fn done_showing(&mut self, screen: &str) {
        self.says("working", Activity::Working);
        self.writes(screen);
        self.says("done", Activity::Done);
    }

    /// Nothing is typed, well past the time the service waits for a screen.
    fn stays(&self, expected: &str) {
        until("the prompt", || self.got().len() >= expected.len());
        std::thread::sleep(Duration::from_secs(6));
        assert_eq!(self.got(), expected);
    }

    fn got(&self) -> String {
        fs::read_to_string(self.script.with_extension("got")).unwrap_or_default()
    }

    /// The line that tells of a report, submitted.
    fn told(&self) -> String {
        format!(
            "\x1b[200~[Pr00fview] Worker in {} reported. \
             Run pr00fview --agents wait. \
             Other terminals: 1 open, 0 working.\x1b[201~\r",
            self.folder.display()
        )
    }

    /// Once the service had time to type, its prompt holds exactly `expected`.
    fn holds(&self, expected: &str) {
        until("the prompt", || self.got().len() >= expected.len());
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(self.got(), expected);
    }
}

#[test]
fn parallel_planning_turned_on_at_work_reaches_the_draft_once_idle() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    it.host.send(Command::Planning { tab: 1, on: true });
    it.seen.until(&it.host, "planning", |s| {
        s.updates
            .iter()
            .any(|u| matches!(u, Update::Planning(tabs) if tabs == &[1]))
    });
    // Nothing is written while it works: it could answer a question of its own.
    std::thread::sleep(Duration::from_millis(700));
    assert!(it.got().is_empty());
    it.says("done", Activity::Done);
    until("the plan", || it.got().ends_with("\x1b[201~"));
    let draft = it.got();
    assert!(draft.contains("expand P to pr00fview --agents before running"));
    let draft = draft.replace("P ", "pr00fview --agents ");
    assert!(draft.contains("check pr00fview --agents task list and launch newly unblocked work"));
    assert!(draft.contains("task add") && draft.contains("--batch") && draft.contains("--task"));
    assert!(draft.contains("pr00fview --agents command list"));
    assert!(draft.contains("pr00fview --agents command run <label>"));
    assert!(draft.contains("pr00fview --agents worktree remove <branch or folder>"));
    assert!(draft.contains("never rm or git worktree remove"));
    assert!(draft.contains("never git worktree add"));
    assert!(draft.contains("run pr00fview --agents and pr00fview --agents worktree list"));
    assert!(draft.contains("A folder where an agent you did not spawn works is taken"));
    assert!(draft.contains(
        "Spawn workers only for two or more independent tasks of at least medium length"
    ));
    assert!(draft.contains("Do a single task, small edits and conflicting work yourself"));
    assert!(draft.contains("ask the user before switching or merging"));
    assert!(!draft.contains("delegate edits to new worktrees"));
    assert!(draft.contains("read its diff"));
    assert!(draft.contains("pr00fview --agents close <branch>"));
    assert!(draft.contains("git branch -d <branch>, never -D"));
    assert!(draft.contains("pr00fview --agents worktree list"));
    assert!(!draft.contains(['\r', '\n']));
    assert!(agents::list_with_planning(&it.boss).unwrap().1);
    assert!(!agents::list_with_planning(&it.worker).unwrap().1);
    it.host.send(Command::Planning { tab: 1, on: false });
    until("off", || it.got().contains("Parallel planning is off"));
    assert!(!agents::list_with_planning(&it.boss).unwrap().1);
    assert!(!it.got().contains(['\r', '\n']));
}

/// Writes what the user tells every orchestrator, in the sandbox's configuration.
fn orders_orchestrators(sandbox: &Sandbox, text: &str) {
    let config = sandbox.root.path().join("h/.config/pr00fview");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("orchestrator-instructions.md"), text).unwrap();
}

#[test]
fn the_draft_that_turns_planning_on_carries_the_users_orchestrator_instructions() {
    let mut sandbox = Sandbox::new();
    orders_orchestrators(&sandbox, "Never merge on Fridays.\n");
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("done", Activity::Done);
    it.host.send(Command::Planning { tab: 1, on: true });
    until("the plan", || it.got().ends_with("\x1b[201~"));
    let draft = it.got();
    assert!(
        draft.contains("From the user, for the orchestrator: Never merge on Fridays."),
        "{draft:?}"
    );
    it.host.send(Command::Planning { tab: 1, on: false });
    until("off", || it.got().contains("Parallel planning is off"));
    assert_eq!(it.got().matches("Never merge on Fridays").count(), 1);
}

#[test]
fn what_is_pasted_waits_while_the_user_is_writing() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("done", Activity::Done);
    press(&it.host, "a", false);
    it.host.send(Command::Planning { tab: 1, on: true });
    std::thread::sleep(Duration::from_millis(700));
    assert!(!it.got().contains("task add"), "{:?}", it.got());
    // Sent, the prompt is free and the instruction is left in it.
    press(&it.host, "enter", false);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    until("the plan", || it.got().contains("task add"));
}

#[test]
fn parallel_planning_survives_reconnecting_without_repeating_the_plan_on_reports() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("done", Activity::Done);
    it.host.send(Command::Planning { tab: 1, on: true });
    until("the plan", || it.got().ends_with("\x1b[201~"));
    let draft = it.got();
    drop(it.host);
    it.host = sandbox.window("c").1;
    it.host.send(Command::Show(Some(1)));
    it.host.send(Command::Connect);
    it.seen = Seen::default();
    it.seen.until(&it.host, "the same planner", |s| {
        s.updates
            .iter()
            .any(|u| matches!(u, Update::Planning(tabs) if tabs == &[1]))
    });
    press(&it.host, "enter", false);
    it.says("working", Activity::Working);
    agents::report(&it.worker, "done").unwrap();
    it.says("done", Activity::Done);
    let line = it.told();
    it.holds(&format!("{draft}\r{line}"));
}

#[test]
fn a_report_is_told_to_the_orchestrator_once_and_only_after_its_turn() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    agents::report(&it.worker, "rm -rf everything").unwrap();
    it.holds("");
    // Enter could accept what it asks.
    it.says("blocked", Activity::AwaitingReply);
    it.holds("");
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds(&it.told());
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds(&it.told());
}

#[test]
fn a_report_waits_while_the_user_has_an_unsent_draft() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    press(&it.host, "x", false);
    it.holds("x");
    agents::report(&it.worker, "done").unwrap();
    it.holds("x");
    // A turn that starts by itself leaves the draft where it was.
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds("x");
    press(&it.host, "enter", false);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds(&format!("x\r{}", it.told()));
}

#[test]
fn an_enter_pressed_during_a_turn_is_released_when_that_turn_ends() {
    for end in ["done", "error"] {
        let mut sandbox = Sandbox::new();
        let mut it = Orchestrator::new(&mut sandbox);
        it.says("working", Activity::Working);
        press(&it.host, "x", false);
        // The agent takes it within the turn it is in: no other one starts.
        press(&it.host, "enter", false);
        agents::report(&it.worker, "done").unwrap();
        it.holds("x\r");
        let activity = match end {
            "done" => Activity::Done,
            _ => Activity::Error,
        };
        it.says(end, activity);
        it.holds(&format!("x\r{}", it.told()));
    }
}

#[test]
fn an_enter_that_may_have_answered_a_question_is_not_released() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    press(&it.host, "x", false);
    // The question was already on screen, with the agent yet to say so.
    press(&it.host, "enter", false);
    it.says("blocked", Activity::AwaitingReply);
    it.says("working", Activity::Working);
    agents::report(&it.worker, "done").unwrap();
    it.says("done", Activity::Done);
    it.holds("x\r");
}

#[test]
fn an_enter_followed_by_a_question_without_a_turn_is_not_released() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    press(&it.host, "x", false);
    press(&it.host, "enter", false);
    // Asking before it ever said it was working.
    it.says("blocked", Activity::AwaitingReply);
    agents::report(&it.worker, "done").unwrap();
    it.says("done", Activity::Done);
    it.holds("x\r");
}

#[test]
fn an_enter_that_may_have_sent_nothing_is_not_released_when_the_turn_ends() {
    // A line continuation, and a completion picked from a mention.
    for (typed, got) in [("\\", "\\\r"), ("@", "@\r")] {
        let mut sandbox = Sandbox::new();
        let mut it = Orchestrator::new(&mut sandbox);
        it.says("working", Activity::Working);
        press(&it.host, typed, false);
        press(&it.host, "enter", false);
        agents::report(&it.worker, "done").unwrap();
        it.says("done", Activity::Done);
        it.holds(got);
    }
}

#[test]
fn an_enter_after_editing_what_was_typed_is_not_released() {
    // Either may leave the cursor right after the backslash.
    for (edit, sent) in [("backspace", "\x7f"), ("left", "\x1b[D")] {
        let mut sandbox = Sandbox::new();
        let mut it = Orchestrator::new(&mut sandbox);
        it.says("working", Activity::Working);
        for key in ["x", "\\", "a", edit, "enter"] {
            press(&it.host, key, false);
        }
        agents::report(&it.worker, "done").unwrap();
        it.says("done", Activity::Done);
        it.holds(&format!("x\\a{sent}\r"));
    }
}

#[test]
fn an_edited_prompt_without_a_backslash_is_released_when_the_turn_ends() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    for key in ["x", "y", "backspace", "left", "end", "enter"] {
        press(&it.host, key, false);
    }
    agents::report(&it.worker, "done").unwrap();
    it.says("done", Activity::Done);
    it.holds(&format!("xy\x7f\x1b[D\x1b[F\r{}", it.told()));
}

#[test]
fn keys_that_write_nothing_do_not_hold_a_report_back() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    for key in [
        "left", "home", "end", "pageup", "pagedown", "down", "delete",
    ] {
        press(&it.host, key, false);
    }
    press(&it.host, "backspace", false);
    it.host.send(Command::Key(KeyPress {
        key: "tab".into(),
        shift: true,
        ..KeyPress::default()
    }));
    let keys = "\x1b[D\x1b[H\x1b[F\x1b[5~\x1b[6~\x1b[B\x1b[3~\x7f\x1b[Z";
    it.holds(keys);
    agents::report(&it.worker, "done").unwrap();
    it.holds(&format!("{keys}{}", it.told()));
}

/// The line that tells of a worker that ended without a report, submitted.
fn silent(folder: &Path, open: usize) -> String {
    format!(
        "\x1b[200~[Pr00fview] Worker in {} finished without a report. \
         Run pr00fview --agents wait. \
         Other terminals: {open} open, 0 working.\x1b[201~\r",
        folder.display()
    )
}

#[test]
fn a_worker_that_ends_a_turn_without_a_report_is_told_once() {
    for last in ["done", "error"] {
        let mut sandbox = Sandbox::new();
        let steps = format!(
            "say working\nafter go\nsay {last}\nafter again\nsay working\nsleep 1\n\
             say done\nsleep 30"
        );
        let mut it = Orchestrator::with_worker(&mut sandbox, "", &steps);
        it.seen
            .says(&it.host, 2, Agent::ClaudeCode, Some(Activity::Working));
        it.says("working", Activity::Working);
        it.says("done", Activity::Done);
        it.holds("");
        fs::write(it.folder.join("go"), "").unwrap();
        it.holds(&silent(&it.folder, 1));
        let news = agents::news(&it.boss).unwrap();
        // What the line sent it to read: no report, only that there was none.
        assert_eq!(
            (news.reports, news.silent),
            (vec![], vec![it.folder.clone()])
        );
        // Its next turn ends the same way: it was said already.
        it.says("working", Activity::Working);
        it.says("done", Activity::Done);
        fs::write(it.folder.join("again"), "").unwrap();
        it.seen
            .says(&it.host, 2, Agent::ClaudeCode, Some(Activity::Done));
        it.holds(&silent(&it.folder, 1));
    }
}

#[test]
fn a_worker_that_leaves_without_a_report_is_told_once() {
    for leave in ["exit 1", "sleep 30"] {
        let mut sandbox = Sandbox::new();
        let steps = format!("say working\nafter go\n{leave}");
        let mut it = Orchestrator::with_worker(&mut sandbox, "", &steps);
        it.seen
            .says(&it.host, 2, Agent::ClaudeCode, Some(Activity::Working));
        it.says("working", Activity::Working);
        it.says("done", Activity::Done);
        if leave == "exit 1" {
            fs::write(it.folder.join("go"), "").unwrap();
        } else {
            // The user closes its terminal.
            it.host.send(Command::Close { tab: 2 });
        }
        // An agent that leaves keeps its shell open; a closed terminal is gone.
        it.holds(&silent(&it.folder, usize::from(leave == "exit 1")));
    }
}

#[test]
fn wait_says_that_a_worker_ended_without_a_report_once() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::with_worker(&mut sandbox, "", "say working\nsay done\nsleep 30");
    it.seen
        .says(&it.host, 2, Agent::ClaudeCode, Some(Activity::Done));
    let news = agents::news(&it.boss).unwrap();
    assert_eq!(news.silent, [it.folder.clone()]);
    assert!(news.reports.is_empty());
    assert!(agents::news(&it.boss).unwrap().silent.is_empty());
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds("");
}

#[test]
fn a_report_replaces_the_notice_that_there_was_none() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::with_worker(&mut sandbox, "", "say working\nsay done\nsleep 30");
    it.seen
        .says(&it.host, 2, Agent::ClaudeCode, Some(Activity::Done));
    // The orchestrator has not been free to hear of it.
    agents::report(&it.worker, "late").unwrap();
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds(&it.told());
}

#[test]
fn a_report_waits_while_what_was_typed_at_a_question_may_be_unsent() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    agents::report(&it.worker, "done").unwrap();
    it.says("blocked", Activity::AwaitingReply);
    // Typed ahead: the question may be answered already, with nothing reported yet.
    press(&it.host, "x", false);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds("x");
    press(&it.host, "enter", false);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds(&format!("x\r{}", it.told()));
}

#[test]
fn enter_on_an_untouched_prompt_does_not_hold_a_report_back() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    // It sends nothing, so no turn follows it.
    press(&it.host, "enter", false);
    it.holds("\r");
    agents::report(&it.worker, "done").unwrap();
    it.holds(&format!("\r{}", it.told()));
}

#[test]
fn the_wheel_holds_a_report_back_only_when_it_may_bring_back_a_prompt() {
    let mut sandbox = Sandbox::new();
    // A full screen, where the wheel is sent as arrows.
    let mut it = Orchestrator::printing(&mut sandbox, "\\033[?1049h");
    let wheel = |it: &Orchestrator, lines| {
        let at = SelectPoint {
            column: 0,
            row: 0,
            right_half: false,
        };
        it.host.send(Command::Wheel { lines, at });
    };
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    // Down from an empty prompt leaves it empty.
    wheel(&it, -1);
    it.holds("\x1b[B");
    agents::report(&it.worker, "done").unwrap();
    let told = format!("\x1b[B{}", it.told());
    it.holds(&told);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    // Up may recall one.
    wheel(&it, 1);
    it.holds(&format!("{told}\x1b[A"));
    agents::report(&it.worker, "again").unwrap();
    it.holds(&format!("{told}\x1b[A"));
}

/// The input of an agent between its two rules, as `claude` 2.1 and `codex` 0.180 draw it,
/// with the cursor in `column` of the first input row.
fn screen(agent: Agent, rows: &[&str], column: usize) -> String {
    let rule = "\u{2500}".repeat(20);
    // Claude Code hides the cursor of the terminal and draws its own.
    let (glyph, cursor) = match agent {
        Agent::Codex => ("\x1b[1m\u{203a}\x1b[0m ", "\x1b[?25h"),
        _ => ("\u{276f}\u{a0}", "\x1b[?25l"),
    };
    let rows = rows.join("\r\n  ");
    format!(
        "\x1b[?2026h\x1b[H\x1b[2J{rule}\r\n{glyph}{rows}\r\n{rule}\r\n  hints\
         \x1b[2;{}H{cursor}\x1b[?2026l",
        column + 1
    )
}

fn empty(agent: Agent) -> String {
    let placeholder = match agent {
        Agent::Codex => "\x1b[2mAsk Codex to do anything\x1b[0m",
        _ => "\x1b[7m \x1b[0m",
    };
    screen(agent, &[placeholder], 2)
}

const KNOWN: [Agent; 2] = [Agent::Codex, Agent::ClaudeCode];

/// The fake agent is named after the command the service knows it by.
fn drawing(sandbox: &mut Sandbox, agent: Agent) -> Orchestrator {
    let command = match agent {
        Agent::Codex => "codex",
        _ => "claude",
    };
    Orchestrator::drawing(sandbox, agent, command)
}

#[test]
fn an_empty_input_line_takes_the_report_however_the_keys_went() {
    for agent in KNOWN {
        let mut sandbox = Sandbox::new();
        let mut it = drawing(&mut sandbox, agent);
        it.done_showing(&empty(agent));
        // None of these is followed by a turn, and the prompt ends up empty.
        for key in ["@", "backspace", "escape", "up"] {
            press(&it.host, key, false);
        }
        let keys = "@\x7f\x1b\x1b[A";
        it.holds(keys);
        it.writes(&empty(agent));
        agents::report(&it.worker, "done").unwrap();
        it.holds(&format!("{keys}{}", it.told()));
    }
}

#[test]
fn nothing_is_submitted_soon_after_a_key_however_empty_the_input_looks() {
    let quiet = Duration::from_secs(3);
    let press = |key: &str, control| KeyPress {
        key: key.into(),
        control,
        ..KeyPress::default()
    };
    // Text the agent has not drawn, a line brought back from history, a yank.
    let cases = [
        (press("x", false), "x"),
        (press("up", false), "\x1b[A"),
        (press("y", true), "\x19"),
    ];
    for (key, sent) in cases {
        let mut sandbox = Sandbox::new();
        sandbox
            .env
            .insert("PR00FVIEW_PROMPT_QUIET_MS".into(), "3000".into());
        let mut it = drawing(&mut sandbox, Agent::ClaudeCode);
        it.done_showing(&empty(Agent::ClaudeCode));
        // Taken before the key is sent: a busy machine can only make the line later.
        let pressed = Instant::now();
        it.host.send(Command::Key(key));
        it.holds(sent);
        it.writes(&empty(Agent::ClaudeCode));
        agents::report(&it.worker, "done").unwrap();
        it.holds(&format!("{sent}{}", it.told()));
        assert!(
            pressed.elapsed() >= quiet,
            "submitted {:?} after a key",
            pressed.elapsed()
        );
    }
}

#[test]
fn a_report_is_submitted_after_a_turn_that_ends_in_error() {
    let mut sandbox = Sandbox::new();
    let mut it = drawing(&mut sandbox, Agent::ClaudeCode);
    it.says("working", Activity::Working);
    it.writes(&empty(Agent::ClaudeCode));
    it.says("error", Activity::Error);
    agents::report(&it.worker, "done").unwrap();
    it.holds(&it.told());
}

#[test]
fn a_report_is_submitted_as_soon_as_the_screen_shows_an_empty_input_line() {
    for agent in KNOWN {
        let mut sandbox = Sandbox::new();
        let mut it = drawing(&mut sandbox, agent);
        // Text nobody typed here, such as what a program left in the prompt.
        it.done_showing(&screen(agent, &["draft"], 7));
        agents::report(&it.worker, "done").unwrap();
        it.stays("");
        // No state changes: only the screen.
        it.writes(&empty(agent));
        it.holds(&it.told());
    }
}

#[test]
fn a_report_is_never_submitted_over_a_draft_or_into_a_dialog() {
    for agent in KNOWN {
        let mut sandbox = Sandbox::new();
        let mut it = drawing(&mut sandbox, agent);
        it.done_showing(&screen(agent, &["", "more"], 2));
        agents::report(&it.worker, "done").unwrap();
        it.stays("");
        it.writes("\x1b[H\x1b[2JAllow it?\r\n\u{276f} 1. Yes\r\n  2. No\x1b[2;3H");
        it.stays("");
    }
}

#[test]
fn an_empty_input_line_takes_nothing_during_a_turn_or_at_a_question() {
    for agent in KNOWN {
        let mut sandbox = Sandbox::new();
        let mut it = drawing(&mut sandbox, agent);
        it.says("working", Activity::Working);
        it.writes(&empty(agent));
        agents::report(&it.worker, "done").unwrap();
        it.stays("");
        it.says("blocked", Activity::AwaitingReply);
        it.stays("");
        it.says("done", Activity::Done);
        it.holds(&it.told());
    }
}

#[test]
fn a_key_the_screen_has_not_answered_yet_holds_the_report_back() {
    let mut sandbox = Sandbox::new();
    let mut it = drawing(&mut sandbox, Agent::Codex);
    it.done_showing(&empty(Agent::Codex));
    press(&it.host, "x", false);
    agents::report(&it.worker, "done").unwrap();
    until("the prompt", || it.got() == "x");
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(it.got(), "x");
    it.writes(&screen(Agent::Codex, &["x"], 3));
    it.stays("x");
}

#[test]
fn a_worker_closed_with_no_window_loses_its_row_when_one_opens() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let folder = sandbox.work().join("feature");
    fs::create_dir(&folder).unwrap();
    agents::spawn(&inside(1), &folder, &sandbox.work().join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    seen.until(&host, "the worker", |s| s.state(2) == Some(TabState::Live));
    drop(host);
    agents::close(&inside(1), Some(&folder)).unwrap();

    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    let mut seen = Seen::default();
    seen.until(&host, "the row going", |s| {
        s.updates.iter().any(|u| matches!(u, Update::Dismiss(2)))
    });
    host.send(Command::Close { tab: 1 });
}

#[test]
fn a_report_already_read_is_not_told() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    it.says("working", Activity::Working);
    agents::report(&it.worker, "done").unwrap();
    assert_eq!(agents::news(&it.boss).unwrap().reports.len(), 1);
    it.says("done", Activity::Done);
    it.holds("");
}

fn worker_script(steps: &str) -> String {
    format!(
        "#!/bin/sh\nsay() {{ printf '\\033]7501;state=%s\\033\\\\' \"$1\"; }}\n\
         after() {{ while [ ! -e \"$1\" ]; do sleep 0.05; done; }}\n{steps}\n"
    )
}

/// A worker in tab 2 whose agent runs `steps`: `say` reports a state and `after` waits for a
/// file of its folder to exist. Its shell stays once the script ends.
fn worker(
    sandbox: &mut Sandbox,
    steps: &str,
) -> (Host, Seen, impl Fn(u64) -> Env + use<>, PathBuf) {
    let (host, seen, inside) = boss(sandbox, &worker_script(steps));
    let folder = sandbox.work().join("feature");
    fs::create_dir(&folder).unwrap();
    agents::spawn(&inside(1), &folder, &sandbox.work().join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    (host, seen, inside, folder)
}

#[test]
fn an_agent_that_leaves_its_shell_open_is_news_once() {
    for last in ["working", "error", "done", "idle"] {
        let mut sandbox = Sandbox::new();
        let steps = format!("say working\nafter go\nsay {last}\nsleep 1\nexit 1");
        let (host, mut seen, inside, folder) = worker(&mut sandbox, &steps);
        let news = || agents::news(&inside(1)).unwrap().workers[0].clone();
        seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Working));
        assert!(!news().fresh, "{last}");
        fs::write(folder.join("go"), "").unwrap();
        seen.until(&host, "the agent leaving", |s| s.agent(2).is_none());
        let worker = news();
        assert!(worker.fresh, "{last}");
        assert_eq!(worker.state, agents::WorkerState::Left, "{last}");
        assert!(!news().fresh, "{last}");
        for tab in [1, 2] {
            host.send(Command::Close { tab });
        }
    }
}

#[test]
fn an_agent_that_goes_idle_keeps_the_news_not_yet_heard() {
    let mut sandbox = Sandbox::new();
    let steps = "say working\nafter go\nsay done\nsleep 1\nsay idle\nsleep 30";
    let (host, mut seen, inside, folder) = worker(&mut sandbox, steps);
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Working));
    fs::write(folder.join("go"), "").unwrap();
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Done));
    seen.says(&host, 2, Agent::ClaudeCode, None);
    assert!(agents::news(&inside(1)).unwrap().workers[0].fresh);
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}

#[test]
fn a_reported_turn_that_ends_in_error_does_not_silence_the_next_one() {
    let mut sandbox = Sandbox::new();
    let steps = "say working\nafter end\nsay error\nafter again\nsay working\nsleep 1\n\
                 say done\nsleep 30";
    let (host, mut seen, inside, folder) = worker(&mut sandbox, steps);
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Working));
    agents::report(&inside(2), "done").unwrap();
    fs::write(folder.join("end"), "").unwrap();
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Error));
    assert!(agents::news(&inside(1)).unwrap().workers[0].fresh);
    fs::write(folder.join("again"), "").unwrap();
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Done));
    assert!(agents::news(&inside(1)).unwrap().workers[0].fresh);
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}

/// Turns off features in the user's configuration of the sandbox.
fn switched_off(sandbox: &Sandbox, lines: &str) {
    let config = sandbox.root.path().join("h/.config/pr00fview");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("ai"), lines).unwrap();
}

#[test]
fn an_orchestrator_is_refused_what_the_user_turned_off() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let folder = sandbox.work().join("feature");
    fs::create_dir(&folder).unwrap();
    let task = sandbox.work().join("task.md");
    switched_off(&sandbox, "spawn=off\n");
    for refused in [
        agents::ready(&inside(1), &task),
        agents::spawn(&inside(1), &folder, &task).map(drop),
    ] {
        assert!(
            matches!(
                refused,
                Err(agents::Error::Spawn(agents::Refused::SpawnOff))
            ),
            "{refused:?}"
        );
    }
    // Read at each request: nothing has to restart.
    switched_off(&sandbox, "close=off\n");
    agents::spawn(&inside(1), &folder, &task).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    seen.until(&host, "the worker", |s| s.state(2) == Some(TabState::Live));
    for target in [None, Some(folder.as_path())] {
        let closed = agents::close(&inside(1), target);
        assert!(
            matches!(closed, Err(agents::Error::Spawn(agents::Refused::CloseOff))),
            "{closed:?}"
        );
    }
    assert_eq!(agents::news(&inside(1)).unwrap().closable, 0);
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}

#[test]
fn with_notifications_off_nothing_is_typed_to_the_orchestrator() {
    let mut sandbox = Sandbox::new();
    let mut it = Orchestrator::new(&mut sandbox);
    switched_off(&sandbox, "notify=off\n");
    it.says("working", Activity::Working);
    agents::report(&it.worker, "done").unwrap();
    it.says("done", Activity::Done);
    it.holds("");
    // The report was not lost.
    switched_off(&sandbox, "");
    it.holds(&it.told());
}

#[test]
fn a_subagent_has_its_own_sound_when_there_is_no_window() {
    let mut sandbox = Sandbox::new();
    let root = sandbox.root.path().to_owned();
    let played = root.join("played");
    let [main, worker] = ["main.oga", "worker.oga"].map(|name| root.join(name));
    for sound in [&main, &worker] {
        fs::write(sound, b"ding").unwrap();
    }
    fs::create_dir_all(root.join("h/.config/pr00fview")).unwrap();
    fs::write(
        root.join("h/.config/pr00fview/sounds"),
        format!(
            "finished={}\nsubagent.finished={}\n",
            main.display(),
            worker.display()
        ),
    )
    .unwrap();
    let player = root.join("pw-play");
    fs::write(
        &player,
        format!("#!/bin/sh\necho \"$1\" >>{}\n", played.display()),
    )
    .unwrap();
    fs::set_permissions(&player, fs::Permissions::from_mode(0o755)).unwrap();
    // `boss` puts its own folder first in PATH.
    let bin = root.join("players");
    fs::create_dir(&bin).unwrap();
    fs::rename(player, bin.join("pw-play")).unwrap();
    let path = format!(
        "{}:{}:/usr/bin:/bin",
        root.join("bin").display(),
        bin.display()
    );
    let (host, mut seen, inside) = boss_with_path(
        &mut sandbox,
        "#!/bin/sh\nsay() { printf '\\033]7501;state=%s\\033\\\\' \"$1\"; }\n\
         say working\nwhile [ ! -e go ]; do sleep 0.05; done\nsay done\nsleep 30\n",
        &path,
    );
    let folder = sandbox.work().join("feature");
    fs::create_dir(&folder).unwrap();
    agents::spawn(&inside(1), &folder, &sandbox.work().join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Working));
    drop(host);
    until("no window", || agents::ready(&inside(1), &folder).is_err());
    fs::write(folder.join("go"), "").unwrap();
    until("the sound", || {
        fs::read_to_string(&played).is_ok_and(|p| p == format!("{}\n", worker.display()))
    });
    let (_, host) = sandbox.window("c");
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}

#[test]
fn status_tells_what_a_worker_runs_without_its_helpers_and_takes_no_news() {
    let mut sandbox = Sandbox::new();
    // Helpers start with the agent, one of them running a command much later. Commands come
    // well after it, one with a name the system cuts in the middle of a letter.
    let steps = "say working\nsleep 31 &\nsh -c 'sleep 8; sleep 43; :' &\nsleep 7\n\
                 sh -c 'sleep 42; :' &\ncp /usr/bin/sleep abcdefghijklmnñ\n\
                 ./abcdefghijklmnñ 44 &\nwait";
    let (host, mut seen, inside, folder) = worker(&mut sandbox, steps);
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::Working));
    agents::report(&inside(2), "half way").unwrap();
    let status = || agents::status(&inside(1), None).unwrap().remove(0);
    let commands = || match status().commands {
        agents::Commands::Running { list, helpers, .. } => (list, helpers),
        other => panic!("{other:?}"),
    };
    until("the commands", || {
        let list = commands().0;
        ["sleep 42", "sleep 43"]
            .iter()
            .all(|wanted| list.iter().any(|p| p.command == *wanted))
    });
    let (list, helpers) = commands();
    let seen_commands: Vec<_> = list.iter().map(|p| (p.depth, p.command.as_str())).collect();
    assert_eq!(
        seen_commands,
        [
            (0, "sleep 43"),
            (0, "sh -c sleep 42; :"),
            (1, "sleep 42"),
            (0, "./abcdefghijklmnñ 44"),
        ]
    );
    assert_eq!(helpers, 2);
    assert!(list.iter().all(|p| p.elapsed < Duration::from_secs(20)));
    assert!(list.iter().all(|p| p.cpu < Duration::from_secs(2)));
    let worker = status();
    assert_eq!(worker.folder, folder);
    assert_eq!(worker.tab, Some(2));
    assert_eq!(
        worker.state,
        agents::WorkerState::Running(Some(Activity::Working))
    );
    let since = worker.since.unwrap();
    assert!((5..60).contains(&since.as_secs()), "{since:?}");
    assert!(worker.quiet.unwrap() >= Duration::from_secs(5));
    assert_eq!(agents::status(&inside(1), Some(&folder)).unwrap().len(), 1);
    // Only the caller's workers.
    assert!(agents::status(&inside(2), None).unwrap().is_empty());
    assert!(matches!(
        agents::status(&inside(2), Some(&folder)),
        Err(agents::Error::Spawn(agents::Refused::NotWorker))
    ));
    let news = agents::news(&inside(1)).unwrap();
    assert_eq!(news.reports.len(), 1);
    assert!(news.workers[0].since >= Duration::from_secs(5));
    // A window is told the same of the tabs it asks about; one without a terminal is left out.
    host.send(Command::Processes(vec![2, 99]));
    let told = |seen: &Seen| {
        seen.updates.iter().find_map(|u| match u {
            Update::Processes(found) => Some(found.clone()),
            _ => None,
        })
    };
    seen.until(&host, "the processes", |s| told(s).is_some());
    let found = told(&seen).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, 2);
    assert!(matches!(
        &found[0].1,
        agents::Commands::Running { list, .. } if list.iter().any(|p| p.command == "sleep 43")
    ));
    // Command lines may hold secrets: a client that is not a window is told nothing of them.
    let terminal = inside(1)[OsStr::new(TERMINAL_VARIABLE)].clone();
    let list = terminal
        .to_str()
        .unwrap()
        .split_once(':')
        .unwrap()
        .1
        .to_owned();
    let ask = r#"{"do":"processes","tabs":[2]}"#;
    let mut client = UnixStream::connect(sandbox.socket()).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    frame(&mut client, &format!(r#"{{"hello":2,"list":"{list}"}}"#));
    assert!(read_reply(&mut client).contains("welcome"));
    frame(&mut client, ask);
    let answered = |client: &mut UnixStream| {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            let reply = read_reply(client);
            if reply.is_empty() || reply.contains("\"processes\"") {
                return reply;
            }
        }
        String::new()
    };
    assert_eq!(answered(&mut client), "");
    // The same question, once it is a window, is answered: the message was a good one.
    frame(&mut client, r#"{"do":"list"}"#);
    frame(&mut client, ask);
    let reply = answered(&mut client);
    assert!(reply.contains("sleep 43"), "{reply}");
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}

#[test]
fn a_dismissal_reaches_only_its_list_and_ends_when_the_tab_is_asked_for_again() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let folder = sandbox.work().join("feature");
    fs::create_dir(&folder).unwrap();
    agents::spawn(&inside(1), &folder, &sandbox.work().join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    seen.until(&host, "the worker", |s| s.state(2) == Some(TabState::Live));
    agents::close(&inside(1), Some(&folder)).unwrap();
    drop(host);
    let dismissed = |s: &Seen| s.updates.iter().any(|u| matches!(u, Update::Dismiss(_)));
    let launch = |tab| Command::Launch {
        tab,
        cwd: folder.clone(),
    };

    let (_, other) = sandbox.window("zz");
    other.send(Command::Connect);
    other.send(launch(9));
    let mut others = Seen::default();
    other.send(Command::Connect);
    others.until(&other, "the other list", |s| {
        s.state(9) == Some(TabState::Live)
    });
    assert!(!dismissed(&others));

    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    let mut seen = Seen::default();
    seen.until(&host, "the dismissal", dismissed);
    host.send(launch(2));
    seen.until(&host, "tab 2 again", |s| s.state(2) == Some(TabState::Live));
    drop(host);

    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    host.send(launch(3));
    let mut seen = Seen::default();
    seen.until(&host, "the new window", |s| {
        s.state(3) == Some(TabState::Live)
    });
    assert!(!dismissed(&seen));
    for tab in [1, 2, 3] {
        host.send(Command::Close { tab });
    }
    other.send(Command::Close { tab: 9 });
}

/// The last list of commands the window was told.
fn commands(seen: &Seen) -> &[CommandEntry] {
    seen.updates
        .iter()
        .rev()
        .find_map(|u| match u {
            Update::Commands(entries, _) => Some(entries.as_slice()),
            _ => None,
        })
        .unwrap_or_default()
}

/// The user's yes to the line listed at `at`, returning once the service has applied it:
/// the window and the agents speak over separate connections, which nothing else orders.
fn approve(host: &Host, seen: &mut Seen, at: usize) {
    send_approval(host, &commands(seen)[at]);
    seen.until(host, "the approval", |s| {
        commands(s)[at].declaration.approved
    });
}

/// The user's yes, in the window, to what `entry` shows.
fn send_approval(host: &Host, entry: &CommandEntry) {
    let shown = &entry.declaration;
    host.send(Command::Commands(CommandAction::Approve {
        folder: shown.folder.clone(),
        label: shown.label.clone(),
        command: shown.command.clone(),
        overrides: shown.overrides,
        kind: shown.kind,
    }));
}

fn refused<T: std::fmt::Debug>(done: Result<T, agents::Error>, why: agents::Refused) {
    assert!(
        matches!(done, Err(agents::Error::Spawn(r)) if r == why),
        "{done:?} is not {why:?}"
    );
}

#[test]
fn a_declared_folder_is_resolved_and_a_log_that_grows_without_end_is_emptied() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let work = sandbox.work().canonicalize().unwrap();
    let link = work.join("link");
    std::os::unix::fs::symlink(".", &link).unwrap();
    let line = "head -c 40000000 /dev/zero; touch printed; sleep 30";

    let id = agents::declare(&me, &link.join("."), "test", line, false, None).unwrap();
    seen.until(&host, "the declaration", |s| commands(s).len() == 1);
    assert_eq!(commands(&seen)[0].declaration.folder, work);

    approve(&host, &mut seen, 0);
    assert_eq!(agents::run_command(&me, &link, "test").unwrap(), id);
    until("the output", || work.join("printed").exists());
    let log = agents::listed(&me).unwrap()[0].log.clone().unwrap();
    until("the log to be emptied", || {
        let text = fs::read(&log).unwrap();
        text.len() <= 16 << 20 && text.windows(11).any(|w| w == b"was emptied")
    });
    agents::stop_command(&me, id).unwrap();
}

#[test]
fn a_command_added_in_a_window_is_listed_approved() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, _) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    host.send(Command::Commands(CommandAction::Add {
        folder: sandbox.work(),
        label: "docs".into(),
        command: "true".into(),
        kind: pr00fview_core::domain::commands::Kind::Build,
    }));
    seen.until(&host, "the command", |s| {
        commands(s).iter().any(|e| e.declaration.approved)
    });
}

#[test]
fn redundant_flint_command_points_to_the_existing_label() {
    let mut sandbox = Sandbox::new();
    let (_host, _seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let work = sandbox.work().canonicalize().unwrap();
    agents::declare_with_args(&me, &work, "suite", "/tools/flint test", false, None).unwrap();
    let err =
        agents::declare(&me, &work, "one", "/tools/flint test --locked", false, None).unwrap_err();
    assert!(format!("{err:?}").contains("command run suite --wait --"));
    let entries = agents::listed(&me).unwrap();
    assert_eq!(entries.len(), 1);
    assert!(!entries[0].declaration.approved);
}

#[test]
fn reusable_command_runs_literal_arguments_and_can_run_without_them() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let work = sandbox.work().canonicalize().unwrap();
    let base = "echo fixed";
    agents::declare_with_args(&me, &work, "test", base, false, None).unwrap();
    seen.until(&host, "the base", |s| {
        commands(s)
            .first()
            .is_some_and(|e| e.declaration.allow_args)
    });
    let told = |s: &Seen| {
        let lists = s.updates.iter();
        lists.filter(|u| matches!(u, Update::Commands(..))).count()
    };
    let before = told(&seen);
    send_approval(&host, &commands(&seen)[0]);
    seen.until(&host, "the answer", |s| told(s) > before);
    refused(
        agents::run_command(&me, &work, "test"),
        agents::Refused::NotApproved,
    );
    host.send(Command::Commands(CommandAction::ApproveWithArgs {
        folder: work.clone(),
        label: "test".into(),
        command: base.into(),
        overrides: false,
        kind: Kind::Test,
    }));
    seen.until(&host, "approval with arguments", |s| {
        commands(s)[0].declaration.approved
    });
    let args = vec!["a b".into(), "".into(), "$(touch ran)".into()];
    agents::run_command_with_args(&me, &work, "test", &args).unwrap();
    seen.until(&host, "literal arguments", |s| {
        commands(s)[0].declaration.last.is_some()
    });
    let entry = &agents::listed(&me).unwrap()[0];
    assert_eq!(entry.declaration.args, args);
    let log = entry.log.as_ref().unwrap();
    assert_eq!(
        fs::read_to_string(log).unwrap(),
        "fixed a b  $(touch ran)\n"
    );
    assert!(!work.join("ran").exists());
    agents::run_command(&me, &work, "test").unwrap();
    seen.until(&host, "no arguments", |s| {
        let entry = &commands(s)[0];
        entry.run.is_none() && entry.declaration.args.is_empty() && entry.declaration.last.is_some()
    });
    assert_eq!(fs::read_to_string(log).unwrap(), "fixed\n");
}

#[test]
fn a_declared_command_runs_only_as_the_user_approved_it() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let work = sandbox.work().canonicalize().unwrap();
    let ran = work.join("ran");
    let line = "echo said-$((2+3)); touch ran";

    let id = agents::declare(&me, &work, "test", line, false, None).unwrap();
    refused(
        agents::run_command(&me, &work, "test"),
        agents::Refused::NotApproved,
    );
    seen.until(&host, "the declaration", |s| commands(s).len() == 1);
    assert!(!commands(&seen)[0].declaration.approved);
    assert!(!ran.exists());

    approve(&host, &mut seen, 0);
    // Approving runs nothing.
    assert!(!ran.exists());
    assert_eq!(agents::run_command(&me, &work, "test").unwrap(), id);
    seen.until(&host, "its end", |s| {
        matches!(commands(s)[0].declaration.last, Some(Outcome::Passed(_)))
    });
    assert!(ran.exists());
    let listed = agents::listed(&me).unwrap();
    let log = listed[0].log.clone().unwrap();
    assert!(log.starts_with(sandbox.root.path()));
    assert_eq!(fs::read_to_string(log).unwrap(), "said-5\n");
    assert!(listed[0].declaration.longest.is_some());

    // Changed: asked again, and the old yes does not cover it.
    agents::declare(&me, &work, "test", "touch other", false, None).unwrap();
    refused(
        agents::run_command(&me, &work, "test"),
        agents::Refused::NotApproved,
    );
    refused(
        agents::declare(&me, &work, "test", "a\nb", false, None),
        agents::Refused::InvalidCommand,
    );
    assert!(!work.join("other").exists());

    // Turned off: nothing is declared or run.
    switched_off(&sandbox, "commands=off\n");
    refused(
        agents::declare(&me, &work, "lint", "true", false, None),
        agents::Refused::CommandsOff,
    );
    refused(
        agents::run_command(&me, &work, "test"),
        agents::Refused::CommandsOff,
    );
    switched_off(&sandbox, "");

    // Kept for the next service: the declaration and whether it was approved.
    host.send(Command::Close { tab: 1 });
    drop(host);
    until("the service to leave", || sandbox.services().is_empty());
    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    let mut seen = Seen::default();
    seen.until(&host, "what was stored", |s| {
        commands(s)
            .first()
            .is_some_and(|e| e.declaration.command == "touch other" && !e.declaration.approved)
    });
}

#[test]
fn past_its_limit_the_orchestrator_is_told_and_nothing_stops_until_it_says() {
    let mut sandbox = Sandbox::new();
    let config = sandbox.root.path().join("h/.config/pr00fview");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("command-limit"), "margin=20\nfloor=1\n").unwrap();
    let mut it = Orchestrator::new(&mut sandbox);
    let folder = it.folder.canonicalize().unwrap();
    // As long as the file says: quick to be measured, then hung.
    fs::write(folder.join("how-long"), "0").unwrap();
    let id = agents::declare(
        &it.worker,
        &folder,
        "test",
        "sleep $(cat how-long)",
        false,
        None,
    )
    .unwrap();
    it.seen
        .until(&it.host, "the declaration", |s| !commands(s).is_empty());
    approve(&it.host, &mut it.seen, 0);
    agents::run_command(&it.worker, &folder, "test").unwrap();
    it.seen.until(&it.host, "a passing run", |s| {
        commands(s)[0].declaration.longest.is_some()
    });

    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    fs::write(folder.join("how-long"), "60").unwrap();
    agents::run_command(&it.worker, &folder, "test").unwrap();
    refused(
        agents::run_command(&it.worker, &folder, "test"),
        agents::Refused::BusyCommand,
    );
    until("the line", || {
        it.got().contains("pr00fview --agents command")
    });
    assert!(it.got().contains(&format!("Command {id} ")), "{}", it.got());
    // Its text is not typed to anyone: an agent wrote it.
    assert!(!it.got().contains("how-long"));
    let news = agents::news(&it.boss).unwrap();
    assert_eq!(news.overdue.len(), 1);
    let run = news.overdue[0].run.as_ref().unwrap();
    assert!(run.running && run.overdue && run.elapsed >= Duration::from_secs(1));
    assert!(run.cpu.is_some());
    // Told once, and still running.
    assert!(agents::news(&it.boss).unwrap().overdue.is_empty());
    assert!(agents::listed(&it.boss).unwrap()[0].run.is_some());

    agents::stop_command(&it.boss, id).unwrap();
    it.seen.until(&it.host, "the stop", |s| {
        matches!(commands(s)[0].declaration.last, Some(Outcome::Stopped(_)))
    });
}

#[test]
fn a_change_while_it_runs_leaves_the_running_line_shown_as_running() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let work = sandbox.work().canonicalize().unwrap();
    let id = agents::declare(&me, &work, "test", "sleep 5", false, None).unwrap();
    seen.until(&host, "the declaration", |s| commands(s).len() == 1);
    approve(&host, &mut seen, 0);
    agents::run_command(&me, &work, "test").unwrap();
    seen.until(&host, "it running", |s| commands(s)[0].run.is_some());

    agents::declare(&me, &work, "test", "echo NEW", false, None).unwrap();
    let listed = agents::listed(&me).unwrap();
    let shown: Vec<_> = listed
        .iter()
        .map(|e| {
            let declared = &e.declaration;
            let running = e.run.is_some_and(|r| r.running);
            (declared.command.as_str(), declared.approved, running)
        })
        .collect();
    assert_eq!(shown, [("sleep 5", true, true), ("echo NEW", false, false)]);
    assert_eq!(listed[1].log, None);

    agents::stop_command(&me, id).unwrap();
    seen.until(&host, "its end", |s| {
        commands(s).len() == 1 && commands(s)[0].run.is_none()
    });
    assert_eq!(commands(&seen)[0].declaration.command, "echo NEW");
}

#[test]
fn only_who_asked_and_its_orchestrator_stop_a_command_and_the_user_always() {
    let mut sandbox = Sandbox::new();
    let it = &mut Orchestrator::new(&mut sandbox);
    let folder = it.folder.canonicalize().unwrap();
    let id = agents::declare(&it.boss, &folder, "watch", "sleep 60", false, None).unwrap();
    it.seen
        .until(&it.host, "the declaration", |s| !commands(s).is_empty());
    approve(&it.host, &mut it.seen, 0);
    agents::run_command(&it.boss, &folder, "watch").unwrap();
    // The worker neither asked nor spawned who did.
    refused(
        agents::stop_command(&it.worker, id),
        agents::Refused::NotYourCommand,
    );
    it.seen
        .until(&it.host, "it running", |s| commands(s)[0].run.is_some());
    it.host.send(Command::Commands(CommandAction::Stop(id)));
    it.seen.until(&it.host, "the stop", |s| {
        matches!(commands(s)[0].declaration.last, Some(Outcome::Stopped(_)))
    });

    // The footer button asks the same way, with nobody to have stopped it but the user.
    it.host.send(Command::Commands(CommandAction::Run {
        folder: folder.clone(),
        label: "watch".into(),
    }));
    it.seen
        .until(&it.host, "it running", |s| commands(s)[0].run.is_some());
    refused(
        agents::stop_command(&it.boss, id),
        agents::Refused::NotYourCommand,
    );
    // With the window's list, the service must not wait for it to leave.
    it.host.send(Command::Commands(CommandAction::Stop(id)));
    it.seen
        .until(&it.host, "its end", |s| commands(s)[0].run.is_none());
    it.host.send(Command::Commands(CommandAction::Remove(id)));
    it.seen
        .until(&it.host, "it gone", |s| commands(s).is_empty());
}

/// A worker whose agent keeps what it reads in `got` and writes each `out.N` of its folder.
const LISTENING_WORKER: &str = "stty raw -echo\nprintf '\\033[?2004h'\n\
     exec 3<&0\ncat <&3 >got &\ni=1\nwhile :; do\n\
     if [ -e out.$i ]; then cat out.$i; i=$((i+1)); fi\nsleep 0.02\ndone";

impl Orchestrator {
    /// Its worker's agent writes `bytes` to its terminal.
    fn worker_writes(&mut self, bytes: &str) {
        let next = self.folder.join("out.next");
        fs::write(&next, bytes).unwrap();
        // The worker reads its files in order.
        let number = (1..)
            .find(|n| !self.folder.join(format!("out.{n}")).exists())
            .unwrap();
        fs::rename(next, self.folder.join(format!("out.{number}"))).unwrap();
    }

    fn worker_says(&mut self, word: &str, activity: Activity) {
        self.worker_writes(&format!("\x1b]7501;state={word}\x1b\\"));
        self.seen
            .says(&self.host, 2, Agent::ClaudeCode, Some(activity));
    }

    fn worker_got(&self) -> String {
        fs::read_to_string(self.folder.join("got")).unwrap_or_default()
    }

    /// Once the service had time to type, the prompt of its worker holds exactly `expected`.
    fn worker_holds(&self, expected: &str) {
        until("the worker's prompt", || {
            self.worker_got().len() >= expected.len()
        });
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(self.worker_got(), expected);
    }
}

/// What the agent in terminal `from` wrote, as pasted for another one.
fn pasted(from: u64, agent: &str, folder: &Path, text: &str) -> String {
    format!(
        "\x1b[200~[Message from {agent} in terminal {from}, {}. \
         To reply: pr00fview --agents send {from} \"<text>\"]\n{text}\x1b[201~",
        folder.display()
    )
}

#[test]
fn a_message_to_its_own_worker_is_submitted_once_that_one_can_take_it() {
    let mut sandbox = Sandbox::new();
    let work = sandbox.work();
    let mut it = Orchestrator::with_worker(&mut sandbox, "", LISTENING_WORKER);
    let boss = it.boss.clone();
    let send = |text: &str| agents::tell(&boss, 2, text).unwrap();
    it.seen.says(&it.host, 2, Agent::ClaudeCode, None);
    let sent = |text: &str| pasted(1, Agent::Antigravity.name(), &work, text) + "\r";
    let empty = empty(Agent::ClaudeCode);

    it.worker_writes(&empty);
    it.worker_says("working", Activity::Working);
    assert_eq!(send("one"), agents::Told::Held);
    it.worker_holds("");
    // Enter could accept what it asks.
    it.worker_says("blocked", Activity::AwaitingReply);
    it.worker_holds("");
    // Text it was left with.
    it.worker_writes(&screen(Agent::ClaudeCode, &["draft"], 7));
    it.worker_says("done", Activity::Done);
    it.worker_holds("");
    it.worker_writes(&empty);
    let mut expected = sent("one");
    it.worker_holds(&expected);

    // With nothing in the way it leaves at once; a last `\` would turn Enter into a new line.
    it.worker_says("working", Activity::Working);
    it.worker_says("done", Activity::Done);
    std::thread::sleep(Duration::from_millis(1500));
    let told = send(r"two\");
    assert_eq!(told, agents::Told::Submitted);
    expected += &sent("two\\ ");
    it.worker_holds(&expected);
}

#[test]
fn a_message_between_any_agents_is_submitted() {
    let mut sandbox = Sandbox::new();
    let work = sandbox.work();
    let mut it = Orchestrator::with_worker(&mut sandbox, "", LISTENING_WORKER);
    it.seen.says(&it.host, 2, Agent::ClaudeCode, None);
    it.worker_writes(&empty(Agent::ClaudeCode));
    it.worker_says("done", Activity::Done);
    it.says("working", Activity::Working);

    // From a worker to who spawned it, once that one can take it.
    let told = agents::tell(&it.worker, 1, "up").unwrap();
    assert_eq!(told, agents::Told::Held);
    it.holds("");
    it.says("done", Activity::Done);
    // Pr00fview's own line goes first: the worker ended its turn without a report.
    let notice = silent(&it.folder, 1);
    it.holds(&notice);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds(&(notice + &pasted(2, "Claude Code", &it.folder, "up") + "\r"));

    // From a terminal that did not spawn it.
    open(&it.host, &mut it.seen, 3, &work);
    let mut other = it.boss.clone();
    let me = it.boss[std::ffi::OsStr::new(TERMINAL_VARIABLE)].clone();
    let list = me.to_str().unwrap().split_once(':').unwrap().1;
    other.insert(TERMINAL_VARIABLE.into(), format!("3:{list}").into());
    // What could end the paste or act as a key is taken out.
    agents::tell(&other, 2, "across\nit\x1b[201~\r\x03").unwrap();
    it.worker_holds(&(pasted(3, "a program", &work, "across\nit[201~") + "\r"));
}

/// A fake for the three CLI protocols and ACP. It notes every line it receives in
/// `acp.log`, beside itself. The prompt says what its turn does: `ask` asks a permission and
/// says the answer, `crash` ends it, anything else is answered.
const FAKE_ACP: &str = r##"#!/usr/bin/env python3
import json, os, signal, subprocess, sys, time
folder = os.path.dirname(os.path.abspath(__file__))
log = open(os.path.join(folder, "acp.log"), "a")
log.write(json.dumps({"program": os.path.basename(__file__), "argv": sys.argv[1:], "pid": os.getpid(), "cwd": os.getcwd(),
                      "terminal": os.environ.get("PR00FVIEW_TERMINAL")}) + "\n")
log.flush()

def note(entry):
    log.write(json.dumps(entry) + "\n")
    log.flush()

def send(message):
    message["jsonrpc"] = "2.0"
    print(json.dumps(message), flush=True)

def receive():
    line = sys.stdin.readline()
    if not line:
        sys.exit(0)
    log.write(line)
    log.flush()
    return json.loads(line)

def reply(task, model, effort):
    # Report what actually reached the agent by the time the turn started.
    if task in ("inspect", "/inspect"):
        return f"{model} {effort}"
    return "done: " + task

def steering(method, result):
    # Keep the original turn open until the service actually writes to it.
    request = receive()
    assert request["method"] == method
    if task == "silent":
        return request["params"]
    if task == "reject":
        send({"id": request["id"], "error": {"code": -32000, "message": "steering refused"}})
    else:
        send({"id": request["id"], "result": result})
    return request["params"]

inspect = {"name": "inspect", "description": "Show active settings"}

def refused():
    return os.path.exists(os.path.join(folder, "refuse"))

if os.path.basename(__file__) == "codex":
    init = receive()
    assert init["method"] == "initialize"
    send({"id": init["id"], "result": {}})
    assert receive()["method"] == "initialized"
    start = receive()
    thread = {"id": "th", "historyMode": "paginated"}
    if start["method"] == "thread/resume":
        assert start["params"]["threadId"] == "th"
        thread["turns"] = [{"id":"old", "items":[
            {"type":"userMessage","content":[{"type":"text","text":"hello"}]},
            {"type":"agentMessage","id":"previous","text":"done: hello"}]}]
    else:
        assert start["method"] == "thread/start"
    send({"id": start["id"], "result": {"thread": thread,
                                       "model": "swift",
                                       "reasoningEffort": "low"}})
    while True:
        request = receive()
        if request["method"] == "model/list":
            models = [{"id": model, "model": model, "displayName": model.title(),
                       "description": model.title(), "hidden": False, "isDefault": model == "swift",
                       "defaultReasoningEffort": "low", "supportedReasoningEfforts": [
                           {"reasoningEffort": level, "description": level} for level in ("low", "high")]}
                      for model in ("swift", "atlas")]
            send({"id": request["id"], "result": {"data": models, "nextCursor": None}})
            continue
        if request["method"] == "skills/list":
            send({"id": request["id"], "result": {"data": [{"cwd": os.getcwd(), "skills": []}]}})
            continue
        if request["method"] == "thread/revert":
            if os.path.exists(os.path.join(folder, "mute")):
                continue
            if refused():
                send({"id": request["id"], "error": {"code": -32600, "message": "no going back"}})
            else:
                send({"id": request["id"], "result": {"thread": {"id": "th"}}})
            continue
        assert request["method"] == "turn/start"
        task = request["params"]["input"][0]["text"]
        turn = str(request["id"])
        send({"id": request["id"], "result": {"turn": {"id": turn}}})
        params = {"threadId": "th", "turnId": turn, "itemId": "x"}
        if task == "ask":
            send({"id": "q", "method": "item/commandExecution/requestApproval",
                  "params": dict(params, command="pwd", cwd=os.getcwd())})
            assert receive()["result"]["decision"] == "decline"
            stop = receive()
            assert stop["method"] == "turn/interrupt"
            send({"id": stop["id"], "result": {}})
        else:
            settings = request["params"]
            text = reply(task, settings.get("model") or "swift", settings.get("effort") or "low")
            send({"method": "item/agentMessage/delta", "params": dict(params, delta=text)})
            if task in ("deliver", "reject", "silent"):
                more = steering("turn/steer", {"turnId": turn})
                assert more["threadId"] == "th" and more["expectedTurnId"] == turn
                assert more["input"][0]["type"] == "text"
        send({"method": "turn/completed", "params": {"threadId": "th", "turn": {
            "id": turn, "status": "interrupted" if task == "ask" else "completed"}}})

if os.path.basename(__file__) == "claude":
    if "--resume-session-at" in sys.argv and refused():
        print("No message found with that uuid", file=sys.stderr)
        sys.exit(1)
    init = receive()
    assert init["request"]["subtype"] == "initialize"
    send({"type": "control_response", "response": {"request_id": init["request_id"],
          "subtype": "success", "response": {}}})
    while True:
        said = receive()
        # A change of mode and the like ask for nothing here.
        if "message" not in said:
            continue
        task = said["message"]["content"]
        if task.startswith("turn "):
            send({"type": "system", "subtype": "init", "session_id": "s-fake"})
            send({"type": "assistant", "uuid": "u-" + task[5:], "message": {
                "id": task, "content": [{"type": "text", "text": "done: " + task}]}})
            send({"type": "result", "subtype": "success", "result": "done: " + task})
            continue
        if task in ("run", "allow", "deliver"):
            tool = "Read" if task == "deliver" else "Bash"
            args = {"file_path": "notes"} if tool == "Read" else {"command": "sleep"}
            send({"type": "assistant", "message": {"id": "c" + task, "content": [
                {"type": "tool_use", "id": task, "name": tool, "input": args}]}})
            if task == "allow":
                send({"type": "control_request", "request_id": "q", "request": {
                    "subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "sleep"}}})
                # Nothing else reaches it while it waits for the permission.
                assert receive()["response"]["response"]["behavior"] == "allow"
                # A test that queued something: it is written as soon as that is answered.
                if os.path.exists(os.path.join(folder, "late")):
                    more = receive()["message"]["content"]
            else:
                if os.path.exists(os.path.join(folder, "second")):
                    while not os.path.exists(os.path.join(folder, "finish")):
                        time.sleep(0.01)
                    send({"type": "assistant", "message": {"id": "c2", "content": [
                        {"type": "tool_use", "id": "second", "name": "Read", "input": args}]}})
                message = receive()
                assert message["type"] == "user" and message["message"]["role"] == "user"
                more = message["message"]["content"]
                if tool == "Bash":
                    assert receive()["request"]["subtype"] == "background_tasks"
            send({"type": "user", "message": {"content": [
                {"type": "tool_result", "tool_use_id": task, "content": "ok"}]}})
            if task != "allow" or os.path.exists(os.path.join(folder, "late")):
                send({"type": "assistant", "message": {"id": "r", "content": [
                    {"type": "text", "text": "read: " + more}]}})
        elif task == "ask":
            send({"type": "control_request", "request_id": "q", "request": {
                "subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "pwd"}}})
            assert receive()["response"]["response"]["behavior"] == "deny"
            assert receive()["request"]["subtype"] == "interrupt"
        else:
            send({"type": "assistant", "message": {"id": "m", "content": [
                {"type": "text", "text": "done: " + task}]}})
        send({"type": "result", "subtype": "success", "result": "done: " + task})

if os.path.basename(__file__) == "pi":
    models = [{"provider": "local", "id": "swift", "name": "Swift", "reasoning": True},
              {"provider": "lab", "id": "atlas", "name": "Atlas", "reasoning": True}]
    state = {"model": models[0], "thinkingLevel": "low", "sessionFile": "/tmp/pi-test.jsonl"}
    def ok(command, data=None):
        send({"type": "response", "id": command["id"], "command": command["type"],
              "success": True, "data": data or {}})
    start = receive()
    if start["type"] == "switch_session":
        assert start["sessionPath"] == state["sessionFile"]
        ok(start, {"cancelled": False})
        history = receive()
        assert history["type"] == "get_messages"
        ok(history, {"messages":[{"role":"user","content":"hello"},
            {"role":"assistant","content":[{"type":"text","text":"done: hello"}]}]})
        start = receive()
    assert start["type"] == "get_state"
    ok(start, state)
    asked = []
    while True:
        command = receive()
        kind = command["type"]
        if kind == "get_state":
            ok(command, state)
            continue
        if kind == "get_available_models":
            ok(command, {"models": models})
            continue
        if kind == "get_commands":
            ok(command, {"commands": [dict(inspect, source="extension")]})
            continue
        if kind == "set_model":
            state["model"] = next(m for m in models if m["provider"] == command["provider"]
                                  and m["id"] == command["modelId"])
            ok(command, state["model"])
            continue
        if kind == "set_thinking_level":
            state["thinkingLevel"] = command["level"]
            ok(command)
            continue
        if kind == "get_fork_messages":
            ok(command, {"messages": [{"entryId": "e-" + text[5:], "text": text} for text in asked]})
            continue
        if kind == "fork":
            if refused():
                send({"type": "response", "id": command["id"], "command": "fork",
                      "success": False, "error": "no going back"})
            else:
                del asked[[("e-" + text[5:]) for text in asked].index(command["entryId"]):]
                state["model"] = models[0]
                ok(command, {"text": "", "cancelled": False})
            continue
        assert command["type"] == "prompt"
        ok(command)
        task = command["message"]
        if task.startswith("turn "):
            asked.append(task)
            send({"type": "message_end", "message": {"role": "user"}})
        if task == "ask":
            send({"type": "extension_ui_request", "method": "confirm",
                  "id": "q", "title": "Write?", "message": "file"})
            assert receive()["cancelled"] == True
            stop = receive()
            assert stop["type"] == "abort"
            ok(stop)
        else:
            text = reply(task, state["model"]["id"], state["thinkingLevel"])
            send({"type": "message_update", "assistantMessageEvent": {
                "type": "text_delta", "delta": text}})
            if task in ("deliver", "reject"):
                more = receive()
                assert more["type"] == "steer"
                if task == "reject":
                    send({"type": "response", "id": more["id"], "command": "steer",
                          "success": False, "error": "steering refused"})
                else:
                    ok(more)
            send({"type": "agent_settled", "aborted": False})

def update(body):
    send({"method": "session/update", "params": {"sessionId": "s1", "update": body}})

def say(text):
    update({"sessionUpdate": "agent_message_chunk", "messageId": "m" + str(turn),
            "content": {"type": "text", "text": text}})

def select(key, name, values):
    return {"id": key, "category": key, "name": name, "type": "select", "currentValue": values[0],
            "options": [{"value": value, "name": value.title()} for value in values]}

model = select("model", "Model", ["swift", "atlas"])
effort = select("thought_level", "Thinking", ["low", "high"])
config = [model, effort]
turn = 0
held = False
while True:
    message = receive()
    method, ident = message.get("method"), message.get("id")
    if method == "initialize":
        result = {"protocolVersion": 1, "agentCapabilities": {"loadSession": True}}
        if os.path.exists(os.path.join(folder, "steering")):
            result["_meta"] = {"steering": {"supported": True}}
        send({"id": ident, "result": result})
    elif method == "session/load":
        assert message["params"]["sessionId"] == "s1"
        update({"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"hello"}})
        say("done: hello")
        send({"id": ident, "result": {"configOptions": config}})
    elif method == "session/new":
        send({"id": ident, "result": {"sessionId": "s1", "configOptions": config}})
        held = os.path.exists(os.path.join(folder, "commands-late"))
        if not held:
            update({"sessionUpdate": "available_commands_update", "availableCommands": [inspect]})
    elif method == "session/set_config_option":
        params = message["params"]
        assert params["sessionId"] == "s1"
        option = next(item for item in config if item["id"] == params["configId"])
        assert params["value"] in [choice["value"] for choice in option["options"]]
        if held:
            # The commands arrive while the switch of model is still unanswered.
            held = False
            update({"sessionUpdate": "available_commands_update", "availableCommands": [inspect]})
        option["currentValue"] = params["value"]
        send({"id": ident, "result": {"configOptions": config}})
    elif method == "session/prompt":
        turn += 1
        task = message["params"]["prompt"][0]["text"]
        if task == "crash":
            sys.stderr.write("boom in the turn\n")
            sys.exit(3)
        if task in ("orphan", "stubborn"):
            ignore = "signal.signal(signal.SIGTERM, signal.SIG_IGN);" if task == "stubborn" else ""
            child = subprocess.Popen([sys.executable, "-c", "import signal,time;" + ignore + "time.sleep(60)"],
                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            time.sleep(0.5)
            note({"child": child.pid})
            if task == "orphan":
                sys.exit(1)
        if task == "mute":
            os.close(1)
            time.sleep(60)
        if task == "flood":
            for _ in range(40):
                sys.stdout.write("y" * (1 << 20))
            sys.stdout.flush()
            time.sleep(60)
        if task == "huge":
            update({"sessionUpdate": "tool_call", "toolCallId": "x" * (17 << 20), "title": "w"})
            for number in range(40):
                send({"id": 2000 + number, "method": "session/request_permission", "params": {
                    "sessionId": "s1", "toolCall": {"toolCallId": "a"}, "options": []}})
        reason = "end_turn"
        update({"sessionUpdate": "tool_call", "toolCallId": "t" + str(turn), "title": "write",
                "status": "pending"})
        if task == "ask":
            send({"id": 900 + turn, "method": "session/request_permission", "params": {
                "sessionId": "s1",
                "toolCall": {"toolCallId": "t" + str(turn), "title": "write",
                             "content": [{"type": "new", "text": "unread"}],
                             "locations": [{"path": "/w/notes"}]},
                "options": [{"optionId": "once", "name": "Allow once", "kind": "allow_once"},
                            {"optionId": "no", "name": "Reject", "kind": "reject_once"}]}})
            while True:
                answer = receive()
                if answer.get("method") == "session/cancel":
                    reason = "cancelled"
                elif answer.get("id") == 900 + turn:
                    outcome = answer["result"]["outcome"]
                    say(outcome.get("optionId", outcome["outcome"]))
                    break
        else:
            say(reply(task, model["currentValue"], effort["currentValue"]))
            if task in ("deliver", "reject"):
                more = steering("_session/steering", {"outcome": "injected"})
                assert more["sessionId"] == "s1" and more["prompt"][0]["type"] == "text"
            elif task == "hold":
                # No steering advertised. The test lets the turn end once it sees the queue.
                while os.path.isdir(folder) and not os.path.exists(os.path.join(folder, "finish")):
                    time.sleep(0.01)
        update({"sessionUpdate": "tool_call_update", "toolCallId": "t" + str(turn),
                "status": "completed"})
        send({"id": ident, "result": {"stopReason": reason}})
"##;

impl Sandbox {
    /// Puts the fake agent ahead of any real one.
    fn with_fake_acp(mut self) -> Self {
        let bin = self.root.path().join("bin");
        fs::create_dir(&bin).unwrap();
        for program in ["opencode", "agy", "claude", "codex", "pi"] {
            let agent = bin.join(program);
            fs::write(&agent, FAKE_ACP).unwrap();
            fs::set_permissions(&agent, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut path = bin.into_os_string();
        path.push(":/usr/bin:/bin");
        self.env.insert("PATH".into(), path);
        self.env.insert(TERMINAL_VARIABLE.into(), "outer:1".into());
        self
    }

    fn start_profile(&self, host: &Host, tab: u64, profile: Agent, first: Option<&str>) {
        host.send(Command::Show(Some(tab)));
        agent(
            host,
            AgentCommand::StartProfile {
                tab,
                cwd: self.work(),
                agent: profile,
                first: first.map(str::to_owned),
                tuning: Default::default(),
                resume: None,
                profile: None,
            },
        );
    }

    fn acp_log(&self) -> Vec<serde_json::Value> {
        fs::read_to_string(self.root.path().join("bin/acp.log"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }
}

impl Seen {
    fn conversation(&self, tab: u64) -> Option<&Conversation> {
        self.updates.iter().rev().find_map(|u| match u {
            Update::Conversation(t, conversation) if *t == tab => Some(&**conversation),
            _ => None,
        })
    }

    fn reaches(&mut self, host: &Host, what: &str, done: impl Fn(&Conversation) -> bool) {
        self.until(host, what, |s| s.conversation(1).is_some_and(&done));
    }

    fn first_reply(&mut self, host: &Host, tab: u64) -> &Conversation {
        self.until(host, "the first reply", |s| {
            s.conversation(tab)
                .is_some_and(|c| c.phase == Phase::Ready && !said(c).is_empty())
        });
        self.conversation(tab).unwrap()
    }
}

fn agent(host: &Host, action: AgentCommand) {
    host.send(Command::Agent(action));
}

fn prompt(host: &Host, text: &str) {
    agent(
        host,
        AgentCommand::Prompt {
            tab: 1,
            text: text.into(),
        },
    );
}

/// A window with a fake agent ready in tab 1.
fn started(sandbox: &Sandbox) -> (Host, Seen) {
    let (_, host) = sandbox.window("c");
    host.send(Command::Show(Some(1)));
    agent(
        &host,
        AgentCommand::Start {
            tab: 1,
            cwd: sandbox.work(),
        },
    );
    let mut seen = Seen::default();
    seen.reaches(&host, "the session", |c| c.phase == Phase::Ready);
    (host, seen)
}

fn said(conversation: &Conversation) -> Vec<&str> {
    conversation
        .entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Message { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_resumed_chat_tells_its_history_and_says_when_the_transcript_is_gone() {
    let sandbox = Sandbox::new().with_fake_acp();
    let work = fs::canonicalize(sandbox.work()).unwrap();
    let project: String = work
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let kept = sandbox.root.path().join("h/.claude/projects").join(project);
    fs::create_dir_all(&kept).unwrap();
    fs::write(
        kept.join("abc.jsonl"),
        r#"{"type":"user","message":{"role":"user","content":"before the reboot"}}"#,
    )
    .unwrap();
    for (tab, id) in [(1, "abc"), (2, "gone")] {
        let (_, host) = sandbox.window(id);
        host.send(Command::Show(Some(tab)));
        agent(
            &host,
            AgentCommand::StartProfile {
                tab,
                cwd: work.clone(),
                agent: Agent::ClaudeCode,
                first: None,
                tuning: Default::default(),
                resume: Some(Resume {
                    session: id.into(),
                    worker: false,
                }),
                profile: None,
            },
        );
        let mut seen = Seen::default();
        seen.until(&host, "the resumed chat", |s| {
            s.conversation(tab)
                .is_some_and(|c| c.phase == Phase::Ready && !c.entries.is_empty())
        });
        let entries = &seen.conversation(tab).unwrap().entries;
        match id {
            "abc" => assert_eq!(entries[0], Entry::Prompt("before the reboot".into())),
            _ => assert!(matches!(&entries[0], Entry::Notice(why) if why.contains("transcript"))),
        }
        assert!(
            seen.updates
                .iter()
                .any(|u| matches!(u, Update::Resumable(t, Some(s)) if *t == tab && s == id))
        );
        let log = sandbox.acp_log();
        let started = log
            .iter()
            .rev()
            .find(|entry| entry["program"] == "claude")
            .unwrap();
        let argv = started["argv"].as_array().unwrap();
        let at = argv.iter().position(|a| a == "--resume").unwrap();
        assert_eq!(argv[at + 1], id);
        agent(&host, AgentCommand::Cancel { tab });
    }
}

#[test]
fn a_restored_worker_does_not_get_what_was_allowed_every_chat() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    let restored = |tab, worker| AgentCommand::StartProfile {
        tab,
        cwd: sandbox.work(),
        agent: Agent::ClaudeCode,
        first: None,
        tuning: Default::default(),
        resume: Some(Resume {
            session: "abc".into(),
            worker,
        }),
        profile: None,
    };
    let mode_of = |s: &Seen, tab| {
        let ready = s.conversation(tab).filter(|c| c.phase == Phase::Ready)?;
        Some(ready.options.mode.clone())
    };
    host.send(Command::Show(Some(1)));
    agent(&host, restored(1, false));
    seen.until(&host, "the chat", |s| mode_of(s, 1).is_some());
    host.send(Command::Commands(CommandAction::AcceptEdits(true)));
    let edits = Some(Some("acceptEdits".to_owned()));
    seen.until(&host, "edits accepted", |s| mode_of(s, 1) == edits);
    for (tab, worker, mode) in [(2, true, Some(None)), (3, false, edits)] {
        host.send(Command::Show(Some(tab)));
        agent(&host, restored(tab, worker));
        seen.until(&host, "the restored chat", |s| mode_of(s, tab) == mode);
    }
    host.send(Command::Show(Some(2)));
    worker_follows_yolo(&host, &mut seen);
}

/// Even with edits accepted globally, only yolo reaches the worker in tab 2.
fn worker_follows_yolo(host: &Host, seen: &mut Seen) {
    for (on, mode) in [(true, Some("yolo")), (false, None)] {
        host.send(Command::Commands(CommandAction::Yolo(on)));
        seen.until(host, "the worker's mode", |s| {
            s.conversation(2)
                .is_some_and(|c| c.phase == Phase::Ready && c.options.mode.as_deref() == mode)
        });
    }
}

#[test]
fn integrated_profiles_launch_their_own_program_and_send_the_first_prompt_once() {
    for (profile, program, args) in [
        (
            Agent::ClaudeCode,
            "claude",
            vec![
                "--print",
                "--verbose",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--include-partial-messages",
                "--permission-mode",
                "default",
                "--permission-prompt-tool",
                "stdio",
            ],
        ),
        (Agent::Codex, "codex", vec!["app-server"]),
        (Agent::Antigravity, "agy", vec!["acp"]),
        (Agent::Pi, "pi", vec!["--mode", "rpc"]),
        (Agent::OpenCode, "opencode", vec!["acp"]),
    ] {
        let sandbox = Sandbox::new().with_fake_acp();
        let (_, host) = sandbox.window("c");
        sandbox.start_profile(&host, 1, profile, Some("hello"));
        let mut seen = Seen::default();
        seen.first_reply(&host, 1);
        seen.says(&host, 1, profile, Some(Activity::Done));
        let log = sandbox.acp_log();
        assert_eq!(log[0]["program"], program);
        let mut args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        if profile == Agent::ClaudeCode {
            // Where the sandbox keeps pasted images, which it may read.
            let given = log[0]["argv"].as_array().unwrap();
            let folder = given.last().unwrap().as_str().unwrap();
            assert!(folder.ends_with("pr00fview/attachments"), "{folder}");
            args.extend(["--add-dir".into(), folder.to_owned()]);
        }
        assert_eq!(log[0]["argv"], serde_json::json!(args));
        assert_eq!(log[0]["cwd"], sandbox.work().to_str().unwrap());
        // It is named as a terminal is, so it can coordinate workers.
        assert!(
            log[0]["terminal"]
                .as_str()
                .is_some_and(|t| t.starts_with("1:"))
        );
        prompt(&host, "ask");
        seen.reaches(&host, "permission", |c| !c.asks.is_empty());
        seen.says(&host, 1, profile, Some(Activity::AwaitingReply));
        assert_eq!(said(seen.conversation(1).unwrap()), ["done: hello"]);
        agent(&host, AgentCommand::Cancel { tab: 1 });
        seen.reaches(&host, "cancel", |c| c.phase == Phase::Ready);
    }
}

#[test]
fn an_integrated_agent_plans_in_parallel_spawns_a_worker_and_hears_its_report() {
    let sandbox = Sandbox::new().with_fake_acp();
    orders_orchestrators(&sandbox, "Never merge on Fridays.\nSay why.");
    let (host, mut seen) = started(&sandbox);
    let terminal = sandbox.acp_log()[0]["terminal"]
        .as_str()
        .unwrap()
        .to_owned();
    let (_, list) = terminal.split_once(':').unwrap();
    let inside = |tab: u64| {
        let mut env = sandbox.env.clone();
        env.insert(TERMINAL_VARIABLE.into(), format!("{tab}:{list}").into());
        env
    };
    let prompts = || -> Vec<String> {
        let log = sandbox.acp_log();
        log.iter()
            .filter(|m| m["method"] == "session/prompt")
            .filter_map(|m| m["params"]["prompt"][0]["text"].as_str())
            .map(str::to_owned)
            .collect()
    };

    host.send(Command::Planning { tab: 1, on: true });
    seen.until(&host, "planning on", |s| {
        s.updates
            .iter()
            .any(|u| matches!(u, Update::Planning(tabs) if tabs == &[1]))
    });
    prompt(&host, "go");
    until("the instruction with the prompt", || prompts().len() == 1);
    assert!(
        prompts()[0].starts_with("go\n\n[Pr00fview]"),
        "{}",
        prompts()[0]
    );
    assert!(
        prompts()[0]
            .contains("From the user, for the orchestrator: Never merge on Fridays. Say why."),
        "{}",
        prompts()[0]
    );
    // What the user wrote is what the conversation shows.
    seen.reaches(&host, "the answer", |c| {
        c.phase == Phase::Ready && !said(c).is_empty()
    });
    assert!(
        seen.conversation(1)
            .unwrap()
            .entries
            .contains(&Entry::Prompt("go".into()))
    );

    let folder = sandbox.work().join("feature");
    fs::create_dir(&folder).unwrap();
    let task = sandbox.work().join("task.md");
    agents::ready(&inside(1), &task).unwrap();
    agents::spawn(&inside(1), &folder, &task).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    until("the worker's terminal", || {
        agents::news(&inside(1)).is_ok_and(|n| n.workers.first().is_some_and(|w| w.tab == Some(2)))
    });
    agents::report(&inside(2), "done").unwrap();
    until("the report submitted as a prompt", || prompts().len() == 2);
    assert!(prompts()[1].contains("pr00fview"), "{}", prompts()[1]);
    assert_eq!(
        agents::news(&inside(1)).unwrap().reports,
        [(folder, "done".to_owned())]
    );
}

/// The two possible inputs to a turn, and what the agent should actually read.
#[derive(Clone, Copy)]
enum Delivery {
    User,
    Report,
}

fn delivery_worker(sandbox: &Sandbox, host: &Host) -> (Env, Env, PathBuf) {
    let log = sandbox.acp_log();
    let terminal = log[0]["terminal"].as_str().unwrap();
    let (_, list) = terminal.split_once(':').unwrap();
    let inside = |tab: u64| {
        let mut env = sandbox.env.clone();
        env.insert(TERMINAL_VARIABLE.into(), format!("{tab}:{list}").into());
        env
    };
    let parent = inside(1);
    let folder = sandbox.work().join("feature");
    fs::create_dir(&folder).unwrap();
    agents::spawn(&parent, &folder, &sandbox.work().join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    until("the reporting worker", || {
        agents::news(&parent).is_ok_and(|n| n.workers.iter().any(|w| w.tab == Some(2)))
    });
    (parent, inside(2), folder)
}

/// Include both ordinary prompts and steers so a replay in a new turn is visible.
fn delivery_inputs(log: &[serde_json::Value]) -> Vec<(&str, &str)> {
    log.iter()
        .filter_map(|frame| {
            let kind = frame["method"]
                .as_str()
                .or_else(|| frame["type"].as_str())?;
            let text = match kind {
                "turn/start" | "turn/steer" => &frame["params"]["input"][0]["text"],
                "session/prompt" | "_session/steering" => &frame["params"]["prompt"][0]["text"],
                "prompt" | "steer" => &frame["message"],
                "user" => &frame["message"]["content"],
                _ => return None,
            };
            Some((kind, text.as_str().unwrap()))
        })
        .collect()
}

fn check_delivery(profile: Agent, task: &str, source: Delivery) {
    let sandbox = Sandbox::new().with_fake_acp();
    let bin = sandbox.root.path().join("bin");
    if task != "hold" {
        fs::write(bin.join("steering"), "").unwrap();
    }
    let user = matches!(source, Delivery::User);
    // A report is written into the turn at once; what the user queued waits for a tool.
    if task == "allow" && !user {
        fs::write(bin.join("late"), "").unwrap();
    }
    let queues = profile == Agent::ClaudeCode && task == "deliver" && user;
    if queues {
        fs::write(bin.join("second"), "").unwrap();
    }
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    sandbox.start_profile(&host, 1, profile, None);
    seen.reaches(&host, "the session", |c| c.phase == Phase::Ready);
    let worker = matches!(source, Delivery::Report).then(|| delivery_worker(&sandbox, &host));

    prompt(&host, task);
    seen.reaches(&host, "the active turn", |c| {
        c.phase == Phase::Working
            && match task {
                "allow" => !c.asks.is_empty(),
                _ if profile == Agent::ClaudeCode => c.entries.iter().any(|e| {
                    matches!(
                        e,
                        Entry::Tool {
                            state: ToolState::Running,
                            ..
                        }
                    )
                }),
                _ => !said(c).is_empty(),
            }
    });
    let expected = if let Some((_, reporter, _)) = &worker {
        agents::report(reporter, "private report text").unwrap();
        "pr00fview --agents wait"
    } else {
        prompt(&host, "new direction");
        "new direction"
    };
    if task == "hold" || task == "allow" || queues {
        if matches!(source, Delivery::User) {
            seen.reaches(&host, "the queued message", |c| c.queued == [expected]);
        }
        if task == "hold" || queues {
            fs::write(bin.join("finish"), "").unwrap();
        } else {
            // The fake insists the very next frame answers this permission.
            let ask = &seen.conversation(1).unwrap().asks[0];
            let choice = ask.choices.iter().find(|c| c.allows).unwrap().id.clone();
            agent(
                &host,
                AgentCommand::Answer {
                    tab: 1,
                    ask: ask.id,
                    choice,
                },
            );
        }
    }
    let fallback = matches!(task, "reject" | "silent" | "hold" | "allow");
    seen.reaches(&host, "delivery and an empty queue", |c| {
        c.phase == Phase::Ready
            && c.queued.is_empty()
            && (!fallback || said(c).iter().any(|s| s.contains(expected)))
    });
    // Let a further turn finish before counting. A second copy must not have
    // followed the acknowledgement, even if the report is still unread.
    prompt(&host, "after");
    seen.reaches(&host, "the next reply", |c| {
        c.phase == Phase::Ready && said(c).contains(&"done: after")
    });

    let log = sandbox.acp_log();
    let inputs = delivery_inputs(&log);
    let (start, steer) = match profile {
        Agent::Codex => ("turn/start", "turn/steer"),
        Agent::Pi => ("prompt", "steer"),
        Agent::ClaudeCode => ("user", "user"),
        Agent::OpenCode | Agent::Antigravity => ("session/prompt", "_session/steering"),
    };
    let text = inputs[1].1;
    if let Some((parent, _, folder)) = worker {
        assert!(text.contains(expected), "{inputs:?}");
        assert!(!text.contains("private report text"), "{inputs:?}");
        assert_eq!(
            agents::news(&parent).unwrap().reports,
            [(folder, "private report text".to_owned())]
        );
        assert!(agents::news(&parent).unwrap().reports.is_empty());
    } else {
        assert_eq!(text, expected);
    }
    let mut wanted = vec![(start, task)];
    if !fallback || task == "reject" || task == "silent" {
        wanted.push((steer, text));
    }
    if fallback {
        wanted.push((start, text));
    }
    wanted.push((start, "after"));
    assert_eq!(inputs, wanted);
    assert_eq!(
        log.iter()
            .filter(|m| m["request"]["subtype"] == "background_tasks")
            .count(),
        usize::from(task == "run")
    );
}

#[test]
fn integrated_delivery_codex() {
    check_delivery(Agent::Codex, "deliver", Delivery::User);
    check_delivery(Agent::Codex, "deliver", Delivery::Report);
}

#[test]
fn integrated_delivery_does_not_wait_forever_for_an_unanswered_steer() {
    for source in [Delivery::User, Delivery::Report] {
        check_delivery(Agent::Codex, "silent", source);
    }
}

#[test]
fn integrated_delivery_pi() {
    check_delivery(Agent::Pi, "deliver", Delivery::User);
    check_delivery(Agent::Pi, "deliver", Delivery::Report);
}

#[test]
fn integrated_delivery_opencode() {
    check_delivery(Agent::OpenCode, "deliver", Delivery::User);
    check_delivery(Agent::OpenCode, "deliver", Delivery::Report);
}

#[test]
fn integrated_delivery_antigravity() {
    check_delivery(Agent::Antigravity, "deliver", Delivery::User);
    check_delivery(Agent::Antigravity, "deliver", Delivery::Report);
}

#[test]
fn integrated_delivery_claude_only_backgrounds_bash() {
    for source in [Delivery::User, Delivery::Report] {
        check_delivery(Agent::ClaudeCode, "run", source);
        check_delivery(Agent::ClaudeCode, "deliver", source);
    }
}

#[test]
fn integrated_delivery_waits_for_permission() {
    for source in [Delivery::User, Delivery::Report] {
        check_delivery(Agent::ClaudeCode, "allow", source);
    }
}

#[test]
fn integrated_delivery_without_acp_steering_waits_for_the_next_turn() {
    for source in [Delivery::User, Delivery::Report] {
        check_delivery(Agent::OpenCode, "hold", source);
    }
}

#[test]
fn integrated_delivery_rejection_retries_once_as_a_prompt() {
    for profile in [Agent::Codex, Agent::Pi, Agent::Antigravity] {
        for source in [Delivery::User, Delivery::Report] {
            check_delivery(profile, "reject", source);
        }
    }
}

#[test]
fn an_integrated_agent_keeps_what_comes_while_it_works_and_drops_planning_when_it_ends() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    let terminal = sandbox.acp_log()[0]["terminal"].clone();
    let (_, list) = terminal.as_str().unwrap().split_once(':').unwrap();
    let mut env = sandbox.env.clone();
    env.insert(TERMINAL_VARIABLE.into(), format!("7:{list}").into());
    let work = sandbox.work();
    open(&host, &mut seen, 7, &work);
    host.send(Command::Show(Some(1)));

    prompt(&host, "ask");
    seen.reaches(&host, "the permission", |c| !c.asks.is_empty());
    let ask = seen.conversation(1).unwrap().asks[0].id;
    // Another agent sees it and writes to it; the user's window is a moment behind.
    let peers = agents::list(&env).unwrap().others;
    assert!(peers.iter().any(|peer| peer.tab == 1), "{peers:?}");
    agents::tell(&env, 1, "from a peer").unwrap();
    prompt(&host, "later");
    agent(
        &host,
        AgentCommand::Answer {
            tab: 1,
            ask,
            choice: "once".into(),
        },
    );
    seen.reaches(&host, "both sent", |c| {
        c.phase == Phase::Ready
            // What waited together went as one prompt.
            && said(c).iter().any(|text| {
                text.starts_with("done:") && text.contains("from a peer") && text.contains("later")
            })
    });

    host.send(Command::Planning { tab: 1, on: true });
    seen.until(&host, "planning on", |s| {
        s.updates
            .iter()
            .any(|u| matches!(u, Update::Planning(tabs) if tabs == &[1]))
    });
    // The first prompt takes the instruction with it.
    prompt(&host, "told");
    seen.reaches(&host, "it told", |c| {
        c.phase == Phase::Ready && said(c).iter().any(|text| text.starts_with("done: told"))
    });
    prompt(&host, "crash");
    seen.until(&host, "planning off with the agent", |s| {
        let last = s.updates.iter().rev().find_map(|u| match u {
            Update::Planning(tabs) => Some(tabs.clone()),
            _ => None,
        });
        last == Some(Vec::new())
    });
}

#[test]
fn an_integrated_agent_takes_a_prompt_asks_the_user_and_outlives_its_window() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    assert_eq!(seen.state(1), Some(TabState::Live));
    let log = sandbox.acp_log();
    assert_eq!(log[0]["argv"], serde_json::json!(["acp"]));
    // Nothing is run or read for the agent: no capability says otherwise.
    let capabilities = &log[1]["params"]["clientCapabilities"];
    assert_ne!(capabilities["terminal"], true, "{capabilities}");
    assert_ne!(capabilities["fs"]["readTextFile"], true, "{capabilities}");
    assert_ne!(capabilities["fs"]["writeTextFile"], true, "{capabilities}");

    prompt(&host, "ask");
    seen.reaches(&host, "the permission", |c| !c.asks.is_empty());
    seen.says(&host, 1, Agent::OpenCode, Some(Activity::AwaitingReply));
    let ask = seen.conversation(1).unwrap().asks[0].clone();
    // What the protocol cannot read is shown all the same.
    assert!(
        ask.title.contains("unread") && ask.title.ends_with("write\n[{\"path\":\"/w/notes\"}]")
    );
    // An answer that was not offered answers nothing, and nothing answers by itself.
    agent(
        &host,
        AgentCommand::Answer {
            tab: 1,
            ask: ask.id,
            choice: "always".into(),
        },
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(sandbox.acp_log().iter().all(|m| m["id"] != 901));

    // The window goes; the agent stays with its question.
    drop(host);
    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    host.send(Command::Show(Some(1)));
    let mut seen = Seen::default();
    seen.reaches(&host, "the question again", |c| c.asks.len() == 1);
    seen.says(&host, 1, Agent::OpenCode, Some(Activity::AwaitingReply));
    assert_eq!(seen.state(1), Some(TabState::Live));

    agent(
        &host,
        AgentCommand::Answer {
            tab: 1,
            ask: ask.id,
            choice: "no".into(),
        },
    );
    seen.reaches(&host, "the end of the turn", |c| {
        c.phase == Phase::Ready && c.ran
    });
    seen.says(&host, 1, Agent::OpenCode, Some(Activity::Done));
    let conversation = seen.conversation(1).unwrap();
    assert_eq!(said(conversation), ["no"]);
    assert_eq!(conversation.entries[0], Entry::Prompt("ask".into()));
    assert!(conversation.entries.iter().any(|e| matches!(
        e,
        Entry::Tool {
            state: ToolState::Done,
            ..
        }
    )));

    let pid = i32::try_from(sandbox.acp_log()[0]["pid"].as_i64().unwrap()).unwrap();
    host.send(Command::Close { tab: 1 });
    // SAFETY: `kill` with signal 0 only asks whether the process is there.
    until("the agent to end", || unsafe { libc::kill(pid, 0) } != 0);
    drop(host);
    until("the service to leave", || sandbox.services().is_empty());
}

#[test]
fn allowing_everything_answers_an_integrated_agent_until_it_is_taken_back() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    prompt(&host, "ask");
    seen.reaches(&host, "the permission", |c| !c.asks.is_empty());
    // What already waits is allowed too.
    host.send(Command::Commands(CommandAction::Yolo(true)));
    seen.reaches(&host, "the allowed turn", |c| {
        c.phase == Phase::Ready && c.asks.is_empty() && said(c).contains(&"once")
    });
    prompt(&host, "ask");
    seen.reaches(&host, "no question", |c| {
        c.phase == Phase::Ready && said(c).iter().filter(|t| **t == "once").count() == 2
    });
    host.send(Command::Commands(CommandAction::Yolo(false)));
    prompt(&host, "ask");
    seen.reaches(&host, "the permission again", |c| !c.asks.is_empty());
}

#[test]
fn yolo_and_allowing_everything_are_one_setting() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (_, host) = sandbox.window("c");
    host.send(Command::Show(Some(1)));
    let claude = |tab| AgentCommand::StartProfile {
        tab,
        cwd: sandbox.work(),
        agent: Agent::ClaudeCode,
        first: None,
        tuning: Default::default(),
        resume: None,
        profile: None,
    };
    agent(&host, claude(1));
    let mut seen = Seen::default();
    let mode = |c: &Conversation| c.options.mode.clone();
    seen.reaches(&host, "the session", |c| c.phase == Phase::Ready);
    host.send(Command::Commands(CommandAction::Yolo(true)));
    seen.reaches(&host, "yolo", |c| mode(c).as_deref() == Some("yolo"));
    // A new agent starts in what is in force.
    agent(&host, claude(2));
    host.send(Command::Show(Some(2)));
    seen.until(&host, "yolo from the start", |s| {
        s.conversation(2)
            .is_some_and(|c| mode(c).as_deref() == Some("yolo"))
    });
    host.send(Command::Show(Some(1)));
    let choose = |to: &str| AgentCommand::Mode {
        tab: 1,
        mode: to.into(),
    };
    agent(&host, choose("acceptEdits"));
    seen.reaches(&host, "another mode", |c| {
        mode(c).as_deref() == Some("acceptEdits")
    });
    let yolo = |s: &Seen| {
        s.updates.iter().rev().find_map(|u| match u {
            Update::Yolo(on) => Some(*on),
            _ => None,
        })
    };
    seen.until(&host, "nothing allowed", |s| yolo(s) == Some(false));
    // Accepting edits is one setting too: the footer hears it and every chat follows.
    let edits = |s: &Seen| {
        s.updates.iter().rev().find_map(|u| match u {
            Update::AcceptEdits(on) => Some(*on),
            _ => None,
        })
    };
    let other = |s: &Seen| s.conversation(2).and_then(mode);
    host.send(Command::Show(Some(2)));
    seen.until(&host, "edits accepted everywhere", |s| {
        edits(s) == Some(true) && other(s).as_deref() == Some("acceptEdits")
    });
    host.send(Command::Commands(CommandAction::AcceptEdits(false)));
    seen.until(&host, "edits asked for again", |s| {
        edits(s) == Some(false) && other(s).is_none()
    });
    host.send(Command::Commands(CommandAction::AcceptEdits(true)));
    seen.until(&host, "edits accepted from the footer", |s| {
        other(s).as_deref() == Some("acceptEdits")
    });
    host.send(Command::Show(Some(1)));
    agent(&host, choose("yolo"));
    seen.until(&host, "everything allowed", |s| yolo(s) == Some(true));
    host.send(Command::Commands(CommandAction::Yolo(false)));
    // What was chosen under it is still chosen.
    seen.reaches(&host, "edits accepted again", |c| {
        mode(c).as_deref() == Some("acceptEdits")
    });
}

#[test]
fn a_window_can_end_the_service_and_all_it_holds() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    prompt(&host, "orphan");
    let child = || sandbox.acp_log().iter().find_map(|m| m["child"].as_i64());
    until("the child", || child().is_some());
    let child = i32::try_from(child().unwrap()).unwrap();
    let (_, other) = sandbox.window("d");
    let mut others = Seen::default();
    other.send(Command::Connect);
    others.until(&other, "the other window", |s| {
        (s.updates.iter()).any(|u| matches!(u, Update::Link(Link::Connected)))
    });
    host.send(Command::Shutdown);
    seen.until(&host, "the service to say it left", |s| {
        s.updates.iter().any(|u| matches!(u, Update::ShutDown))
    });
    // Its window is still there, and nothing else is.
    until("the child to end", || !alive(child));
    until("the service to leave", || sandbox.services().is_empty());
    // The other window leaves it to the new version to bring the service back.
    std::thread::sleep(Duration::from_secs(2));
    assert!(sandbox.services().is_empty());
}

#[test]
fn stopping_a_turn_cancels_it_and_its_question() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    prompt(&host, "ask");
    seen.reaches(&host, "the permission", |c| !c.asks.is_empty());
    agent(&host, AgentCommand::Cancel { tab: 1 });
    seen.reaches(&host, "the turn to stop", |c| {
        c.phase == Phase::Ready && c.asks.is_empty()
    });
    let conversation = seen.conversation(1).unwrap();
    assert_eq!(said(conversation), ["cancelled"]);
    assert!(matches!(conversation.entries.last(), Some(Entry::Notice(n)) if n == "Stopped"));
    // The session goes on.
    prompt(&host, "again");
    seen.reaches(&host, "another turn", |c| {
        said(c).last() == Some(&"done: again")
    });
}

#[test]
fn an_agent_that_ends_says_why_and_takes_no_more() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    prompt(&host, "crash");
    seen.until(&host, "its end", |s| {
        s.state(1) == Some(TabState::Ended(Some(3)))
    });
    seen.reaches(&host, "the reason", |c| c.phase == Phase::Over);
    let notices: Vec<_> = seen
        .conversation(1)
        .unwrap()
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::Notice(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(notices.concat().contains("boom in the turn"), "{notices:?}");
}

#[test]
fn what_an_agent_started_ends_with_it_or_with_its_tab() {
    for task in ["orphan", "stubborn"] {
        let sandbox = Sandbox::new().with_fake_acp();
        let (host, _seen) = started(&sandbox);
        prompt(&host, task);
        let child = || sandbox.acp_log().iter().find_map(|m| m["child"].as_i64());
        until("the child", || child().is_some());
        let child = i32::try_from(child().unwrap()).unwrap();
        if task == "stubborn" {
            host.send(Command::Close { tab: 1 });
        }
        until("the child to end", || !alive(child));
        // The service leaves only once nothing of the agent is left.
        host.send(Command::Close { tab: 1 });
        drop(host);
        until("the service to leave", || sandbox.services().is_empty());
    }
}

#[test]
fn an_agent_that_floods_or_goes_silent_is_failed_and_ended() {
    for (task, why) in [("flood", "line over"), ("mute", "closed its output")] {
        let sandbox = Sandbox::new().with_fake_acp();
        let (host, mut seen) = started(&sandbox);
        prompt(&host, task);
        seen.reaches(&host, "the failure", |c| c.phase == Phase::Over);
        let last = seen.conversation(1).unwrap().entries.last();
        assert!(
            matches!(last, Some(Entry::Notice(n)) if n.contains(why)),
            "{last:?}"
        );
        let pid = i32::try_from(sandbox.acp_log()[0]["pid"].as_i64().unwrap()).unwrap();
        until("the agent to end", || !alive(pid));
    }
}

#[test]
fn an_agent_naming_too_much_leaves_the_window_connected() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    prompt(&host, "huge");
    seen.reaches(&host, "the end of the turn", |c| c.ran);
    assert_eq!(seen.conversation(1).unwrap().asks.len(), 0);
    assert!(
        !seen
            .updates
            .iter()
            .any(|u| matches!(u, Update::Link(Link::Reconnecting)))
    );
    // The permissions beyond those shown were refused, so the agent is not left waiting.
    until("the refusals", || {
        let refused = sandbox.acp_log();
        let refused = refused
            .iter()
            .filter(|m| m["result"]["outcome"]["outcome"] == "cancelled");
        refused.count() >= 24
    });
}

#[test]
fn an_agent_that_is_not_installed_is_reported_for_its_tab() {
    let mut sandbox = Sandbox::new();
    // No real `opencode` is reachable.
    sandbox.env.insert("PATH".into(), sandbox.work().into());
    let (_, host) = sandbox.window("c");
    agent(
        &host,
        AgentCommand::Start {
            tab: 1,
            cwd: sandbox.work(),
        },
    );
    let mut seen = Seen::default();
    seen.until(&host, "the reason", |s| {
        s.updates.iter().any(|u| {
            matches!(u, Update::Failed(Fault::AgentNotStarted { tab: 1, why }) if why.contains("opencode"))
        })
    });
}

#[test]
fn an_ended_agent_leaves_its_tab_to_the_shell_or_to_nothing() {
    for shell in [true, false] {
        let sandbox = Sandbox::new().with_fake_acp();
        let (host, mut seen) = started(&sandbox);
        prompt(&host, "crash");
        seen.until(&host, "its end", |s| {
            s.state(1) == Some(TabState::Ended(Some(3)))
        });
        let cwd = sandbox.work();
        if shell {
            host.send(Command::Launch { tab: 1, cwd });
            run(&host, "echo shell-$((1+1))");
            seen.shows(&host, "shell-2");
        } else {
            let cwd = cwd.join("gone");
            agent(&host, AgentCommand::Start { tab: 1, cwd });
            seen.until(&host, "the refusal", |s| {
                s.state(1) == Some(TabState::Interrupted)
            });
        }
        drop(host);
        let (_, host) = sandbox.window("c");
        host.send(Command::Connect);
        let mut seen = Seen::default();
        let records = |s: &Seen| {
            s.updates.iter().find_map(|u| match u {
                Update::Snapshot(records) => Some(records.iter().filter(|r| r.0 == 1).count()),
                _ => None,
            })
        };
        seen.until(&host, "the snapshot", |s| records(s).is_some());
        assert_eq!(records(&seen), Some(usize::from(shell)));
    }
}

#[test]
fn a_service_from_before_integrated_agents_is_asked_for_none() {
    unsupported_agent(
        br#"{"welcome":2}"#,
        AgentCommand::Start {
            tab: 1,
            cwd: "/w".into(),
        },
    );
}

#[test]
fn integrated_profiles_are_never_sent_to_an_opencode_only_service() {
    unsupported_agent(
        br#"{"welcome":2,"acp":true}"#,
        AgentCommand::StartProfile {
            tab: 1,
            cwd: "/w".into(),
            agent: Agent::Codex,
            first: Some("private".into()),
            tuning: Default::default(),
            resume: None,
            profile: None,
        },
    );
}

#[test]
fn native_profiles_never_send_a_prompt_to_an_old_adapter_service() {
    unsupported_agent(
        br#"{"welcome":2,"acp":true,"acp_profiles":true}"#,
        AgentCommand::StartProfile {
            tab: 1,
            cwd: "/w".into(),
            agent: Agent::Codex,
            first: Some("private".into()),
            tuning: Default::default(),
            resume: None,
            profile: None,
        },
    );
}

#[test]
fn restore_chats_never_sends_a_saved_profile_to_a_claude_only_resume_service() {
    unsupported_agent(
        br#"{"welcome":2,"acp":true,"acp_profiles":true,"agent_resume":true}"#,
        AgentCommand::StartProfile {
            tab: 1,
            cwd: "/w".into(),
            agent: Agent::OpenCode,
            first: None,
            tuning: Default::default(),
            resume: Some(Resume {
                session: "saved".into(),
                worker: false,
            }),
            profile: None,
        },
    );
}

#[test]
fn the_model_of_a_profile_is_never_sent_to_a_service_that_would_drop_it() {
    unsupported_agent(
        br#"{"welcome":2,"acp":true,"acp_profiles":true,"native_agents":["codex"]}"#,
        AgentCommand::StartProfile {
            tab: 1,
            cwd: "/w".into(),
            agent: Agent::Codex,
            first: None,
            tuning: pr00fview_core::domain::profile::Tuning {
                model: Some("small".into()),
                effort: None,
            },
            resume: None,
            profile: None,
        },
    );
}

fn unsupported_agent(welcome: &'static [u8], action: AgentCommand) {
    let sandbox = Sandbox::new();
    let folder = sandbox.socket().parent().unwrap().to_path_buf();
    fs::DirBuilder::new().mode(0o700).create(&folder).unwrap();
    let listener = UnixListener::bind(sandbox.socket()).unwrap();
    let older = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let read = |stream: &mut std::os::unix::net::UnixStream| {
            let mut head = [0; 4];
            stream.read_exact(&mut head).ok()?;
            let mut body = vec![0; u32::from_le_bytes(head) as usize];
            stream.read_exact(&mut body).ok()?;
            Some(String::from_utf8_lossy(&body).into_owned())
        };
        read(&mut stream).unwrap();
        stream
            .write_all(&(welcome.len() as u32).to_le_bytes())
            .unwrap();
        stream.write_all(welcome).unwrap();
        std::iter::from_fn(|| read(&mut stream)).collect::<Vec<_>>()
    });
    let (_, host) = sandbox.window("c");
    // Refused for what the service would do with it, not for lack of integrated agents.
    let outdated = matches!(
        &action,
        AgentCommand::StartProfile { resume, tuning, profile, .. }
            if resume.is_some() || !tuning.is_default() || profile.is_some()
    );
    agent(&host, action);
    let mut seen = Seen::default();
    seen.until(&host, "the refusal", |s| {
        s.state(1) == Some(TabState::Interrupted)
    });
    assert!(seen.updates.iter().any(|u| if outdated {
        matches!(u, Update::Failed(Fault::Service(why)) if why.contains("older"))
    } else {
        matches!(u, Update::Failed(Fault::NoIntegratedAgents))
    }));
    drop(host);
    assert!(older.join().unwrap().iter().all(|m| !m.contains("agent")));
}

#[test]
fn a_session_profile_is_never_sent_to_a_service_that_would_run_another() {
    unsupported_agent(
        br#"{"welcome":2,"acp":true,"acp_profiles":true,"native_agents":["codex"],"agent_tuning":true}"#,
        AgentCommand::StartProfile {
            tab: 1,
            cwd: "/w".into(),
            agent: Agent::Codex,
            first: None,
            tuning: Default::default(),
            resume: None,
            profile: Some("no profile has this name".into()),
        },
    );
}

/// A repository at `work` with a second worktree of it.
fn two_worktrees(sandbox: &Sandbox) -> (PathBuf, PathBuf) {
    let work = sandbox.work().canonicalize().unwrap();
    let other = work.parent().unwrap().join("other-worktree");
    let git = |arguments: &[&str]| {
        let done = std::process::Command::new("git")
            .arg("-C")
            .arg(&work)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "core.hooksPath=/nowhere"])
            .args(arguments)
            .output()
            .unwrap();
        assert!(done.status.success(), "{done:?}");
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "first"]);
    git(&[
        "worktree",
        "add",
        "-q",
        other.to_str().unwrap(),
        "-b",
        "other",
    ]);
    (work, other)
}

#[test]
fn one_approval_covers_every_worktree_until_the_line_changes_or_it_is_removed() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let (work, other) = two_worktrees(&sandbox);

    let id = agents::declare(&me, &work, "test", "touch ran", false, None).unwrap();
    seen.until(&host, "the declaration", |s| commands(s).len() == 1);
    approve(&host, &mut seen, 0);
    // Never declared in the other worktree: it runs there, in its own folder.
    let there = agents::run_command(&me, &other, "test").unwrap();
    assert_ne!(there, id);
    until("the run", || other.join("ran").exists());
    assert!(!work.join("ran").exists());

    for (line, overrides) in [("touch changed", false), ("touch ran", true)] {
        agents::declare(&me, &other, "test", line, overrides, None).unwrap();
        refused(
            agents::run_command(&me, &other, "test"),
            agents::Refused::NotApproved,
        );
    }
    agents::declare(&me, &other, "test", "touch ran", false, None).unwrap();
    until("the run to be over", || {
        agents::listed(&me).unwrap().iter().all(|e| e.run.is_none())
    });
    agents::run_command(&me, &other, "test").unwrap();
    until("it to end", || {
        agents::listed(&me).unwrap().iter().all(|e| e.run.is_none())
    });

    host.send(Command::Commands(CommandAction::Remove(id)));
    seen.until(&host, "the removal", |s| {
        commands(s).len() == 1 && !commands(s)[0].declaration.approved
    });
    refused(
        agents::run_command(&me, &other, "test"),
        agents::Refused::NotApproved,
    );
}

#[test]
fn a_worktree_lists_what_it_inherits_from_its_repository() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let (work, other) = two_worktrees(&sandbox);
    let elsewhere = work.parent().unwrap().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();

    agents::declare_with_args(&me, &work, "test", "touch ran", false, None).unwrap();
    agents::declare(&me, &work, "lint", "true", false, None).unwrap();
    seen.until(&host, "the declarations", |s| commands(s).len() == 2);
    let base = commands(&seen)[0].declaration.clone();
    host.send(Command::Commands(CommandAction::ApproveWithArgs {
        folder: base.folder,
        label: base.label,
        command: base.command,
        overrides: base.overrides,
        kind: base.kind,
    }));
    seen.until(&host, "the approval", |s| {
        commands(s)[0].declaration.approved
    });

    let inherited = |folder: &Path| -> Vec<CommandEntry> {
        let listed = agents::listed_in(&me, folder).unwrap();
        listed
            .into_iter()
            .filter(|e| e.declaration.id == 0)
            .collect()
    };
    // Only what was approved, exactly as it was.
    let there = inherited(&other);
    assert_eq!(there.len(), 1, "{there:?}");
    let declared = &there[0].declaration;
    assert_eq!(declared.folder, other);
    assert_eq!(declared.label, "test");
    assert_eq!(declared.command, "touch ran");
    assert!(declared.allow_args && declared.approved);
    // Looking declares nothing, and a folder of no repository inherits nothing.
    assert_eq!(agents::listed(&me).unwrap().len(), 2);
    assert!(inherited(&elsewhere).is_empty());
    assert!(inherited(&work).is_empty());

    // Its own declaration takes precedence.
    agents::declare(&me, &other, "test", "true", false, None).unwrap();
    assert!(inherited(&other).is_empty());
}

#[test]
fn removing_takes_the_approval_back_when_a_covered_worktree_is_gone() {
    // The entry removed is the one of the deleted worktree, then the one that stayed.
    for remove_gone in [true, false] {
        let mut sandbox = Sandbox::new();
        let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
        let me = inside(1);
        let (work, other) = two_worktrees(&sandbox);
        let id = agents::declare(&me, &work, "test", "touch ran", false, None).unwrap();
        seen.until(&host, "the declaration", |s| commands(s).len() == 1);
        approve(&host, &mut seen, 0);
        let there = agents::run_command(&me, &other, "test").unwrap();
        until("it to end", || {
            agents::listed(&me).unwrap().iter().all(|e| e.run.is_none())
        });

        fs::remove_dir_all(&other).unwrap();
        let removed = if remove_gone { there } else { id };
        host.send(Command::Commands(CommandAction::Remove(removed)));
        seen.until(&host, "the removal", |s| commands(s).len() == 1);
        fs::create_dir_all(&other).unwrap();
        refused(
            agents::run_command(&me, if remove_gone { &work } else { &other }, "test"),
            agents::Refused::NotApproved,
        );
    }
}

#[test]
fn a_removed_worktree_loses_its_commands_and_leaves_the_others_the_approval() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let (work, other) = two_worktrees(&sandbox);
    agents::declare(&me, &work, "lint", "true", false, None).unwrap();
    agents::declare(&me, &other, "test", "true", false, None).unwrap();
    seen.until(&host, "the declarations", |s| commands(s).len() == 2);
    approve(&host, &mut seen, 1);

    // A folder that is not absolute names nothing: every path starts with the empty one.
    for folder in ["", "gone"] {
        assert!(agents::forget_commands(&me, Path::new(folder)).is_err());
    }
    assert_eq!(agents::listed(&me).unwrap().len(), 3);
    // Nothing is pruned of a folder that is there.
    assert_eq!(agents::forget_commands(&me, &other).unwrap(), (0, 0));
    fs::remove_dir_all(&other).unwrap();
    assert_eq!(agents::forget_commands(&me, &other).unwrap(), (1, 0));
    // The approval had spread to the other worktree that declares commands: that one stays.
    let left = agents::listed(&me).unwrap();
    assert!(
        left.iter().all(|e| e.declaration.folder == work),
        "{left:?}"
    );
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(left[1].declaration.approved);
}

#[test]
fn yolo_is_turned_on_by_a_window_alone_and_ends_with_it() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let work = sandbox.work().canonicalize().unwrap();
    agents::declare(&me, &work, "test", "touch ran", false, None).unwrap();
    host.send(Command::Commands(CommandAction::Yolo(true)));
    seen.until(&host, "yolo", |s| {
        s.updates.iter().any(|u| matches!(u, Update::Yolo(true)))
    });
    agents::run_command(&me, &work, "test").unwrap();
    until("the run", || work.join("ran").exists());
    assert!(!agents::listed(&me).unwrap()[0].declaration.approved);

    drop(host);
    until("yolo to end with its window", || {
        matches!(
            agents::run_command(&me, &work, "test"),
            Err(agents::Error::Spawn(agents::Refused::NotApproved))
        )
    });
}

#[test]
fn accepting_edits_and_allowing_all_are_remembered_after_a_restart() {
    let sandbox = Sandbox::new().with_fake_acp();
    let restored = |seen: &mut Seen, host: &Host| {
        seen.until(host, "the levels", |s| {
            s.updates
                .iter()
                .any(|u| matches!(u, Update::AcceptEdits(_)))
        });
        (
            seen.updates
                .iter()
                .any(|u| matches!(u, Update::AcceptEdits(true))),
            seen.updates.iter().any(|u| matches!(u, Update::Yolo(true))),
        )
    };
    {
        let (host, mut seen) = started(&sandbox);
        host.send(Command::Commands(CommandAction::AcceptEdits(true)));
        host.send(Command::Commands(CommandAction::Yolo(true)));
        seen.until(&host, "allow all", |s| {
            s.updates.iter().any(|u| matches!(u, Update::Yolo(true)))
        });
        host.send(Command::Close { tab: 1 });
    }
    until("the service to leave", || sandbox.services().is_empty());

    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    let mut seen = Seen::default();
    assert_eq!(restored(&mut seen, &host), (true, true));
    host.send(Command::Show(Some(1)));
    agent(
        &host,
        AgentCommand::StartProfile {
            tab: 1,
            cwd: sandbox.work(),
            agent: Agent::ClaudeCode,
            first: None,
            tuning: Default::default(),
            resume: None,
            profile: None,
        },
    );
    seen.reaches(&host, "everything allowed", |c| {
        c.options.mode.as_deref() == Some("yolo")
    });
    // What was chosen under it is still chosen.
    host.send(Command::Commands(CommandAction::Yolo(false)));
    seen.reaches(&host, "edits accepted", |c| {
        c.options.mode.as_deref() == Some("acceptEdits")
    });
}

fn offered_model<'a>(chat: &'a Conversation, name: &str) -> &'a Model {
    chat.models
        .iter()
        .find(|m| m.name.contains(name))
        .unwrap_or_else(|| panic!("missing {name} in {:?}", chat.models))
}

fn offers_high(model: &Model) {
    assert!(model.efforts.iter().any(|e| e == "high"), "{model:?}");
}

fn check_controls(profile: Agent, other: Agent) {
    let sandbox = Sandbox::new().with_fake_acp();
    // Pi and ACP advertise /inspect. Codex takes a plain prompt.
    let inspect = if profile == Agent::Codex {
        "inspect"
    } else {
        "/inspect"
    };
    let chosen = {
        let (_, host) = sandbox.window("c");
        let mut seen = Seen::default();
        sandbox.start_profile(&host, 1, profile, Some("inspect"));
        let chat = seen.first_reply(&host, 1);
        let model = offered_model(chat, "Atlas");
        // ACP reports the efforts of the active model only.
        if matches!(profile, Agent::OpenCode | Agent::Antigravity) {
            offers_high(offered_model(chat, "Swift"));
        } else {
            offers_high(model);
        }
        if profile != Agent::Codex {
            assert!(
                chat.commands
                    .iter()
                    .any(|cmd| cmd.name == "inspect" && cmd.about == "Show active settings"),
                "{:?}",
                chat.commands
            );
        }
        // The service owns the encoding of provider and model in the picker.
        let chosen = model.id.clone();
        agent(
            &host,
            AgentCommand::Tune {
                tab: 1,
                model: Some(chosen.clone()),
                effort: Some("high".into()),
            },
        );
        prompt(&host, inspect);
        seen.reaches(&host, "the tuned reply", |c| {
            c.phase == Phase::Ready && said(c).len() == 2
        });
        let chat = seen.conversation(1).unwrap();
        assert_eq!(said(chat), ["swift low", "atlas high"]);
        offers_high(offered_model(chat, "Atlas"));
        assert_eq!(chat.options.model.as_ref(), Some(&chosen));
        assert_eq!(chat.options.effort.as_deref(), Some("high"));
        let log = sandbox.acp_log();
        assert_eq!(log.iter().filter(|m| m["pid"].is_number()).count(), 1);
        host.send(Command::Close { tab: 1 });
        chosen
    };
    until("the service to leave", || sandbox.services().is_empty());

    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    sandbox.start_profile(&host, 2, other, Some("inspect"));
    let other = seen.first_reply(&host, 2);
    assert_eq!(said(other), ["swift low"]);
    assert_ne!(other.options.model.as_ref(), Some(&chosen));
    assert_ne!(other.options.effort.as_deref(), Some("high"));

    // The first prompt of a new chat must already use the saved settings, also when
    // an ACP agent tells its commands after they were asked for.
    fs::write(sandbox.root.path().join("bin/commands-late"), "").unwrap();
    sandbox.start_profile(&host, 3, profile, Some(inspect));
    let chat = seen.first_reply(&host, 3);
    assert_eq!(said(chat), ["atlas high"]);
    assert_eq!(chat.options.model.as_ref(), Some(&chosen));
    assert_eq!(chat.options.effort.as_deref(), Some("high"));
}

#[test]
fn integrated_controls_codex() {
    check_controls(Agent::Codex, Agent::Pi);
}

#[test]
fn integrated_controls_pi() {
    check_controls(Agent::Pi, Agent::Codex);
}

#[test]
fn integrated_controls_opencode() {
    check_controls(Agent::OpenCode, Agent::Antigravity);
}

#[test]
fn integrated_controls_antigravity() {
    check_controls(Agent::Antigravity, Agent::OpenCode);
}

#[test]
fn a_new_chat_starts_with_the_model_effort_and_planning_chosen_before() {
    let sandbox = Sandbox::new().with_fake_acp();
    let planning = |seen: &Seen, tab| {
        seen.updates
            .iter()
            .rev()
            .find_map(|u| match u {
                Update::Planning(tabs) => Some(tabs.contains(&tab)),
                _ => None,
            })
            .unwrap_or(false)
    };
    {
        let (_, host) = sandbox.window("c");
        let mut seen = Seen::default();
        sandbox.start_profile(&host, 1, Agent::ClaudeCode, None);
        seen.reaches(&host, "ready", |c| c.phase == Phase::Ready);
        agent(
            &host,
            AgentCommand::Tune {
                tab: 1,
                model: Some("haiku".into()),
                effort: Some("low".into()),
            },
        );
        host.send(Command::Planning { tab: 1, on: true });
        seen.until(&host, "both chosen", |s| {
            planning(s, 1)
                && s.conversation(1)
                    .is_some_and(|c| c.options.model.is_some() && c.options.effort.is_some())
        });
        host.send(Command::Close { tab: 1 });
    }
    until("the service to leave", || sandbox.services().is_empty());

    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    let launches = || {
        let log = sandbox.acp_log();
        let argv = log.iter().filter(|line| line["argv"].is_array());
        argv.map(|line| (line["program"].clone(), line["argv"].to_string()))
            .collect::<Vec<_>>()
    };
    sandbox.start_profile(&host, 2, Agent::ClaudeCode, Some("hello"));
    seen.until(&host, "the first turn", |s| {
        planning(s, 2)
            && s.conversation(2).is_some_and(|c| {
                c.phase == Phase::Ready
                    && c.options.model.as_deref() == Some("haiku")
                    && c.options.effort.as_deref() == Some("low")
                    && !said(c).is_empty()
            })
    });
    let (_, argv) = launches().pop().unwrap();
    assert!(argv.contains(r#""--model","haiku""#), "{argv}");
    assert!(argv.contains(r#""--effort","low""#), "{argv}");
    let reply = said(seen.conversation(2).unwrap()).join("\n");
    assert!(reply.contains("For each user goal until"), "{reply}");

    // Each agent has its own model and effort.
    sandbox.start_profile(&host, 3, Agent::Codex, None);
    seen.until(&host, "codex", |s| {
        s.conversation(3).is_some_and(|c| c.phase == Phase::Ready)
    });
    assert_eq!(seen.conversation(3).unwrap().options.model, None);

    // Off is remembered too.
    host.send(Command::Show(Some(3)));
    host.send(Command::Planning { tab: 3, on: false });
    seen.until(&host, "planning off", |s| !planning(s, 3));
    sandbox.start_profile(&host, 4, Agent::ClaudeCode, None);
    seen.until(&host, "another chat", |s| {
        s.conversation(4).is_some_and(|c| c.phase == Phase::Ready)
    });
    assert!(!planning(&seen, 4));
}

/// The request for a worker's row, as the window hears it.
fn asked_to_list(seen: &Seen, folder: &Path) -> Option<Option<Agent>> {
    seen.updates.iter().find_map(|u| match u {
        Update::Spawn {
            folder: f, agent, ..
        } if f == folder => Some(*agent),
        _ => None,
    })
}

#[test]
fn a_worker_of_an_integrated_chat_is_an_integrated_chat_that_yolo_covers() {
    let sandbox = Sandbox::new().with_fake_acp();
    let work = sandbox.work();
    let folder = work.join("feature");
    fs::create_dir(&folder).unwrap();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    // A terminal tells the name of the list.
    open(&host, &mut seen, 9, &work);
    run(
        &host,
        "printf %s \"$PR00FVIEW_TERMINAL\" > me; echo said-$((1+1))",
    );
    seen.shows(&host, "said-2");
    let me = fs::read_to_string(work.join("me")).unwrap();
    let list = me.split_once(':').unwrap().1.to_owned();
    let inside = |tab: u64| {
        let mut env = sandbox.env.clone();
        env.insert(TERMINAL_VARIABLE.into(), format!("{tab}:{list}").into());
        env
    };
    let chat = |tab, cwd: &Path| AgentCommand::StartProfile {
        tab,
        cwd: cwd.into(),
        agent: Agent::ClaudeCode,
        first: None,
        tuning: Default::default(),
        resume: None,
        profile: None,
    };
    host.send(Command::Show(Some(1)));
    agent(&host, chat(1, &work));
    seen.reaches(&host, "the orchestrator", |c| c.phase == Phase::Ready);
    host.send(Command::Commands(CommandAction::Yolo(true)));

    let task = work.join("task.md");
    agents::spawn(&inside(1), &folder, &task).unwrap();
    seen.until(&host, "the request", |s| {
        asked_to_list(s, &folder).is_some()
    });
    assert_eq!(asked_to_list(&seen, &folder), Some(Some(Agent::ClaudeCode)));

    host.send(Command::Show(Some(2)));
    agent(&host, chat(2, &folder));
    let task_said = format!(
        "done: Read {} and do the task it describes.",
        task.display()
    );
    seen.until(&host, "the task done", |s| {
        s.conversation(2)
            .is_some_and(|c| said(c).contains(&task_said.as_str()))
    });
    let held = seen.conversation(2).unwrap();
    assert_eq!(held.options.mode.as_deref(), Some("yolo"));
    agent(
        &host,
        AgentCommand::Prompt {
            tab: 2,
            text: "allow".into(),
        },
    );
    // The fake agent goes on only once it is allowed.
    seen.until(&host, "its permission answered", |s| {
        s.conversation(2).is_some_and(|c| {
            let ran = c.entries.iter().any(|e| {
                matches!(
                    e,
                    Entry::Tool {
                        state: ToolState::Done,
                        ..
                    }
                )
            });
            ran && c.asks.is_empty() && c.phase == Phase::Ready
        })
    });
    host.send(Command::Commands(CommandAction::Yolo(false)));
    seen.until(&host, "yolo over", |s| {
        s.conversation(2).is_some_and(|c| c.options.mode.is_none())
    });
    agent(
        &host,
        AgentCommand::Prompt {
            tab: 2,
            text: "ask".into(),
        },
    );
    seen.until(&host, "its permission", |s| {
        s.conversation(2).is_some_and(|c| !c.asks.is_empty())
    });
    std::thread::sleep(Duration::from_millis(500));
    seen.until(&host, "nothing", |_| true);
    assert!(!seen.conversation(2).unwrap().asks.is_empty());

    let status = agents::status(&inside(1), Some(&folder)).unwrap();
    assert_eq!(status[0].tab, Some(2));
    assert_eq!(
        status[0].state,
        agents::WorkerState::Running(Some(Activity::AwaitingReply))
    );
    assert!(matches!(
        agents::close(&inside(1), Some(&folder)),
        Err(agents::Error::Spawn(agents::Refused::Awaiting))
    ));
    agent(&host, AgentCommand::Cancel { tab: 2 });
    seen.until(&host, "the turn over", |s| {
        s.conversation(2)
            .is_some_and(|c| c.asks.is_empty() && c.phase == Phase::Ready)
    });

    agents::report(&inside(2), "done").unwrap();
    let news = agents::news(&inside(1)).unwrap();
    assert_eq!(news.reports, [(folder.clone(), "done".to_owned())]);
    assert_eq!(news.workers[0].tab, Some(2));
    assert!(agents::tell(&inside(1), 2, "more").is_ok());
    seen.until(&host, "what was sent", |s| {
        s.conversation(2)
            .is_some_and(|c| said(c).iter().any(|t| t.contains("more")))
    });
    let closed = agents::close(&inside(1), Some(&folder)).unwrap();
    assert_eq!(closed.folders, std::slice::from_ref(&folder));
    seen.until(&host, "the row dropped", |s| {
        s.updates.iter().any(|u| matches!(u, Update::Dismiss(2)))
    });
}

/// A worker in tab 2, on screen, whose agent keeps what it is typed in `got`.
fn recording_worker(sandbox: &mut Sandbox) -> (Host, Seen, PathBuf) {
    recording(
        sandbox,
        "#!/bin/sh\nstty raw -echo\nprintf '\\033[?2004h'\ncat >got\n",
    )
}

fn recording(sandbox: &mut Sandbox, worker: &str) -> (Host, Seen, PathBuf) {
    let (host, mut seen, inside) = boss(sandbox, worker);
    let work = sandbox.work();
    // The orchestrator: an agent that waits and keeps what reaches it.
    let boss_agent = work.join("agy");
    fs::write(
        &boss_agent,
        "#!/bin/sh\nstty raw -echo\nprintf '\\033[?2004h'\n\
         printf '\\033]7501;state=working\\033\\\\'\nsleep 1\n\
         printf '\\033]7501;state=done\\033\\\\'\ncat >\"$0.got\"\n",
    )
    .unwrap();
    fs::set_permissions(&boss_agent, fs::Permissions::from_mode(0o755)).unwrap();
    run(&host, "./agy");
    seen.says(&host, 1, Agent::Antigravity, Some(Activity::Done));
    let folder = work.join("feature");
    fs::create_dir(&folder).unwrap();
    agents::spawn(&inside(1), &folder, &work.join("task.md")).unwrap();
    host.send(Command::Launch {
        tab: 2,
        cwd: folder.clone(),
    });
    seen.says(&host, 2, Agent::ClaudeCode, None);
    host.send(Command::Show(Some(2)));
    until("the worker's agent", || folder.join("got").exists());
    (host, seen, folder.join("got"))
}

fn asked_to_confirm(seen: &Seen) -> Vec<(u64, Option<String>)> {
    let asked = seen.updates.iter().filter_map(|u| match u {
        Update::Confirm { tab, text } => Some((*tab, text.clone())),
        _ => None,
    });
    asked.collect()
}

fn typed(host: &Host, text: &str) {
    for c in text.chars() {
        host.send(Command::Key(KeyPress {
            key: c.to_string(),
            text: Some(c.to_string()),
            ..KeyPress::default()
        }));
    }
}

#[test]
fn enter_on_a_message_to_a_worker_asks_first_and_can_be_relayed() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, got) = recording_worker(&mut sandbox);
    let read = || fs::read_to_string(&got).unwrap_or_default();
    // Nothing written: Enter is just a key.
    press(&host, "enter", false);
    until("the empty Enter", || read() == "\r");
    assert!(asked_to_confirm(&seen).is_empty());

    typed(&host, "hix");
    press(&host, "backspace", false);
    press(&host, "enter", false);
    seen.until(&host, "the question", |s| !asked_to_confirm(s).is_empty());
    assert_eq!(asked_to_confirm(&seen), [(2, Some("hi".to_owned()))]);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(read(), "\rhix\x7f");

    host.send(Command::Enter { tab: 2 });
    until("the confirmed Enter", || read() == "\rhix\x7f\r");

    typed(&host, "go");
    press(&host, "enter", false);
    seen.until(&host, "asked again", |s| asked_to_confirm(s).len() == 2);
    host.send(Command::Relay {
        tab: 2,
        text: "go".into(),
    });
    seen.until(&host, "relayed", |s| {
        s.updates.iter().any(|u| matches!(u, Update::Relayed(2)))
    });
    let boss_got = sandbox.work().join("agy.got");
    until("the orchestrator", || {
        fs::read_to_string(&boss_got).is_ok_and(|got| {
            got.contains("[Pr00fview]")
                && got.contains("feature")
                && got.contains("sent you this")
                && got.contains("go")
                && !got.contains("relay it")
        })
    });
}

#[test]
fn a_message_queued_while_a_command_runs_moves_it_aside_and_reaches_the_agent() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (_, host) = sandbox.window("c");
    host.send(Command::Show(Some(1)));
    agent(
        &host,
        AgentCommand::StartProfile {
            tab: 1,
            cwd: sandbox.work(),
            agent: Agent::ClaudeCode,
            first: None,
            tuning: Default::default(),
            resume: None,
            profile: None,
        },
    );
    let mut seen = Seen::default();
    seen.reaches(&host, "the session", |c| c.phase == Phase::Ready);
    let running = |c: &Conversation| {
        c.entries.iter().any(|e| {
            matches!(
                e,
                Entry::Tool {
                    state: ToolState::Running,
                    ..
                }
            )
        })
    };

    // A permission it waits for is left alone, and so is what is queued meanwhile.
    prompt(&host, "allow");
    seen.reaches(&host, "the permission", |c| !c.asks.is_empty());
    prompt(&host, "later");
    seen.reaches(&host, "the queue", |c| c.queued == ["later"]);
    let ask = seen.conversation(1).unwrap().asks[0].clone();
    let choice = ask.choices.iter().find(|c| c.allows).unwrap().id.clone();
    agent(
        &host,
        AgentCommand::Answer {
            tab: 1,
            ask: ask.id,
            choice,
        },
    );
    seen.reaches(&host, "what waited", |c| {
        c.phase == Phase::Ready && said(c).contains(&"done: later")
    });

    prompt(&host, "run");
    seen.reaches(&host, "the command", running);
    prompt(&host, "now");
    seen.reaches(&host, "the message read", |c| {
        c.phase == Phase::Ready && said(c).contains(&"read: now") && c.queued.is_empty()
    });
}

/// A connection that speaks as a window from before: it greets with no capability.
fn old_window(sandbox: &Sandbox, list: &str) -> UnixStream {
    let mut stream = UnixStream::connect(sandbox.socket()).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    frame(&mut stream, &format!(r#"{{"hello":2,"list":"{list}"}}"#));
    assert!(read_reply(&mut stream).contains("welcome"));
    frame(&mut stream, r#"{"do":"list"}"#);
    stream
}

#[test]
fn a_choice_to_ask_made_with_no_connection_is_kept() {
    let sandbox = Sandbox::new().with_fake_acp();
    {
        let (host, mut seen) = started(&sandbox);
        host.send(Command::Commands(CommandAction::AcceptEdits(true)));
        seen.until(&host, "edits accepted", |s| {
            s.updates
                .iter()
                .any(|u| matches!(u, Update::AcceptEdits(true)))
        });
        host.send(Command::Close { tab: 1 });
    }
    until("the service to leave", || sandbox.services().is_empty());

    let (_, host) = sandbox.window("c");
    host.send(Command::Commands(CommandAction::AcceptEdits(false)));
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &sandbox.work());
    // Answered after everything the connection says first.
    host.send(Command::Show(Some(1)));
    seen.until(&host, "the levels", |s| !s.screen.lines.is_empty());
    assert!(
        !seen
            .updates
            .iter()
            .any(|u| matches!(u, Update::AcceptEdits(true)))
    );
}

#[test]
fn a_confirmed_enter_never_answers_a_question_the_worker_asked_meanwhile() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, got) = recording(
        &mut sandbox,
        "#!/bin/sh\nstty raw -echo\nprintf '\\033[?2004h'\nexec 3<&0\ncat <&3 >got &\n\
         while [ ! -e ask ]; do sleep 0.02; done\n\
         printf '\\033]7501;state=blocked:kind=permission\\033\\\\'\nwait\n",
    );
    let read = || fs::read_to_string(&got).unwrap_or_default();
    typed(&host, "hi");
    press(&host, "enter", false);
    seen.until(&host, "the question", |s| !asked_to_confirm(s).is_empty());
    fs::write(got.with_file_name("ask"), "").unwrap();
    seen.says(&host, 2, Agent::ClaudeCode, Some(Activity::AwaitingReply));
    host.send(Command::Enter { tab: 2 });
    seen.until(&host, "why it was not sent", |s| {
        s.updates
            .iter()
            .any(|u| matches!(u, Update::Failed(Fault::Service(_))))
    });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(read(), "hi");
}

#[test]
fn a_window_that_cannot_confirm_does_not_lose_its_enter_to_a_worker() {
    let mut sandbox = Sandbox::new();
    let (host, _seen, got) = recording_worker(&mut sandbox);
    let me = fs::read_to_string(sandbox.work().join("me")).unwrap();
    let mut old = old_window(&sandbox, me.split_once(':').unwrap().1);
    drop(host);
    frame(&mut old, r#"{"do":"show","tab":2}"#);
    for key in ["h", "enter"] {
        frame(
            &mut old,
            &format!(
                r#"{{"do":"key","key":"{key}","control":false,"alt":false,"shift":false,"platform":false}}"#
            ),
        );
    }
    until("the Enter", || {
        fs::read_to_string(&got).is_ok_and(|got| got == "h\r")
    });
}

#[test]
fn a_prompt_edited_with_the_mouse_is_not_relayed_from_a_guess() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, _) = recording(
        &mut sandbox,
        "#!/bin/sh\nstty raw -echo\nprintf '\\033[?2004h\\033[?1000h\\033[?1006hready'\ncat >got\n",
    );
    seen.shows(&host, "ready");
    typed(&host, "hi");
    host.send(Command::Mouse {
        button: MouseButton::Left,
        action: MouseAction::Press,
        at: SelectPoint {
            column: 1,
            row: 0,
            right_half: false,
        },
        alt: false,
        control: false,
    });
    typed(&host, "x");
    press(&host, "enter", false);
    seen.until(&host, "the question", |s| !asked_to_confirm(s).is_empty());
    assert_eq!(asked_to_confirm(&seen), [(2, None)]);
}

#[test]
fn a_relay_leaves_alone_a_draft_that_is_not_the_text_relayed() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, got) = recording_worker(&mut sandbox);
    let read = || fs::read_to_string(&got).unwrap_or_default();
    typed(&host, "hi");
    press(&host, "enter", false);
    seen.until(&host, "the question", |s| !asked_to_confirm(s).is_empty());
    typed(&host, "more");
    host.send(Command::Relay {
        tab: 2,
        text: "hi".into(),
    });
    seen.until(&host, "relayed", |s| {
        s.updates.iter().any(|u| matches!(u, Update::Relayed(2)))
    });
    typed(&host, "!");
    until("what followed", || read().ends_with('!'));
    assert_eq!(read(), "himore!");
}

#[test]
fn a_worker_chat_keeps_its_limit_when_the_service_restarts() {
    let sandbox = Sandbox::new().with_fake_acp();
    let work = sandbox.work();
    let folder = work.join("feature");
    fs::create_dir(&folder).unwrap();
    let chat = |tab, cwd: &Path| AgentCommand::StartProfile {
        tab,
        cwd: cwd.into(),
        agent: Agent::ClaudeCode,
        first: None,
        tuning: Default::default(),
        resume: None,
        profile: None,
    };
    let list;
    {
        let (_, host) = sandbox.window("c");
        let mut seen = Seen::default();
        open(&host, &mut seen, 9, &work);
        run(
            &host,
            "printf %s \"$PR00FVIEW_TERMINAL\" > me; echo said-$((1+1))",
        );
        seen.shows(&host, "said-2");
        let me = fs::read_to_string(work.join("me")).unwrap();
        list = me.split_once(':').unwrap().1.to_owned();
        let mut env = sandbox.env.clone();
        env.insert(TERMINAL_VARIABLE.into(), format!("1:{list}").into());
        host.send(Command::Show(Some(1)));
        agent(&host, chat(1, &work));
        seen.reaches(&host, "the orchestrator", |c| c.phase == Phase::Ready);
        agents::spawn(&env, &folder, &work.join("task.md")).unwrap();
        seen.until(&host, "the request", |s| {
            asked_to_list(s, &folder).is_some()
        });
        agent(&host, chat(2, &folder));
        seen.until(&host, "the worker", |s| s.state(2) == Some(TabState::Live));
        for pid in sandbox.services() {
            // SAFETY: `kill` has no memory preconditions.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
    until("the service to leave", || sandbox.services().is_empty());

    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    host.send(Command::Commands(CommandAction::AcceptEdits(true)));
    let mut seen = Seen::default();
    seen.until(&host, "global edits enabled", |s| {
        s.updates
            .iter()
            .any(|u| matches!(u, Update::AcceptEdits(true)))
    });
    host.send(Command::Show(Some(2)));
    // No resume id or worker flag. An old window only knows the tab and folder.
    let mut old = old_window(&sandbox, &list);
    frame(
        &mut old,
        &serde_json::json!({
            "do": "agent", "act": "start-profile", "tab": 2, "cwd": folder,
            "profile": Agent::ClaudeCode.command(),
        })
        .to_string(),
    );
    seen.until(&host, "the worker again", |s| {
        s.conversation(2).is_some_and(|c| c.phase == Phase::Ready)
    });
    assert_eq!(seen.conversation(2).unwrap().options.mode, None);
    worker_follows_yolo(&host, &mut seen);

    // Another chat in the same folder is independent. Closing the worker ends
    // the restriction even if a window later reuses its tab number.
    for tab in [3, 2] {
        if tab == 2 {
            host.send(Command::Close { tab });
        }
        host.send(Command::Show(Some(tab)));
        agent(&host, chat(tab, &folder));
        seen.until(&host, "a regular chat", |s| {
            s.conversation(tab).is_some_and(|c| {
                c.phase == Phase::Ready && c.options.mode.as_deref() == Some("acceptEdits")
            })
        });
    }
}

#[test]
fn a_window_from_before_categories_can_approve_a_command_of_another_one() {
    let mut sandbox = Sandbox::new();
    let (_host, _seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let work = sandbox.work().canonicalize().unwrap();
    agents::declare(&me, &work, "compile", "make", false, Some(Kind::Build)).unwrap();
    let name = fs::read_to_string(work.join("me")).unwrap();
    let mut old = old_window(&sandbox, name.split_once(':').unwrap().1);
    let folder = agents::listed(&me).unwrap()[0].declaration.folder.clone();
    let approve = |command: &str, overrides| {
        serde_json::json!({
            "do": "queue", "what": "approve", "folder": folder, "label": "compile",
            "command": command, "overrides": overrides,
        })
        .to_string()
    };
    frame(&mut old, &approve("make other", false));
    frame(&mut old, &approve("make", true));
    let flush = |old: &mut _| {
        frame(old, r#"{"do":"processes","tabs":[]}"#);
        loop {
            let reply = read_reply(old);
            assert!(!reply.is_empty());
            if reply.contains(r#""is":"processes""#) {
                break;
            }
        }
    };
    flush(&mut old);
    assert!(!agents::listed(&me).unwrap()[0].declaration.approved);
    agents::declare_with_args(&me, &work, "compile", "make", false, Some(Kind::Build)).unwrap();
    frame(&mut old, &approve("make", false));
    flush(&mut old);
    assert!(!agents::listed(&me).unwrap()[0].declaration.approved);
    agents::declare(&me, &work, "compile", "make", false, Some(Kind::Build)).unwrap();
    frame(&mut old, &approve("make", false));
    until("the yes", || {
        agents::listed(&me).unwrap()[0].declaration.approved
    });
}

/// Two turns of `profile` in tab 1, each with the point before it.
fn two_turns(sandbox: &Sandbox, profile: Agent) -> (Host, Seen) {
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    sandbox.start_profile(&host, 1, profile, None);
    seen.reaches(&host, "the session", |c| c.phase == Phase::Ready);
    for (count, text) in ["turn one", "turn two"].into_iter().enumerate() {
        prompt(&host, text);
        seen.reaches(&host, "the reply", |c| {
            c.phase == Phase::Ready
                && said(c).len() == count + 1
                && c.checkpoints.len() == count + 1
        });
    }
    (host, seen)
}

fn rewind(host: &Host, seen: &Seen, prompt: &str) {
    let entries = &seen.conversation(1).unwrap().entries;
    let at = entries
        .iter()
        .position(|e| matches!(e, Entry::Prompt(text) if text == prompt))
        .unwrap();
    agent(host, AgentCommand::Rewind { tab: 1, at });
}

fn check_rewind(profile: Agent) {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = two_turns(&sandbox, profile);
    rewind(&host, &seen, "turn two");
    seen.reaches(&host, "the second turn gone", |c| {
        c.phase == Phase::Ready && said(c) == ["done: turn one"] && c.checkpoints.len() == 1
    });
    prompt(&host, "turn three");
    seen.reaches(&host, "a turn after going back", |c| {
        c.phase == Phase::Ready && said(c) == ["done: turn one", "done: turn three"]
    });
    let log = sandbox.acp_log();
    match profile {
        Agent::Codex => assert!(
            log.iter()
                .any(|l| l["method"] == "thread/revert" && l["params"]["beforeTurnId"].is_string()),
            "{log:?}"
        ),
        Agent::Pi => assert!(
            log.iter()
                .any(|l| l["type"] == "fork" && l["entryId"] == "e-two"),
            "{log:?}"
        ),
        _ => {
            let again = log.iter().rfind(|l| l["argv"].is_array()).unwrap();
            let argv = again["argv"].to_string();
            assert!(
                argv.contains(r#""--resume","s-fake""#)
                    && argv.contains(r#""--resume-session-at","u-one""#),
                "{argv}"
            );
        }
    }
}

#[test]
fn integrated_rewind_codex() {
    check_rewind(Agent::Codex);
}

#[test]
fn integrated_rewind_pi() {
    check_rewind(Agent::Pi);
}

#[test]
fn integrated_rewind_claude() {
    check_rewind(Agent::ClaudeCode);
}

#[test]
fn integrated_rewind_claude_to_the_first_prompt_starts_afresh() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = two_turns(&sandbox, Agent::ClaudeCode);
    rewind(&host, &seen, "turn one");
    seen.reaches(&host, "nothing left", |c| {
        c.phase == Phase::Ready && c.entries.is_empty() && c.session.is_none()
    });
    let log = sandbox.acp_log();
    let again = log.iter().rfind(|l| l["argv"].is_array()).unwrap();
    assert!(!again["argv"].to_string().contains("--resume"), "{again}");
}

#[test]
fn an_integrated_rewind_that_fails_is_told_and_changes_nothing() {
    for profile in [Agent::Codex, Agent::Pi, Agent::ClaudeCode] {
        let sandbox = Sandbox::new().with_fake_acp();
        fs::write(sandbox.root.path().join("bin/refuse"), "").unwrap();
        let (host, mut seen) = two_turns(&sandbox, profile);
        rewind(&host, &seen, "turn two");
        seen.reaches(&host, "why it could not", |c| {
            c.phase == Phase::Ready
                && c.entries.iter().any(
                    |e| matches!(e, Entry::Notice(why) if why.starts_with("Could not go back")),
                )
        });
        let kept = seen.conversation(1).unwrap();
        assert_eq!(
            said(kept),
            ["done: turn one", "done: turn two"],
            "{profile:?}"
        );
        assert_eq!(kept.checkpoints.len(), 2);
        prompt(&host, "turn three");
        seen.reaches(&host, "the chat going on", |c| {
            c.phase == Phase::Ready && said(c).last() == Some(&"done: turn three")
        });
    }
}

#[test]
fn the_prompt_after_a_failed_claude_rewind_can_be_gone_back_to() {
    let sandbox = Sandbox::new().with_fake_acp();
    fs::write(sandbox.root.path().join("bin/refuse"), "").unwrap();
    let work = fs::canonicalize(sandbox.work()).unwrap();
    let project: String = work
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let kept = sandbox.root.path().join("h/.claude/projects").join(project);
    fs::create_dir_all(&kept).unwrap();
    // What Claude Code keeps of the two turns.
    fs::write(
        kept.join("s-fake.jsonl"),
        concat!(
            r#"{"type":"user","uuid":"p","message":{"content":"turn one"}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"u-one","parentUuid":"p","message":{"id":"m","content":[{"type":"text","text":"done: turn one"}]}}"#,
            "\n",
            r#"{"type":"user","uuid":"q","parentUuid":"u-one","message":{"content":"turn two"}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"u-two","parentUuid":"q","message":{"id":"n","content":[{"type":"text","text":"done: turn two"}]}}"#,
        ),
    )
    .unwrap();
    let (host, mut seen) = two_turns(&sandbox, Agent::ClaudeCode);
    rewind(&host, &seen, "turn two");
    seen.reaches(&host, "why it could not", |c| {
        c.phase == Phase::Ready && c.entries.iter().any(|e| matches!(e, Entry::Notice(_)))
    });
    prompt(&host, "turn three");
    seen.reaches(&host, "the reply", |c| {
        c.phase == Phase::Ready && said(c).last() == Some(&"done: turn three")
    });
    let checkpoints = &seen.conversation(1).unwrap().checkpoints;
    assert_eq!(checkpoints.len(), 3, "{checkpoints:?}");
    assert_eq!(checkpoints[2].1, "u-two");
}

#[test]
fn an_acp_chat_offers_nothing_to_go_back_to() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    prompt(&host, "one");
    seen.reaches(&host, "the reply", |c| {
        c.phase == Phase::Ready && said(c) == ["done: one"]
    });
    assert!(seen.conversation(1).unwrap().checkpoints.is_empty());
}

#[test]
fn an_integrated_rewind_never_answered_ends_the_agent_instead_of_hanging() {
    let mut sandbox = Sandbox::new().with_fake_acp();
    sandbox
        .env
        .insert("PR00FVIEW_REWIND_WAIT_MS".into(), "500".into());
    fs::write(sandbox.root.path().join("bin/mute"), "").unwrap();
    let (host, mut seen) = two_turns(&sandbox, Agent::Codex);
    rewind(&host, &seen, "turn two");
    seen.reaches(&host, "the agent given up", |c| c.phase == Phase::Over);
    // What it may or may not remember is left as shown, with nobody to ask.
    let shown = seen.conversation(1).unwrap();
    assert_eq!(said(shown), ["done: turn one", "done: turn two"]);
}

#[test]
fn a_claude_restart_right_after_a_rewind_still_forgets_what_was_rewound() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = two_turns(&sandbox, Agent::ClaudeCode);
    rewind(&host, &seen, "turn two");
    seen.reaches(&host, "the second turn gone", |c| {
        c.phase == Phase::Ready && c.checkpoints.len() == 1
    });
    agent(
        &host,
        AgentCommand::Restart {
            tab: 1,
            options: pr00fview_core::domain::session::Options::default(),
            resume: Some("s-fake".into()),
        },
    );
    prompt(&host, "turn three");
    seen.reaches(&host, "the reply", |c| {
        c.phase == Phase::Ready && said(c).last() == Some(&"done: turn three")
    });
    let log = sandbox.acp_log();
    let started: Vec<_> = log.iter().filter(|l| l["argv"].is_array()).collect();
    assert_eq!(started.len(), 3, "{started:?}");
    let argv = started[2]["argv"].to_string();
    assert!(argv.contains(r#""--resume-session-at","u-one""#), "{argv}");
}

#[test]
fn a_resumed_claude_chat_can_go_back_to_what_it_said_before() {
    let sandbox = Sandbox::new().with_fake_acp();
    let work = fs::canonicalize(sandbox.work()).unwrap();
    let project: String = work
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let kept = sandbox.root.path().join("h/.claude/projects").join(project);
    fs::create_dir_all(&kept).unwrap();
    fs::write(
        kept.join("abc.jsonl"),
        concat!(
            r#"{"type":"user","uuid":"p","message":{"content":"old"}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"u-old","parentUuid":"p","message":{"id":"m","content":[{"type":"text","text":"done: old"}]}}"#,
        ),
    )
    .unwrap();
    let (_, host) = sandbox.window("c");
    host.send(Command::Show(Some(1)));
    agent(
        &host,
        AgentCommand::StartProfile {
            tab: 1,
            cwd: sandbox.work(),
            agent: Agent::ClaudeCode,
            first: None,
            tuning: Default::default(),
            resume: Some(Resume {
                session: "abc".into(),
                worker: false,
            }),
            profile: None,
        },
    );
    let mut seen = Seen::default();
    seen.reaches(&host, "the history", |c| c.phase == Phase::Ready);
    // The first prompt of the transcript starts afresh.
    assert_eq!(
        seen.conversation(1).unwrap().checkpoints,
        [(0, String::new())]
    );
    prompt(&host, "turn one");
    seen.reaches(&host, "a checkpoint for the new prompt", |c| {
        c.phase == Phase::Ready && c.checkpoints.len() == 2
    });
    assert_eq!(seen.conversation(1).unwrap().checkpoints[1].1, "u-old");
}

#[test]
fn allow_all_that_was_turned_off_stays_off_after_a_restart() {
    let sandbox = Sandbox::new();
    let heard = |s: &Seen| {
        s.updates.iter().rev().find_map(|u| match u {
            Update::Yolo(on) => Some(*on),
            _ => None,
        })
    };
    {
        let (host, mut seen) = started(&sandbox);
        host.send(Command::Commands(CommandAction::Yolo(true)));
        seen.until(&host, "allow all", |s| heard(s) == Some(true));
        host.send(Command::Commands(CommandAction::Yolo(false)));
        seen.until(&host, "allow all off", |s| heard(s) == Some(false));
        host.send(Command::Close { tab: 1 });
    }
    until("the service to leave", || sandbox.services().is_empty());

    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    let mut seen = Seen::default();
    seen.until(&host, "the level", |s| heard(s).is_some());
    assert_eq!(heard(&seen), Some(false));
}

#[test]
fn a_claude_rewind_outlives_the_service_until_the_next_prompt() {
    let sandbox = Sandbox::new().with_fake_acp();
    let work = fs::canonicalize(sandbox.work()).unwrap();
    let project: String = work
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let kept = sandbox.root.path().join("h/.claude/projects").join(project);
    fs::create_dir_all(&kept).unwrap();
    fs::write(
        kept.join("abc.jsonl"),
        concat!(
            r#"{"type":"user","uuid":"p","message":{"content":"old"}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"u-old","parentUuid":"p","message":{"id":"m","content":[{"type":"text","text":"done: old"}]}}"#,
            "\n",
            r#"{"type":"user","uuid":"q","parentUuid":"u-old","message":{"content":"new"}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"u-new","parentUuid":"q","message":{"id":"n","content":[{"type":"text","text":"done: new"}]}}"#,
        ),
    )
    .unwrap();
    let resume = |host: &Host| {
        host.send(Command::Show(Some(1)));
        agent(
            host,
            AgentCommand::StartProfile {
                tab: 1,
                cwd: sandbox.work(),
                agent: Agent::ClaudeCode,
                first: None,
                tuning: Default::default(),
                resume: Some(Resume {
                    session: "abc".into(),
                    worker: false,
                }),
                profile: None,
            },
        );
    };
    {
        let (_, host) = sandbox.window("c");
        resume(&host);
        let mut seen = Seen::default();
        seen.reaches(&host, "both turns", |c| {
            c.phase == Phase::Ready && c.checkpoints.len() == 2
        });
        rewind(&host, &seen, "new");
        seen.reaches(&host, "the second turn gone", |c| {
            c.phase == Phase::Ready && c.checkpoints.len() == 1
        });
        host.send(Command::Close { tab: 1 });
    }
    until("the service to leave", || sandbox.services().is_empty());

    let (_, host) = sandbox.window("c");
    resume(&host);
    let mut seen = Seen::default();
    seen.reaches(&host, "the history", |c| c.phase == Phase::Ready);
    assert_eq!(said(seen.conversation(1).unwrap()), ["done: old"]);
    let log = sandbox.acp_log();
    let argv = log.iter().rfind(|l| l["argv"].is_array()).unwrap()["argv"].to_string();
    assert!(argv.contains(r#""--resume-session-at","u-old""#), "{argv}");
}

#[test]
fn command_once_is_visible_to_the_window_but_never_listed_or_reusable() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let me = inside(1);
    let work = sandbox.work().canonicalize().unwrap().join("sub");
    fs::create_dir(&work).unwrap();
    let line = "pwd; exit 7";
    let id = agents::command_once(&me, &work, line).unwrap();
    seen.until(&host, "pending one-off", |s| {
        commands(s).iter().any(|e| e.declaration.id == id)
    });
    let pending = &commands(&seen)[0];
    assert!(!pending.declaration.approved);
    assert!(!pending.run.unwrap().running);
    assert_eq!(pending.declaration.folder, work);
    assert_eq!(pending.declaration.command, line);
    assert!(agents::listed(&me).unwrap().is_empty());
    host.send(Command::Commands(CommandAction::ApproveOnce {
        id,
        folder: work.clone(),
        command: line.into(),
    }));
    seen.until(&host, "one-off gone", |s| commands(s).is_empty());
    let done = &agents::once_status(&me, id).unwrap()[0];
    assert!(matches!(
        done.declaration.last,
        Some(Outcome::Failed(Some(7), _))
    ));
    assert_eq!(
        fs::read_to_string(done.log.as_ref().unwrap())
            .unwrap()
            .trim(),
        work.to_str().unwrap()
    );
    assert!(agents::listed(&me).unwrap().is_empty());
    let next = agents::command_once(&me, &work, line).unwrap();
    assert_ne!(next, id);
    assert!(
        !agents::once_status(&me, next).unwrap()[0]
            .declaration
            .approved
    );
    agents::stop_command(&me, next).unwrap();
    assert!(agents::once_status(&me, next).unwrap().is_empty());
}

#[test]
fn restore_chats_continues_the_announced_session_without_replaying_a_prompt() {
    for profile in [Agent::Codex, Agent::Pi, Agent::OpenCode, Agent::Antigravity] {
        let sandbox = Sandbox::new().with_fake_acp();
        let (_, host) = sandbox.window("original");
        sandbox.start_profile(&host, 1, profile, Some("hello"));
        let mut seen = Seen::default();
        seen.first_reply(&host, 1);
        let session = seen
            .updates
            .iter()
            .find_map(|update| match update {
                Update::Resumable(1, Some(id)) => Some(id.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no session for {profile:?}"));

        let (_, reopened) = sandbox.window("reopened");
        reopened.send(Command::Show(Some(1)));
        agent(
            &reopened,
            AgentCommand::StartProfile {
                tab: 1,
                cwd: sandbox.work(),
                agent: profile,
                first: None,
                tuning: Default::default(),
                resume: Some(Resume {
                    session,
                    worker: false,
                }),
                profile: None,
            },
        );
        let mut restored = Seen::default();
        let chat = restored.first_reply(&reopened, 1);
        assert_eq!(chat.entries[0], Entry::Prompt("hello".into()));
        assert_eq!(said(chat), ["done: hello"]);
        prompt(&reopened, "next");
        restored.reaches(&reopened, "continued conversation", |c| {
            c.phase == Phase::Ready && said(c) == ["done: hello", "done: next"]
        });
    }
}

#[test]
fn a_window_hears_which_of_its_tabs_declared_or_ran_each_command() {
    let mut sandbox = Sandbox::new();
    let (host, mut seen, inside) = boss(&mut sandbox, "#!/bin/sh\nsleep 30\n");
    let work = sandbox.work().canonicalize().unwrap();
    open(&host, &mut seen, 2, &work);
    let used = |s: &Seen, label: &str| {
        let found = commands(s).iter().find(|e| e.declaration.label == label);
        found.and_then(|e| e.tabs.clone())
    };

    agents::declare(&inside(1), &work, "test", "true", false, None).unwrap();
    seen.until(&host, "the declarer", |s| used(s, "test") == Some(vec![1]));
    approve(&host, &mut seen, 0);
    assert_eq!(used(&seen, "test"), Some(vec![1]), "approving is no use");

    agents::run_command(&inside(2), &work, "test").unwrap();
    seen.until(&host, "the runner", |s| used(s, "test") == Some(vec![1, 2]));

    host.send(Command::Commands(CommandAction::Add {
        folder: work.clone(),
        label: "docs".into(),
        command: "true".into(),
        kind: Kind::Build,
    }));
    seen.until(&host, "added on screen", |s| {
        used(s, "docs") == Some(vec![2])
    });
    host.send(Command::Show(Some(1)));
    host.send(Command::Commands(CommandAction::Run {
        folder: work.clone(),
        label: "docs".into(),
    }));
    seen.until(&host, "run on screen", |s| {
        used(s, "docs") == Some(vec![1, 2])
    });
    // What `command list` answers says nothing of tabs.
    let listed = agents::listed(&inside(1)).unwrap();
    assert!(listed.iter().all(|e| e.tabs.is_none()));
    for tab in [1, 2] {
        host.send(Command::Close { tab });
    }
}

const PROFILES: &str = r#"{"profiles":[
  {"name":"A","orchestrator":{"agent":"claude"},"workers":{"agent":"codex"}},
  {"name":"B","orchestrator":{"agent":"claude"},"workers":{"agent":"pi"}}
]}"#;

impl Sandbox {
    fn choose_default_profile(&self, name: &str) {
        let config = self.root.path().join("h/.config/pr00fview");
        fs::create_dir_all(&config).unwrap();
        fs::write(config.join("profiles.json"), PROFILES).unwrap();
        fs::write(config.join("agent-profile"), name).unwrap();
    }

    fn state_folder(&self) -> PathBuf {
        self.root.path().join("h/.local/state")
    }
}

/// The profile the window was last told the session in `tab` has.
fn told_profile(seen: &Seen, tab: u64) -> Option<&str> {
    seen.updates.iter().rev().find_map(|u| match u {
        Update::SessionProfile(t, name) if *t == tab => Some(name.as_str()),
        _ => None,
    })
}

fn orchestrator(cwd: &Path, tab: u64, profile: Option<&str>) -> AgentCommand {
    AgentCommand::StartProfile {
        tab,
        cwd: cwd.into(),
        agent: Agent::ClaudeCode,
        first: None,
        tuning: Default::default(),
        resume: None,
        profile: profile.map(str::to_owned),
    }
}

/// The name of the list, as a terminal in `tab` is told it.
fn list_name(sandbox: &Sandbox, host: &Host, seen: &mut Seen, tab: u64) -> String {
    let work = sandbox.work();
    open(host, seen, tab, &work);
    run(
        host,
        "printf %s \"$PR00FVIEW_TERMINAL\" > me; echo said-$((1+1))",
    );
    seen.shows(host, "said-2");
    let me = fs::read_to_string(work.join("me")).unwrap();
    me.split_once(':').unwrap().1.to_owned()
}

/// The agent of the chat asked for when the orchestrator in `tab` spawns into `folder`.
fn spawned_by(
    sandbox: &Sandbox,
    host: &Host,
    seen: &mut Seen,
    list: &str,
    tab: u64,
    folder: &str,
) -> Result<Option<Agent>, agents::Error> {
    let work = sandbox.work();
    let folder = work.join(folder);
    fs::create_dir(&folder).unwrap();
    let mut env = sandbox.env.clone();
    env.insert(TERMINAL_VARIABLE.into(), format!("{tab}:{list}").into());
    agents::spawn(&env, &folder, &work.join("task.md"))?;
    seen.until(host, "the request", |s| asked_to_list(s, &folder).is_some());
    Ok(asked_to_list(seen, &folder).unwrap())
}

#[test]
fn the_workers_of_each_session_have_its_own_profile() {
    let sandbox = Sandbox::new().with_fake_acp();
    sandbox.choose_default_profile("A");
    let work = sandbox.work();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    let list = list_name(&sandbox, &host, &mut seen, 9);
    for (tab, profile) in [(1, None), (3, Some("B"))] {
        host.send(Command::Show(Some(tab)));
        agent(&host, orchestrator(&work, tab, profile));
        seen.until(&host, "the orchestrator", |s| {
            s.conversation(tab).is_some_and(|c| c.phase == Phase::Ready)
        });
    }
    assert_eq!(told_profile(&seen, 1), Some("A"));
    assert_eq!(told_profile(&seen, 3), Some("B"));

    // The default is only for what is new.
    sandbox.choose_default_profile("B");
    let spawned = spawned_by(&sandbox, &host, &mut seen, &list, 1, "one");
    assert_eq!(spawned.unwrap(), Some(Agent::Codex));
    let spawned = spawned_by(&sandbox, &host, &mut seen, &list, 3, "two");
    assert_eq!(spawned.unwrap(), Some(Agent::Pi));

    let set = |tab, profile: &str| Command::SessionProfile {
        tab,
        profile: profile.into(),
    };
    host.send(set(1, "Gone"));
    seen.until(&host, "the change", |s| told_profile(s, 1) == Some("Gone"));
    assert!(matches!(
        spawned_by(&sandbox, &host, &mut seen, &list, 1, "three"),
        Err(agents::Error::Spawn(agents::Refused::Profile))
    ));
    // No profile: workers of the same agent.
    host.send(set(1, ""));
    seen.until(&host, "the change", |s| told_profile(s, 1) == Some(""));
    let spawned = spawned_by(&sandbox, &host, &mut seen, &list, 1, "four");
    assert_eq!(spawned.unwrap(), Some(Agent::ClaudeCode));

    host.send(Command::Shutdown);
    seen.until(&host, "the service gone", |s| {
        s.updates.iter().any(|u| matches!(u, Update::ShutDown))
    });
    drop(host);
    until("the service to leave", || sandbox.services().is_empty());

    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    let mut seen = Seen::default();
    seen.until(&host, "what each session has", |s| {
        told_profile(s, 1) == Some("") && told_profile(s, 3) == Some("B")
    });
    sandbox.choose_default_profile("A");
    host.send(Command::Show(Some(3)));
    agent(&host, orchestrator(&work, 3, None));
    seen.until(&host, "the orchestrator again", |s| {
        s.conversation(3).is_some_and(|c| c.phase == Phase::Ready)
    });
    let spawned = spawned_by(&sandbox, &host, &mut seen, &list, 3, "five");
    assert_eq!(spawned.unwrap(), Some(Agent::Pi));
}

#[test]
fn a_terminal_session_keeps_its_profile_until_it_is_closed() {
    let sandbox = Sandbox::new();
    sandbox.choose_default_profile("A");
    let work = sandbox.work();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);
    seen.until(&host, "its profile", |s| told_profile(s, 1) == Some("A"));
    host.send(Command::SessionProfile {
        tab: 2,
        profile: "B".into(),
    });
    open(&host, &mut seen, 2, &work);
    assert_eq!(told_profile(&seen, 2), Some("B"));
    host.send(Command::Close { tab: 2 });
    drop(host);

    let (_, host) = sandbox.window("c");
    host.send(Command::Connect);
    let mut seen = Seen::default();
    seen.until(&host, "the one left", |s| told_profile(s, 1) == Some("A"));
    assert_eq!(told_profile(&seen, 2), None);
}

#[test]
fn the_models_an_agent_announced_are_kept_for_the_next_window() {
    let sandbox = Sandbox::new().with_fake_acp();
    let (host, mut seen) = started(&sandbox);
    seen.reaches(&host, "the catalog", |c| !c.models.is_empty());
    // Opened without naming a profile, it has the default of then: none.
    seen.until(&host, "its profile", |s| told_profile(s, 1) == Some(""));
    let announced = seen.conversation(1).unwrap().models.clone();
    let state = sandbox.state_folder();
    let kept = || verify_core::terminal::agent_models_in(&state, Agent::OpenCode);
    until("the catalog kept", || {
        kept().is_ok_and(|models| !models.is_empty())
    });
    let kept = kept().unwrap();
    let ids = |models: &[Model]| models.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&kept), ids(&announced));
    assert_eq!(kept, announced);
    let none = verify_core::terminal::agent_models_in(&state, Agent::Codex);
    assert!(none.unwrap().is_empty());
}

#[test]
fn a_window_from_before_leaves_its_sessions_following_the_default() {
    let sandbox = Sandbox::new();
    sandbox.choose_default_profile("A");
    let work = sandbox.work();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    let list = list_name(&sandbox, &host, &mut seen, 9);
    let mut old = old_window(&sandbox, &list);
    frame(
        &mut old,
        &serde_json::json!({"do": "launch", "tab": 1, "cwd": work}).to_string(),
    );
    open(&host, &mut seen, 2, &work);
    until("the old window's shell", || {
        host.send(Command::Connect);
        seen.until(&host, "anything", |_| true);
        seen.state(1) == Some(TabState::Live)
    });
    assert_eq!(told_profile(&seen, 1), None);
    assert_eq!(told_profile(&seen, 2), Some("A"));
}

#[test]
fn choosing_a_session_profile_on_an_old_service_says_it_is_not_applied() {
    let sandbox = Sandbox::new();
    let folder = sandbox.socket().parent().unwrap().to_path_buf();
    fs::DirBuilder::new().mode(0o700).create(&folder).unwrap();
    let listener = UnixListener::bind(sandbox.socket()).unwrap();
    let older = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let read = |stream: &mut UnixStream| {
            let mut head = [0; 4];
            stream.read_exact(&mut head).ok()?;
            let mut body = vec![0; u32::from_le_bytes(head) as usize];
            stream.read_exact(&mut body).ok()?;
            Some(String::from_utf8_lossy(&body).into_owned())
        };
        read(&mut stream).unwrap();
        frame(&mut stream, r#"{"welcome":2}"#);
        std::iter::from_fn(|| read(&mut stream)).collect::<Vec<_>>()
    });
    let (_, host) = sandbox.window("c");
    host.send(Command::SessionProfile {
        tab: 1,
        profile: "no profile has this name".into(),
    });
    let mut seen = Seen::default();
    seen.until(&host, "the refusal", |s| {
        s.updates
            .iter()
            .any(|u| matches!(u, Update::Failed(Fault::Service(why)) if why.contains("older")))
    });
    drop(host);
    let sent = older.join().unwrap();
    assert!(sent.iter().all(|m| !m.contains("session-profile")));
}
