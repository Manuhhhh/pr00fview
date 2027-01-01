//! Command line: `pr00fview [<workspace>]`, `pr00fview <file.rs> <file.lean> <aeneas-module>`,
//! `pr00fview <file>…`,
//! `pr00fview --install <extension-folder or GitHub link>` or
//! `pr00fview --agents [send <terminal> <text> | spawn <branch> <task> [--task <number>] |
//! report <text> | wait |
//! status [<branch or folder>] | close [<branch or folder>] | task add <title> [--batch <name>]
//! [--branch <branch>] [--after <number>]... | task list [--pending | --all | --batch <name>] |
//! task done <number> |
//! command set <label> <command> [--overrides] [--allow-args] [--kind <category>] | command run <label> [--wait [--verbose]] [-- <args...>] | command once <shell-line> [--wait [--verbose]] | command stop <number> |
//! command list [--all] | worktree list | worktree remove <branch or folder>]`, or
//! `pr00fview --help | --version`.
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use pr00fview_core::{application::workspace::Target, domain::commands::Kind};

pub const USAGE: &str = "usage: pr00fview [--welcome] [<workspace>]\n       pr00fview <file.rs> <file.lean> <aeneas-module>\n       pr00fview <file>...\n       pr00fview --install <extension-folder or GitHub link>\n       pr00fview --agents [send <terminal> <text> | spawn <branch> <task> [--task <number>] | report <text> | wait | status [<branch or folder>] | close [<branch or folder>] | task add <title> [--batch <name>] [--branch <branch>] [--after <number>]... | task list [--pending | --all | --batch <name>] | task done <number> | command set <label> <command> [--overrides] [--allow-args] [--kind build|run|lint|check|test|debug|install] | command run <label> [--wait [--verbose]] [-- <args...>] | command once <shell-line> [--wait [--verbose]] | command stop <number> | command list [--all] | worktree list | worktree remove <branch or folder>]\n       pr00fview --help | --version";

#[derive(Debug, PartialEq, Eq)]
pub enum Mode {
    /// Print the usage and exit.
    Help,
    /// Print the version and exit.
    Version,
    /// Discover the files of a workspace; without a path, of the last one.
    Workspace(Option<PathBuf>),
    /// Review exactly one Rust file against one Lean file.
    Files(Target),
    /// Open these files, in the running window when there is one.
    Open(Vec<PathBuf>),
    /// Copy an extension folder, or those of a GitHub link, into the extensions directory
    /// and exit.
    Install(PathBuf),
    /// List the agents in the other terminals and exit.
    Agents,
    /// Leave a message in the prompt of the agent in a terminal and exit.
    Tell(u64, String),
    /// Open a worker on a new branch, with its task, and exit. The number is that of the
    /// task of the list it works on.
    Spawn(String, String, Option<u64>),
    /// Tell whoever spawned this terminal and exit.
    Report(String),
    /// Wait for news of the workers and exit.
    Wait,
    /// Tell how the workers, or the one named, are and what they run, and exit.
    Status(Option<String>),
    /// Close the terminals of finished workers, or of the one named, and exit.
    Close(Option<String>),
    /// Add a task to the list of this project and exit.
    TaskAdd {
        title: String,
        batch: Option<String>,
        branch: Option<String>,
        /// The tasks it waits for.
        after: Vec<u64>,
    },
    /// List the batches of this project, with their tasks and states, and exit.
    TaskList(TaskView),
    /// Mark a task of this project done and exit.
    TaskDone(u64),
    /// List the worktrees, telling which are unused, and exit.
    Worktrees,
    /// Remove the unused worktree of this branch or folder and exit.
    RemoveWorktree(String),
    /// Declare, queue, stop or list commands and exit.
    Command(CommandMode),
}

/// Which tasks `task list` prints.
#[derive(Debug, PartialEq, Eq)]
pub enum TaskView {
    /// Unfinished tasks and counts of finished batches.
    Open,
    /// Unfinished tasks without the finished batch summary.
    Pending,
    All,
    Batch(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum CommandMode {
    Set {
        label: String,
        command: String,
        overrides: bool,
        allow_args: bool,
        /// The button that lists it; `None`: the one its label names, if any.
        kind: Option<Kind>,
    },
    Run {
        label: String,
        /// Until the command ends.
        wait: bool,
        verbose: bool,
        args: Vec<String>,
    },
    Once {
        line: String,
        wait: bool,
        verbose: bool,
    },
    Stop(u64),
    List {
        all: bool,
    },
}

/// Whether an argument in the place of a path is rather an option: a path that starts with
/// a dash is written `./-name`. A lone `-` is not one.
fn is_flag(arg: &OsString) -> bool {
    arg.len() > 1 && arg.as_encoded_bytes().starts_with(b"-")
}

/// Takes a leading `--welcome` off, which opens the window on the first-run screen. It
/// goes alone or before a workspace; anything else keeps it, to be refused with the usage.
pub fn welcome(args: &mut Vec<OsString>) -> bool {
    let asked = match args.as_slice() {
        [flag] => flag == "--welcome",
        [flag, root] => flag == "--welcome" && !is_flag(root),
        _ => false,
    };
    if asked {
        args.remove(0);
    }
    asked
}

/// The files to open when every argument names one: what a file manager passes.
pub fn files(args: &[OsString], is_file: impl Fn(&Path) -> bool) -> Option<Vec<PathBuf>> {
    let named =
        |arg: &OsString| !arg.as_encoded_bytes().starts_with(b"--") && is_file(Path::new(arg));
    (!args.is_empty() && args.iter().all(named)).then(|| args.iter().map(PathBuf::from).collect())
}

/// `None` for an unknown option, a wrong count of arguments, or text that is not UTF-8.
/// Paths may be any bytes.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Option<Mode> {
    let argv: Vec<OsString> = args.into_iter().collect();
    let first = argv.first().and_then(|arg| arg.to_str());
    match (first, argv.as_slice()) {
        (Some("--help"), [_]) => Some(Mode::Help),
        (Some("--version"), [_]) => Some(Mode::Version),
        (Some("--install"), [_, folder]) => Some(Mode::Install(folder.into())),
        (Some("--install"), _) => None,
        (Some("--agents"), _) => {
            let text: Option<Vec<String>> =
                argv.into_iter().map(|arg| arg.into_string().ok()).collect();
            agents(&text?)
        }
        (_, args) if args.iter().any(is_flag) => None,
        (_, []) => Some(Mode::Workspace(None)),
        (_, [root]) => Some(Mode::Workspace(Some(root.into()))),
        (_, [rust, lean, module]) => Some(Mode::Files(Target {
            rust: rust.into(),
            lean: vec![lean.into()],
            module: module.to_str()?.to_owned(),
        })),
        _ => None,
    }
}

/// What a command line that starts with `--agents` asks for.
fn agents(argv: &[String]) -> Option<Mode> {
    match argv {
        [_] => Some(Mode::Agents),
        [_, send, to, text] if send == "send" && !text.trim().is_empty() => {
            Some(Mode::Tell(to.parse().ok()?, text.clone()))
        }
        [_, spawn, branch, task] if spawn == "spawn" && !task.trim().is_empty() => {
            Some(Mode::Spawn(branch.clone(), task.clone(), None))
        }
        [_, spawn, branch, task, flag, id]
            if spawn == "spawn" && !task.trim().is_empty() && flag == "--task" =>
        {
            let id = id.parse().ok()?;
            Some(Mode::Spawn(branch.clone(), task.clone(), Some(id)))
        }
        [_, report, text] if report == "report" && !text.trim().is_empty() => {
            Some(Mode::Report(text.clone()))
        }
        [_, wait] if wait == "wait" => Some(Mode::Wait),
        [_, status] if status == "status" => Some(Mode::Status(None)),
        [_, status, target] if status == "status" && !target.trim().is_empty() => {
            Some(Mode::Status(Some(target.clone())))
        }
        [_, close] if close == "close" => Some(Mode::Close(None)),
        [_, close, target] if close == "close" && !target.trim().is_empty() => {
            Some(Mode::Close(Some(target.clone())))
        }
        [_, task, add, title, options @ ..]
            if task == "task" && add == "add" && !title.trim().is_empty() =>
        {
            task_add(title, options)
        }
        [_, task, list] if task == "task" && list == "list" => Some(Mode::TaskList(TaskView::Open)),
        [_, task, list, all] if task == "task" && list == "list" && all == "--all" => {
            Some(Mode::TaskList(TaskView::All))
        }
        [_, task, list, pending] if task == "task" && list == "list" && pending == "--pending" => {
            Some(Mode::TaskList(TaskView::Pending))
        }
        [_, task, list, batch, name] if task == "task" && list == "list" && batch == "--batch" => {
            Some(Mode::TaskList(TaskView::Batch(name.clone())))
        }
        [_, task, done, id] if task == "task" && done == "done" => {
            Some(Mode::TaskDone(id.parse().ok()?))
        }
        [_, worktree, list] if worktree == "worktree" && list == "list" => Some(Mode::Worktrees),
        [_, worktree, remove, target]
            if worktree == "worktree" && remove == "remove" && !target.trim().is_empty() =>
        {
            Some(Mode::RemoveWorktree(target.clone()))
        }
        [_, command, rest @ ..] if command == "command" => command_mode(rest).map(Mode::Command),
        _ => None,
    }
}

/// One of the categories that have a button, as written after `--kind`.
fn category(name: &str) -> Option<Kind> {
    Some(Kind::of(name)).filter(|kind| *kind != Kind::Custom && kind.name() == name)
}

/// What follows `--agents command`.
fn command_mode(args: &[String]) -> Option<CommandMode> {
    let said = |text: &String| !text.trim().is_empty();
    match args {
        [set, label, command, flags @ ..] if set == "set" && said(label) && said(command) => {
            let mut allow_args = false;
            let (mut overrides, mut kind) = (false, None);
            let mut flags = flags.iter();
            while let Some(flag) = flags.next() {
                match flag.as_str() {
                    "--allow-args" if !allow_args => allow_args = true,
                    "--overrides" if !overrides => overrides = true,
                    "--kind" if kind.is_none() => kind = Some(category(flags.next()?)?),
                    _ => return None,
                }
            }
            Some(CommandMode::Set {
                label: label.clone(),
                command: command.clone(),
                overrides,
                allow_args,
                kind,
            })
        }
        [run, label, flags @ ..] if matches!(run.as_str(), "run" | "once") && said(label) => {
            let (wait, rest) = match flags {
                [flag, rest @ ..] if flag == "--wait" => (true, rest),
                _ => (false, flags),
            };
            let (verbose, rest) = match rest {
                [flag, rest @ ..] if wait && flag == "--verbose" => (true, rest),
                _ => (false, rest),
            };
            if run == "once" {
                return rest.is_empty().then(|| CommandMode::Once {
                    line: label.clone(),
                    wait,
                    verbose,
                });
            }
            let args = match rest {
                [] => Vec::new(),
                [separator, args @ ..] if separator == "--" => args.to_vec(),
                _ => return None,
            };
            Some(CommandMode::Run {
                label: label.clone(),
                wait,
                verbose,
                args,
            })
        }
        [stop, id] if stop == "stop" => Some(CommandMode::Stop(id.parse().ok()?)),
        [list] if list == "list" => Some(CommandMode::List { all: false }),
        [list, all] if list == "list" && all == "--all" => Some(CommandMode::List { all: true }),
        _ => None,
    }
}

/// The options of `task add`, each at most once but `--after`.
fn task_add(title: &str, options: &[String]) -> Option<Mode> {
    let (mut batch, mut branch) = (None, None);
    let mut after = Vec::new();
    for pair in options.chunks(2) {
        let [flag, value] = pair else {
            return None;
        };
        if flag == "--after" {
            after.push(value.parse().ok()?);
            continue;
        }
        let into = match flag.as_str() {
            "--batch" => &mut batch,
            "--branch" => &mut branch,
            _ => return None,
        };
        if value.trim().is_empty() || into.replace(value.clone()).is_some() {
            return None;
        }
    }
    Some(Mode::TaskAdd {
        title: title.to_owned(),
        batch,
        branch,
        after,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn welcome_goes_alone_or_before_a_workspace() {
        for (given, asked, left) in [
            (&["--welcome"][..], true, &[][..]),
            (&["--welcome", "/w"], true, &["/w"]),
            (&["/w"], false, &["/w"]),
            (
                &["--welcome", "--agents"],
                false,
                &["--welcome", "--agents"],
            ),
        ] {
            let mut args = argv(given);
            assert_eq!(welcome(&mut args), asked, "{given:?}");
            assert_eq!(args, argv(left));
        }
    }

    #[test]
    fn a_task_is_added_with_its_batch_and_branch_and_marked_done_by_number() {
        let parsed = |items: &[&str]| parse(argv(items));
        let add = |batch: Option<&str>, branch: Option<&str>| {
            Some(Mode::TaskAdd {
                title: "Fix it".into(),
                batch: batch.map(Into::into),
                branch: branch.map(Into::into),
                after: Vec::new(),
            })
        };
        let base = ["--agents", "task", "add", "Fix it"];
        assert_eq!(parsed(&base), add(None, None));
        let with = |rest: &[&str]| parsed(&[&base[..], rest].concat());
        assert_eq!(with(&["--batch", "two"]), add(Some("two"), None));
        assert_eq!(
            with(&["--branch", "feat/x", "--batch", "two"]),
            add(Some("two"), Some("feat/x"))
        );
        assert_eq!(
            parsed(&["--agents", "task", "done", "3"]),
            Some(Mode::TaskDone(3))
        );
        for wrong in [
            &["--batch"][..],
            &["--batch", " "],
            &["--branch", "a", "--branch", "b"],
            &["x"],
        ] {
            assert_eq!(with(wrong), None, "{wrong:?}");
        }
        let after = with(&["--after", "1", "--batch", "two", "--after", "3"]);
        assert!(
            matches!(&after, Some(Mode::TaskAdd { after, .. }) if after == &[1, 3]),
            "{after:?}"
        );
        assert_eq!(with(&["--after", "x"]), None);
        assert_eq!(with(&["--after"]), None);
        assert_eq!(parsed(&["--agents", "task", "add", " "]), None);
        assert_eq!(parsed(&["--agents", "task", "done", "x"]), None);
        assert_eq!(parsed(&["--agents", "task"]), None);
    }

    #[test]
    fn tasks_are_listed_and_a_spawn_names_the_task_it_works_on() {
        let parsed = |items: &[&str]| parse(argv(items));
        assert_eq!(
            parsed(&["--agents", "task", "list"]),
            Some(Mode::TaskList(TaskView::Open))
        );
        let pending = parsed(&["--agents", "task", "list", "--pending"]);
        assert_eq!(pending, Some(Mode::TaskList(TaskView::Pending)));
        let all = parsed(&["--agents", "task", "list", "--all"]);
        assert_eq!(all, Some(Mode::TaskList(TaskView::All)));
        let one = parsed(&["--agents", "task", "list", "--batch", "Release"]);
        assert_eq!(one, Some(Mode::TaskList(TaskView::Batch("Release".into()))));
        assert_eq!(parsed(&["--agents", "task", "list", "x"]), None);
        let spawn = |task| Some(Mode::Spawn("topic".into(), "do it".into(), task));
        let base = ["--agents", "spawn", "topic", "do it"];
        assert_eq!(parsed(&base), spawn(None));
        let with = |rest: &[&str]| parsed(&[&base[..], rest].concat());
        assert_eq!(with(&["--task", "3"]), spawn(Some(3)));
        for wrong in [
            &["--task"][..],
            &["--task", "x"],
            &["--branch", "3"],
            &["--task", "3", "x"],
        ] {
            assert_eq!(with(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn arguments_that_all_name_files_are_files_to_open() {
        let exists = |path: &Path| {
            let name = path.to_str().unwrap();
            name.starts_with('/') || name.ends_with(".rs")
        };
        let asked = |items: &[&str]| files(&argv(items), exists);
        assert_eq!(asked(&["/a.txt"]), Some(vec!["/a.txt".into()]));
        assert_eq!(
            asked(&["/a.txt", "b.rs", "/c"]),
            Some(vec!["/a.txt".into(), "b.rs".into(), "/c".into()])
        );
        for other in [
            &[][..],
            &["folder"],
            &["a.rs", "b.rs", "grid_index"],
            &["--install", "/a"],
        ] {
            assert_eq!(asked(other), None, "{other:?}");
        }
    }

    #[test]
    fn three_arguments_are_rust_lean_and_module() {
        assert_eq!(
            parse(argv(&["a.rs", "b.lean", "grid_index"])),
            Some(Mode::Files(Target {
                rust: "a.rs".into(),
                lean: vec!["b.lean".into()],
                module: "grid_index".into(),
            }))
        );
    }

    #[test]
    fn no_argument_asks_for_a_workspace_and_one_argument_opens_it() {
        assert_eq!(parse(argv(&[])), Some(Mode::Workspace(None)));
        assert_eq!(
            parse(argv(&["../bevy"])),
            Some(Mode::Workspace(Some("../bevy".into())))
        );
    }

    #[test]
    fn install_takes_exactly_one_folder() {
        assert_eq!(
            parse(argv(&["--install", "lean4"])),
            Some(Mode::Install("lean4".into()))
        );
        assert_eq!(parse(argv(&["--install"])), None);
        assert_eq!(parse(argv(&["--install", "a", "b"])), None);
    }

    #[test]
    fn agents_are_listed_or_written_to_and_a_folder_of_that_name_still_opens() {
        assert_eq!(parse(argv(&["--agents"])), Some(Mode::Agents));
        assert_eq!(
            parse(argv(&["--agents", "send", "3", "are you on a.rs?"])),
            Some(Mode::Tell(3, "are you on a.rs?".into()))
        );
        for wrong in [
            &["--agents", "3"][..],
            &["--agents", "send", "3"],
            &["--agents", "send", "x", "hi"],
            &["--agents", "send", "3", " "],
            &["--agents", "send", "3", "two", "words"],
        ] {
            assert_eq!(parse(argv(wrong)), None);
        }
        assert_eq!(
            parse(argv(&["agents"])),
            Some(Mode::Workspace(Some("agents".into())))
        );
    }

    #[test]
    fn any_other_count_is_a_usage_error() {
        assert_eq!(parse(argv(&["a.rs", "b.lean"])), None);
        assert_eq!(parse(argv(&["a.rs", "b.lean", "m", "extra"])), None);
    }

    #[test]
    fn agents_spawn_report_and_wait() {
        let parsed = |items: &[&str]| parse(argv(items));
        assert_eq!(
            parsed(&["--agents", "spawn", "feat/x", "Add x"]),
            Some(Mode::Spawn("feat/x".into(), "Add x".into(), None))
        );
        assert_eq!(
            parsed(&["--agents", "report", "done"]),
            Some(Mode::Report("done".into()))
        );
        assert_eq!(parsed(&["--agents", "wait"]), Some(Mode::Wait));
        assert_eq!(parsed(&["--agents", "close"]), Some(Mode::Close(None)));
        assert_eq!(
            parsed(&["--agents", "close", "feat/x"]),
            Some(Mode::Close(Some("feat/x".into())))
        );
        assert_eq!(parsed(&["--agents", "status"]), Some(Mode::Status(None)));
        assert_eq!(
            parsed(&["--agents", "status", "feat/x"]),
            Some(Mode::Status(Some("feat/x".into())))
        );
        assert_eq!(parsed(&["--agents", "status", " "]), None);
        assert_eq!(parsed(&["--agents", "close", " "]), None);
        assert_eq!(parsed(&["--agents", "spawn", "feat/x", " "]), None);
        assert_eq!(parsed(&["--agents", "report"]), None);
    }

    #[test]
    fn worktrees_are_listed_and_removed_one_at_a_time() {
        let parsed = |items: &[&str]| parse(argv(items));
        assert_eq!(
            parsed(&["--agents", "worktree", "list"]),
            Some(Mode::Worktrees)
        );
        assert_eq!(
            parsed(&["--agents", "worktree", "remove", "feat/x"]),
            Some(Mode::RemoveWorktree("feat/x".into()))
        );
        for wrong in [
            &["--agents", "worktree"][..],
            &["--agents", "worktree", "remove"],
            &["--agents", "worktree", "remove", " "],
            &["--agents", "worktree", "remove", "a", "b"],
            &["--agents", "worktree", "remove", "a", "--force"],
        ] {
            assert_eq!(parsed(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn command_once_accepts_one_line_and_only_wait_flags() {
        let once = |flags: &[&str]| {
            let mut items = vec!["--agents", "command", "once", "echo a && echo b"];
            items.extend_from_slice(flags);
            parse(argv(&items))
        };
        for flags in [&[][..], &["--wait"], &["--wait", "--verbose"]] {
            assert_eq!(
                once(flags),
                Some(Mode::Command(CommandMode::Once {
                    line: "echo a && echo b".into(),
                    wait: !flags.is_empty(),
                    verbose: flags.len() == 2,
                }))
            );
        }
        for flags in [&["--verbose"][..], &["--", "args"], &["--wait", "--wait"]] {
            assert!(once(flags).is_none());
        }
    }

    #[test]
    fn commands_are_declared_run_stopped_and_listed() {
        let parsed = |items: &[&str]| parse(argv(items));
        let asked = |command| Some(Mode::Command(command));
        let declared = |overrides| {
            asked(CommandMode::Set {
                label: "test".into(),
                command: "make test".into(),
                overrides,
                allow_args: false,
                kind: None,
            })
        };
        let set = ["--agents", "command", "set", "test", "make test"];
        assert_eq!(parsed(&set), declared(false));
        assert_eq!(
            parsed(&[&set[..], &["--allow-args"]].concat()),
            asked(CommandMode::Set {
                label: "test".into(),
                command: "make test".into(),
                overrides: false,
                allow_args: true,
                kind: None,
            })
        );
        assert_eq!(
            parsed(&[&set[..], &["--allow-args", "--allow-args"]].concat()),
            None
        );
        assert_eq!(
            parsed(&[
                "--agents", "command", "run", "test", "--wait", "--", "--wait", "", "a b", "--"
            ]),
            asked(CommandMode::Run {
                label: "test".into(),
                wait: true,
                verbose: false,
                args: ["--wait", "", "a b", "--"].map(String::from).to_vec()
            })
        );
        assert_eq!(
            parsed(&["--agents", "command", "run", "test", "--wait", "--verbose"]),
            asked(CommandMode::Run {
                label: "test".into(),
                wait: true,
                verbose: true,
                args: vec![],
            })
        );
        assert_eq!(
            parsed(&["--agents", "command", "run", "test", "--verbose"]),
            None
        );
        assert_eq!(
            parsed(&["--agents", "command", "run", "test", "extra"]),
            None
        );
        assert_eq!(
            parsed(&[&set[..], &["--overrides"]].concat()),
            declared(true)
        );
        for kind in ["build", "run", "lint", "check", "test", "debug"] {
            let flags = ["--kind", kind, "--overrides"];
            assert_eq!(
                parsed(&[&set[..], &flags].concat()),
                asked(CommandMode::Set {
                    label: "test".into(),
                    command: "make test".into(),
                    overrides: true,
                    allow_args: false,
                    kind: Some(Kind::of(kind)),
                })
            );
        }
        for flags in [
            &["--kind"][..],
            &["--kind", "custom"],
            &["--kind", "deploy"],
            &["--kind", "run", "--kind", "test"],
        ] {
            assert_eq!(parsed(&[&set[..], flags].concat()), None, "{flags:?}");
        }
        assert_eq!(
            parsed(&["--agents", "command", "run", "test"]),
            asked(CommandMode::Run {
                label: "test".into(),
                wait: false,
                verbose: false,
                args: vec![],
            })
        );
        assert_eq!(
            parsed(&["--agents", "command", "stop", "3"]),
            asked(CommandMode::Stop(3))
        );
        assert_eq!(
            parsed(&["--agents", "command", "list"]),
            asked(CommandMode::List { all: false })
        );
        assert_eq!(
            parsed(&["--agents", "command", "list", "--all"]),
            asked(CommandMode::List { all: true })
        );
        for wrong in [
            &["--agents", "command"][..],
            &["--agents", "command", "set", "test"],
            &["--agents", "command", "set", " ", "ls"],
            &["--agents", "command", "set", "test", " "],
            &["--agents", "command", "set", "test", "ls", "--yes"],
            &["--agents", "command", "stop", "x"],
            &["--agents", "command", "approve", "1"],
        ] {
            assert_eq!(parsed(wrong), None, "{wrong:?}");
        }
    }
}
