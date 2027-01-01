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

mod approvals;
mod confirmed_enter;
mod controls;
mod declared_commands;
mod delivery;
mod foreground;
mod integrated_agents;
mod integrated_sessions;
mod lifecycle;
mod messaging;
mod orchestration;
mod reports;
mod rewind;
mod session_profiles;
mod worker_messages;
mod worker_news;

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

fn prompted_agent(folder: &Path, name: &str) {
    let path = folder.join(name);
    fs::write(&path, "#!/bin/sh\nprintf %s \"$1\" >got\nsleep 30\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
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

/// Writes what the user tells every orchestrator, in the sandbox's configuration.
fn orders_orchestrators(sandbox: &Sandbox, text: &str) {
    let config = sandbox.root.path().join("h/.config/pr00fview");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("orchestrator-instructions.md"), text).unwrap();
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

/// The fake agent is named after the command the service knows it by.
fn drawing(sandbox: &mut Sandbox, agent: Agent) -> Orchestrator {
    let command = match agent {
        Agent::Codex => "codex",
        _ => "claude",
    };
    Orchestrator::drawing(sandbox, agent, command)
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

/// Turns off features in the user's configuration of the sandbox.
fn switched_off(sandbox: &Sandbox, lines: &str) {
    let config = sandbox.root.path().join("h/.config/pr00fview");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("ai"), lines).unwrap();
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
        if kind == "get_session_stats":
            ok(command, {"tokens": {"input": 5, "output": 7, "cacheRead": 0, "cacheWrite": 0}})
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

/// The request for a worker's row, as the window hears it.
fn asked_to_list(seen: &Seen, folder: &Path) -> Option<Option<Agent>> {
    seen.updates.iter().find_map(|u| match u {
        Update::Spawn {
            folder: f, agent, ..
        } if f == folder => Some(*agent),
        _ => None,
    })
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
