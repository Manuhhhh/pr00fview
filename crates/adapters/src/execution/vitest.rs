use std::{
    collections::HashSet,
    fs,
    io::{BufRead, BufReader, Read},
    os::unix::fs::MetadataExt,
    path::Path,
    process::Command,
    sync::atomic::AtomicBool,
    time::Duration,
};

use proofview_core::domain::execution::{Outcome, RunReport, RunRequest, Status, attribute_rows};
use serde_json::Value;

use super::{Target, cancelled, fingerprint, report, resolve};
use crate::supervisor::{self, CapturedOutput, Termination};

pub(super) const ID: &str = "vitest";
const REPORT_LIMIT: u64 = 4 * 1024 * 1024;

pub(super) fn fingerprint(target: &Target) -> Result<String, String> {
    // Inspect but never execute a tool for freshness. A shell wrapper can
    // select another runtime even when its own shell path is absolute.
    const UNPINNED: &str = "Vitest runtime or dependency closure is not pinned";
    let mut header = Vec::new();
    BufReader::new(
        fingerprint::regular_file(&target.executable).map_err(|error| error.to_string())?,
    )
    .take(256)
    .read_until(b'\n', &mut header)
    .map_err(|error| error.to_string())?;
    let runtime = std::str::from_utf8(&header)
        .ok()
        .and_then(|line| line.strip_suffix('\n')?.strip_prefix("#!"))
        .filter(|path| !path.bytes().any(|byte| byte.is_ascii_whitespace()))
        .map(Path::new)
        .filter(|path| path.is_absolute() && path.file_name().is_some_and(|name| name == "node"))
        .ok_or(UNPINNED)?;
    let runtime = resolve(runtime)?;
    if !runtime.starts_with(&target.workspace) {
        return Err(UNPINNED.into());
    }
    // A script called `node` could itself dispatch through PATH. Only accept
    // a direct native interpreter that is included in the saved inputs.
    let mut interpreter = fingerprint::regular_file(&runtime).map_err(|error| error.to_string())?;
    let mode = interpreter.metadata().map_err(|error| error.to_string())?.mode();
    let mut magic = [0; 4];
    if mode & 0o111 == 0
        || interpreter.read_exact(&mut magic).is_err()
        || !matches!(&magic, b"\x7fELF" | b"\xcf\xfa\xed\xfe" | b"\xca\xfe\xba\xbe")
    {
        return Err(UNPINNED.into());
    }
    fingerprint::snapshot(ID, target, &runtime)
}

pub(super) fn run(request: &RunRequest, cancel: &AtomicBool) -> Result<RunReport, String> {
    if cancelled(cancel) {
        return Ok(report("Vitest cancelled", Vec::new()));
    }
    let target = Target::resolve(request, ID)?;
    let filter = file_filter(&target.workspace, &target.file)?;
    let before = fingerprint(&target);
    let scratch = tempfile::Builder::new()
        .prefix("proofview-vitest-")
        .tempdir()
        .map_err(|error| format!("Vitest report directory: {error}"))?;
    let output = resolve(scratch.path())?.join("result.json");
    let mut output_arg = std::ffi::OsString::from("--outputFile=");
    output_arg.push(&output);
    let mut command = Command::new(&target.launcher);
    command
        .current_dir(&target.package)
        .args(["run", "--reporter=json"])
        .arg(output_arg)
        .arg(filter);
    let process = supervisor::run(command, b"", cancel, Duration::from_secs(60))
        .map_err(|error| format!("Vitest launch or supervision failed: {error}"))?;
    let mut diagnostics = Vec::new();
    capture("stdout", process.stdout, &mut diagnostics);
    capture("stderr", process.stderr, &mut diagnostics);
    match process.termination {
        Termination::Cancelled => return Ok(report("Vitest cancelled", diagnostics)),
        Termination::TimedOut => return Ok(report("Vitest timed out", diagnostics)),
        Termination::Exited => {}
    }
    let code = process.status.and_then(|status| status.code());
    let parsed = read_report(&output).and_then(|value| {
        retain_report_diagnostics(&value, &mut diagnostics);
        interpret(&value, &target.file, code)
    });
    let (success, cases) = match parsed {
        Ok(parsed) => parsed,
        Err(error) => {
            diagnostics.push(format!("Vitest report: {error} (exit code {code:?})"));
            return Ok(report("Vitest evidence unavailable", diagnostics));
        }
    };
    let num_cases = cases.len();
    let rows = attribute_rows(request, cases);
    let catalog_size = request
        .rows
        .iter()
        .filter(|row| {
            row.identity.provider == request.file.provider
                && row.identity.root == request.file.root
                && row.identity.path == request.file.path
        })
        .count();
    if num_cases > rows.len() {
        diagnostics.push(format!(
            "{} reported cases left unassigned",
            num_cases - rows.len()
        ));
    }
    if catalog_size > rows.len() {
        diagnostics.push(format!(
            "{} discovered rows without evidence",
            catalog_size - rows.len()
        ));
    }
    let fingerprint = match before {
        Ok(before) => match Target::resolve(request, ID).and_then(|now| fingerprint(&now)) {
            Ok(after) if before == after => Some(before),
            Ok(_) => {
                diagnostics.push("Vitest inputs changed during execution".into());
                None
            }
            Err(error) => {
                diagnostics.push(format!("Vitest inputs not established: {error}"));
                None
            }
        },
        Err(error) => {
            diagnostics.push(format!("Vitest inputs not established: {error}"));
            None
        }
    };
    let summary = if success {
        "Vitest passed"
    } else {
        "Vitest failed"
    };
    Ok(RunReport {
        summary: summary.into(),
        diagnostics,
        rows,
        fingerprint,
    })
}

fn file_filter<'a>(workspace: &Path, file: &'a Path) -> Result<&'a str, String> {
    let filter = file
        .to_str()
        .filter(|path| !path.contains(['\\', ':']))
        .ok_or("selected file cannot be represented by an exact Vitest filter")?;
    // Vitest's positional filter is a case-insensitive substring. Use an
    // absolute path, and refuse case-folded siblings up to the workspace,
    // or a sibling whose name has the selected filename as a prefix.
    let mut path = file;
    while path != workspace {
        let parent = path.parent().ok_or("selected file has no parent")?;
        let name = path.file_name().ok_or("selected file has no name")?;
        let folded = name.to_string_lossy().to_lowercase();
        for entry in fs::read_dir(parent).map_err(|error| error.to_string())? {
            let candidate = entry.map_err(|error| error.to_string())?.file_name();
            let other = candidate.to_string_lossy().to_lowercase();
            if candidate != name
                && (other == folded || (path == file && other.starts_with(&folded)))
            {
                return Err("selected file would also match another path in Vitest".into());
            }
        }
        path = parent;
    }
    Ok(filter)
}

fn capture(stream: &str, output: CapturedOutput, diagnostics: &mut Vec<String>) {
    if !output.bytes.is_empty() {
        diagnostics.push(format!(
            "{stream}: {}",
            String::from_utf8_lossy(&output.bytes)
        ));
    }
    if output.truncated {
        diagnostics.push(format!("{stream}: output truncated"));
    }
}

fn read_report(path: &Path) -> Result<Value, String> {
    let mut bytes = Vec::new();
    let fresh = fingerprint::regular_file(path)
        .map_err(|error| format!("cannot open the fresh report: {error}"))?;
    if fresh.metadata().map_err(|error| error.to_string())?.nlink() != 1 {
        return Err("fresh report must not share a hard link".into());
    }
    fresh
        .take(REPORT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("cannot read the fresh report: {error}"))?;
    if bytes.len() as u64 > REPORT_LIMIT {
        return Err("exceeds the report size limit".into());
    }
    let value = serde_json::from_slice(&bytes).map_err(|error| format!("invalid JSON: {error}"))?;
    unique_members(&bytes, &mut 0)?;
    Ok(value)
}

// serde_json's Value keeps only the final occurrence of an object member.
// Check names in the already validated JSON before treating the Value as
// evidence. Decoding names also catches escape-equivalent duplicates.
fn unique_members(input: &[u8], cursor: &mut usize) -> Result<(), String> {
    fn ws(input: &[u8], cursor: &mut usize) {
        while input.get(*cursor).is_some_and(u8::is_ascii_whitespace) {
            *cursor += 1;
        }
    }
    fn quoted(input: &[u8], cursor: &mut usize) -> std::ops::Range<usize> {
        let start = *cursor;
        *cursor += 1;
        loop {
            match input[*cursor] {
                b'"' => {
                    *cursor += 1;
                    return start..*cursor;
                }
                b'\\' => *cursor += 2,
                _ => *cursor += 1,
            }
        }
    }
    ws(input, cursor);
    match input[*cursor] {
        b'"' => {
            quoted(input, cursor);
        }
        b'{' | b'[' => {
            let object = input[*cursor] == b'{';
            let end = if object { b'}' } else { b']' };
            let mut names = HashSet::new();
            *cursor += 1;
            ws(input, cursor);
            while input[*cursor] != end {
                if object {
                    let name: String = serde_json::from_slice(&input[quoted(input, cursor)])
                        .map_err(|error| error.to_string())?;
                    if !names.insert(name) {
                        return Err("duplicate JSON object member".into());
                    }
                    ws(input, cursor);
                    *cursor += 1; // colon
                }
                unique_members(input, cursor)?;
                ws(input, cursor);
                if input[*cursor] == b',' {
                    *cursor += 1;
                    ws(input, cursor);
                }
            }
            *cursor += 1;
        }
        _ => {
            while input.get(*cursor).is_some_and(|byte| {
                !byte.is_ascii_whitespace() && !matches!(byte, b',' | b'}' | b']')
            }) {
                *cursor += 1;
            }
        }
    }
    Ok(())
}

fn retain_report_diagnostics(value: &Value, diagnostics: &mut Vec<String>) {
    for key in ["message", "errors", "unhandledErrors"] {
        if let Some(message) = value.get(key).filter(|entry| has_error(entry)) {
            diagnostics.push(format!("Vitest {key}: {message}"));
        }
    }
    for file in value["testResults"].as_array().into_iter().flatten() {
        if let Some(message) = file["message"].as_str().filter(|text| !text.is_empty()) {
            diagnostics.push(format!("Vitest file: {message}"));
        }
        for case in file["assertionResults"].as_array().into_iter().flatten() {
            let title = case["fullName"].as_str().unwrap_or("unknown assertion");
            let messages = case["failureMessages"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>();
            if !messages.is_empty() {
                diagnostics.push(format!("{title}: {}", messages.join("\n")));
            }
        }
    }
}

fn has_error(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => !text.is_empty(),
        Value::Array(entries) => !entries.is_empty(),
        _ => true,
    }
}

fn interpret(
    value: &Value,
    file: &Path,
    code: Option<i32>,
) -> Result<(bool, Vec<(String, Outcome)>), String> {
    let success = value["success"].as_bool().ok_or("missing success flag")?;
    if !matches!((success, code), (true, Some(0)) | (false, Some(1))) {
        return Err("exit status contradicts the report or is not a test exit".into());
    }
    if ["message", "errors", "unhandledErrors"]
        .into_iter()
        .any(|key| has_error(&value[key]))
        || value["snapshot"]["failure"] == Value::Bool(true)
    {
        return Err("global errors prevent attribution".into());
    }
    let files = value["testResults"]
        .as_array()
        .ok_or("missing file results")?;
    let [result] = files.as_slice() else {
        return Err("expected exactly one file result".into());
    };
    if result["name"].as_str().map(Path::new) != Some(file) {
        return Err("result is not for the selected file".into());
    }
    let tests = result["assertionResults"]
        .as_array()
        .ok_or("missing assertion results")?;
    let file_status = result["status"].as_str().ok_or("missing file status")?;
    let message = result["message"].as_str().ok_or("missing file message")?;
    let mut cases = Vec::new();
    let mut ambiguous = HashSet::new();
    let mut counts = [0; 4];
    for test in tests {
        let (key, outcome, index, lossy_key) = assertion(test)?;
        counts[index] += 1;
        if lossy_key {
            ambiguous.insert(key.clone());
        }
        cases.push((key, outcome));
    }
    for (key, _) in &mut cases {
        if ambiguous.contains(key) {
            key.clear();
        }
    }
    let [passed, failed, skipped, todo] = counts;
    for (field, actual) in [
        ("numTotalTests", tests.len() as u64),
        ("numPassedTests", passed),
        ("numFailedTests", failed),
        ("numPendingTests", skipped),
        ("numTodoTests", todo),
    ] {
        if value[field].as_u64() != Some(actual) {
            return Err(format!("inconsistent {field}"));
        }
    }
    // Suite totals count describe blocks as well as files. Do not equate them
    // with testResults.len(), but contradictory counters cannot be evidence.
    let mut suite_counts = [0; 4];
    for (count, key) in suite_counts.iter_mut().zip([
        "numTotalTestSuites",
        "numPassedTestSuites",
        "numFailedTestSuites",
        "numPendingTestSuites",
    ]) {
        *count = value[key]
            .as_u64()
            .ok_or_else(|| format!("invalid {key}"))?;
    }
    let [total, passed_suites, failed_suites, pending_suites] = suite_counts;
    if total == 0
        || passed_suites
            .checked_add(failed_suites)
            .and_then(|n| n.checked_add(pending_suites))
            != Some(total)
        || success != (failed_suites == 0)
    {
        return Err("inconsistent suite counts".into());
    }
    // A nonempty file message is file-wide evidence.
    match (success, file_status) {
        (true, "passed") if failed == 0 && !cases.is_empty() && message.is_empty() => {}
        (true, "skipped")
            if passed == 0 && failed == 0 && !cases.is_empty() && message.is_empty() => {}
        (false, "failed") if !message.is_empty() => cases.clear(),
        (false, "failed") if failed > 0 => {}
        _ => return Err("file status contradicts the assertions or lacks evidence".into()),
    }
    Ok((success, cases))
}

fn assertion(test: &Value) -> Result<(String, Outcome, usize, bool), String> {
    let title = test["title"].as_str().ok_or("missing case title")?;
    let mut names = strings(&test["ancestorTitles"]).ok_or("invalid suite titles")?;
    names.push(title);
    if test["fullName"].as_str() != Some(names.join(" ").as_str()) {
        return Err("case fullName contradicts its title and suites".into());
    }
    let messages = strings(&test["failureMessages"]).ok_or("invalid case failure messages")?;
    let (status, index) = match test["status"].as_str() {
        Some("passed") => (Status::Passed, 0),
        Some("failed") => (Status::Failed, 1),
        Some("skipped") => (Status::Skipped, 2),
        Some("todo") => (Status::Pending, 3),
        _ => return Err("unknown case status".into()),
    };
    if status != Status::Failed && !messages.is_empty() {
        return Err("case status contradicts its failure messages".into());
    }
    // The catalog uses a textual separator, not an escaped vector of parts.
    // An embedded separator can collide with a differently structured title.
    let lossy_key = names.iter().any(|part| part.contains(" > "));
    Ok((
        names.join(" > "),
        Outcome {
            status,
            detail: messages.join("\n"),
            trace: Vec::new(),
        },
        index,
        lossy_key,
    ))
}

fn strings(value: &Value) -> Option<Vec<&str>> {
    value.as_array()?.iter().map(Value::as_str).collect()
}
