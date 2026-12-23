//! Runs the tests of one Blood file and reads the report `blood test` writes as JSON.
use std::{env, path::PathBuf, process::Command, sync::atomic::AtomicBool, time::Duration};

use pr00fview_core::domain::execution::{Outcome, RunReport, RunRequest, Status, attribute_rows};
use serde_json::Value;

use super::{cancelled, relative, report, resolve};
use crate::{native_lsp, supervisor};

const DEADLINE: Duration = Duration::from_secs(10 * 60);
pub(super) const UNPINNED: &str = "Blood toolchain and dependencies are not pinned";

pub(super) fn run(request: &RunRequest, cancel: &AtomicBool) -> Result<RunReport, String> {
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
    if cancelled(cancel) {
        return Ok(report("blood test cancelled", Vec::new()));
    }
    let program = native_lsp::search_path()
        .iter()
        .flat_map(env::split_paths)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("blood"))
        .find(|file: &PathBuf| file.is_file())
        .ok_or("blood was not found")?;
    let mut command = Command::new(program);
    command
        .current_dir(&package)
        // A cached verdict would be shown as if the test had just run.
        .env("BLOOD_NO_VERDICT_CACHE", "1")
        .arg("test")
        // A leading `./` keeps a file named like an option from being read as one.
        .arg(PathBuf::from(".").join(&request.file.path))
        // The default development build fails to link with recent GNU ld.
        .args(["--release", "--format=json"]);
    let process = supervisor::run(command, b"", cancel, DEADLINE)
        .map_err(|error| format!("blood launch or supervision failed: {error}"))?;
    let mut diagnostics = vec![UNPINNED.to_owned()];
    let stderr = String::from_utf8_lossy(&process.stderr.bytes);
    if !stderr.is_empty() {
        diagnostics.push(format!("stderr: {stderr}"));
    }
    match process.termination {
        supervisor::Termination::Cancelled => {
            return Ok(report("blood test cancelled", diagnostics));
        }
        supervisor::Termination::TimedOut => {
            return Ok(report("blood test timed out", diagnostics));
        }
        supervisor::Termination::Exited => {}
    }
    let code = process.status.and_then(|status| status.code());
    let parsed = if process.stdout.truncated {
        Err("output truncated".to_owned())
    } else {
        interpret(&process.stdout.bytes, code)
    };
    let parsed = match parsed {
        Ok(parsed) => parsed,
        Err(error) => {
            diagnostics.push(format!("blood test: {error} (exit code {code:?})"));
            diagnostics.push(format!(
                "stdout: {}",
                String::from_utf8_lossy(&process.stdout.bytes)
            ));
            return Ok(report("blood test evidence unavailable", diagnostics));
        }
    };
    diagnostics.extend(parsed.notes);
    let rows = attribute_rows(request, parsed.cases);
    let failed = rows.iter().any(|r| r.outcome.status == Status::Failed);
    let summary = match () {
        () if rows.is_empty() => "blood test ran none of this file's tests",
        () if failed => "blood test failed",
        () if parsed.refused > 0 => "blood test could not build some tests",
        () => "blood test passed",
    };
    Ok(RunReport {
        summary: summary.into(),
        diagnostics,
        rows,
        fingerprint: None,
    })
}

struct Parsed {
    cases: Vec<(String, Outcome)>,
    refused: u64,
    notes: Vec<String>,
}

/// The counts and the exit status must agree with the cases, or none of it is evidence.
fn interpret(stdout: &[u8], code: Option<i32>) -> Result<Parsed, String> {
    let report: Value =
        serde_json::from_slice(stdout).map_err(|error| format!("unreadable report: {error}"))?;
    let count = |key: &str| report[key].as_u64().ok_or(format!("missing {key}"));
    if report["exit_code"].as_i64() != code.map(i64::from) {
        return Err("exit status contradicts the report".into());
    }
    let (mut passed, mut failed) = (0, 0);
    let mut cases = Vec::new();
    let mut notes = Vec::new();
    for choice in report["choices"].as_array().ok_or("missing choices")? {
        let name = choice["name"].as_str().ok_or("a case without a name")?;
        let observation = &choice["observation"];
        let detail = observation["detail"]
            .as_str()
            .unwrap_or_default()
            .trim_end();
        let status = match observation["stop"].as_str() {
            Some("Complete") => Status::Passed,
            Some("Failed") => Status::Failed,
            other => {
                let why = choice["refusal"].as_str().filter(|why| !why.is_empty());
                let why = why.or(other).unwrap_or("not run");
                notes.push(format!("{name}: {why}"));
                continue;
            }
        };
        if status == Status::Passed {
            passed += 1;
        } else {
            failed += 1;
        }
        cases.push((
            name.to_owned(),
            Outcome {
                status,
                detail: detail.to_owned(),
                trace: Vec::new(),
            },
        ));
    }
    if passed != count("passed")? || failed != count("failed")? {
        return Err("cases contradict the totals".into());
    }
    if code == Some(0) && (failed > 0 || report["ok"] != true) {
        return Err("a successful exit contradicts the report".into());
    }
    Ok(Parsed {
        cases,
        refused: count("refused")?,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_consistent_report_is_evidence() {
        let out = br#"{"choices":[{"name":"a","observation":{"stop":"Complete","detail":""}},{"name":"b","observation":{"stop":"Failed","detail":"2 != 3\n"}},{"name":"c","observation":null,"refusal":"[check] rejected"}],"passed":1,"failed":1,"refused":1,"ok":false,"exit_code":1}"#;
        let parsed = interpret(out, Some(1)).unwrap();
        let read: Vec<_> = parsed
            .cases
            .iter()
            .map(|(n, o)| (n.as_str(), o.status, o.detail.as_str()))
            .collect();
        assert_eq!(
            read,
            [("a", Status::Passed, ""), ("b", Status::Failed, "2 != 3")]
        );
        assert_eq!(parsed.notes, ["c: [check] rejected"]);
        assert!(interpret(out, Some(0)).is_err());
        let lying = br#"{"choices":[],"passed":1,"failed":0,"refused":0,"ok":true,"exit_code":0}"#;
        assert!(interpret(lying, Some(0)).is_err());
    }
}
