//! Local TLA-ts model checking. The workspace copy contains ordinary tool
//! artifacts; it is not a sandbox for trusted model or tool code.
use std::{
    fs::Permissions,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
    process::Command,
    sync::atomic::AtomicBool,
    time::Duration,
};

use proofview_core::domain::execution::{Outcome, RunReport, RunRequest, Status, attribute_rows};

use super::{Target, cancelled, fingerprint, report, resolve};
use crate::supervisor::{self, Termination};
pub(super) use crate::tla::ID;

const TOOL: &str = "tla";
const COMPLETE: &str = "TLA-ts model exploration completed";
const VIOLATED: &str = "TLA-ts invariant violated";
const UNAVAILABLE: &str = "TLA-ts evidence unavailable";

pub(super) fn fingerprint(request: &RunRequest) -> Result<String, String> {
    fingerprint_target(&Target::resolve(request, TOOL)?)
}

fn fingerprint_target(target: &Target) -> Result<String, String> {
    let file = fingerprint::regular_file(&target.executable).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.nlink() != 1 {
        return Err("TLA-ts executable shares a hard link".into());
    }
    fingerprint::node_snapshot(
        ID,
        target,
        file,
        "TLA-ts runtime or dependency closure is not pinned",
    )
}

pub(super) fn run(request: &RunRequest, cancel: &AtomicBool) -> Result<RunReport, String> {
    if cancelled(cancel) {
        return Ok(report("TLA-ts cancelled", Vec::new()));
    }
    let target = Target::resolve(request, TOOL)?;
    let model = &request.file.path;
    if model.extension().is_none_or(|ext| ext != "ts") {
        return Err("TLA-ts expects a TypeScript model".into());
    }
    let temp = resolve(&std::env::temp_dir())?;
    if temp.starts_with(&target.workspace) {
        return Err("TLA-ts requires a temporary directory outside the workspace".into());
    }
    let scratch = tempfile::Builder::new()
        .prefix("proofview-tla-")
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(temp)
        .map_err(|error| format!("TLA-ts workspace directory: {error}"))?;
    let before = fingerprint_target(&target);
    let staged = fingerprint::stage(ID, &target, scratch.path(), cancel);
    if cancelled(cancel) {
        return Ok(report("TLA-ts cancelled", Vec::new()));
    }
    let staged = staged.map_err(|error| format!("TLA-ts workspace copy: {error}"))?;
    let package = scratch.path().join(&request.file.root);
    if !package.join(model).is_file() {
        return Err("TLA-ts model is not available in the source copy".into());
    }
    // Keep the installation in place so the tool can load its own assets,
    // but recheck confinement after the potentially lengthy source copy.
    let executable = Target::resolve(request, TOOL)?.executable;
    if executable != target.executable {
        return Err("TLA-ts launcher changed during workspace copy".into());
    }
    // Keep a relative positional model path, without letting a leading dash
    // turn the selected path into a TLC argument.
    let argument = if model.as_os_str().as_encoded_bytes().starts_with(b"-") {
        Path::new(".").join(model)
    } else {
        model.clone()
    };
    let mut command = Command::new(executable);
    command.current_dir(&package).arg(&argument);
    let process = supervisor::run(command, b"", cancel, Duration::from_secs(60))
        .map_err(|error| format!("TLA-ts launch or supervision failed: {error}"))?;
    let mut diagnostics = Vec::new();
    for (name, output) in [("stdout", &process.stdout), ("stderr", &process.stderr)] {
        if !output.bytes.is_empty() {
            diagnostics.push(format!(
                "{name}: {}",
                String::from_utf8_lossy(&output.bytes)
            ));
        }
        if output.truncated {
            diagnostics.push(format!("{name}: output truncated"));
        }
    }
    match process.termination {
        Termination::Cancelled => return Ok(report("TLA-ts cancelled", diagnostics)),
        Termination::TimedOut => return Ok(report("TLA-ts timed out", diagnostics)),
        Termination::Exited => {}
    }
    let code = process.status.and_then(|status| status.code());
    let (summary, rows) = match code {
        Some(75) => ("TLA-ts inconclusive", Vec::new()),
        Some(0 | 12) => {
            let verdict = std::str::from_utf8(&process.stdout.bytes)
                .ok()
                .filter(|_| !process.stdout.truncated && !process.stderr.truncated)
                // TLC evidence is on stdout; independent stderr diagnostics
                // cannot silently be reconciled with a success or violation.
                .filter(|_| process.stderr.bytes.iter().all(u8::is_ascii_whitespace))
                .and_then(|stdout| interpret(stdout, &package, &argument, code == Some(0)));
            match verdict {
                Some(None) => (COMPLETE, Vec::new()),
                Some(Some((name, outcome))) => {
                    let rows = attribute_rows(request, vec![(name, outcome)]);
                    if rows.is_empty() {
                        diagnostics.push("TLA-ts invariant left unassigned".into());
                    }
                    (VIOLATED, rows)
                }
                None => {
                    diagnostics.push(format!(
                        "TLA-ts output is incomplete or inconsistent (exit code {code:?})"
                    ));
                    return Ok(report(UNAVAILABLE, diagnostics));
                }
            }
        }
        _ => {
            diagnostics.push(format!("TLA-ts exited with code {code:?}"));
            ("TLA-ts tool error", Vec::new())
        }
    };
    let freshness = before.and_then(|before| {
        let current = fingerprint(request)?;
        let sources = fingerprint::source_snapshot(ID, &target)?;
        Ok((before == current && sources == staged).then_some(current))
    });
    let fingerprint = match freshness {
        Ok(Some(current)) => Some(current),
        Ok(None) => {
            diagnostics.push("TLA-ts inputs changed during execution".into());
            None
        }
        Err(error) => {
            diagnostics.push(format!("TLA-ts inputs not established: {error}"));
            None
        }
    };
    Ok(RunReport {
        summary: summary.into(),
        diagnostics,
        rows,
        fingerprint,
    })
}

// Recognize the captured TLC protocol conservatively. In particular, neither
// the exit status nor an isolated success/violation line is sufficient.
fn interpret(
    output: &str,
    package: &Path,
    argument: &Path,
    success: bool,
) -> Option<Option<(String, Outcome)>> {
    if !output.ends_with('\n') {
        return None;
    }
    let mut lines = output.lines().peekable();
    exact(lines.next()?, "TLC2 Version 0.0.24 (rev: tla-ts)")?;
    nonempty_suffix(
        lines.next()?,
        "Running breadth-first search Model-Checking with ",
    )?;
    let parsed = Path::new(lines.next()?.strip_prefix("Parsing file ")?);
    if parsed != argument && parsed != package.join(argument) {
        return None;
    }
    nonempty_suffix(lines.next()?, "Starting... ")?;
    exact(lines.next()?, "Computing initial states...")?;
    let initial_states = if success
        || lines
            .peek()?
            .starts_with("Finished computing initial states: ")
    {
        let initial = lines
            .next()?
            .strip_prefix("Finished computing initial states: ")?;
        let (count, rest) = initial.split_once(" distinct state")?;
        let generated_at = rest.strip_prefix('s').unwrap_or(rest);
        nonempty_suffix(generated_at, " generated at ")?;
        Some(number(count)?)
    } else {
        // A violation can occur before TLC finishes computing initial states.
        None
    };
    let outcome = if success {
        exact(
            lines.next()?,
            "Model checking completed. No error has been found.",
        )?;
        if lines.peek()?.starts_with("  Estimates of the probability ") {
            exact(
                lines.next()?,
                "  Estimates of the probability that TLC did not check all reachable states",
            )?;
            exact(
                lines.next()?,
                "  because two distinct states had the same fingerprint:",
            )?;
            let probability = nonempty_suffix(lines.next()?, "  calculated (optimistic):  val = ")?
                .parse::<f64>()
                .ok()?;
            if !(0.0..=1.0).contains(&probability) {
                return None;
            }
            // Larger state spaces also report the observed collision estimate.
            if lines.peek()?.starts_with("  based on the actual ") {
                let actual =
                    nonempty_suffix(lines.next()?, "  based on the actual fingerprints:  val = ")?
                        .parse::<f64>()
                        .ok()?;
                if !(0.0..=1.0).contains(&actual) {
                    return None;
                }
            }
        }
        None
    } else {
        let detail = lines.next()?;
        let violated = detail.strip_prefix("Error: Invariant ")?;
        // TLC stops without statistics when the initial state already fails.
        if let Some(name) = violated.strip_suffix(" is violated by the initial state:") {
            return initial_violation(name, detail, lines).map(Some);
        }
        let name = invariant_name(violated.strip_suffix(" is violated.")?)?;
        exact(lines.next()?, "Error: The behavior up to this point is:")?;
        let mut trace = Vec::new();
        while lines.peek()?.starts_with("State ") {
            let header = lines.next()?;
            let (index, action) = header.strip_prefix("State ")?.split_once(": <")?;
            if index != (trace.len() + 1).to_string() || action.strip_suffix('>')?.is_empty() {
                return None;
            }
            let mut state = header.to_owned();
            let first = lines.peek()?.trim();
            if !first
                .split_once(" = ")
                .is_some_and(|(name, value)| !name.is_empty() && !value.is_empty())
            {
                return None;
            }
            while !lines.peek()?.is_empty() {
                let line = lines.next()?;
                if line.starts_with("State ") || line.starts_with("Error: ") {
                    return None;
                }
                state.push('\n');
                state.push_str(line);
            }
            lines.next()?;
            trace.push(state);
        }
        if trace.is_empty() {
            return None;
        }
        Some((
            name.to_owned(),
            Outcome {
                status: Status::Counterexample,
                detail: detail.into(),
                trace,
            },
        ))
    };
    let (generated, rest) = lines.next()?.split_once(" states generated, ")?;
    let (distinct, queued) = rest.split_once(" distinct states found, ")?;
    let (generated, distinct, queued) = (
        number(generated)?,
        number(distinct)?,
        number(queued.strip_suffix(" states left on queue.")?)?,
    );
    if initial_states.is_some_and(|count| count == 0 || count > distinct)
        || distinct > generated
        || queued > distinct
        || (success && queued != 0)
    {
        return None;
    }
    let depth = number(
        lines
            .next()?
            .strip_prefix("The depth of the complete state graph search is ")?
            .strip_suffix('.')?,
    )?;
    if let Some((_, outcome)) = &outcome {
        let steps = outcome.trace.len() as u64;
        if steps > generated || steps - 1 > depth {
            return None;
        }
    }
    if success {
        if depth == 0 {
            return None;
        }
        nonempty_suffix(
            lines.next()?,
            "The average outdegree of the complete state graph is ",
        )?;
    }
    finished(lines.next()?)?;
    if !success
        && lines
            .peek()
            .is_some_and(|line| line.starts_with("Trace exploration spec path: "))
    {
        nonempty_suffix(lines.next()?, "Trace exploration spec path: ")?;
    }
    lines.next().is_none().then_some(outcome)
}

fn initial_violation<'a>(
    name: &str,
    detail: &str,
    mut lines: impl Iterator<Item = &'a str>,
) -> Option<(String, Outcome)> {
    let name = invariant_name(name)?;
    let mut state = Vec::new();
    loop {
        let line = lines.next()?;
        if line.is_empty() {
            break;
        }
        if line.starts_with("Error: ") || !line.contains(" = ") && !line.starts_with(' ') {
            return None;
        }
        state.push(line);
    }
    if state.is_empty() {
        return None;
    }
    finished(lines.next()?)?;
    lines.next().is_none().then(|| {
        (
            name.into(),
            Outcome {
                status: Status::Counterexample,
                detail: detail.into(),
                trace: vec![state.join("\n")],
            },
        )
    })
}

fn invariant_name(name: &str) -> Option<&str> {
    let mut chars = name.chars();
    let first = chars.next()?;
    let valid = (first.is_alphabetic() || matches!(first, '_' | '$'))
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'));
    valid.then_some(name)
}

fn finished(line: &str) -> Option<()> {
    let (duration, time) = line.strip_prefix("Finished in ")?.split_once(" at (")?;
    (!duration.is_empty() && !time.strip_suffix(')')?.is_empty()).then_some(())
}

fn number(text: &str) -> Option<u64> {
    if text.bytes().all(|byte| byte.is_ascii_digit()) {
        text.parse().ok()
    } else {
        None
    }
}

fn exact(line: &str, expected: &str) -> Option<()> {
    (line == expected).then_some(())
}

fn nonempty_suffix<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    let suffix = line.strip_prefix(prefix)?;
    (!suffix.is_empty()).then_some(suffix)
}
