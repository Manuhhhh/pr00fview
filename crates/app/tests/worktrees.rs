//! `--agents worktree list` and `remove` against a real repository and a terminal service of
//! their own, in an isolated runtime folder. Each refusal leaves the folder where it was.
#![cfg(target_os = "linux")]
use pr00fview_core::{
    domain::{keys::KeyPress, terminal::TabState},
    ports::terminal::{Command as Ask, CommandAction, TerminalHost, Update},
};
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{Duration, Instant},
};
use verify_core::terminal::{Config, Env, Host, SERVICE_ARGUMENT, start};

struct Sandbox {
    root: PathBuf,
    env: Env,
    host: Option<Host>,
    live: Vec<u64>,
    tabs: u64,
}

impl Sandbox {
    fn new(name: &str) -> Self {
        // Short, for the socket.
        let root = std::env::temp_dir().join(format!("pvw-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut env = Env::new();
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        for (variable, folder) in [("HOME", "h"), ("XDG_RUNTIME_DIR", "r"), ("W", "w")] {
            let path = root.join(folder);
            fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
            env.insert(variable.into(), path.into());
        }
        for (variable, value) in [("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/sh")] {
            env.insert(variable.into(), value.into());
        }
        let home = root.join("h");
        env.insert("XDG_CONFIG_HOME".into(), home.clone().into());
        env.insert("XDG_STATE_HOME".into(), home.into());
        let sandbox = Self {
            root,
            env,
            host: None,
            live: Vec::new(),
            tabs: 0,
        };
        let main = sandbox.main();
        fs::create_dir_all(&main).unwrap();
        git(&main, &["init", "-q", "-b", "develop"]);
        fs::write(main.join(".gitignore"), "ignored/\n").unwrap();
        fs::write(main.join("a.txt"), "a\n").unwrap();
        git(&main, &["add", "."]);
        git(&main, &["commit", "-qm", "start"]);
        sandbox
    }

    fn main(&self) -> PathBuf {
        self.root.join("w/repo")
    }

    /// A worktree on a new branch `name`, with nothing of its own yet.
    fn worktree(&self, name: &str) -> PathBuf {
        let folder = self.root.join("w").join(name);
        let path = folder.to_str().unwrap();
        git(&self.main(), &["worktree", "add", "-q", "-b", name, path]);
        folder
    }

    /// Opens a terminal in `cwd`, in a window that stays for the rest of the test.
    fn terminal(&mut self, cwd: &Path) -> u64 {
        if self.host.is_none() {
            let (_, host) = start(Config {
                env: self.env.clone(),
                service: vec![
                    env!("CARGO_BIN_EXE_pr00fview").into(),
                    SERVICE_ARGUMENT.into(),
                ],
                folder: Some(self.root.join("list")),
            });
            self.host = Some(host);
        }
        self.tabs += 1;
        let tab = self.tabs;
        let host = self.host.as_ref().unwrap();
        host.send(Ask::Show(Some(tab)));
        host.send(Ask::Launch {
            tab,
            cwd: cwd.into(),
        });
        let live = &mut self.live;
        until("a live shell", || {
            for update in host.poll() {
                match update {
                    Update::State(tab, TabState::Live) => live.push(tab),
                    Update::Snapshot(all) => {
                        let found = all.iter().filter(|r| r.1 == TabState::Live);
                        live.extend(found.map(|r| r.0));
                    }
                    _ => {}
                }
            }
            live.contains(&tab)
        });
        tab
    }

    fn type_in(&self, tab: u64, line: &str) {
        let host = self.host.as_ref().unwrap();
        host.send(Ask::Show(Some(tab)));
        host.send(Ask::Paste(line.into()));
        host.send(Ask::Key(KeyPress {
            key: "enter".into(),
            ..KeyPress::default()
        }));
    }

    /// The commands that follow are those of a program in a new terminal.
    fn inside(&mut self) {
        let outside = self.root.join("w");
        let tab = self.terminal(&outside);
        let file = outside.join("me");
        self.type_in(tab, "printf '%s.' \"$PR00FVIEW_TERMINAL\" > me");
        let mut me = String::new();
        until("its name", || {
            me = fs::read_to_string(&file).unwrap_or_default();
            me.ends_with('.')
        });
        me.pop();
        self.env.insert("PR00FVIEW_TERMINAL".into(), me.into());
    }

    fn run(&self, cwd: &Path, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_pr00fview"))
            .arg("--agents")
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .envs(&self.env)
            .output()
            .unwrap()
    }

    fn remove(&self, target: &str) -> Output {
        self.run(&self.main(), &["worktree", "remove", target])
    }

    /// Removing `folder` fails for `reason`, and it is still there.
    fn kept(&self, folder: &Path, reason: &str) {
        let out = self.remove(folder.to_str().unwrap());
        refused(&out, reason);
        assert!(folder.join("a.txt").exists(), "{reason}: removed");
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let marker = format!("XDG_RUNTIME_DIR={}", self.root.join("r").display());
        let has = |file: PathBuf, wanted: &str| {
            fs::read(file).is_ok_and(|all| all.split(|b| *b == 0).any(|p| p == wanted.as_bytes()))
        };
        for entry in fs::read_dir("/proc").into_iter().flatten().flatten() {
            let process = entry.path();
            if has(process.join("cmdline"), SERVICE_ARGUMENT)
                && has(process.join("environ"), &marker)
            {
                let _ = Command::new("kill")
                    .arg("-9")
                    .arg(entry.file_name())
                    .status();
            }
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn git(folder: &Path, args: &[&str]) {
    let done = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap();
    assert!(done.success(), "git {args:?}");
}

fn refused(out: &Output, reason: &str) {
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{reason}: {said}");
    assert!(said.contains(reason), "{reason}: {said}");
}

fn succeeded(out: &Output) -> String {
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{said}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_merged_clean_worktree_is_removed_and_its_branch_stays() {
    let mut sandbox = Sandbox::new("ok");
    let done = sandbox.worktree("done");
    fs::write(done.join("b.txt"), "b\n").unwrap();
    git(&done, &["add", "."]);
    git(&done, &["commit", "-qm", "b"]);
    git(&sandbox.main(), &["merge", "-q", "done"]);
    fs::create_dir(done.join("ignored")).unwrap();
    fs::write(done.join("ignored/out"), "x").unwrap();
    sandbox.inside();

    let listed = succeeded(&sandbox.run(&sandbox.main(), &["worktree", "list"]));
    assert!(
        listed.contains(&format!("{} [done]: unused", done.display())),
        "{listed}"
    );
    assert!(
        listed.contains("[develop]: kept, it is the main worktree"),
        "{listed}"
    );
    assert!(done.exists(), "listing removes nothing");

    let said = succeeded(&sandbox.remove("done"));
    assert!(said.contains("branch done is kept"), "{said}");
    assert!(
        said.contains("ignored files went with it: ignored"),
        "{said}"
    );
    assert!(!done.exists());
    git(&sandbox.main(), &["rev-parse", "-q", "--verify", "done"]);
}

#[test]
fn what_git_holds_keeps_a_worktree() {
    let mut sandbox = Sandbox::new("git");
    sandbox.inside();

    let ahead = sandbox.worktree("ahead");
    fs::write(ahead.join("b.txt"), "b\n").unwrap();
    git(&ahead, &["add", "."]);
    git(&ahead, &["commit", "-qm", "b"]);
    sandbox.kept(&ahead, "its branch ahead is not merged into develop");

    let edited = sandbox.worktree("edited");
    fs::write(edited.join("a.txt"), "changed\n").unwrap();
    sandbox.kept(&edited, "uncommitted or untracked files: a.txt");

    let new = sandbox.worktree("new");
    fs::write(new.join("mine.txt"), "mine\n").unwrap();
    sandbox.kept(&new, "uncommitted or untracked files: mine.txt");
    assert!(new.join("mine.txt").exists());

    let hidden = sandbox.worktree("hidden");
    git(&hidden, &["update-index", "--assume-unchanged", "a.txt"]);
    fs::write(hidden.join("a.txt"), "changed\n").unwrap();
    sandbox.kept(&hidden, "Git was told not to look at: a.txt");

    let nested = sandbox.worktree("nested");
    fs::create_dir_all(nested.join("ignored/own")).unwrap();
    git(&nested.join("ignored/own"), &["init", "-q"]);
    sandbox.kept(&nested, "a repository of its own");

    let detached = sandbox.worktree("detached");
    git(&detached, &["checkout", "-q", "--detach"]);
    sandbox.kept(&detached, "it is on no branch");

    let locked = sandbox.worktree("locked");
    git(
        &sandbox.main(),
        &["worktree", "lock", locked.to_str().unwrap()],
    );
    sandbox.kept(&locked, "it is locked");

    let main = sandbox.main();
    sandbox.kept(&main, "it is the main worktree");

    let own = sandbox.worktree("own");
    let out = sandbox.run(&own, &["worktree", "remove", "own"]);
    refused(&out, "you are in it");
    assert!(own.exists());

    // Merged is told against the branch of where it is called from.
    let out = sandbox.run(&ahead, &["worktree", "remove", "own"]);
    succeeded(&out);

    refused(&sandbox.remove("nothing"), "no worktree of this repository");

    git(&main, &["checkout", "-q", "--detach"]);
    sandbox.kept(&new, "uncommitted");
    let merged = sandbox.worktree("merged");
    sandbox.kept(&merged, "no branch is checked out where you are");
}

#[test]
fn an_open_terminal_keeps_a_worktree() {
    let mut sandbox = Sandbox::new("term");
    sandbox.inside();
    let reason = "a terminal is open in it";

    let opened = sandbox.worktree("opened");
    let tab = sandbox.terminal(&opened);
    sandbox.kept(&opened, reason);
    // Also once its shell went elsewhere: the session is still of that folder.
    sandbox.type_in(tab, "cd .. && touch moved");
    until("cd", || sandbox.root.join("w/moved").exists());
    sandbox.kept(&opened, reason);

    let visited = sandbox.worktree("visited");
    let tab = sandbox.terminal(&sandbox.root.join("w"));
    sandbox.type_in(tab, "cd visited && touch ../there");
    until("cd", || sandbox.root.join("w/there").exists());
    sandbox.kept(&visited, reason);

    // Asked for and not yet started.
    let main = sandbox.main();
    succeeded(&sandbox.run(&main, &["spawn", "awaited", "do it"]));
    let awaited = sandbox.root.join("w/repo-worktrees/awaited");
    sandbox.kept(&awaited, reason);
}

#[test]
fn nothing_is_removed_without_knowing_the_terminals_or_with_closing_switched_off() {
    let mut sandbox = Sandbox::new("off");
    let done = sandbox.worktree("done");
    let main = sandbox.main();
    refused(&sandbox.remove("done"), "not a Pr00fview terminal");
    refused(
        &sandbox.run(&main, &["worktree", "list"]),
        "not a Pr00fview terminal",
    );
    assert!(done.exists());

    sandbox.inside();
    let config = sandbox.root.join("h/pr00fview");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("ai"), "close=off\n").unwrap();
    sandbox.kept(&done, "the user turned off closing workers");
    // Listing changes nothing, so it stays.
    succeeded(&sandbox.run(&main, &["worktree", "list"]));
}

#[test]
fn a_report_marks_the_task_of_its_branch() {
    let mut sandbox = Sandbox::new("report");
    let main = sandbox.main();
    sandbox.inside();
    let added = ["task", "add", "Fix it", "--branch", "feat"];
    succeeded(&sandbox.run(&main, &added));
    // The terminal of the orchestrator stays listed: the worker's opens in the new worktree.
    succeeded(&sandbox.run(&main, &["spawn", "feat", "do it"]));
    let lists = sandbox.root.join("h/pr00fview/task-lists");
    let reported = || {
        let files = fs::read_dir(&lists).unwrap().flatten().map(|e| e.path());
        files
            .filter(|f| f.extension().is_some_and(|kind| kind == "json"))
            .any(|f| fs::read_to_string(f).unwrap().contains("\"reported\":true"))
    };
    assert!(!reported());

    let folder = sandbox.root.join("w/repo-worktrees/feat");
    let worker = sandbox.terminal(&folder);
    let orchestrator = sandbox.env[std::ffi::OsStr::new("PR00FVIEW_TERMINAL")].clone();
    let (_, list) = orchestrator.to_str().unwrap().split_once(':').unwrap();
    let inside = format!("{worker}:{list}");
    sandbox
        .env
        .insert("PR00FVIEW_TERMINAL".into(), inside.into());
    succeeded(&sandbox.run(&folder, &["report", "done"]));
    assert!(reported());
}

#[test]
fn command_once_wait_returns_the_exit_code_and_verbose_output() {
    let mut sandbox = Sandbox::new("once");
    sandbox.inside();
    let host = sandbox.host.as_ref().unwrap();
    host.send(Ask::Commands(CommandAction::Yolo(true)));
    until("Allow all in the test service", || {
        host.poll().iter().any(|u| matches!(u, Update::Yolo(true)))
    });
    let cwd = sandbox.main();
    let out = sandbox.run(
        &cwd,
        &["command", "once", "echo failed-line; exit 7", "--wait"],
    );
    assert_eq!(out.status.code(), Some(7));
    assert!(String::from_utf8_lossy(&out.stdout).contains("failed-line"));
    let out = sandbox.run(
        &cwd,
        &["command", "once", "echo passed-line", "--wait", "--verbose"],
    );
    assert!(succeeded(&out).contains("passed-line"));
}

#[test]
fn a_queued_or_running_command_keeps_a_worktree() {
    let mut sandbox = Sandbox::new("command");
    sandbox.inside();
    let busy = sandbox.worktree("busy");
    let set = ["command", "set", "wait", "sleep 30"];
    succeeded(&sandbox.run(&busy, &set));
    let host = sandbox.host.as_ref().unwrap();
    host.send(Ask::Commands(CommandAction::Approve {
        folder: busy.clone(),
        label: "wait".into(),
        command: "sleep 30".into(),
        overrides: false,
        kind: pr00fview_core::domain::commands::Kind::Custom,
    }));
    until("the command starts", || {
        let out = sandbox.run(&busy, &["command", "run", "wait"]);
        out.status.success()
    });

    sandbox.kept(&busy, "a declared command is queued or running there");
    succeeded(&sandbox.run(&busy, &["command", "stop", "1"]));
}

#[test]
fn a_branch_that_is_also_a_folder_of_another_worktree_removes_neither() {
    let mut sandbox = Sandbox::new("twice");
    sandbox.inside();
    let named = sandbox.worktree("twice");
    // Another worktree, in the folder `twice` below where it is called from.
    let below = sandbox.main().join("twice");
    let path = below.to_str().unwrap();
    git(
        &sandbox.main(),
        &["worktree", "add", "-q", "-b", "other", path],
    );

    refused(&sandbox.remove("twice"), "give the folder");
    assert!(named.exists() && below.exists());

    succeeded(&sandbox.remove("./twice"));
    assert!(named.exists() && !below.exists());
}

#[test]
fn what_tools_leave_behind_is_discarded_with_the_worktree() {
    let mut sandbox = Sandbox::new("left");
    sandbox.inside();
    let done = sandbox.worktree("done");
    fs::create_dir_all(done.join(".atl")).unwrap();
    fs::write(done.join(".atl/registry.md"), "x").unwrap();
    fs::create_dir(done.join(".codegraph")).unwrap();
    fs::write(done.join(".codegraph/index"), "x").unwrap();
    // What the links point at, outside the worktree, stays.
    let shared = sandbox.root.join("shared");
    fs::create_dir(&shared).unwrap();
    fs::write(shared.join("flint"), "x").unwrap();
    std::os::unix::fs::symlink(&shared, done.join(".flint-local")).unwrap();
    std::os::unix::fs::symlink(&shared, done.join(".atl/link")).unwrap();

    let listed = succeeded(&sandbox.run(&sandbox.main(), &["worktree", "list"]));
    assert!(listed.contains("[done]: unused"), "{listed}");
    assert!(
        done.join(".flint-local").exists(),
        "listing removes nothing"
    );

    let said = succeeded(&sandbox.remove("done"));
    assert!(
        said.contains("Discarded tool leftovers: .atl/, .codegraph/, .flint-local\n"),
        "{said}"
    );
    assert!(!done.exists());
    assert_eq!(fs::read_to_string(shared.join("flint")).unwrap(), "x");
}

#[test]
fn only_exact_tool_leftovers_are_discarded() {
    let mut sandbox = Sandbox::new("strict");
    sandbox.inside();
    let outside = sandbox.root.join("outside");
    fs::create_dir(&outside).unwrap();

    // A real folder is not the link the tools leave.
    let real = sandbox.worktree("real");
    fs::create_dir(real.join(".flint-local")).unwrap();
    fs::write(real.join(".flint-local/flint"), "x").unwrap();
    sandbox.kept(&real, "uncommitted or untracked files: .flint-local/");
    assert!(real.join(".flint-local/flint").exists());

    // Anything else still refuses, and nothing is discarded then.
    let mixed = sandbox.worktree("mixed");
    fs::create_dir(mixed.join(".atl")).unwrap();
    fs::write(mixed.join(".atl/x"), "x").unwrap();
    fs::write(mixed.join("mine.txt"), "mine").unwrap();
    sandbox.kept(&mixed, "uncommitted or untracked files: mine.txt");
    assert!(mixed.join(".atl/x").exists());

    let file = sandbox.worktree("file");
    fs::write(file.join(".codegraph"), "x").unwrap();
    sandbox.kept(&file, "uncommitted or untracked files: .codegraph");

    let link = sandbox.worktree("link");
    std::os::unix::fs::symlink(&outside, link.join(".atl")).unwrap();
    sandbox.kept(&link, "uncommitted or untracked files: .atl");

    // Work of its own may be nowhere else.
    let repo = sandbox.worktree("nested");
    fs::create_dir_all(repo.join(".atl/own")).unwrap();
    git(&repo.join(".atl/own"), &["init", "-q"]);
    sandbox.kept(&repo, "uncommitted or untracked files: .atl/");

    // What Git tracks there is no leftover.
    let tracked = sandbox.worktree("tracked");
    fs::create_dir(tracked.join(".atl")).unwrap();
    fs::write(tracked.join(".atl/kept"), "a").unwrap();
    git(&tracked, &["add", ".atl"]);
    git(&tracked, &["commit", "-qm", "atl"]);
    git(&sandbox.main(), &["merge", "-q", "tracked"]);
    fs::write(tracked.join(".atl/kept"), "changed").unwrap();
    sandbox.kept(&tracked, "uncommitted or untracked files: .atl/kept");
}

#[test]
fn tasks_are_listed_and_spawn_links_one_and_tells_what_is_open() {
    let mut sandbox = Sandbox::new("spawn");
    let done = sandbox.worktree("done");
    sandbox.inside();
    let main = sandbox.main();
    let agents = |args: &[&str]| succeeded(&sandbox.run(&main, args));

    assert!(agents(&["task", "list"]).contains("No task in this project."));
    agents(&["task", "add", "Fix it", "--batch", "one"]);
    agents(&["task", "add", "Write it", "--batch", "two"]);
    let listed = agents(&["task", "list"]);
    assert!(
        listed.contains("Batch one (0 of 1 done):\n- 1 [pending] Fix it\n"),
        "{listed}"
    );
    assert!(listed.contains("Batch two (0 of 1 done):"), "{listed}");

    let unknown = sandbox.run(&main, &["spawn", "nope", "do it", "--task", "9"]);
    refused(&unknown, "no task 9");
    assert!(!sandbox.root.join("w/repo-worktrees/nope").exists());

    let said = agents(&["spawn", "topic", "do it", "--task", "2"]);
    assert!(said.contains("Task 2 is linked to branch topic."), "{said}");
    // The caller is left out; the worker yet to start counts as at work.
    assert!(
        said.contains("Other terminals: 1 open, 1 working."),
        "{said}"
    );
    assert!(
        !said.contains("[done]:") && !said.contains("command set"),
        "{said}"
    );
    let said = agents(&["worktree", "list"]);
    assert!(
        said.contains(&format!(
            "{} [done]: unused, can be removed",
            done.display()
        )),
        "{said}"
    );
    assert!(said.contains("[topic]: kept, a terminal is open"), "{said}");
    let listed = agents(&["task", "list"]);
    assert!(
        listed.contains("- 2 [in progress, topic] Write it"),
        "{listed}"
    );

    let other = sandbox.worktree("other");
    let said = succeeded(&sandbox.remove("done"));
    assert!(!said.contains("[other]:"), "{said}");
    let said = agents(&["worktree", "list"]);
    assert!(
        said.contains(&format!(
            "{} [other]: unused, can be removed",
            other.display()
        )),
        "{said}"
    );
    assert!(!said.contains("[done]:"), "{said}");
}

#[test]
fn finishing_the_last_task_warns_about_worktrees_left_over() {
    let mut sandbox = Sandbox::new("warn");
    let main = sandbox.main();
    let unused = sandbox.worktree("merged");
    let dirty = sandbox.worktree("dirty");
    fs::write(dirty.join("new.txt"), "n\n").unwrap();
    let detached = sandbox.worktree("detached");
    git(&detached, &["checkout", "-q", "--detach"]);
    fs::write(detached.join("a.txt"), "changed\n").unwrap();
    let ahead = sandbox.worktree("ahead");
    fs::write(ahead.join("b.txt"), "b\n").unwrap();
    git(&ahead, &["add", "."]);
    git(&ahead, &["commit", "-qm", "b"]);
    fs::write(main.join("here.txt"), "h\n").unwrap();
    sandbox.inside();
    for title in ["one", "two"] {
        succeeded(&sandbox.run(&main, &["task", "add", title]));
    }

    let first = succeeded(&sandbox.run(&main, &["task", "done", "1"]));
    assert_eq!(first, "Task 1 is done.\n");

    // From inside a worktree, which is still one of those left over.
    let last = succeeded(&sandbox.run(&dirty, &["task", "done", "2"]));
    let line = |folder: &Path| {
        let start = format!("- {} [", folder.display());
        last.lines().find(|l| l.starts_with(&start))
    };
    assert!(last.starts_with("Task 2 is done.\n"), "{last}");
    assert!(last.contains("nothing was removed"), "{last}");
    assert!(line(&unused).is_some_and(|l| l.ends_with("unused, can be removed")));
    assert!(
        line(&dirty).is_some_and(|l| l.contains("untracked files: new.txt")),
        "{last}"
    );
    assert!(
        line(&detached).is_some_and(|l| l.contains("untracked files: a.txt")),
        "{last}"
    );
    assert!(line(&ahead).is_none() && line(&main).is_none(), "{last}");
    for folder in [&unused, &dirty, &detached] {
        assert!(folder.join("a.txt").exists());
    }

    let again = succeeded(&sandbox.run(&main, &["task", "done", "2"]));
    assert_eq!(again, "Task 2 is done.\n");
}

#[test]
fn finishing_the_last_task_says_nothing_without_worktrees_left_over() {
    let mut sandbox = Sandbox::new("none");
    let main = sandbox.main();
    let ahead = sandbox.worktree("ahead");
    fs::write(ahead.join("b.txt"), "b\n").unwrap();
    git(&ahead, &["add", "."]);
    git(&ahead, &["commit", "-qm", "b"]);
    sandbox.inside();
    succeeded(&sandbox.run(&main, &["task", "add", "one"]));
    let out = sandbox.run(&main, &["task", "done", "1"]);
    assert_eq!(succeeded(&out), "Task 1 is done.\n");
    assert!(out.stderr.is_empty());
}

#[test]
fn outside_a_terminal_the_warning_tells_what_git_can() {
    let sandbox = Sandbox::new("outside");
    let main = sandbox.main();
    for title in ["one", "two"] {
        succeeded(&sandbox.run(&main, &["task", "add", title]));
    }
    // With no linked worktree there is nothing to say.
    let out = sandbox.run(&main, &["task", "done", "1"]);
    assert_eq!(succeeded(&out), "Task 1 is done.\n");
    let out = sandbox.run(&main, &["task", "done", "2"]);
    assert_eq!(succeeded(&out), "Task 2 is done.\n");
    assert!(out.stderr.is_empty());

    let clean = sandbox.worktree("clean");
    let dirty = sandbox.worktree("dirty");
    fs::write(dirty.join("new.txt"), "n\n").unwrap();
    succeeded(&sandbox.run(&main, &["task", "add", "three"]));
    let out = sandbox.run(&main, &["task", "done", "3"]);
    let said = succeeded(&out);
    assert!(out.stderr.is_empty());
    let line = |folder: &Path| {
        let start = format!("- {} [", folder.display());
        said.lines().find(|l| l.starts_with(&start))
    };
    assert!(
        line(&clean).is_some_and(|l| l.ends_with("open terminals are unknown")),
        "{said}"
    );
    assert!(
        line(&dirty).is_some_and(|l| l.contains("untracked files: new.txt")),
        "{said}"
    );
    assert!(!said.contains("unused"), "{said}");
    assert!(clean.exists() && dirty.exists());
}

#[test]
fn the_warning_lists_unfinished_and_locked_worktrees_with_their_reason() {
    let mut sandbox = Sandbox::new("held");
    let main = sandbox.main();
    let side = sandbox.worktree("side");
    fs::write(side.join("b.txt"), "b\n").unwrap();
    git(&side, &["add", "."]);
    git(&side, &["commit", "-qm", "b"]);
    let merging = sandbox.worktree("merging");
    git(&merging, &["merge", "-q", "--no-ff", "--no-commit", "side"]);
    let locked = sandbox.worktree("locked");
    fs::write(locked.join("new.txt"), "n\n").unwrap();
    let kept = sandbox.worktree("kept");
    for folder in [&locked, &kept] {
        git(&main, &["worktree", "lock", folder.to_str().unwrap()]);
    }
    sandbox.inside();
    succeeded(&sandbox.run(&main, &["task", "add", "one"]));

    let said = succeeded(&sandbox.run(&main, &["task", "done", "1"]));
    let line = |folder: &Path| {
        let start = format!("- {} [", folder.display());
        said.lines().find(|l| l.starts_with(&start))
    };
    assert!(
        line(&merging)
            .is_some_and(|l| l.ends_with("a merge, rebase or cherry-pick is unfinished in it")),
        "{said}"
    );
    assert!(
        line(&locked).is_some_and(
            |l| l.ends_with("it is locked and has uncommitted or untracked files: new.txt")
        ),
        "{said}"
    );
    assert!(line(&kept).is_none() && line(&side).is_none(), "{said}");
}
