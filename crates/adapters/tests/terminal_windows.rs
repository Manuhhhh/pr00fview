//! The real terminal service of Windows: a pseudoconsole for each shell, and a pipe between the
//! windows and the service, which this test binary also plays.
#![cfg(windows)]

use pr00fview_core::{
    domain::{
        agent::{Activity, Agent, Presence},
        files::plain,
        keys::KeyPress,
        screen::Screen,
        terminal::TabState,
    },
    ports::terminal::{Command, Link, SavedList, TerminalHost, Update},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process,
    time::{Duration, Instant},
};
use verify_core::terminal::{
    Config, Env, Host,
    agents::{self, Refusal, TERMINAL_VARIABLE},
    serve, start,
};

const SERVICE_FLAG: &str = "PR00FVIEW_TEST_SERVICE";

/// Not a test by itself: the process the other tests start.
#[test]
fn the_service_of_these_tests() {
    if std::env::var_os(SERVICE_FLAG).is_none() {
        return;
    }
    serve(std::env::vars_os().collect(), Duration::from_millis(700)).unwrap();
}

fn powershell(script: &str) -> String {
    let done = process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .unwrap();
    String::from_utf8_lossy(&done.stdout).into_owned()
}

struct Sandbox {
    root: tempfile::TempDir,
    env: Env,
}

impl Sandbox {
    fn new() -> Self {
        let root = tempfile::Builder::new().prefix("pv").tempdir().unwrap();
        let mut env: Env = std::env::vars_os().collect();
        for (name, folder) in [
            ("XDG_RUNTIME_DIR", "r"),
            ("XDG_CONFIG_HOME", "h"),
            ("WORK", "w"),
        ] {
            let path = root.path().join(folder);
            fs::create_dir(&path).unwrap();
            env.insert(name.into(), path.into());
        }
        env.insert("HERDR_PANE".into(), "outer".into());
        env.insert(SERVICE_FLAG.into(), "1".into());
        Self { root, env }
    }

    /// By its whole name, as shells say it: the temporary folder may come as `RUNNER~1`.
    fn work(&self) -> PathBuf {
        plain(self.root.path().join("w").canonicalize().unwrap())
    }

    /// Tells the service of this sandbox from the others: a test that does not exist.
    fn mark(&self) -> String {
        let name = self.root.path().file_name().unwrap().to_string_lossy();
        format!("sandbox-{name}")
    }

    fn window(&self, folder: &str) -> (SavedList, Host) {
        start(Config {
            env: self.env.clone(),
            service: vec![
                std::env::current_exe().unwrap().into(),
                "--exact".into(),
                "the_service_of_these_tests".into(),
                "--nocapture".into(),
                "--skip".into(),
                self.mark().into(),
            ],
            folder: Some(self.root.path().join(folder)),
        })
    }

    fn services(&self) -> Vec<u32> {
        let found = powershell(&format!(
            "Get-CimInstance Win32_Process -Filter \"CommandLine like '%--skip%{}%'\" | \
             Where-Object Name -ne powershell.exe | ForEach-Object ProcessId",
            self.mark()
        ));
        found
            .lines()
            .filter_map(|l| l.trim().parse().ok())
            .collect()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        // Whatever a failed test left running; a passing one has nothing here.
        self.services().into_iter().for_each(end);
    }
}

fn end(pid: u32) {
    let _ = process::Command::new("taskkill")
        .args(["/f", "/pid", &pid.to_string()])
        .output();
}

fn alive(pid: u32) -> bool {
    let listed = process::Command::new("tasklist")
        .args(["/nh", "/fi", &format!("PID eq {pid}")])
        .output()
        .unwrap();
    String::from_utf8_lossy(&listed.stdout).contains(&format!(" {pid} "))
}

const LONG: Duration = Duration::from_secs(40);

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + LONG;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[derive(Default)]
struct Seen {
    updates: Vec<Update>,
    screen: Screen,
}

impl Seen {
    fn until(&mut self, host: &Host, what: &str, done: impl Fn(&Seen) -> bool) {
        let deadline = Instant::now() + LONG;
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
    fn number(&mut self, host: &Host, marker: &str) -> u32 {
        let read = |screen: &Screen| {
            screen.text().lines().find_map(|line| {
                let rest = line.trim_end().strip_prefix(marker)?.strip_suffix(';')?;
                rest.parse().ok()
            })
        };
        self.until(host, marker, |s| read(&s.screen).is_some());
        read(&self.screen).expect("number")
    }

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
    seen.screen = Screen::default();
    // What is typed before the prompt is there may be lost.
    seen.until(host, "a prompt", |s| {
        s.state(tab) == Some(TabState::Live)
            && s.screen.columns == 100
            && s.screen.text().trim_end().ends_with('>')
    });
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

    run(&host, "echo \"pid=$PID;\"");
    let shell = seen.number(&host, "pid=");
    run(
        &host,
        "echo \"$([char]27)[31mred ñ 漢$([char]27)[0m herdr=[$env:HERDR_PANE]\"",
    );
    seen.shows(&host, "red ñ 漢 herdr=[]");
    host.send(Command::Resize {
        columns: 90,
        rows: 20,
    });
    seen.until(&host, "the new size", |s| s.screen.columns == 90);
    run(
        &host,
        "echo \"$([Console]::WindowWidth)x$([Console]::WindowHeight)\"",
    );
    seen.shows(&host, "90x20");

    // A flood does not stall the terminal or the window.
    run(
        &host,
        "cmd /c 'for /l %i in (1,1,20000) do @echo 0123456789'; echo flood-$(1+1)",
    );
    seen.shows(&host, "flood-2");

    run(&host, "ping -t 127.0.0.1");
    seen.shows(&host, "127.0.0.1: ");
    press(&host, "c", true);
    // What is typed while a program ends is lost, as in any other terminal of Windows.
    seen.until(&host, "the prompt again", |s| {
        let text = s.screen.text();
        text.contains("Control-C") && text.trim_end().ends_with('>')
    });
    run(&host, "echo back-$(2+2)");
    seen.shows(&host, "back-4");
    assert_eq!(sandbox.services().len(), 1);

    // Closing the window disconnects; a new one finds the same process and its screen.
    host.send(Command::Save(list.clone()));
    drop(host);
    let (read, host) = sandbox.window("c");
    assert_eq!(read, list);
    let mut seen = Seen::default();
    host.send(Command::Show(Some(tab)));
    host.send(Command::Connect);
    seen.shows(&host, "back-4");
    assert_eq!(seen.state(tab), Some(TabState::Live));
    run(&host, "clear; echo \"again=$PID;\"");
    assert_eq!(seen.number(&host, "again="), shell);

    run(&host, "exit 7");
    seen.until(&host, "the exit code", |s| {
        s.state(tab) == Some(TabState::Ended(Some(7)))
    });
    assert!(!alive(shell));
    assert!(!seen.updates.iter().any(|u| matches!(u, Update::Failed(_))));
    drop(host);
    until("the idle service to exit", || sandbox.services().is_empty());
}

#[test]
fn closing_a_terminal_ends_all_it_started_and_spares_the_others() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);
    // One in the terminal and one hidden away from it, which no console can tell to end.
    run(
        &host,
        "$a=Start-Process ping '-t','127.0.0.1' -PassThru -WindowStyle Hidden; \
         $b=Start-Process ping '-t','127.0.0.1' -PassThru -NoNewWindow -RedirectStandardOutput x; \
         clear; echo \"pid=$PID;\" \"a=$($a.Id);\" \"b=$($b.Id);\"",
    );
    let started = ["pid=", "a=", "b="].map(|marker| seen.number(&host, marker));
    open(&host, &mut seen, 2, &work);
    run(&host, "clear; echo \"pid=$PID;\"");
    let other = seen.number(&host, "pid=");
    assert!(started.iter().all(|pid| alive(*pid)));

    host.send(Command::Close { tab: 1 });
    until("the shell and its programs to end", || {
        !started.iter().any(|pid| alive(*pid))
    });
    assert!(alive(other));
    host.send(Command::Close { tab: 2 });
    until("the other shell to end", || !alive(other));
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
    second.send(Command::Show(Some(1)));
    second.send(Command::Paste("exit\r".into()));
    second.send(Command::Close { tab: 1 });
    std::thread::sleep(Duration::from_millis(300));
    run(&first, "echo still-$(3+3)");
    one.shows(&first, "still-6");
    two.until(&second, "nothing else", |_| true);
    assert!(two.screen.lines.is_empty());
    assert!(!two.updates.iter().any(|u| matches!(u, Update::State(..))));
    first.send(Command::Close { tab: 1 });
}

#[test]
fn losing_the_service_ends_its_programs_and_starts_another_without_rerunning() {
    let sandbox = Sandbox::new();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &sandbox.work());
    run(&host, "echo \"pid=$PID;\"");
    let shell = seen.number(&host, "pid=");
    sandbox.services().into_iter().for_each(end);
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
    until("the shell to end with its service", || !alive(shell));
}

#[test]
fn the_folder_follows_the_shell() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    let deep = work.join("a ñ");
    fs::create_dir(&deep).unwrap();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);
    assert_eq!(seen.screen.cwd, Some(work.clone()));
    let at = |seen: &mut Seen, folder: &Path| {
        seen.until(&host, "the folder", |s| {
            s.screen.cwd.as_deref() == Some(folder)
        });
    };
    run(&host, "cd 'a ñ'");
    at(&mut seen, &deep);
    run(&host, "cmd /k echo in-%RANDOM%");
    seen.until(&host, "cmd", |s| {
        let text = s.screen.text();
        let end = text.trim_end().lines().next_back().unwrap_or_default();
        text.contains("\nin-") && end.ends_with('>') && !end.starts_with("PS ")
    });
    run(&host, "cd ..");
    at(&mut seen, &work);
    run(&host, "exit");
    at(&mut seen, &deep);
    // What is not a folder of the disk leaves the last one.
    run(&host, "cd HKCU:; echo hive-$(1+1)");
    seen.shows(&host, "hive-2");
    assert_eq!(seen.screen.cwd, Some(deep));
    host.send(Command::Close { tab: 1 });
}

/// A script that stands for an agent: each line it reads is the next status it reports.
fn fake_agent(folder: &Path, name: &str, start: &str) {
    let text = format!(
        "@echo off\r\n{start}echo up-%0\r\n:next\r\nset state=quit\r\nset /p state=\r\n\
         if \"%state%\"==\"quit\" exit /b 0\r\n\
         <nul set /p x=\x1b]7501;state=%state%\x1b\\\r\ngoto next\r\n"
    );
    fs::write(folder.join(format!("{name}.cmd")), text).unwrap();
}

#[test]
fn the_agent_in_a_terminal_and_what_it_reports_follow_it_in_and_out() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    for name in ["codex", "claude", "opencode", "agy", "pi", "codex-helper"] {
        fake_agent(&work, name, "");
    }
    fs::write(
        work.join("both.cmd"),
        "@start /b cmd /c claude.cmd\r\n@pi.cmd\r\n",
    )
    .unwrap();
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);

    // Look-alikes, arguments and printed text are nobody.
    run(&host, r".\codex-helper");
    seen.shows(&host, "up-");
    run(&host, "quit");
    run(
        &host,
        "echo \"$([char]27)]7501;state=working$([char]27)\\\"; cmd /c echo codex; echo text-$(1+1)",
    );
    seen.shows(&host, "text-2");
    std::thread::sleep(Duration::from_secs(1));
    seen.until(&host, "nothing", |_| true);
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
        run(&host, &format!(r".\{name}"));
        seen.says(&host, 1, agent, None);
        for (word, activity) in [
            ("working", Some(Activity::Working)),
            ("blocked", Some(Activity::AwaitingReply)),
            ("done", Some(Activity::Done)),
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
    host.send(Command::Close { tab: 1 });
}

#[test]
fn an_agent_sees_the_others_and_leaves_them_a_message_without_sending_it() {
    let sandbox = Sandbox::new();
    let work = sandbox.work();
    fake_agent(&work, "claude", "");
    // The one that takes pastes shows what it was given without running it.
    fake_agent(&work, "codex", "<nul set /p x=\x1b[?2004h\r\n");
    let (_, host) = sandbox.window("c");
    let mut seen = Seen::default();
    open(&host, &mut seen, 1, &work);
    run(
        &host,
        &format!(
            "[IO.File]::WriteAllText(\"$pwd\\me\",$env:{TERMINAL_VARIABLE}); echo said-$(1+1)"
        ),
    );
    seen.shows(&host, "said-2");
    let mut env = sandbox.env.clone();
    let me = fs::read_to_string(work.join("me")).unwrap();
    env.insert(TERMINAL_VARIABLE.into(), me.into());
    run(&host, r".\claude");
    seen.says(&host, 1, Agent::ClaudeCode, None);
    open(&host, &mut seen, 2, &work);
    run(&host, r".\codex");
    seen.says(&host, 2, Agent::Codex, None);
    open(&host, &mut seen, 3, &work);

    let found = agents::list(&env).unwrap();
    assert_eq!(found.you, 1);
    let listed: Vec<_> = found
        .others
        .iter()
        .map(|p| (p.tab, p.presence.agent, p.folder.clone()))
        .collect();
    assert_eq!(listed, [(2, Agent::Codex, Some(work.clone()))]);
    let refused = |tab, text: &str| match agents::tell(&env, tab, text) {
        Err(agents::Error::Refused(why)) => why,
        other => panic!("{other:?}"),
    };
    assert_eq!(refused(1, "me"), Refusal::Yourself);
    assert_eq!(refused(3, "hi"), Refusal::NoAgent);

    host.send(Command::Show(Some(2)));
    seen.shows(&host, "up-");
    agents::tell(&env, 2, "are you editing a.rs?").unwrap();
    seen.shows(&host, "Message from Claude Code in terminal 1");
    for tab in 1..=3 {
        host.send(Command::Close { tab });
    }
}
