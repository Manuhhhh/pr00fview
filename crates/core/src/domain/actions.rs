//! The commands an extension offers for a file: run, check, test, lint and debug, each possibly
//! in several ways. Pure data; whoever shows them types the chosen line into a terminal.

use std::path::Path;

use super::files::claims;

/// What a command is for. In the order they are offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    Run,
    Check,
    Test,
    Lint,
    Debug,
}

/// One way of doing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub kind: ActionKind,
    /// What tells it apart in a list, such as `Release`.
    pub label: String,
    /// The line to type. `{file}` is the open file and `{cargo}` the chosen Cargo.
    pub command: String,
    /// The file name endings it is offered for.
    pub suffixes: Vec<String>,
    /// Offered only for a file holding this text.
    pub contains: Option<String>,
    /// Offered only inside a package the extension found, and run there.
    pub in_package: bool,
    /// Offered only for the project as a whole, never for the open file.
    pub project: bool,
}

impl Action {
    pub fn handles(&self, name: &str, text: &str) -> bool {
        self.suffixes.iter().any(|s| claims(s, Path::new(name)))
            && self.contains.as_deref().is_none_or(|c| text.contains(c))
    }

    /// Whether it can be typed with no file open.
    pub fn needs_file(&self) -> bool {
        self.contains.is_some() || self.command.contains("{file}")
    }

    /// The line to type, with `file` and `cargo` already quoted for a shell.
    pub fn line(&self, file: &str, cargo: &str) -> String {
        // The file goes last: what its name holds is never read as a placeholder.
        self.command
            .replace("{cargo}", cargo)
            .replace("{file}", file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_takes_the_cargo_and_the_file_and_a_name_is_not_expanded_again() {
        let action = Action {
            kind: ActionKind::Run,
            label: "Dev".into(),
            command: "{cargo} run -- {file}".into(),
            suffixes: vec![".rs".into()],
            contains: Some("fn main(".into()),
            in_package: false,
            project: false,
        };
        assert_eq!(
            action.line("'{cargo}.rs'", "flint"),
            "flint run -- '{cargo}.rs'"
        );
        assert!(action.handles("a.rs", "fn main() {}"));
        assert!(!action.handles("a.rs", "fn other() {}"));
        assert!(!action.handles("a.ts", "fn main() {}"));
    }
}
