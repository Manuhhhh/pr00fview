//! Syntax highlighting with `syntect` (pure-Rust regex backend) and installable extensions.
//!
//! An extension is a folder directly below the extensions directory. Its top level holds
//! `*.sublime-syntax` grammars and optional `*.tmTheme` themes. Anything broken is reported
//! once and skipped; highlighting then degrades to uncolored text and never fails a review.
use std::{
    env,
    ffi::OsStr,
    fs,
    io::{self, Cursor},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::OnceLock,
};

use proofview_core::{
    domain::highlight::{LineSpans, Span},
    ports::highlight::Highlighter,
};
use syntect::{
    easy::HighlightLines,
    highlighting::{FontStyle, Theme, ThemeSet},
    parsing::{SyntaxDefinition, SyntaxSet, SyntaxSetBuilder},
    util::LinesWithEndings,
};

/// Largest extension file that is read or installed.
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const SYNTAX: &str = "sublime-syntax";
const THEME: &str = "tmTheme";
const DEFAULT_THEME: &str = "base16-eighties.dark";

/// Where extensions are installed: `$PROOFVIEW_EXTENSIONS`, else
/// `$XDG_CONFIG_HOME/proofview/extensions`, else `~/.config/proofview/extensions`.
/// Empty variables count as unset.
pub fn extensions_dir() -> Option<PathBuf> {
    let var = |name| {
        env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    extensions_dir_from(
        var("PROOFVIEW_EXTENSIONS"),
        var("XDG_CONFIG_HOME"),
        var("HOME"),
    )
}

pub fn extensions_dir_from(
    explicit: Option<PathBuf>,
    xdg_config: Option<PathBuf>,
    home: Option<PathBuf>,
) -> Option<PathBuf> {
    explicit.or_else(|| {
        let config = xdg_config.or_else(|| home.map(|h| h.join(".config")))?;
        Some(config.join("proofview").join("extensions"))
    })
}

/// Highlights with the built-in syntaxes plus the installed extensions. The grammars and
/// the theme are loaded on first use, once, so starting the app stays fast.
pub struct SyntectHighlighter {
    dir: Option<PathBuf>,
    state: OnceLock<State>,
}

struct State {
    syntaxes: SyntaxSet,
    theme: Theme,
    problems: Vec<String>,
}

impl SyntectHighlighter {
    pub fn new(extensions: Option<PathBuf>) -> Self {
        Self {
            dir: extensions,
            state: OnceLock::new(),
        }
    }

    /// What was wrong with the installed extensions. Forces the load.
    pub fn problems(&self) -> &[String] {
        &self.state().problems
    }

    fn state(&self) -> &State {
        self.state.get_or_init(|| {
            let state = State::load(self.dir.as_deref());
            for problem in &state.problems {
                eprintln!("proofview: extension ignored: {problem}");
            }
            state
        })
    }
}

impl Highlighter for SyntectHighlighter {
    fn highlight(&self, extension: &str, text: &str) -> Vec<LineSpans> {
        let none = || text.lines().map(|_| Vec::new()).collect::<Vec<_>>();
        let state = self.state();
        let Some(syntax) = state.syntaxes.find_syntax_by_extension(extension) else {
            return none();
        };
        // A grammar from an extension may misbehave; coloring is never worth a failed review.
        catch_unwind(AssertUnwindSafe(|| {
            let mut lines = HighlightLines::new(syntax, &state.theme);
            let mut out = Vec::new();
            for line in LinesWithEndings::from(text) {
                let Ok(styled) = lines.highlight_line(line, &state.syntaxes) else {
                    return None;
                };
                out.push(spans_of(line, &styled));
            }
            Some(out)
        }))
        .ok()
        .flatten()
        .unwrap_or_else(none)
    }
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
    fn load(dir: Option<&Path>) -> Self {
        let mut problems = Vec::new();
        let mut builder = SyntaxSet::load_defaults_newlines().into_builder();
        let mut theme = None;
        for ext in dir.map(extension_folders).unwrap_or_default() {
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
            themes.remove(DEFAULT_THEME).unwrap_or_default()
        });
        Self {
            syntaxes: builder.build(),
            theme,
            problems,
        }
    }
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

fn read_capped(path: &Path) -> Result<String, String> {
    let len = fs::metadata(path).map_err(|e| e.to_string())?.len();
    if len > MAX_FILE_BYTES {
        return Err(format!("larger than {MAX_FILE_BYTES} bytes"));
    }
    fs::read_to_string(path).map_err(|e| e.to_string())
}

/// Immediate subfolders (symlinks are skipped), sorted. A missing directory has none.
fn extension_folders(dir: &Path) -> Vec<PathBuf> {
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
/// Refuses a folder without a grammar or theme at its top level, an existing destination, a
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
    let has_extension = files.iter().any(|f| {
        f.parent() == Some(Path::new(""))
            && f.extension().is_some_and(|e| e == SYNTAX || e == THEME)
    });
    if !has_extension {
        return refuse(format!(
            "{} has no .{SYNTAX} or .{THEME} file",
            source.display()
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
