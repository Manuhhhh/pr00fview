//! Command line: `proofview <file.rs> <file.lean> <aeneas-module>`.

pub const USAGE: &str = "usage: proofview <file.rs> <file.lean> <aeneas-module>";

#[derive(Debug, PartialEq, Eq)]
pub struct Args {
    pub rust_path: String,
    pub lean_path: String,
    pub module: String,
}

/// `None` unless exactly three arguments are given.
pub fn parse(args: impl IntoIterator<Item = String>) -> Option<Args> {
    let argv: Vec<String> = args.into_iter().collect();
    let [rust_path, lean_path, module] = <[String; 3]>::try_from(argv).ok()?;
    Some(Args {
        rust_path,
        lean_path,
        module,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn three_arguments_are_rust_lean_and_module() {
        let args = parse(argv(&["a.rs", "b.lean", "grid_index"])).unwrap();
        assert_eq!(
            args,
            Args {
                rust_path: "a.rs".into(),
                lean_path: "b.lean".into(),
                module: "grid_index".into(),
            }
        );
    }

    #[test]
    fn any_other_count_is_a_usage_error() {
        assert_eq!(parse(argv(&[])), None);
        assert_eq!(parse(argv(&["a.rs", "b.lean"])), None);
        assert_eq!(parse(argv(&["a.rs", "b.lean", "m", "extra"])), None);
    }
}
