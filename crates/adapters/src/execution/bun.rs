//! Runs one test file with `bun test` and reads the JUnit report it writes.
use std::{
    collections::HashMap, env, fs, io::Read, path::PathBuf, process::Command,
    sync::atomic::AtomicBool, time::Duration,
};

use pr00fview_core::domain::execution::{Outcome, RunReport, RunRequest, Status, attribute_rows};

use super::{cancelled, relative, report, resolve};
use crate::{native_lsp, supervisor};

const DEADLINE: Duration = Duration::from_secs(60);
const REPORT_LIMIT: u64 = 4 * 1024 * 1024;
pub(super) const UNPINNED: &str = "Bun runtime and dependencies are not pinned";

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
        return Ok(report("bun test cancelled", Vec::new()));
    }
    let home = env::var_os("HOME").map(|home| PathBuf::from(home).join(".bun/bin"));
    let program = native_lsp::search_path()
        .iter()
        .flat_map(env::split_paths)
        .chain(home)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("bun"))
        .find(|file| file.is_file())
        .ok_or("bun was not found")?;
    let scratch = tempfile::Builder::new()
        .prefix("pr00fview-bun-")
        .tempdir()
        .map_err(|error| format!("Bun report directory: {error}"))?;
    let output = resolve(scratch.path())?.join("result.xml");
    let mut outfile = std::ffi::OsString::from("--reporter-outfile=");
    outfile.push(&output);
    let mut command = Command::new(program);
    command
        .current_dir(&package)
        .arg("test")
        // With `./` it names this file alone rather than filtering by substring.
        .arg(PathBuf::from(".").join(&request.file.path))
        .arg("--reporter=junit")
        .arg(outfile);
    let process = supervisor::run(command, b"", cancel, DEADLINE)
        .map_err(|error| format!("bun launch or supervision failed: {error}"))?;
    let mut diagnostics = vec![UNPINNED.to_owned()];
    for (stream, bytes) in [
        ("stdout", &process.stdout.bytes),
        ("stderr", &process.stderr.bytes),
    ] {
        if !bytes.is_empty() {
            diagnostics.push(format!("{stream}: {}", String::from_utf8_lossy(bytes)));
        }
    }
    match process.termination {
        supervisor::Termination::Cancelled => {
            return Ok(report("bun test cancelled", diagnostics));
        }
        supervisor::Termination::TimedOut => {
            return Ok(report("bun test timed out", diagnostics));
        }
        supervisor::Termination::Exited => {}
    }
    let code = process.status.and_then(|status| status.code());
    let mut xml = String::new();
    let parsed = fs::File::open(&output)
        .and_then(|file| file.take(REPORT_LIMIT).read_to_string(&mut xml))
        .map_err(|error| format!("no report: {error}"))
        .and_then(|_| interpret(&xml, code));
    let (failed, cases) = match parsed {
        Ok(parsed) => parsed,
        Err(error) => {
            diagnostics.push(format!("bun test: {error} (exit code {code:?})"));
            return Ok(report("bun test evidence unavailable", diagnostics));
        }
    };
    let rows = attribute_rows(request, cases);
    let verdict = if failed { "failed" } else { "passed" };
    Ok(RunReport {
        summary: if rows.is_empty() {
            "bun test ran none of the listed tests".into()
        } else {
            format!("bun test {verdict}")
        },
        diagnostics,
        rows,
        fingerprint: None,
    })
}

/// A tag's name, its attributes, and whether it closes or closes itself.
struct Tag<'a> {
    name: &'a str,
    attributes: HashMap<&'a str, String>,
    closing: bool,
    empty: bool,
}

/// The tags of the report. Bun escapes `<` and `>` in text and attributes.
fn tags(xml: &str) -> Result<Vec<Tag<'_>>, String> {
    let mut out = Vec::new();
    for piece in xml.split('<').skip(1) {
        let (body, _) = piece.split_once('>').ok_or("unclosed tag")?;
        if body.starts_with(['?', '!']) {
            continue;
        }
        let closing = body.starts_with('/');
        let empty = body.ends_with('/');
        let body = body.trim_matches('/').trim_end();
        let end = body.find(char::is_whitespace).unwrap_or(body.len());
        let (name, mut rest) = body.split_at(end);
        let mut attributes = HashMap::new();
        while let Some((key, value)) = rest.split_once("=\"") {
            let (value, after) = value.split_once('"').ok_or("unclosed attribute")?;
            attributes.insert(key.trim(), unescape(value));
            rest = after;
        }
        out.push(Tag {
            name,
            attributes,
            closing,
            empty,
        });
    }
    Ok(out)
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find(';') else { break };
        let name = &rest[1..end];
        let number = name.strip_prefix('#').and_then(|n| {
            n.strip_prefix('x')
                .map_or_else(|| n.parse().ok(), |hex| u32::from_str_radix(hex, 16).ok())
        });
        match name {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ => out.extend(number.and_then(char::from_u32)),
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Whether any test failed, and each case under its `describe` names. The counts and the
/// exit status must agree with the cases, or none of it is evidence.
fn interpret(xml: &str, code: Option<i32>) -> Result<(bool, Vec<(String, Outcome)>), String> {
    let mut totals = None;
    // One entry per open suite; the outermost is the file and names no `describe`.
    let mut suites: Vec<String> = Vec::new();
    let mut cases: Vec<(Vec<String>, Status, String)> = Vec::new();
    let mut open = false;
    for tag in tags(xml)? {
        let attribute = |key: &str| tag.attributes.get(key).cloned().unwrap_or_default();
        match (tag.name, tag.closing) {
            ("testsuites", false) => {
                let count = |key: &str| attribute(key).parse::<usize>().ok();
                totals = Some((count("tests"), count("failures"), count("skipped")));
            }
            ("testsuite", false) if !tag.empty => suites.push(attribute("name")),
            ("testsuite", true) => {
                suites.pop();
            }
            ("testcase", false) => {
                let mut names: Vec<String> = suites.iter().skip(1).cloned().collect();
                names.push(attribute("name"));
                cases.push((names, Status::Passed, String::new()));
                open = !tag.empty;
            }
            ("testcase", true) => open = false,
            ("failure" | "error", false) if open => {
                let case = cases.last_mut().ok_or("a failure outside a case")?;
                case.1 = Status::Failed;
                case.2 = attribute("message").trim_end().to_owned();
            }
            ("skipped", false) if open => {
                let case = cases.last_mut().ok_or("a skip outside a case")?;
                case.1 = match attribute("message").as_str() {
                    "TODO" => Status::Pending,
                    _ => Status::Skipped,
                };
            }
            _ => {}
        }
    }
    let count = |wanted: &[Status]| cases.iter().filter(|c| wanted.contains(&c.1)).count();
    let failed = count(&[Status::Failed]);
    let skipped = count(&[Status::Skipped, Status::Pending]);
    if totals != Some((Some(cases.len()), Some(failed), Some(skipped))) {
        return Err("cases contradict the totals".into());
    }
    if code != Some(i32::from(failed > 0)) {
        return Err("exit status contradicts the report".into());
    }
    let cases = cases
        .into_iter()
        .map(|(names, status, detail)| {
            // An embedded separator can collide with a differently nested title.
            let key = if names.iter().any(|n| n.contains(" > ")) {
                String::new()
            } else {
                names.join(" > ")
            };
            let outcome = Outcome {
                status,
                detail,
                trace: Vec::new(),
            };
            (key, outcome)
        })
        .collect();
    Ok((failed > 0, cases))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_consistent_report_is_evidence() {
        let xml = r#"<?xml version="1.0"?>
<testsuites name="bun test" tests="3" failures="1" skipped="1">
  <testsuite name="a.test.ts">
    <testsuite name="in &lt;ner&gt;">
      <testcase name="passes" />
      <testcase name="fails &quot;q&quot;">
        <failure message="Expected: 2&#10;Received: 1&#10;">text</failure>
      </testcase>
    </testsuite>
    <testcase name="later"><skipped message="TODO" /></testcase>
  </testsuite>
</testsuites>"#;
        let (failed, cases) = interpret(xml, Some(1)).unwrap();
        assert!(failed);
        let read: Vec<_> = cases
            .iter()
            .map(|(k, o)| (k.as_str(), o.status, o.detail.as_str()))
            .collect();
        assert_eq!(
            read,
            [
                ("in <ner> > passes", Status::Passed, ""),
                (
                    "in <ner> > fails \"q\"",
                    Status::Failed,
                    "Expected: 2\nReceived: 1"
                ),
                ("later", Status::Pending, ""),
            ]
        );
        assert!(interpret(xml, Some(0)).is_err());
        assert!(
            interpret(
                "<testsuites tests=\"1\" failures=\"0\" skipped=\"0\">",
                Some(0)
            )
            .is_err()
        );
    }
}
