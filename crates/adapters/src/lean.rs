//! Minimal Lean theorem scanner, and the reader for `#print axioms` output.
use pr00fview_core::{
    domain::symbols::contains_word,
    ports::{analysis::TheoremScanner, check::EvidenceReader},
};

pub use pr00fview_core::domain::symbols::Theorem;

/// Lean analysis for the theorem-scanner port.
#[derive(Debug, Clone, Copy, Default)]
pub struct LeanScanner;

impl TheoremScanner for LeanScanner {
    fn theorems(&self, lean_source: &str) -> Vec<Theorem> {
        parse_theorems(lean_source)
    }
}

/// Reads Lean's `#print axioms` lines for the evidence port.
#[derive(Debug, Clone, Copy, Default)]
pub struct LeanEvidence;

impl EvidenceReader for LeanEvidence {
    fn evidence(&self, output: &str, theorem: &str) -> Result<Option<Vec<String>>, String> {
        evidence_of(output, theorem).map_err(String::from)
    }
}

pub fn parse_theorems(src: &str) -> Vec<Theorem> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let head = lines[i]
            .strip_prefix("theorem ")
            .or_else(|| lines[i].strip_prefix("lemma "));
        let Some(head) = head else {
            i += 1;
            continue;
        };
        // The block runs until the next unindented, non-empty line.
        let mut j = i + 1;
        while j < lines.len() && (lines[j].is_empty() || lines[j].starts_with(char::is_whitespace))
        {
            j += 1;
        }
        let mut block = head.to_string();
        for l in &lines[i + 1..j] {
            block.push('\n');
            block.push_str(l);
        }
        let head = head.trim_start();
        let name_end = head.find(char::is_whitespace).unwrap_or(head.len());
        let name = head[..name_end].to_string();
        let name_off = block.len() - block.trim_start().len() + name_end;
        let after_name = &block[name_off.min(block.len())..];
        let (statement, proof) = match after_name.find(":=") {
            Some(p) => (&after_name[..p], &after_name[p + 2..]),
            None => (after_name, ""),
        };
        out.push(Theorem {
            name,
            line: i + 1,
            statement: statement.trim().to_string(),
            has_sorry: contains_word(proof, "sorry"),
        });
        i = j;
    }
    out
}

/// Evidence for `name`: `Ok(None)` when no line mentions it, `Err` when the
/// evidence is ambiguous (several mentions) or not Lean's exact line format.
fn evidence_of(output: &str, name: &str) -> Result<Option<Vec<String>>, &'static str> {
    let marker = format!("'{name}' ");
    let mut mentions = output.lines().filter(|line| line.contains(&marker));
    let Some(line) = mentions.next() else {
        return Ok(None);
    };
    if mentions.next().is_some() {
        return Err("conflicting #print axioms evidence");
    }
    exact_evidence(line.trim_end(), name)
        .map(Some)
        .ok_or("malformed #print axioms evidence")
}

/// Parses a whole line that is exactly one of Lean's two `#print axioms` forms.
fn exact_evidence(line: &str, name: &str) -> Option<Vec<String>> {
    let rest = line.strip_prefix(&format!("'{name}' "))?;
    if rest == "does not depend on any axioms" {
        return Some(Vec::new());
    }
    let list = rest
        .strip_prefix("depends on axioms: [")?
        .strip_suffix(']')?;
    let axioms: Vec<String> = list.split(", ").map(String::from).collect();
    axioms.iter().all(|a| is_axiom_name(a)).then_some(axioms)
}

pub(crate) fn is_axiom_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '\''))
}
