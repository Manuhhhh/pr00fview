//! Command line: `pr00fview [<workspace>]`, `pr00fview <file.rs> <file.lean> <aeneas-module>`,
//! `pr00fview --install <extension-folder or GitHub link>` or
//! `pr00fview --agents [send <terminal> <text> | spawn <branch> <task> | report <text> | wait |
//! status [<branch or folder>] | close [<branch or folder>]]`.
use std::path::PathBuf;

use pr00fview_core::application::workspace::Target;

pub const USAGE: &str = "usage: pr00fview [<workspace>]\n       pr00fview <file.rs> <file.lean> <aeneas-module>\n       pr00fview --install <extension-folder or GitHub link>\n       pr00fview --agents [send <terminal> <text> | spawn <branch> <task> | report <text> | wait | status [<branch or folder>] | close [<branch or folder>]]";

#[derive(Debug, PartialEq, Eq)]
pub enum Mode {
    /// Discover the files of a workspace; without a path, of the last one.
    Workspace(Option<PathBuf>),
    /// Review exactly one Rust file against one Lean file.
    Files(Target),
    /// Copy an extension folder, or those of a GitHub link, into the extensions directory
    /// and exit.
    Install(PathBuf),
    /// List the agents in the other terminals and exit.
    Agents,
    /// Leave a message in the prompt of the agent in a terminal and exit.
    Tell(u64, String),
    /// Open a worker on a new branch, with its task, and exit.
    Spawn(String, String),
    /// Tell whoever spawned this terminal and exit.
    Report(String),
    /// Wait for news of the workers and exit.
    Wait,
    /// Tell how the workers, or the one named, are and what they run, and exit.
    Status(Option<String>),
    /// Close the terminals of finished workers, or of the one named, and exit.
    Close(Option<String>),
}

/// `None` unless there are zero, one or three arguments, `--install <folder or link>` or
/// `--agents [send <terminal> <text>]`.
pub fn parse(args: impl IntoIterator<Item = String>) -> Option<Mode> {
    let argv: Vec<String> = args.into_iter().collect();
    if argv.first().is_some_and(|flag| flag == "--install") {
        return match argv.as_slice() {
            [_, folder] => Some(Mode::Install(folder.into())),
            _ => None,
        };
    }
    if argv.first().is_some_and(|flag| flag == "--agents") {
        return match argv.as_slice() {
            [_] => Some(Mode::Agents),
            [_, send, to, text] if send == "send" && !text.trim().is_empty() => {
                Some(Mode::Tell(to.parse().ok()?, text.clone()))
            }
            [_, spawn, branch, task] if spawn == "spawn" && !task.trim().is_empty() => {
                Some(Mode::Spawn(branch.clone(), task.clone()))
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
            _ => None,
        };
    }
    match <[String; 3]>::try_from(argv) {
        Ok([rust, lean, module]) => Some(Mode::Files(Target {
            rust: rust.into(),
            lean: vec![lean.into()],
            module,
        })),
        Err(argv) => match argv.as_slice() {
            [] => Some(Mode::Workspace(None)),
            [root] => Some(Mode::Workspace(Some(root.into()))),
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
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
            Some(Mode::Spawn("feat/x".into(), "Add x".into()))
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
}
