//! Runs the tests of one Rust file with Cargo, or with Flint where the project chose it.
//! It never falls back from one to the other: a Cargo pass is not a Flint pass.
use std::{
    collections::HashMap,
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
    time::Duration,
};

use pr00fview_core::domain::{
    execution::{Outcome, RunReport, RunRequest, Status, attribute_rows},
    panel::Mode,
};

use super::{cancelled, relative, report, resolve};
use crate::{project_prefs, supervisor};

/// Building can take long before the first test runs.
const DEADLINE: Duration = Duration::from_secs(10 * 60);
pub(super) const UNPINNED: &str = "Rust toolchain and dependencies are not pinned";

/// Where one file's tests are: the Cargo target to build and their module prefix.
#[derive(Debug, PartialEq)]
struct Selection {
    target: Vec<String>,
    prefix: String,
}

pub(super) fn run(request: &RunRequest, cancel: &AtomicBool) -> Result<RunReport, String> {
    let flint = project_prefs::load(&request.workspace).get("flint").mode == Mode::On;
    let tool = if flint { "flint" } else { "cargo" };
    if !request.workspace.is_absolute()
        || !relative(&request.file.root)
        || !relative(&request.file.path)
    {
        return Err("expected an absolute workspace and relative package/file paths".into());
    }
    let workspace = resolve(&request.workspace)?;
    let package = resolve(&workspace.join(&request.file.root))?;
    if !package.starts_with(&workspace) || !package.join(&request.file.path).is_file() {
        return Err("selected file is not inside the workspace".into());
    }
    let selection = select(&request.file.path, package.join("src/lib.rs").is_file())?;
    let keys: Vec<&str> = request
        .rows
        .iter()
        .filter(|row| row.identity.root == request.file.root)
        .filter(|row| row.identity.path == request.file.path)
        .map(|row| row.identity.key.as_str())
        .collect();
    if keys.is_empty() {
        return Err("no tests are listed for this file".into());
    }
    if cancelled(cancel) {
        return Ok(report(&format!("{tool} test cancelled"), Vec::new()));
    }
    let program = program(tool, &workspace, &package)?;
    let mut command = Command::new(program);
    command
        .current_dir(&package)
        .env("CARGO_TERM_COLOR", "never")
        .arg("test")
        .args(&selection.target)
        .args(["--", "--exact"])
        .args(keys.iter().map(|k| format!("{}{k}", selection.prefix)));
    let process = supervisor::run(command, b"", cancel, DEADLINE)
        .map_err(|error| format!("{tool} launch or supervision failed: {error}"))?;
    let stdout = String::from_utf8_lossy(&process.stdout.bytes);
    let mut diagnostics = vec![UNPINNED.to_owned()];
    let stderr = String::from_utf8_lossy(&process.stderr.bytes);
    for (stream, text) in [("stdout", &stdout), ("stderr", &stderr)] {
        if !text.is_empty() {
            diagnostics.push(format!("{stream}: {text}"));
        }
    }
    match process.termination {
        supervisor::Termination::Cancelled => {
            return Ok(report(&format!("{tool} test cancelled"), diagnostics));
        }
        supervisor::Termination::TimedOut => {
            return Ok(report(&format!("{tool} test timed out"), diagnostics));
        }
        supervisor::Termination::Exited => {}
    }
    let code = process.status.and_then(|status| status.code());
    let parsed = if process.stdout.truncated {
        Err("output truncated".to_owned())
    } else {
        interpret(&stdout, code, &selection.prefix)
    };
    let (failed, cases) = match parsed {
        Ok(parsed) => parsed,
        Err(error) => {
            diagnostics.push(format!("{tool} test: {error} (exit code {code:?})"));
            return Ok(report(
                &format!("{tool} test evidence unavailable"),
                diagnostics,
            ));
        }
    };
    let rows = attribute_rows(request, cases);
    if keys.len() > rows.len() {
        diagnostics.push(format!(
            "{} discovered rows without evidence",
            keys.len() - rows.len()
        ));
    }
    let verdict = if failed { "failed" } else { "passed" };
    Ok(RunReport {
        summary: if rows.is_empty() {
            format!("{tool} test ran none of this file's tests")
        } else {
            format!("{tool} test {verdict}")
        },
        diagnostics,
        rows,
        fingerprint: None,
    })
}

fn select(file: &Path, has_library: bool) -> Result<Selection, String> {
    let mut parts: Vec<&str> = file
        .components()
        .map(|c| match c {
            Component::Normal(part) => part.to_str(),
            _ => None,
        })
        .collect::<Option<_>>()
        .ok_or("selected file name is not UTF-8")?;
    let name = parts
        .pop()
        .and_then(|n| n.strip_suffix(".rs"))
        .ok_or("not a Rust file")?;
    let words = |list: &[&str]| list.iter().map(|&w| w.to_owned()).collect();
    let library = if has_library { "--lib" } else { "--bins" };
    let (target, mut modules) = match parts.as_slice() {
        ["tests"] => (words(&["--test", name]), Vec::new()),
        ["tests", test] if name == "main" => (words(&["--test", test]), Vec::new()),
        ["src"] if name == "lib" => (words(&["--lib"]), Vec::new()),
        ["src"] if name == "main" => (words(&["--bins"]), Vec::new()),
        ["src", "bin"] => (words(&["--bin", name]), Vec::new()),
        ["src", "bin", bin, rest @ ..] => {
            let mut modules = rest.to_vec();
            if !(rest.is_empty() && name == "main") {
                modules.push(name);
            }
            (words(&["--bin", bin]), modules)
        }
        ["src", rest @ ..] => {
            let mut modules = rest.to_vec();
            modules.push(name);
            (words(&[library]), modules)
        }
        _ => return Err("run this from a file under src or a test file under tests".into()),
    };
    if modules.last() == Some(&"mod") {
        modules.pop();
    }
    let prefix = modules.iter().map(|m| format!("{m}::")).collect();
    Ok(Selection { target, prefix })
}

/// Flint may be the project's own launcher; Cargo is always the machine's.
fn program(tool: &str, workspace: &Path, package: &Path) -> Result<PathBuf, String> {
    let runnable = |file: &PathBuf| {
        fs::metadata(file).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    let local = (tool == "flint")
        .then(|| [package.join(tool), workspace.join(tool)])
        .into_iter()
        .flatten();
    let path = env::var_os("PATH").unwrap_or_default();
    let home = env::var_os("HOME").map(|home| PathBuf::from(home).join(".cargo/bin"));
    local
        .chain(
            env::split_paths(&path)
                .chain(home)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(tool)),
        )
        .find(runnable)
        .ok_or_else(|| format!("{tool} was not found"))
}

/// Whether any test failed, and each reported outcome of this file's modules. The counts and
/// the exit status must agree with the lines, or none of it is evidence.
fn interpret(
    stdout: &str,
    code: Option<i32>,
    prefix: &str,
) -> Result<(bool, Vec<(String, Outcome)>), String> {
    let mut seen = [0_u64; 3];
    let mut totals = [0_u64; 3];
    let mut results = 0;
    let mut cases = Vec::new();
    let mut outputs: HashMap<&str, String> = HashMap::new();
    let mut printing = None;
    for line in stdout.lines() {
        if let Some(name) = line
            .strip_prefix("---- ")
            .and_then(|l| l.strip_suffix(" stdout ----"))
        {
            printing = Some(name);
        } else if line == "failures:" {
            printing = None;
        } else if let Some(name) = printing {
            let text = outputs.entry(name).or_default();
            text.push_str(line);
            text.push('\n');
        } else if let Some(summary) = line.strip_prefix("test result: ") {
            results += 1;
            for (total, word) in totals.iter_mut().zip([" passed", " failed", " ignored"]) {
                *total += summary
                    .split([';', '.'])
                    .find_map(|part| part.trim().strip_suffix(word)?.parse::<u64>().ok())
                    .ok_or("unreadable result line")?;
            }
        } else if let Some((name, said)) = line
            .strip_prefix("test ")
            .and_then(|l| l.rsplit_once(" ... "))
        {
            let status = match said {
                "ok" => Status::Passed,
                "FAILED" => Status::Failed,
                said if said.starts_with("ignored") => Status::Skipped,
                _ => return Err(format!("unknown result for {name}")),
            };
            seen[match status {
                Status::Passed => 0,
                Status::Failed => 1,
                _ => 2,
            }] += 1;
            cases.push((name.strip_suffix(" - should panic").unwrap_or(name), status));
        }
    }
    if results == 0 {
        return Err("no test results; the build may have failed".into());
    }
    if seen != totals {
        return Err("result lines contradict the totals".into());
    }
    let failed = seen[1] > 0;
    if code != Some(if failed { 101 } else { 0 }) {
        return Err("exit status contradicts the results".into());
    }
    let cases = cases
        .into_iter()
        .filter_map(|(name, status)| {
            let detail = outputs.get(name).map(|d| d.trim_end().to_owned());
            let outcome = Outcome {
                status,
                detail: detail.unwrap_or_default(),
                trace: Vec::new(),
            };
            Some((name.strip_prefix(prefix)?.to_owned(), outcome))
        })
        .collect();
    Ok((failed, cases))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_selects_its_target_and_module() {
        let of = |file: &str, lib| select(Path::new(file), lib).map(|s| (s.target, s.prefix));
        let made = |target: &[&str], prefix: &str| {
            Ok((
                target.iter().map(|&w| w.to_owned()).collect::<Vec<_>>(),
                prefix.to_owned(),
            ))
        };
        assert_eq!(of("src/lib.rs", true), made(&["--lib"], ""));
        assert_eq!(of("src/a/mod.rs", true), made(&["--lib"], "a::"));
        assert_eq!(of("src/a/b.rs", false), made(&["--bins"], "a::b::"));
        assert_eq!(of("src/bin/x.rs", true), made(&["--bin", "x"], ""));
        assert_eq!(of("tests/it.rs", true), made(&["--test", "it"], ""));
        assert!(of("tests/it/helpers.rs", true).is_err());
    }

    #[test]
    fn only_consistent_output_is_evidence() {
        let out = "test a::ok ... ok\ntest a::no - should panic ... FAILED\ntest a::later ... ignored, slow\n\nfailures:\n\n---- a::no stdout ----\nboom\n\nfailures:\n    a::no\n\ntest result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
        let (failed, cases) = interpret(out, Some(101), "a::").unwrap();
        assert!(failed);
        let read: Vec<_> = cases
            .iter()
            .map(|(k, o)| (k.as_str(), o.status, o.detail.as_str()))
            .collect();
        assert_eq!(
            read,
            [
                ("ok", Status::Passed, ""),
                ("no", Status::Failed, "boom"),
                ("later", Status::Skipped, ""),
            ]
        );
        assert!(interpret(out, Some(0), "a::").is_err());
        assert!(interpret("test a::ok ... ok\n", Some(0), "").is_err());
        assert!(interpret("error: could not compile\n", Some(101), "").is_err());
    }
}
