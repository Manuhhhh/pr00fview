//! Syntax highlighting with `syntect` (Oniguruma regex backend) and installable extensions.
//!
//! An extension is a folder directly below the extensions directory. Its top level holds
//! `*.sublime-syntax` grammars and optional `*.tmTheme` themes. Anything broken is reported
//! once and skipped; highlighting then degrades to uncolored text and never fails a review.
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    env,
    ffi::OsStr,
    fs,
    io::{self, Cursor},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};

use pr00fview_core::{
    domain::{
        dotenv::is_dotenv,
        files::{DOCKERFILE, is_dockerfile},
        highlight::{LineSpans, Span},
    },
    ports::highlight::Highlighter,
};
use syntect::{
    easy::HighlightLines,
    highlighting::{
        Color, FontStyle, HighlightIterator, HighlightState, Highlighter as Styler, StyleModifier,
        Theme, ThemeItem, ThemeSet,
    },
    parsing::{ParseState, SyntaxDefinition, SyntaxReference, SyntaxSet, SyntaxSetBuilder},
    util::LinesWithEndings,
};

use crate::rust_names::RustNames;

/// Largest extension file that is read or installed.
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const SYNTAX: &str = "sublime-syntax";
const THEME: &str = "tmTheme";
const DEFAULT_THEME: &str = "base16-eighties.dark";

/// Where extensions are installed: `$PR00FVIEW_EXTENSIONS`, else
/// `$XDG_CONFIG_HOME/pr00fview/extensions`, else `~/.config/pr00fview/extensions`
/// (`%APPDATA%\pr00fview\extensions` on Windows).
/// Empty variables count as unset.
pub fn extensions_dir() -> Option<PathBuf> {
    let var = |name| {
        env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let config = var("XDG_CONFIG_HOME");
    #[cfg(windows)]
    let config = config
        .filter(|path| path.is_absolute())
        .or_else(|| var("APPDATA"));
    extensions_dir_from(var("PR00FVIEW_EXTENSIONS"), config, var("HOME"))
}

pub fn extensions_dir_from(
    explicit: Option<PathBuf>,
    xdg_config: Option<PathBuf>,
    home: Option<PathBuf>,
) -> Option<PathBuf> {
    explicit.or_else(|| {
        let config = xdg_config.or_else(|| home.map(|h| h.join(".config")))?;
        Some(config.join("pr00fview").join("extensions"))
    })
}

/// Highlights with the built-in syntaxes plus the installed extensions. The grammars and
/// the theme are loaded on first use, once, so starting the app stays fast.
pub struct SyntectHighlighter {
    dir: Option<PathBuf>,
    /// The folders of `dir` that are left out.
    off: BTreeSet<String>,
    state: Arc<OnceLock<State>>,
    memo: Mutex<Memo>,
    /// Starts on the first long text. It owns the `Session`s, which cannot leave a thread.
    worker: Mutex<Option<mpsc::Sender<Job>>>,
    /// Lines run through the grammar so far; lets tests and benchmarks see the work saved.
    parsed: Arc<AtomicUsize>,
}

/// A long text to color on the worker thread, answered through `reply`.
struct Job {
    name: String,
    text: String,
    reply: mpsc::Sender<Option<Vec<LineSpans>>>,
}

/// A text colored line by line, with the grammar state at the start of every line (and at the
/// end). Its grammar state holds raw pointers of the regex engine, so a session never leaves
/// the worker thread that made it. A later, edited version of the text restarts from the first changed line and stops as
/// soon as the state matches the old one again, reusing everything after it.
struct Session {
    lines: Vec<String>,
    spans: Vec<LineSpans>,
    /// `lines.len() + 1` entries.
    starts: Vec<(ParseState, HighlightState)>,
}

/// Shorter texts are colored whole: remembering their state would save nothing.
const SESSION_MIN_LINES: usize = 32;

/// Most recent results, so going back to a file that did not change costs no coloring.
/// Keyed by the exact file name and text: an edited file is a different key, never stale.
#[derive(Default)]
struct Memo {
    order: VecDeque<(String, String)>,
    spans: HashMap<(String, String), Vec<LineSpans>>,
}

/// Memoized results kept; the oldest goes first.
const MEMO_ENTRIES: usize = 64;
/// Texts larger than this are colored every time instead of being kept.
const MEMO_MAX_BYTES: usize = 1024 * 1024;

struct State {
    syntaxes: SyntaxSet,
    theme: Theme,
    problems: Vec<String>,
}

impl SyntectHighlighter {
    pub fn new(extensions: Option<PathBuf>) -> Self {
        Self::without(extensions, BTreeSet::new())
    }

    /// [`Self::new`], leaving out the extensions whose folder is in `off`.
    pub fn without(extensions: Option<PathBuf>, off: BTreeSet<String>) -> Self {
        Self {
            dir: extensions,
            off,
            state: Arc::new(OnceLock::new()),
            memo: Mutex::default(),
            worker: Mutex::default(),
            parsed: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Lines the grammar has parsed since the start. Repeated or edited texts add few.
    pub fn parsed_lines(&self) -> usize {
        self.parsed.load(Ordering::Relaxed)
    }

    /// Results currently remembered; never more than the fixed limit.
    pub fn memoized(&self) -> usize {
        self.memo
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .spans
            .len()
    }

    /// What was wrong with the installed extensions. Forces the load.
    pub fn problems(&self) -> &[String] {
        &self.state().problems
    }

    fn state(&self) -> &State {
        self.state.get_or_init(|| {
            let state = State::load(self.dir.as_deref(), &self.off);
            for problem in &state.problems {
                eprintln!("pr00fview: extension ignored: {problem}");
            }
            state
        })
    }
}

impl Highlighter for SyntectHighlighter {
    fn highlight(&self, name: &str, text: &str) -> Vec<LineSpans> {
        let key = (name.to_owned(), text.to_owned());
        let lock = || self.memo.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(hit) = lock().spans.get(&key) {
            return hit.clone();
        }
        let spans = self.color(name, text);
        if text.len() <= MEMO_MAX_BYTES {
            let mut memo = lock();
            if memo.spans.insert(key.clone(), spans.clone()).is_none() {
                memo.order.push_back(key);
                while memo.order.len() > MEMO_ENTRIES {
                    if let Some(old) = memo.order.pop_front() {
                        memo.spans.remove(&old);
                    }
                }
            }
        }
        spans
    }
}

impl SyntectHighlighter {
    fn color(&self, name: &str, text: &str) -> Vec<LineSpans> {
        let none = || text.lines().map(|_| Vec::new()).collect::<Vec<_>>();
        let state = self.state();
        let Some(syntax) = syntax_for(&state.syntaxes, name, text) else {
            return none();
        };
        let lines: Vec<&str> = LinesWithEndings::from(text).collect();
        if lines.len() >= SESSION_MIN_LINES
            && let Some(spans) = self.color_on_worker(name, text)
        {
            return spans;
        }
        // A grammar from an extension may misbehave; coloring is never worth a failed review.
        catch_unwind(AssertUnwindSafe(|| {
            advance(&self.parsed, syntax, state, None, &lines)
        }))
        .ok()
        .flatten()
        .map_or_else(none, |session| session.spans)
    }

    /// Colors a long text on the worker thread, which remembers the previous text of the same
    /// language. `None` if the worker is gone or failed; the caller then colors it whole.
    fn color_on_worker(&self, name: &str, text: &str) -> Option<Vec<LineSpans>> {
        let (reply, answer) = mpsc::channel();
        let job = Job {
            name: name.to_owned(),
            text: text.to_owned(),
            reply,
        };
        let sender = {
            let mut worker = self.worker.lock().unwrap_or_else(PoisonError::into_inner);
            if worker.is_none() {
                let (tx, rx) = mpsc::channel();
                let (state, parsed) = (self.state.clone(), self.parsed.clone());
                thread::Builder::new()
                    .name("pr00fview-highlight".into())
                    .spawn(move || run_worker(&rx, &state, &parsed))
                    .ok()?;
                *worker = Some(tx);
            }
            worker.clone()?
        };
        sender.send(job).ok()?;
        answer.recv().ok()?
    }
}

/// The grammar claiming the whole name (`Makefile`, or a bare `lean`), else its suffix.
/// `.env.local` and the like are `env` files, and `Dockerfile.dev` a `Dockerfile`.
/// A script none of them knows says in its first line (`#!/bin/sh`) what runs it.
fn syntax_for<'a>(syntaxes: &'a SyntaxSet, name: &str, text: &str) -> Option<&'a SyntaxReference> {
    let named = syntaxes.find_syntax_by_extension(name).or_else(|| {
        if is_dotenv(Path::new(name)) {
            return syntaxes.find_syntax_by_extension("env");
        }
        if is_dockerfile(Path::new(name)) {
            return syntaxes.find_syntax_by_extension(DOCKERFILE);
        }
        let (_, suffix) = name.rsplit_once('.')?;
        syntaxes.find_syntax_by_extension(suffix)
    });
    named.or_else(|| {
        let first = text.lines().next().filter(|line| line.starts_with("#!"))?;
        syntaxes.find_syntax_by_first_line(first)
    })
}

/// Colors the jobs one at a time, keeping the last text of each language as a `Session`.
fn run_worker(jobs: &mpsc::Receiver<Job>, state: &OnceLock<State>, parsed: &AtomicUsize) {
    // Keyed by the grammar itself: two grammars may share a display name.
    let mut sessions: HashMap<*const SyntaxReference, Session> = HashMap::new();
    for job in jobs {
        let answer = (|| {
            let state = state.get()?;
            let syntax = syntax_for(&state.syntaxes, &job.name, &job.text)?;
            let lines: Vec<&str> = LinesWithEndings::from(&job.text).collect();
            let previous = sessions.remove(&std::ptr::from_ref(syntax));
            let session = catch_unwind(AssertUnwindSafe(|| {
                advance(parsed, syntax, state, previous, &lines)
            }))
            .ok()
            .flatten()?;
            let spans = session.spans.clone();
            sessions.insert(std::ptr::from_ref(syntax), session);
            Some(spans)
        })();
        let _ = job.reply.send(answer);
    }
}

/// Colors `lines`, starting from the first line that differs from `previous` and stopping
/// where the grammar state agrees with it again. `None` if the grammar fails.
fn advance(
    parsed: &AtomicUsize,
    syntax: &SyntaxReference,
    state: &State,
    previous: Option<Session>,
    lines: &[&str],
) -> Option<Session> {
    let new_len = lines.len();
    let (prefix, suffix) = previous.as_ref().map_or((0, 0), |old| {
        let prefix = old
            .lines
            .iter()
            .zip(lines)
            .take_while(|(a, b)| a.as_str() == **b)
            .count();
        let room = old.lines.len().min(new_len) - prefix;
        let suffix = old
            .lines
            .iter()
            .rev()
            .zip(lines.iter().rev())
            .take(room)
            .take_while(|(a, b)| a.as_str() == **b)
            .count();
        (prefix, suffix)
    });
    let mut spans: Vec<LineSpans> = Vec::with_capacity(new_len);
    let mut starts = Vec::with_capacity(new_len + 1);
    let mut running = match &previous {
        Some(old) => {
            spans.extend(old.spans[..prefix].iter().cloned());
            starts.extend(old.starts[..prefix].iter().cloned());
            old.starts[prefix].clone()
        }
        None => {
            let (highlight, parse) = HighlightLines::new(syntax, &state.theme).state();
            (parse, highlight)
        }
    };
    let styler = Styler::new(&state.theme);
    let names = RustNames::for_syntax(syntax);
    for (i, line) in lines.iter().enumerate().skip(prefix) {
        if let Some(old) = &previous
            && i + suffix >= new_len
        {
            let at = i + old.lines.len() - new_len;
            if old.starts[at] == running {
                spans.extend(old.spans[at..].iter().cloned());
                starts.extend(old.starts[at..].iter().cloned());
                break;
            }
        }
        starts.push(running.clone());
        let (mut parse, mut highlight) = running;
        let mut ops = parse.parse_line(line, &state.syntaxes).ok()?;
        if let Some(names) = &names {
            ops = names.mark(line, ops, highlight.path.clone())?;
        }
        let styled: Vec<_> = HighlightIterator::new(&mut highlight, &ops, line, &styler).collect();
        spans.push(spans_of(line, &styled));
        parsed.fetch_add(1, Ordering::Relaxed);
        running = (parse, highlight);
    }
    if starts.len() == new_len {
        starts.push(running);
    }
    Some(Session {
        lines: lines.iter().map(|l| (*l).to_owned()).collect(),
        spans,
        starts,
    })
}

/// Spans of one line, without its terminator, with equal neighbors merged.
fn spans_of(line: &str, styled: &[(syntect::highlighting::Style, &str)]) -> LineSpans {
    let visible = line.trim_end_matches(['\n', '\r']).len();
    let mut spans: LineSpans = Vec::new();
    let mut at = 0;
    for (style, piece) in styled {
        let (start, end) = (at, (at + piece.len()).min(visible));
        at += piece.len();
        if start >= end {
            continue;
        }
        let span = Span {
            start,
            end,
            color: Some(
                u32::from(style.foreground.r) << 16
                    | u32::from(style.foreground.g) << 8
                    | u32::from(style.foreground.b),
            ),
            bold: style.font_style.contains(FontStyle::BOLD),
            italic: style.font_style.contains(FontStyle::ITALIC),
        };
        match spans.last_mut() {
            Some(last)
                if last.end == span.start
                    && (last.color, last.bold, last.italic)
                        == (span.color, span.bold, span.italic) =>
            {
                last.end = span.end;
            }
            _ => spans.push(span),
        }
    }
    spans
}

impl State {
    fn load(dir: Option<&Path>, off: &BTreeSet<String>) -> Self {
        let mut problems = Vec::new();
        let mut builder = SyntaxSet::load_defaults_newlines().into_builder();
        for (language, grammar) in [
            ("Batch", include_str!("batch.sublime-syntax")),
            ("Blood", include_str!("blood.sublime-syntax")),
            ("Dockerfile", include_str!("dockerfile.sublime-syntax")),
            ("Dotenv", include_str!("dotenv.sublime-syntax")),
            ("Inno Setup", include_str!("inno.sublime-syntax")),
            ("Lean", include_str!("lean.sublime-syntax")),
            ("PowerShell", include_str!("powershell.sublime-syntax")),
            ("TOML", include_str!("toml.sublime-syntax")),
            ("TypeScript", include_str!("typescript.sublime-syntax")),
            ("React", include_str!("react.sublime-syntax")),
            ("Angular", include_str!("angular.sublime-syntax")),
        ] {
            match parse_syntax(grammar) {
                Ok(definition) => builder.add(definition),
                Err(error) => problems.push(format!("{language}: {error}")),
            }
        }
        let mut theme = None;
        for ext in folders_without(dir, off) {
            let folder = ext.display().to_string();
            let files = match files_in(&ext) {
                Ok(files) => files,
                Err(e) => {
                    problems.push(format!("{folder}: {e}"));
                    continue;
                }
            };
            for path in files {
                let kind = path.extension().and_then(OsStr::to_str);
                if kind != Some(SYNTAX) && kind != Some(THEME) {
                    continue;
                }
                let loaded = read_capped(&path).and_then(|text| match kind {
                    Some(SYNTAX) => parse_syntax(&text).map(|def| {
                        builder.add(def);
                        None
                    }),
                    _ => parse_theme(&text).map(Some),
                });
                match loaded {
                    Ok(Some(t)) => theme = Some(t),
                    Ok(None) => {}
                    Err(e) => problems.push(format!("{}: {e}", path.display())),
                }
            }
        }
        let theme = theme.unwrap_or_else(|| {
            let mut themes = ThemeSet::load_defaults().themes;
            let mut theme = themes.remove(DEFAULT_THEME).unwrap_or_default();
            theme.scopes.extend(added_styles());
            theme
        });
        Self {
            syntaxes: builder.build(),
            theme,
            problems,
        }
    }
}

/// What the built-in theme leaves in the color of plain text, in colors it already has:
/// macros in its red, and in JSON the quotes in the green of strings and the brackets and
/// braces in its yellow.
fn added_styles() -> impl Iterator<Item = ThemeItem> {
    [
        ("support.macro, entity.name.macro", 0xf2, 0x77, 0x7a),
        (
            "source.json punctuation.definition.string",
            0x99,
            0xcc,
            0x99,
        ),
        ("source.json punctuation.section", 0xff, 0xcc, 0x66),
    ]
    .into_iter()
    .filter_map(|(scope, r, g, b)| {
        Some(ThemeItem {
            scope: scope.parse().ok()?,
            style: StyleModifier {
                foreground: Some(Color { r, g, b, a: 0xff }),
                ..StyleModifier::default()
            },
        })
    })
}

/// Parses a grammar and proves that it links, so one bad grammar cannot break the others.
fn parse_syntax(text: &str) -> Result<SyntaxDefinition, String> {
    let def = SyntaxDefinition::load_from_str(text, true, None).map_err(|e| e.to_string())?;
    let trial = def.clone();
    catch_unwind(AssertUnwindSafe(|| {
        let mut builder = SyntaxSetBuilder::new();
        builder.add(trial);
        builder.build();
    }))
    .map_err(|_| "the grammar does not link".to_string())?;
    Ok(def)
}

fn parse_theme(text: &str) -> Result<Theme, String> {
    ThemeSet::load_from_reader(&mut Cursor::new(text.as_bytes())).map_err(|e| e.to_string())
}

pub(crate) fn read_capped(path: &Path) -> Result<String, String> {
    let len = fs::metadata(path).map_err(|e| e.to_string())?.len();
    if len > MAX_FILE_BYTES {
        return Err(format!("larger than {MAX_FILE_BYTES} bytes"));
    }
    fs::read_to_string(path).map_err(|e| e.to_string())
}

/// Immediate subfolders (symlinks are skipped), sorted. A missing directory has none.
pub(crate) fn extension_folders(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    found.sort();
    found
}

/// Those of `dir` whose name is not in `off`.
pub(crate) fn folders_without(dir: Option<&Path>, off: &BTreeSet<String>) -> Vec<PathBuf> {
    let mut found = dir.map(extension_folders).unwrap_or_default();
    found.retain(|f| {
        let name = f.file_name().and_then(OsStr::to_str);
        name.is_none_or(|name| !off.contains(name))
    });
    found
}

/// Regular files directly inside `dir` (symlinks are skipped), sorted.
fn files_in(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            found.push(entry.path());
        }
    }
    found.sort();
    Ok(found)
}

/// Copies the extension folder `source` into `extensions` and returns the new folder.
/// Refuses a folder without a grammar, theme, icon or palette manifest at its top level, an existing destination, a
/// file above [`MAX_FILE_BYTES`] and a symlink as `source`. Symlinks and other non-regular
/// files inside it are not copied. Nothing is left behind when it fails.
pub fn install(source: &Path, extensions: &Path) -> io::Result<PathBuf> {
    let refuse = |message: String| Err(io::Error::new(io::ErrorKind::InvalidInput, message));
    if fs::symlink_metadata(source)?.file_type().is_symlink() {
        return refuse(format!("{} is a symlink", source.display()));
    }
    if !fs::metadata(source)?.is_dir() {
        return refuse(format!("{} is not a folder", source.display()));
    }
    let source = fs::canonicalize(source)?;
    let Some(name) = source.file_name() else {
        return refuse(format!("{} has no folder name", source.display()));
    };
    let mut files = Vec::new();
    collect(&source, Path::new(""), &mut files)?;
    // Refused here rather than ignored later, so its author hears why.
    let declared = source.join(crate::actions::MANIFEST);
    if fs::symlink_metadata(&declared).is_ok_and(|m| m.is_file()) {
        crate::actions::parse(&fs::read(&declared)?)?;
    }
    if !files.iter().any(|f| declares(f)) {
        return refuse(format!(
            "{} has no .{SYNTAX}, .{THEME}, {}, {} or {} file",
            source.display(),
            crate::icons::MANIFEST,
            crate::palettes::MANIFEST,
            crate::actions::MANIFEST
        ));
    }
    for file in &files {
        if fs::metadata(source.join(file))?.len() > MAX_FILE_BYTES {
            return refuse(format!(
                "{} is larger than {MAX_FILE_BYTES} bytes",
                file.display()
            ));
        }
    }
    fs::create_dir_all(extensions)?;
    if fs::canonicalize(extensions)?.starts_with(&source) {
        return refuse(format!(
            "{} is inside the folder being installed",
            extensions.display()
        ));
    }
    let destination = extensions.join(name);
    match fs::create_dir(&destination) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            return refuse(format!("{} already exists", destination.display()));
        }
        Err(e) => return Err(e),
    }
    let copied = files.iter().try_for_each(|file| {
        let to = destination.join(file);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(source.join(file), to).map(drop)
    });
    if let Err(e) = copied {
        // The folder was created by this call, so it holds nothing else.
        fs::remove_dir_all(&destination).ok();
        return Err(e);
    }
    Ok(destination)
}

/// Whether `file`, relative to a folder, makes that folder an extension.
fn declares(file: &Path) -> bool {
    file.parent() == Some(Path::new(""))
        && (file.extension().is_some_and(|e| e == SYNTAX || e == THEME)
            || file == Path::new(crate::icons::MANIFEST)
            || file == Path::new(crate::palettes::MANIFEST)
            || file == Path::new(crate::actions::MANIFEST))
}

/// What an extension of data brings, as a manifest names it.
pub(crate) fn brings(folder: &Path) -> io::Result<Vec<&'static str>> {
    let files = files_in(folder)?;
    let named = |name: &str| files.iter().any(|f| f.file_name() == Some(name.as_ref()));
    let colors = |f: &PathBuf| f.extension().is_some_and(|e| e == SYNTAX || e == THEME);
    let kinds = [
        ("coloring", files.iter().any(colors)),
        ("palette", named(crate::palettes::MANIFEST)),
        ("icons", named(crate::icons::MANIFEST)),
        ("actions", named(crate::actions::MANIFEST)),
    ];
    let kinds = kinds.into_iter().filter(|(_, there)| *there);
    Ok(kinds.map(|(kind, _)| kind).collect())
}

/// Whether `folder` has something [`install`] accepts at its top level.
pub(crate) fn is_extension(folder: &Path) -> bool {
    files_in(folder).is_ok_and(|files| {
        files
            .iter()
            .filter_map(|f| f.file_name())
            .any(|name| declares(Path::new(name)))
    })
}

/// Relative paths of the regular files below `root/relative`; symlinks are never followed.
fn collect(root: &Path, relative: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(root.join(relative))? {
        let entry = entry?;
        let path = relative.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect(root, &path, out)?;
        } else if kind.is_file() {
            out.push(path);
        }
    }
    Ok(())
}
