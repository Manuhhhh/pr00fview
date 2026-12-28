//! In-memory fakes for the core ports. Each test file uses a subset.
#![allow(dead_code)]

use std::{
    cell::RefCell,
    collections::HashMap,
    io,
    path::{Path, PathBuf},
};

use pr00fview_core::{
    domain::{
        freshness::Snapshot,
        highlight::{LineSpans, Span},
        symbols::{LeanScan, RustFn, Theorem, Unsupported},
        verdict::Diagnostics,
    },
    ports::{
        analysis::{FunctionScanner, TheoremScanner},
        check::{CheckBackend, EvidenceReader},
        files::{FileLister, FileReader},
        highlight::Highlighter,
    },
};

#[derive(Default)]
pub struct MemFiles {
    pub files: HashMap<PathBuf, Vec<u8>>,
}

impl MemFiles {
    pub fn with(mut self, path: &str, bytes: impl Into<Vec<u8>>) -> Self {
        self.files.insert(PathBuf::from(path), bytes.into());
        self
    }
}

impl FileReader for MemFiles {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.files.get(path).cloned().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("no such file: {}", path.display()),
            )
        })
    }
}

/// Functions are lines starting with `fn `; the name ends at `(`.
pub struct LineFns;

impl FunctionScanner for LineFns {
    fn functions(&self, rust_source: &str) -> Vec<RustFn> {
        rust_source
            .lines()
            .enumerate()
            .filter_map(|(i, line)| {
                let rest = line.strip_prefix("fn ")?;
                let name = rest.split('(').next()?.trim().to_string();
                Some(RustFn { name, line: i + 1 })
            })
            .collect()
    }
}

/// Theorems are lines starting with `theorem `. The statement runs to `:=`. The proof is
/// the rest of that line plus the indented lines below it; `sorry` in it marks the proof.
pub struct LineThms;

impl TheoremScanner for LineThms {
    /// A `SKIP` line is one declaration it cannot list; at a `STOP` line it stops reading.
    fn scan(&self, lean_source: &str) -> LeanScan {
        let mut unsupported = Vec::new();
        let mut end = lean_source.len();
        let mut at = 0;
        for (i, line) in lean_source.split_inclusive('\n').enumerate() {
            let gap = |reason, stops| Unsupported {
                line: i + 1,
                reason,
                stops,
            };
            match line.trim_end() {
                "SKIP" => unsupported.push(gap("skipped here", false)),
                "STOP" => {
                    unsupported.push(gap("stopped here", true));
                    end = at;
                    break;
                }
                _ => {}
            }
            at += line.len();
        }
        LeanScan {
            theorems: line_theorems(&lean_source[..end]),
            unsupported,
        }
    }
}

fn line_theorems(lean_source: &str) -> Vec<Theorem> {
    let lines: Vec<&str> = lean_source.lines().collect();
    lines
        .iter()
        .enumerate()
        .filter_map(|(i, line)| {
            let rest = line.strip_prefix("theorem ")?;
            let name = rest.split_whitespace().next()?.to_string();
            let (statement, head_proof) = rest.split_once(":=").unwrap_or((rest, ""));
            let block: Vec<&str> = lines[i + 1..]
                .iter()
                .copied()
                .take_while(|l| l.starts_with(' '))
                .collect();
            let proof = format!("{head_proof}\n{}", block.join("\n"));
            Some(Theorem {
                statement: statement.replacen(name.as_str(), "", 1).trim().to_string(),
                name,
                line: i + 1,
                has_sorry: proof.contains("sorry"),
            })
        })
        .collect()
}

/// Output lines look like `<theorem> axioms: a, b`; `none` lists no axioms.
/// Two lines for one theorem are ambiguous.
pub struct LineEvidence;

impl EvidenceReader for LineEvidence {
    fn evidence(&self, output: &str, theorem: &str) -> Result<Option<Vec<String>>, String> {
        let prefix = format!("{theorem} axioms: ");
        let found: Vec<&str> = output
            .lines()
            .filter_map(|line| line.strip_prefix(prefix.as_str()))
            .collect();
        match found.as_slice() {
            [] => Ok(None),
            [list] if *list == "none" => Ok(Some(Vec::new())),
            [list] => Ok(Some(list.split(", ").map(String::from).collect())),
            _ => Err("conflicting #print axioms evidence".to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub snapshot_paths: Vec<String>,
    pub names: Vec<String>,
}

/// Replies with a fixed result and records each call.
pub struct FakeBackend {
    pub reply: Result<Diagnostics, String>,
    pub calls: RefCell<Vec<Call>>,
}

impl FakeBackend {
    pub fn replying(reply: Result<Diagnostics, String>) -> Self {
        Self {
            reply,
            calls: RefCell::new(Vec::new()),
        }
    }

    pub fn call_count(&self) -> usize {
        self.calls.borrow().len()
    }
}

impl CheckBackend for FakeBackend {
    fn check(&self, snapshot: &Snapshot, names: &[String]) -> Result<Diagnostics, String> {
        self.calls.borrow_mut().push(Call {
            snapshot_paths: snapshot.iter().map(|(p, _)| p.clone()).collect(),
            names: names.to_vec(),
        });
        self.reply.clone()
    }
}

/// A check that exited with `exit` and printed `stdout`.
pub fn exited(exit: i32, stdout: &str) -> Result<Diagnostics, String> {
    Ok(Diagnostics {
        exit_code: Some(exit),
        stdout: stdout.to_string(),
        stderr: String::new(),
        error: None,
    })
}

/// Lists the in-memory files below a directory, as the real adapter lists a directory tree.
impl FileLister for MemFiles {
    fn list(&self, dir: &Path, extension: &str, recursive: bool) -> io::Result<Vec<PathBuf>> {
        let mut found: Vec<PathBuf> = self
            .files
            .keys()
            .filter(|p| p.extension().is_some_and(|e| e == extension))
            .filter(|p| match p.strip_prefix(dir) {
                Ok(rest) => recursive || rest.components().count() == 1,
                Err(_) => false,
            })
            .cloned()
            .collect();
        found.sort();
        if found.is_empty() && !self.files.keys().any(|p| p.starts_with(dir)) {
            return Err(io::Error::new(io::ErrorKind::NotFound, "no such directory"));
        }
        Ok(found)
    }
}

/// Colors every non-empty line as one span whose color tells what was asked
/// (a `.rs` file = 1, anything else = 2) and records each request.
#[derive(Default)]
pub struct FakeHighlighter {
    pub calls: RefCell<Vec<(String, String)>>,
}

impl Highlighter for FakeHighlighter {
    fn highlight(&self, extension: &str, text: &str) -> Vec<LineSpans> {
        self.calls
            .borrow_mut()
            .push((extension.to_string(), text.to_string()));
        let color = if extension.ends_with(".rs") { 1 } else { 2 };
        text.lines()
            .map(|line| {
                if line.is_empty() {
                    Vec::new()
                } else {
                    vec![Span {
                        start: 0,
                        end: line.len(),
                        color: Some(color),
                        bold: false,
                        italic: false,
                    }]
                }
            })
            .collect()
    }
}

/// Highlights nothing: one empty span list per line.
pub struct NoColor;

impl Highlighter for NoColor {
    fn highlight(&self, _: &str, text: &str) -> Vec<LineSpans> {
        text.lines().map(|_| Vec::new()).collect()
    }
}
