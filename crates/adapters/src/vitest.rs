//! Vitest provider: detection from file names and manifests, and a literal reading of test
//! cases. No process is ever started and no TypeScript is parsed: a small scanner reads
//! `describe`, `it` and `test` calls whose first argument is a plain string.
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use pr00fview_core::{
    domain::panel::{Category, Declaration, Identity, relation},
    ports::{
        extension::{Detection, Discovery, Inventory, Provider, ProviderError},
        files::FileReader,
    },
};

const ID: &str = "vitest";
const CAP: u64 = 1 << 20;
const CONFIG_EXTENSIONS: [&str; 6] = ["ts", "mts", "cts", "js", "mjs", "cjs"];
const TEST_EXTENSIONS: [&str; 6] = ["ts", "tsx", "js", "jsx", "mts", "cts"];
const DEPENDENCY_SECTIONS: [&str; 3] = ["dependencies", "devDependencies", "peerDependencies"];

#[derive(Debug, Default, Clone, Copy)]
pub struct Vitest;

impl Provider for Vitest {
    fn id(&self) -> &str {
        ID
    }

    fn category(&self) -> Category {
        Category::Tests
    }

    /// A package root (a directory with `package.json`, or one holding a Vitest config) applies
    /// when `package.json` lists `vitest` as a dependency, when it has `vitest.config.*` or
    /// `vitest.workspace.*`, or when its `vite.config.*` contains `test:` (a cheap signal: a
    /// `test` block may also be absent or commented out). An unreadable, oversized or invalid
    /// `package.json` gives no dependency signal. Each test file belongs to its nearest root.
    fn detect(&self, inventory: &Inventory) -> Result<Vec<Detection>, ProviderError> {
        let mut roots: Vec<PathBuf> = inventory
            .files
            .iter()
            .filter(|f| matches!(name(f), "package.json") || config_kind(f).is_some())
            .map(|f| f.parent().unwrap_or(Path::new("")).to_path_buf())
            .collect();
        roots.sort();
        roots.dedup();
        let mut found = Vec::new();
        for root in &roots {
            let has = |file: &str| inventory.files.contains(&root.join(file));
            let reason = if has("package.json")
                && let Some(section) = declared_section(&inventory.root.join(root))
            {
                Some(format!("vitest in package.json {section}"))
            } else {
                config_reason(inventory, root)
            };
            let Some(reason) = reason else { continue };
            let mut files: Vec<PathBuf> = inventory
                .files
                .iter()
                .filter(|f| is_test_file(f) && owner(&roots, f) == Some(root))
                .cloned()
                .collect();
            files.sort();
            found.push(Detection {
                root: root.clone(),
                reason,
                files,
            });
        }
        Ok(found)
    }

    /// Cases of the open file if it is a test, of same-named candidates, and of every test file
    /// of the root, in that order. An unreadable open file is an error; another unreadable file
    /// is reported as a warning so the rest still lists.
    fn discover(
        &self,
        detection: &Detection,
        file: &Path,
        reader: &dyn FileReader,
    ) -> Result<Discovery, ProviderError> {
        let root = &detection.root;
        let mut files = Vec::new();
        if is_test_file(file) && file.starts_with(root) {
            files.push(file.to_path_buf());
        }
        let base = base_name(file);
        let mut same: Vec<&PathBuf> = detection
            .files
            .iter()
            .filter(|f| base.is_some() && base_name(f) == base)
            .collect();
        same.sort();
        files.extend(same.into_iter().cloned());
        files.extend(detection.files.iter().cloned());
        let mut seen = HashSet::new();
        files.retain(|f| seen.insert(f.clone()));

        let mut out = Discovery::default();
        for path in files {
            let text = reader
                .read(&path)
                .map_err(|e| e.to_string())
                .and_then(|b| String::from_utf8(b).map_err(|_| "not UTF-8 text".to_string()));
            let text = match text {
                Ok(text) => text,
                Err(message) if path == file => {
                    return Err(ProviderError(format!("{}: {message}", path.display())));
                }
                Err(message) => {
                    out.warnings
                        .push(format!("{}: file not read ({message})", path.display()));
                    continue;
                }
            };
            let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            let (cases, dynamic) = read_cases(&text);
            for line in dynamic {
                out.warnings.push(format!(
                    "{}:{line} dynamic case name not read",
                    path.display()
                ));
            }
            for (key, title, line) in cases {
                out.declarations.push(Declaration {
                    identity: Identity {
                        provider: ID.into(),
                        root: root.clone(),
                        path: relative.clone(),
                        key,
                    },
                    label: title,
                    line,
                    relation: relation(&path, &[], file),
                    links: Vec::new(),
                });
            }
        }
        Ok(out)
    }
}

fn name(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("")
}

/// `Some(true)` for `vitest.config|workspace.*`, `Some(false)` for `vite.config.*`.
fn config_kind(path: &Path) -> Option<bool> {
    let name = name(path);
    let (stem, ext) = name.rsplit_once('.')?;
    if !CONFIG_EXTENSIONS.contains(&ext) {
        return None;
    }
    match stem {
        "vitest.config" | "vitest.workspace" => Some(true),
        "vite.config" => Some(false),
        _ => None,
    }
}

fn config_reason(inventory: &Inventory, root: &Path) -> Option<String> {
    let mut vite = None;
    let mut candidates: Vec<&PathBuf> = inventory
        .files
        .iter()
        .filter(|f| f.parent().unwrap_or(Path::new("")) == root)
        .collect();
    candidates.sort();
    for file in candidates {
        match config_kind(file) {
            Some(true) => return Some(name(file).to_string()),
            Some(false) if vite.is_none() => {
                let text = read_capped(&inventory.root.join(file))?;
                if text.contains("test:") {
                    vite = Some(format!("{} has a test block", name(file)));
                }
            }
            _ => {}
        }
    }
    vite
}

/// Nearest package root above a file.
fn owner<'a>(roots: &'a [PathBuf], file: &Path) -> Option<&'a PathBuf> {
    roots
        .iter()
        .filter(|r| file.starts_with(r))
        .max_by_key(|r| r.components().count())
}

pub(crate) fn read_capped(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(CAP + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > CAP {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn declared_section(dir: &Path) -> Option<&'static str> {
    let text = read_capped(&dir.join("package.json"))?;
    let sections = dependency_keys(&text)?;
    DEPENDENCY_SECTIONS.into_iter().find(|s| {
        sections
            .iter()
            .any(|(n, keys)| n == s && keys.iter().any(|k| k == "vitest"))
    })
}

fn is_test_file(path: &Path) -> bool {
    let name = name(path);
    if path.components().any(|c| c.as_os_str() == "node_modules") {
        return false;
    }
    let mut parts = name.rsplit('.');
    let (Some(ext), Some(marker), Some(stem)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !stem.is_empty() && matches!(marker, "test" | "spec") && TEST_EXTENSIONS.contains(&ext)
}

/// File name without extension and without a trailing `.test` or `.spec`.
fn base_name(path: &Path) -> Option<&str> {
    let stem = path.file_stem()?.to_str()?;
    Some(
        stem.strip_suffix(".test")
            .or_else(|| stem.strip_suffix(".spec"))
            .unwrap_or(stem),
    )
}

// ---- package.json: a tiny validating scanner, keys of the dependency objects only ----

type Sections = Vec<(String, Vec<String>)>;

/// Keys of the top-level `dependencies`, `devDependencies` and `peerDependencies` objects.
/// `None` when the text is not valid JSON or not an object.
fn dependency_keys(text: &str) -> Option<Sections> {
    let mut json = Json {
        b: text.as_bytes(),
        i: 0,
    };
    json.ws();
    let sections = json.top_object()?;
    json.ws();
    (json.i == json.b.len()).then_some(sections)
}

struct Json<'a> {
    b: &'a [u8],
    i: usize,
}

impl Json<'_> {
    fn ws(&mut self) {
        while self.b.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> Option<()> {
        self.ws();
        (self.b.get(self.i) == Some(&c)).then(|| self.i += 1)
    }

    fn top_object(&mut self) -> Option<Sections> {
        let mut sections = Vec::new();
        self.eat(b'{')?;
        self.ws();
        if self.b.get(self.i) == Some(&b'}') {
            self.i += 1;
            return Some(sections);
        }
        loop {
            self.ws();
            let key = self.string()?;
            self.eat(b':')?;
            self.ws();
            if DEPENDENCY_SECTIONS.contains(&key.as_str()) && self.b.get(self.i) == Some(&b'{') {
                sections.push((key, self.object(0)?));
            } else {
                self.value(0)?;
            }
            self.ws();
            match self.b.get(self.i)? {
                b',' => self.i += 1,
                b'}' => {
                    self.i += 1;
                    return Some(sections);
                }
                _ => return None,
            }
        }
    }

    /// An object; returns its keys and skips the values.
    fn object(&mut self, depth: usize) -> Option<Vec<String>> {
        let mut keys = Vec::new();
        self.eat(b'{')?;
        self.ws();
        if self.b.get(self.i) == Some(&b'}') {
            self.i += 1;
            return Some(keys);
        }
        loop {
            self.ws();
            keys.push(self.string()?);
            self.eat(b':')?;
            self.value(depth + 1)?;
            self.ws();
            match self.b.get(self.i)? {
                b',' => self.i += 1,
                b'}' => {
                    self.i += 1;
                    return Some(keys);
                }
                _ => return None,
            }
        }
    }

    fn value(&mut self, depth: usize) -> Option<()> {
        if depth > 64 {
            return None;
        }
        self.ws();
        match self.b.get(self.i)? {
            b'{' => self.object(depth).map(drop),
            b'[' => {
                self.i += 1;
                self.ws();
                if self.b.get(self.i) == Some(&b']') {
                    self.i += 1;
                    return Some(());
                }
                loop {
                    self.value(depth + 1)?;
                    self.ws();
                    match self.b.get(self.i)? {
                        b',' => self.i += 1,
                        b']' => {
                            self.i += 1;
                            return Some(());
                        }
                        _ => return None,
                    }
                }
            }
            b'"' => self.string().map(drop),
            _ => {
                let start = self.i;
                while self
                    .b
                    .get(self.i)
                    .is_some_and(|c| !b",]} \t\r\n".contains(c))
                {
                    self.i += 1;
                }
                let word = std::str::from_utf8(&self.b[start..self.i]).ok()?;
                let literal = matches!(word, "true" | "false" | "null");
                (literal || word.parse::<f64>().is_ok()).then_some(())
            }
        }
    }

    fn string(&mut self) -> Option<String> {
        if self.b.get(self.i) != Some(&b'"') {
            return None;
        }
        self.i += 1;
        let mut out = Vec::new();
        loop {
            match *self.b.get(self.i)? {
                b'"' => {
                    self.i += 1;
                    return String::from_utf8(out).ok();
                }
                b'\\' => {
                    let escaped = *self.b.get(self.i + 1)?;
                    out.push(escaped);
                    self.i += 2;
                }
                c if c < 0x20 => return None,
                c => {
                    out.push(c);
                    self.i += 1;
                }
            }
        }
    }
}

// ---- test files: literal scanner ----

enum Kind {
    Describe(Option<String>),
    Loop,
}

/// (key, title, line) per readable case, and the lines of calls whose name could not be read.
pub(crate) fn read_cases(text: &str) -> (Vec<(String, String, usize)>, Vec<usize>) {
    let b = text.as_bytes();
    let newlines: Vec<usize> = (0..b.len()).filter(|&i| b[i] == b'\n').collect();
    let line_of = |at: usize| newlines.partition_point(|&p| p < at) + 1;
    let (mut cases, mut dynamic) = (Vec::new(), Vec::new());
    let mut seen: HashMap<String, usize> = HashMap::new();
    let (mut i, mut depth) = (0, 0usize);
    let mut blocks: Vec<(Kind, usize)> = Vec::new();
    let mut pending: Option<(usize, Kind)> = None;
    let (mut for_head, mut for_armed): (Option<usize>, Option<usize>) = (None, None);
    while i < b.len() {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i = text[i + 2..].find("*/").map_or(b.len(), |p| i + 2 + p + 2);
            }
            b'\'' | b'"' => i = skip_string(b, i),
            b'`' => i = skip_template(b, i),
            b'(' | b'[' => {
                depth += 1;
                i += 1;
            }
            b')' | b']' => {
                depth = depth.saturating_sub(1);
                if pending.as_ref().is_some_and(|(d, _)| depth <= *d) {
                    pending = None;
                }
                if b[i] == b')' && for_head == Some(depth) {
                    for_head = None;
                    for_armed = Some(depth);
                }
                i += 1;
            }
            b'{' => {
                if pending.as_ref().is_some_and(|(d, _)| depth == d + 1) {
                    blocks.push((pending.take().unwrap().1, depth + 1));
                } else if for_armed == Some(depth) {
                    for_armed = None;
                    blocks.push((Kind::Loop, depth + 1));
                }
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                while blocks.last().is_some_and(|(_, d)| *d > depth) {
                    blocks.pop();
                }
                i += 1;
            }
            c if is_ident(c) && !c.is_ascii_digit() => {
                let start = i;
                while i < b.len() && is_ident(b[i]) {
                    i += 1;
                }
                let word = &text[start..i];
                let member = start > 0 && b[start - 1] == b'.';
                if member {
                    if matches!(word, "forEach" | "map" | "flatMap" | "filter" | "reduce")
                        && b.get(i) == Some(&b'(')
                    {
                        pending = Some((depth, Kind::Loop));
                    }
                    continue;
                }
                match word {
                    "for" | "while" => {
                        let at = skip_ws(b, i);
                        if b.get(at) == Some(&b'(') {
                            for_head = Some(depth);
                        }
                    }
                    "describe" | "it" | "test" => {
                        let call = read_call(text, i);
                        let Some(call) = call else { continue };
                        let line = line_of(start);
                        let is_describe = word == "describe";
                        i = call.resume;
                        let in_loop = blocks.iter().any(|(k, _)| matches!(k, Kind::Loop));
                        let unknown_suite = blocks
                            .iter()
                            .any(|(k, _)| matches!(k, Kind::Describe(None)));
                        if is_describe {
                            pending = Some((depth, Kind::Describe(call.title)));
                            if call.dynamic {
                                dynamic.push(line);
                            }
                        } else if call.title.is_none() || in_loop || unknown_suite {
                            dynamic.push(line);
                        } else if let Some(title) = call.title {
                            let mut key = blocks
                                .iter()
                                .filter_map(|(k, _)| match k {
                                    Kind::Describe(Some(t)) => Some(t.as_str()),
                                    _ => None,
                                })
                                .chain([title.as_str()])
                                .collect::<Vec<_>>()
                                .join(" > ");
                            let n = seen.entry(key.clone()).or_insert(0);
                            *n += 1;
                            if *n > 1 {
                                key = format!("{key} #{n}");
                            }
                            cases.push((key, title, line));
                        }
                    }
                    _ => {}
                }
            }
            _ => i += 1,
        }
    }
    (cases, dynamic)
}

struct Call {
    title: Option<String>,
    /// The name was an expression, a template with `${}`, or came from `.each`.
    dynamic: bool,
    /// Where scanning continues: at the call's `(`.
    resume: usize,
}

/// Reads modifiers (`.skip`, `.only`, `.todo`...) and the first argument after `describe`,
/// `it` or `test`. `None` when the word is not a call (an import, a variable).
fn read_call(text: &str, mut at: usize) -> Option<Call> {
    let b = text.as_bytes();
    let mut each = false;
    while b.get(at) == Some(&b'.') {
        let start = at + 1;
        at = start;
        while at < b.len() && is_ident(b[at]) {
            at += 1;
        }
        match &text[start..at] {
            "" => return None,
            "each" | "skipIf" | "runIf" => {
                each |= &text[start..at] == "each";
                if b.get(at) != Some(&b'(') {
                    return None;
                }
                at = skip_balanced(b, at)?;
            }
            _ => {}
        }
    }
    let open = skip_ws(b, at);
    if b.get(open) != Some(&b'(') {
        return None;
    }
    let arg = skip_ws(b, open + 1);
    let title = match b.get(arg) {
        Some(b'\'' | b'"') => literal(b, arg),
        Some(b'`') => literal(b, arg).filter(|(s, _)| !has_substitution(b, arg, s)),
        _ => None,
    }
    .filter(|(_, end)| matches!(b.get(skip_ws(b, *end)), Some(b',' | b')')))
    .map(|(s, _)| s);
    Some(Call {
        dynamic: title.is_none() || each,
        title: if each { None } else { title },
        resume: open,
    })
}

/// A template literal body contains `${` unescaped.
fn has_substitution(b: &[u8], start: usize, _title: &str) -> bool {
    let end = skip_template(b, start);
    let mut i = start + 1;
    while i < end {
        match b[i] {
            b'\\' => i += 2,
            b'$' if b.get(i + 1) == Some(&b'{') => return true,
            _ => i += 1,
        }
    }
    false
}

fn literal(b: &[u8], start: usize) -> Option<(String, usize)> {
    let quote = b[start];
    let mut out = Vec::new();
    let mut i = start + 1;
    loop {
        match *b.get(i)? {
            c if c == quote => return Some((String::from_utf8(out).ok()?, i + 1)),
            b'\\' => {
                out.push(*b.get(i + 1)?);
                i += 2;
            }
            b'\n' if quote != b'`' => return None,
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while b.get(i).is_some_and(|c| c.is_ascii_whitespace()) {
        i += 1;
    }
    i
}

/// Past the closing quote; an unterminated string ends at the line end.
fn skip_string(b: &[u8], start: usize) -> usize {
    let quote = b[start];
    let mut i = start + 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            c if c == quote => return i + 1,
            b'\n' => return i,
            _ => i += 1,
        }
    }
    b.len()
}

/// Past the closing backtick, skipping `${ ... }` substitutions.
fn skip_template(b: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'`' => return i + 1,
            b'$' if b.get(i + 1) == Some(&b'{') => {
                i = skip_balanced_braces(b, i + 1);
            }
            _ => i += 1,
        }
    }
    b.len()
}

fn skip_balanced_braces(b: &[u8], start: usize) -> usize {
    let mut depth = 0usize;
    let mut i = start;
    while i < b.len() {
        match b[i] {
            b'\'' | b'"' => i = skip_string(b, i),
            b'`' => i = skip_template(b, i),
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth -= 1;
                i += 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => i += 1,
        }
    }
    b.len()
}

/// Past the `)` matching the `(` at `start`.
fn skip_balanced(b: &[u8], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = start;
    while i < b.len() {
        match b[i] {
            b'\'' | b'"' => i = skip_string(b, i),
            b'`' => i = skip_template(b, i),
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth -= 1;
                i += 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => i += 1,
        }
    }
    None
}
