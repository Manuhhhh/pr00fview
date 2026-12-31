//! `actions.json`: the commands an extension offers. Reading it runs nothing.
use std::{fs, io, path::Path};

use pr00fview_core::domain::actions::{Action, ActionKind};
use serde_json::Value;

pub const MANIFEST: &str = "actions.json";
const MAX_BYTES: u64 = 64 * 1024;
const MOST: usize = 32;
const MAX_LABEL: usize = 40;
const MAX_COMMAND: usize = 300;

macro_rules! built_in {
    ($($id:literal),+) => {[$(($id, include_str!(concat!(
        "../../../extensions/native/", $id, "/actions.json"
    )))),+]};
}

/// What the extensions that ship with Pr00fview offer, by their id.
pub fn built_in() -> Vec<(String, Vec<Action>)> {
    built_in!(
        "rust-tests",
        "flint",
        "blood-tests",
        "bun",
        "vitest",
        "lean",
        "docker"
    )
    .into_iter()
    .map(|(id, text)| (id.to_owned(), parse(text.as_bytes()).unwrap_or_default()))
    .collect()
}

/// The actions declared in `folder`; a missing or refused file declares none.
pub fn read(folder: &Path) -> Vec<Action> {
    let file = folder.join(MANIFEST);
    let small = fs::symlink_metadata(&file).is_ok_and(|m| m.is_file() && m.len() <= MAX_BYTES);
    small
        .then(|| fs::read(&file).ok())
        .flatten()
        .and_then(|bytes| parse(&bytes).ok())
        .unwrap_or_default()
}

fn refuse(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// Text that is shown and typed as it reads: one line, with nothing that hides or reorders.
fn plain(value: &Value, most: usize) -> Option<String> {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    value
        .as_str()
        .filter(|t| !t.trim().is_empty() && t.chars().count() <= most && !t.contains(hidden))
        .map(str::to_owned)
}

fn action(value: &Value) -> Option<Action> {
    let kind = match value["kind"].as_str()? {
        "run" => ActionKind::Run,
        "check" => ActionKind::Check,
        "test" => ActionKind::Test,
        "lint" => ActionKind::Lint,
        "debug" => ActionKind::Debug,
        _ => return None,
    };
    let suffixes = value["suffixes"].as_array()?;
    let suffixes: Option<Vec<String>> = suffixes.iter().map(|s| plain(s, 40)).collect();
    Some(Action {
        kind,
        label: plain(&value["label"], MAX_LABEL)?,
        command: plain(&value["command"], MAX_COMMAND)?,
        suffixes: suffixes.filter(|s| !s.is_empty())?,
        contains: match value.get("contains") {
            Some(text) => Some(text.as_str()?.to_owned()),
            None => None,
        },
        in_package: value
            .get("in_package")
            .map_or(Some(false), Value::as_bool)?,
        project: value.get("project").map_or(Some(false), Value::as_bool)?,
    })
}

/// Every action of a manifest, or why it is refused. One bad entry refuses the whole file.
pub fn parse(bytes: &[u8]) -> io::Result<Vec<Action>> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|e| refuse(format!("invalid {MANIFEST}: {e}")))?;
    let listed = value["actions"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= MOST)
        .ok_or_else(|| refuse(format!("{MANIFEST} needs 1 to {MOST} actions")))?;
    listed
        .iter()
        .enumerate()
        .map(|(at, value)| {
            action(value)
                .ok_or_else(|| refuse(format!("{MANIFEST}: action {} is not valid", at + 1)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_built_in_file_is_read_whole() {
        for (id, actions) in built_in() {
            assert!(!actions.is_empty(), "{id}");
        }
    }

    #[test]
    fn docker_offers_its_build_for_every_dockerfile() {
        let (_, actions) = built_in().into_iter().find(|b| b.0 == "docker").unwrap();
        let [build] = actions.as_slice() else {
            panic!("{actions:?}");
        };
        assert_eq!(build.line("'a'", "cargo"), "docker build -f 'a' .");
        assert!(!build.in_package && build.handles("api/Dockerfile.dev", ""));
        assert!(!build.handles("a.rs", ""));
    }

    #[test]
    fn mistyped_optional_fields_refuse_the_whole_file() {
        let valid = serde_json::json!({
            "kind": "run", "label": "Go", "command": "go", "suffixes": [".go"]
        });
        let mut file = serde_json::json!({"actions": [valid, valid]});
        let actions = parse(file.to_string().as_bytes()).unwrap();
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0].contains, None);
        assert!(!actions[0].project && !actions[0].in_package);

        for (key, value) in [
            ("contains", Value::Bool(false)),
            ("project", Value::String("true".into())),
            ("in_package", Value::Null),
        ] {
            file["actions"][1] = valid.clone();
            file["actions"][1][key] = value;
            let error = parse(file.to_string().as_bytes()).unwrap_err();
            assert!(error.to_string().contains("action 2"), "{key}: {error}");
        }
    }

    #[test]
    fn a_command_that_would_type_more_than_it_shows_is_refused() {
        let with = |command: &str| {
            let value = serde_json::json!({ "actions": [
                { "kind": "run", "label": "Go", "command": command, "suffixes": [".py"] }
            ]});
            parse(value.to_string().as_bytes())
        };
        assert_eq!(with("python {file}").unwrap().len(), 1);
        for refused in ["ls\nrm x", "ls\rrm x", "ls\u{1b}[2K", "ls \u{202e}x", "  "] {
            assert!(with(refused).is_err(), "{refused:?}");
        }
    }

    #[test]
    fn rust_offers_its_debuggers_as_the_runner_of_the_program() {
        let (_, actions) = built_in()
            .into_iter()
            .find(|b| b.0 == "rust-tests")
            .unwrap();
        let debug: Vec<_> = actions
            .iter()
            .filter(|a| a.kind == ActionKind::Debug)
            .map(|a| a.line("", "cargo"))
            .collect();
        assert_eq!(
            debug,
            [
                "cargo run --config \"target.'cfg(all())'.runner=['rust-gdb','--args']\"",
                "cargo run --config \"target.'cfg(all())'.runner=['rust-lldb','--']\"",
            ]
        );
    }
}
