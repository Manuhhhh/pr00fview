//! Command line: `proofview [<workspace>]`, `proofview <file.rs> <file.lean> <aeneas-module>`
//! or `proofview --install <extension-folder>`.
use std::path::PathBuf;

use proofview_core::application::workspace::Target;

pub const USAGE: &str = "usage: proofview [<workspace>]\n       proofview <file.rs> <file.lean> <aeneas-module>\n       proofview --install <extension-folder>";

#[derive(Debug, PartialEq, Eq)]
pub enum Mode {
    /// Discover the files of a workspace; without a path the window asks for one.
    Workspace(Option<PathBuf>),
    /// Review exactly one Rust file against one Lean file.
    Files(Target),
    /// Copy an extension folder into the extensions directory and exit.
    Install(PathBuf),
}

/// `None` unless there are zero, one or three arguments, or `--install <folder>`.
pub fn parse(args: impl IntoIterator<Item = String>) -> Option<Mode> {
    let argv: Vec<String> = args.into_iter().collect();
    if argv.first().is_some_and(|flag| flag == "--install") {
        return match argv.as_slice() {
            [_, folder] => Some(Mode::Install(folder.into())),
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
    fn any_other_count_is_a_usage_error() {
        assert_eq!(parse(argv(&["a.rs", "b.lean"])), None);
        assert_eq!(parse(argv(&["a.rs", "b.lean", "m", "extra"])), None);
    }
}
