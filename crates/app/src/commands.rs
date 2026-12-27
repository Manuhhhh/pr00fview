//! Compact command text shared by the CLI and Commands cards.
use pr00fview_core::domain::commands::accepts_args;

/// Only for summaries. Approval must always show the original line.
pub(crate) fn summary(line: &str) -> String {
    if !accepts_args(line) {
        return "…".into();
    }
    let mut words = line.split_whitespace();
    let program = words.next().unwrap_or_default();
    let name = program.rsplit('/').next().unwrap_or_default();
    match (name, words.next()) {
        ("cargo" | "flint", Some(action @ ("build" | "check" | "clippy" | "run" | "test")))
        | ("make", Some(action @ ("build" | "check" | "lint" | "run" | "test" | "ci"))) => {
            format!("{program} {action}")
        }
        _ => program.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_actions_follow_the_program() {
        for (line, shown) in [
            ("./flint test --locked", "./flint test"),
            ("make lint COMPILER=cargo", "make lint"),
            ("cargo build -p app", "cargo build"),
            ("make private-target", "make"),
            ("echo test", "echo"),
            ("cargo --locked build", "cargo"),
            ("TOKEN=private make test", "…"),
            ("cd private && make test", "…"),
            ("echo $(secret)", "…"),
            ("sh -c 'private'", "…"),
        ] {
            assert_eq!(summary(line), shown);
        }
    }
}
