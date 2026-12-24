//! Highlighting and extension installation through the public adapter API, on disposable folders.
#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::{fs, path::Path};

use pr00fview_core::{domain::highlight::Span, ports::highlight::Highlighter};
use tempfile::TempDir;
use verify_core::highlight::{MAX_FILE_BYTES, SyntectHighlighter, extensions_dir_from, install};

fn grammar(extension: &str, keyword: &str) -> String {
    format!(
        "%YAML 1.2\n---\nname: Tiny {extension}\nfile_extensions: [{extension}]\nscope: source.tiny\ncontexts:\n  main:\n    - match: '\\b(?:{keyword})\\b'\n      scope: keyword.control.tiny\n    - match: '--.*$'\n      scope: comment.line.tiny\n"
    )
}

fn theme(keyword: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>name</key><string>Tiny</string>
<key>settings</key><array>
<dict><key>settings</key><dict>
<key>foreground</key><string>#101010</string>
<key>background</key><string>#FFFFFF</string></dict></dict>
<dict><key>scope</key><string>keyword.control</string><key>settings</key><dict>
<key>foreground</key><string>{keyword}</string><key>fontStyle</key><string>bold</string></dict></dict>
<dict><key>scope</key><string>comment</string><key>settings</key><dict>
<key>foreground</key><string>#00FF00</string><key>fontStyle</key><string>italic</string></dict></dict>
</array></dict></plist>"#
    )
}

fn put(dir: &Path, name: &str, text: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join(name), text).unwrap();
}

fn span(start: usize, end: usize, color: u32, bold: bool, italic: bool) -> Span {
    Span {
        start,
        end,
        color: Some(color),
        bold,
        italic,
    }
}

#[test]
fn without_extensions_rust_and_lean_are_colored_and_unknown_languages_stay_plain() {
    let colors = SyntectHighlighter::new(None);
    let rust = colors.highlight("rs", "fn main() {}\n// done\n");
    assert_eq!(rust.len(), 2);
    assert!(rust[0].iter().any(|s| s.color.is_some()));
    assert!(
        rust.iter()
            .flatten()
            .all(|s| s.start < s.end && s.end <= 12)
    );
    assert_eq!(
        colors.highlight("unknown-pr00fview-language", "theorem a\n\nb"),
        vec![vec![], vec![], vec![]]
    );
    let statement = "(x : I32) : grid.index x ⦃ i => 0 ≤ i.val ∧ i.val < I32.max ⦄";
    let lean = colors.highlight("lean", statement);
    assert_eq!(lean.len(), 1);
    let color = |token: &str| {
        let offset = statement.find(token).unwrap();
        lean[0]
            .iter()
            .find(|s| (s.start..s.end).contains(&offset))
            .and_then(|s| s.color)
    };
    for token in ["I32", "grid.index", "≤", "0", "∧"] {
        assert!(color(token).is_some(), "{token}");
        assert_ne!(color(token), color(" "), "{token} should stand out");
    }
    assert!(colors.problems().is_empty());
}

#[test]
fn a_missing_extensions_directory_is_not_a_problem() {
    let tmp = TempDir::new().unwrap();
    let colors = SyntectHighlighter::new(Some(tmp.path().join("absent")));
    assert!(colors.problems().is_empty());
    assert!(!colors.highlight("rs", "fn a() {}")[0].is_empty());
}

#[test]
fn an_installed_grammar_and_theme_color_lean_with_exact_spans() {
    let tmp = TempDir::new().unwrap();
    let ext = tmp.path().join("lean4");
    put(&ext, "Lean.sublime-syntax", &grammar("lean", "theorem"));
    put(&ext, "Tiny.tmTheme", &theme("#FF0000"));
    let colors = SyntectHighlighter::new(Some(tmp.path().to_path_buf()));
    let lines = colors.highlight("lean", "theorem x -- hi\r\nnone\n");
    assert!(colors.problems().is_empty(), "{:?}", colors.problems());
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0][0], span(0, 7, 0xFF0000, true, false));
    assert_eq!(
        *lines[0].last().unwrap(),
        span(10, 15, 0x00FF00, false, true)
    );
    // The terminator is never part of a span, and the theme's own foreground is kept.
    assert!(lines[0].iter().all(|s| s.end <= 15));
    assert_eq!(lines[1], vec![span(0, 4, 0x101010, false, false)]);
}

#[test]
fn an_installed_extension_wins_over_the_built_in_grammar() {
    let tmp = TempDir::new().unwrap();
    put(
        &tmp.path().join("mine"),
        "Rust.sublime-syntax",
        &grammar("rs", "fn"),
    );
    put(&tmp.path().join("mine"), "Tiny.tmTheme", &theme("#FF0000"));
    let colors = SyntectHighlighter::new(Some(tmp.path().to_path_buf()));
    assert_eq!(
        colors.highlight("rs", "fn a")[0][0],
        span(0, 2, 0xFF0000, true, false)
    );
}

#[test]
fn the_last_theme_by_path_wins() {
    let tmp = TempDir::new().unwrap();
    let ext = tmp.path().join("pair");
    put(&ext, "Lean.sublime-syntax", &grammar("lean", "theorem"));
    put(&ext, "a.tmTheme", &theme("#111111"));
    put(&ext, "b.tmTheme", &theme("#222222"));
    let colors = SyntectHighlighter::new(Some(tmp.path().to_path_buf()));
    assert_eq!(
        colors.highlight("lean", "theorem")[0][0].color,
        Some(0x222222)
    );
}

#[test]
fn an_extension_left_out_brings_neither_grammar_nor_theme() {
    let tmp = TempDir::new().unwrap();
    for (folder, suffix, color) in [("a", "aaa", "#111111"), ("b", "bbb", "#222222")] {
        let folder = tmp.path().join(folder);
        put(&folder, "One.sublime-syntax", &grammar(suffix, "theorem"));
        put(&folder, "one.tmTheme", &theme(color));
    }
    let colors =
        SyntectHighlighter::without(Some(tmp.path().to_path_buf()), ["b".to_owned()].into());
    assert_eq!(
        colors.highlight("aaa", "theorem")[0][0].color,
        Some(0x111111)
    );
    assert_eq!(colors.highlight("bbb", "theorem"), vec![vec![]]);
}

#[test]
fn broken_files_are_reported_and_never_break_the_rest() {
    let tmp = TempDir::new().unwrap();
    put(
        &tmp.path().join("a-broken"),
        "Bad.sublime-syntax",
        "not: [a grammar",
    );
    put(&tmp.path().join("a-broken"), "Bad.tmTheme", "<plist>");
    put(
        &tmp.path().join("b-good"),
        "Lean.sublime-syntax",
        &grammar("lean", "theorem"),
    );
    let big = tmp.path().join("c-big");
    put(&big, "Big.sublime-syntax", &grammar("big", "x"));
    fs::OpenOptions::new()
        .write(true)
        .open(big.join("Big.sublime-syntax"))
        .unwrap()
        .set_len(MAX_FILE_BYTES + 1)
        .unwrap();
    let colors = SyntectHighlighter::new(Some(tmp.path().to_path_buf()));
    assert_eq!(colors.problems().len(), 3, "{:?}", colors.problems());
    assert!(colors.problems()[0].contains("Bad.sublime-syntax"));
    assert!(colors.problems()[1].contains("Bad.tmTheme"));
    assert!(colors.problems()[2].contains("Big.sublime-syntax"));
    assert!(!colors.highlight("lean", "theorem")[0].is_empty());
    assert_eq!(colors.highlight("big", "x"), vec![vec![]]);
    assert!(!colors.highlight("rs", "fn a() {}")[0].is_empty());
}

#[test]
fn the_extensions_directory_follows_the_environment_order() {
    let p = |s: &str| Some(s.into());
    assert_eq!(extensions_dir_from(p("/x"), p("/c"), p("/h")), p("/x"));
    assert_eq!(
        extensions_dir_from(None, p("/c"), p("/h")),
        p("/c/pr00fview/extensions")
    );
    assert_eq!(
        extensions_dir_from(None, None, p("/h")),
        p("/h/.config/pr00fview/extensions")
    );
    assert_eq!(extensions_dir_from(None, None, None), None);
}

fn source_folder(tmp: &Path) -> std::path::PathBuf {
    let src = tmp.join("src").join("lean4");
    put(&src, "Lean.sublime-syntax", &grammar("lean", "theorem"));
    put(&src, "LICENSE", "MIT");
    put(&src.join("sub"), "notes.txt", "n");
    src
}

#[cfg(unix)]
#[test]
fn install_copies_regular_files_and_reports_the_destination() {
    let tmp = TempDir::new().unwrap();
    let src = source_folder(tmp.path());
    symlink("/etc/hostname", src.join("link")).unwrap();
    let ext = tmp.path().join("ext");
    let dest = install(&src, &ext).unwrap();
    assert_eq!(dest, ext.join("lean4"));
    assert_eq!(fs::read_to_string(dest.join("LICENSE")).unwrap(), "MIT");
    assert!(dest.join("sub/notes.txt").is_file());
    assert!(dest.join("Lean.sublime-syntax").is_file());
    assert!(!dest.join("link").exists() && fs::symlink_metadata(dest.join("link")).is_err());
    let colors = SyntectHighlighter::new(Some(ext));
    assert!(!colors.highlight("lean", "theorem")[0].is_empty());
}

#[test]
fn install_refuses_an_existing_destination_without_touching_it() {
    let tmp = TempDir::new().unwrap();
    let src = source_folder(tmp.path());
    let ext = tmp.path().join("ext");
    put(&ext.join("lean4"), "keep.txt", "old");
    let err = install(&src, &ext).unwrap_err();
    assert!(err.to_string().contains("already exists"), "{err}");
    assert_eq!(fs::read_dir(ext.join("lean4")).unwrap().count(), 1);
    assert_eq!(
        fs::read_to_string(ext.join("lean4/keep.txt")).unwrap(),
        "old"
    );
}

#[test]
fn install_refuses_a_folder_without_grammar_or_theme() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("plain");
    put(&src, "readme.txt", "x");
    put(&src.join("deep"), "Late.sublime-syntax", "x");
    let ext = tmp.path().join("ext");
    let err = install(&src, &ext).unwrap_err();
    assert!(err.to_string().contains("no .sublime-syntax"), "{err}");
    assert!(!ext.join("plain").exists());
}

#[cfg(unix)]
#[test]
fn install_refuses_symlinked_sources_oversized_files_and_missing_folders() {
    let tmp = TempDir::new().unwrap();
    let src = source_folder(tmp.path());
    let ext = tmp.path().join("ext");
    let link = tmp.path().join("linked");
    symlink(&src, &link).unwrap();
    assert!(
        install(&link, &ext)
            .unwrap_err()
            .to_string()
            .contains("symlink")
    );
    fs::OpenOptions::new()
        .write(true)
        .open(src.join("LICENSE"))
        .unwrap()
        .set_len(MAX_FILE_BYTES + 1)
        .unwrap();
    assert!(
        install(&src, &ext)
            .unwrap_err()
            .to_string()
            .contains("larger than")
    );
    assert!(!ext.join("lean4").exists());
    assert_eq!(
        install(&tmp.path().join("gone"), &ext).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    let file = tmp.path().join("file");
    fs::write(&file, "x").unwrap();
    assert!(
        install(&file, &ext)
            .unwrap_err()
            .to_string()
            .contains("not a folder")
    );
}

#[test]
fn install_accepts_a_single_theme_folder() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("dark");
    put(&src, "Dark.tmTheme", &theme("#333333"));
    let dest = install(&src, &tmp.path().join("ext")).unwrap();
    assert!(dest.join("Dark.tmTheme").is_file());
}

#[test]
fn the_bundled_lean4_example_extension_loads_and_colors_a_theorem() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let tmp = TempDir::new().unwrap();
    let dest = install(&repo.join("extensions/lean4"), tmp.path()).unwrap();
    assert!(dest.join("NOTICE.md").is_file() && dest.join("LICENSE-MIT").is_file());
    let colors = SyntectHighlighter::new(Some(tmp.path().to_path_buf()));
    let lines = colors.highlight("lean", "theorem a.b : x = 1 := by\n  sorry -- later\n");
    assert!(colors.problems().is_empty(), "{:?}", colors.problems());
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0][0].start, 0);
    assert_eq!(lines[0][0].end, 7);
    assert!(lines[1].iter().any(|s| s.color.is_some()));
}

#[test]
fn repeated_highlighting_is_remembered_but_never_stale_or_unbounded() {
    let colors = SyntectHighlighter::new(None);
    let first = colors.highlight("rs", "fn main() {}\n");
    assert_eq!(colors.highlight("rs", "fn main() {}\n"), first);
    assert_eq!(colors.memoized(), 1);
    // An edited text is a different key and gets its own coloring.
    let edited = colors.highlight("rs", "// fn main() {}\n");
    assert_ne!(edited, first);
    assert_eq!(colors.memoized(), 2);
    for i in 0..200 {
        colors.highlight("rs", &format!("fn f{i}() {{}}\n"));
    }
    assert!(colors.memoized() <= 64);
}

fn long_rust(lines: usize) -> String {
    (0..lines)
        .map(|i| format!("fn f{i}() {{ let x = \"s{i}\"; }} // note {i}\n"))
        .collect()
}

#[test]
fn an_edited_long_text_is_colored_like_a_fresh_one_with_little_work() {
    let colors = SyntectHighlighter::new(None);
    let base = long_rust(200);
    colors.highlight("rs", &base);
    let first = colors.parsed_lines();
    assert_eq!(first, 200);

    let edits = [
        // One character typed.
        base.replacen("let x", "let xy", 1),
        // A line moved.
        {
            let mut lines: Vec<&str> = base.split_inclusive('\n').collect();
            lines.swap(100, 101);
            lines.concat()
        },
        // A block comment opened and later closed: the colors in between change.
        {
            let mut lines: Vec<String> = base.split_inclusive('\n').map(str::to_owned).collect();
            lines[50] = format!("/* {}", lines[50]);
            lines[60] = format!("*/ {}", lines[60]);
            lines.concat()
        },
        // Lines removed and added, and an edit at the very end.
        format!(
            "// top\n{}fn last() {{}}\n",
            &base[base.find('\n').unwrap() + 1..]
        ),
        // An unterminated comment: everything below changes.
        base.replacen("fn f10()", "/* fn f10()", 1),
    ];
    for edited in &edits {
        let before = colors.parsed_lines();
        let incremental = colors.highlight("rs", edited);
        let fresh = SyntectHighlighter::new(None).highlight("rs", edited);
        assert_eq!(incremental, fresh);
        assert!(colors.parsed_lines() - before <= 201);
    }

    // A one-character edit re-parses a handful of lines, not the file.
    colors.highlight("rs", &base);
    let before = colors.parsed_lines();
    colors.highlight("rs", &base.replacen("let x", "let xy", 1));
    assert!(
        colors.parsed_lines() - before <= 3,
        "{} lines",
        colors.parsed_lines() - before
    );
}

#[test]
fn an_installed_grammar_colors_any_language_by_suffix_or_whole_file_name() {
    let tmp = TempDir::new().unwrap();
    let ext = tmp.path().join("tiny");
    put(&ext, "Suffix.sublime-syntax", &grammar("tiny", "rule"));
    put(&ext, "Named.sublime-syntax", &grammar("Tinyfile", "rule"));
    put(&ext, "Tiny.tmTheme", &theme("#FF0000"));
    let colors = SyntectHighlighter::new(Some(tmp.path().to_path_buf()));
    let keyword = span(0, 4, 0xFF0000, true, false);
    for name in ["a.tiny", "Tinyfile", "tiny"] {
        assert_eq!(colors.highlight(name, "rule x")[0][0], keyword, "{name}");
    }
    assert_eq!(colors.highlight("a.other", "rule x"), vec![vec![]]);
    assert!(colors.problems().is_empty(), "{:?}", colors.problems());
}

#[test]
fn the_whole_name_is_tried_before_the_suffix() {
    let tmp = TempDir::new().unwrap();
    let ext = tmp.path().join("order");
    put(
        &ext,
        "Whole.sublime-syntax",
        &grammar("Build.tiny", "whole"),
    );
    put(&ext, "Suffix.sublime-syntax", &grammar("tiny", "rule"));
    put(&ext, "Tiny.tmTheme", &theme("#FF0000"));
    let colors = SyntectHighlighter::new(Some(tmp.path().to_path_buf()));
    let keyword = |end| span(0, end, 0xFF0000, true, false);
    assert_eq!(colors.highlight("Build.tiny", "whole")[0][0], keyword(5));
    assert_eq!(colors.highlight("a.tiny", "rule")[0][0], keyword(4));
}

#[test]
fn long_texts_of_grammars_sharing_a_display_name_do_not_mix() {
    let tmp = TempDir::new().unwrap();
    let ext = tmp.path().join("twins");
    let twin = |suffix: &str, keyword: &str| {
        grammar(suffix, keyword).replace(&format!("name: Tiny {suffix}"), "name: Twin")
    };
    put(&ext, "A.sublime-syntax", &twin("one", "alpha"));
    put(&ext, "B.sublime-syntax", &twin("two", "beta"));
    put(&ext, "Tiny.tmTheme", &theme("#FF0000"));
    let colors = SyntectHighlighter::new(Some(tmp.path().to_path_buf()));
    let text = "alpha beta\n".repeat(64);
    assert_eq!(
        colors.highlight("a.one", &text)[0][0],
        span(0, 5, 0xFF0000, true, false)
    );
    assert!(colors.highlight("a.two", &text)[0].contains(&span(6, 10, 0xFF0000, true, false)));
}

#[test]
fn blood_colors_keywords_types_and_the_use_of_names() {
    let text = "namespace app\nstruct Point { x: i64 }\nfn f(p: Point) -> u8 { area(p) }\n";
    let spans = SyntectHighlighter::new(None).highlight("a.blood", text);
    let colored = |line: usize, word: &str| {
        let at = text.lines().nth(line).unwrap().find(word).unwrap();
        let span = spans[line]
            .iter()
            .find(|s| s.start <= at && at < s.end)
            .unwrap_or_else(|| panic!("{word} has no span"));
        span.color.unwrap_or_else(|| panic!("{word} has no color"))
    };
    let plain = colored(2, "p:");
    for (line, word) in [
        (0, "namespace"),
        (1, "Point"),
        (1, "i64"),
        (2, "Point"),
        (2, "u8"),
        (2, "area"),
    ] {
        assert_ne!(colored(line, word), plain, "{word}");
    }
}

#[test]
fn blood_colors_modules_variables_fields_and_constants() {
    let text = "\
namespace sandbox.sim
fn tick(mut s: sandbox.App) needs { std.sys.Net } {
    let dvx = s.world.w / sandbox.CELL * T.MAX
    s.view.resized(dvx).scope(move fd)
    for i in 0..count { std.bytes.of_str(name) }
    \"$dir/x\"
}
pub fn Tracker.sample(t: u8) {}
// s.world
const CELL: u8 = 1
extern service Pointer {}
";
    let spans = SyntectHighlighter::new(None).highlight("a.blood", text);
    let colored = |line: usize, word: &str| {
        let at = text.lines().nth(line).unwrap().find(word).unwrap();
        let span = spans[line].iter().find(|s| s.start <= at && at < s.end);
        span.and_then(|s| s.color).unwrap()
    };
    let (variable, ty, function) = (0xf2777a, 0xffcc66, 0x6699cc);
    let (constant, keyword) = (0xf99157, 0xcc99cc);
    let wrong: Vec<_> = [
        (0, "namespace", keyword),
        (0, "sandbox", ty),
        (0, "sim", ty),
        (1, "tick", function),
        (1, "mut", keyword),
        (1, "s:", variable),
        (1, "sandbox", ty),
        (1, "App", ty),
        (1, "std", ty),
        (1, "sys", ty),
        (2, "dvx", variable),
        (2, "s.world", variable),
        (2, "world", variable),
        (2, "sandbox", ty),
        (2, "CELL", constant),
        (2, "T.", ty),
        (2, "MAX", constant),
        // A keyword after a dot is a name.
        (3, "view", variable),
        (3, "resized", function),
        (3, "scope", function),
        (3, "move", keyword),
        (4, "in", keyword),
        (4, "count", variable),
        (4, "std", ty),
        (4, "bytes", ty),
        (4, "of_str", function),
        (5, "$dir", variable),
        (7, "Tracker", ty),
        (7, "sample", function),
        (8, "world", 0x747369),
        (9, "const", keyword),
        (10, "extern", keyword),
    ]
    .into_iter()
    .filter(|(line, word, color)| colored(*line, word) != *color)
    .map(|(line, word, _)| format!("{line} {word} {:06x}", colored(line, word)))
    .collect();
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn rust_colors_impl_headers_paths_types_and_qualified_calls() {
    let text = "\
impl fmt::Display for Proof<Lean> {
    fn show(&self, out: Output) -> State {
        let fns = rust::parse_functions(&source);
        check(fns.iter().collect::<Vec<_>>());
        State::Done(Proof::new(limits::MAX), field.name)
    }
}
// rust::commented(Proof)
let s = \"rust::quoted(Proof)\";
async fn later(x: &dyn Show) { crate::run(x).await }
";
    let spans = SyntectHighlighter::new(None).highlight("rs", text);
    let colored = |line: usize, word: &str| {
        let at = text.lines().nth(line).unwrap().find(word).unwrap();
        let span = spans[line]
            .iter()
            .find(|s| s.start <= at && at < s.end)
            .unwrap_or_else(|| panic!("{word} has no span"));
        span.color.unwrap_or_else(|| panic!("{word} has no color"))
    };
    let (plain, variable) = (0xd3d0c8, 0xf2777a);
    let (ty, function) = (0xffcc66, colored(3, "check"));
    assert_ne!(function, plain);
    for (line, word, color) in [
        (0, "fmt", ty),
        (0, "Display", ty),
        (0, "Proof", ty),
        (0, "Lean", ty),
        (1, "Output", ty),
        (1, "State", ty),
        (2, "fns", variable),
        (2, "rust", ty),
        (2, "parse_functions", function),
        (2, "source", variable),
        (3, "iter", function),
        (3, "collect", function),
        (3, "Vec", ty),
        (4, "State", ty),
        (4, "Done", ty),
        (4, "Proof", ty),
        (4, "new", function),
        (4, "limits", ty),
        (4, "MAX", 0xf99157),
        (4, "field", variable),
        (4, "name", variable),
        (7, "rust", 0x747369),
        (7, "Proof", 0x747369),
        (8, "rust", 0x99cc99),
        (8, "Proof", 0x99cc99),
        (9, "Show", ty),
        (9, "run", function),
    ] {
        assert_eq!(colored(line, word), color, "{word} on line {line}");
    }
    for word in ["async", "dyn", "crate", "await"] {
        assert_ne!(colored(9, word), plain, "{word}");
    }
}

#[test]
fn rust_colors_macro_calls_and_definitions() {
    let text = "\
macro_rules! square { ($x:expr) => { $x * $x }; }
fn main() {
    println!(\"{}\", square!(2));
    let ready = tracing::info!(\"go\") != other;
    let all = vec![1]; if left!=right {}
}
// println!(1)
";
    let spans = SyntectHighlighter::new(None).highlight("rs", text);
    let colored = |line: usize, word: &str| {
        let at = text.lines().nth(line).unwrap().find(word).unwrap();
        let span = spans[line].iter().find(|s| s.start <= at && at < s.end);
        span.and_then(|s| s.color).unwrap()
    };
    let (variable, macro_color) = (0xf2777a, 0xf2777a);
    let wrong: Vec<_> = [
        (0, "square", macro_color),
        (2, "println", macro_color),
        (2, "!", macro_color),
        (2, "square", macro_color),
        (3, "tracing", 0xffcc66),
        (3, "info", macro_color),
        (3, "!(", macro_color),
        (3, "ready", variable),
        (3, "other", variable),
        (4, "vec", macro_color),
        (4, "left", variable),
        (6, "println", 0x747369),
    ]
    .into_iter()
    .filter(|(line, word, color)| colored(*line, word) != *color)
    .map(|(line, word, _)| format!("{line} {word} {:06x}", colored(line, word)))
    .collect();
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn rust_colors_variables_fields_wildcards_and_impl_arguments() {
    let text = "\
fn parse(args: impl Iterator<Item = String>) -> bool {
    let argv = args.first(); match argv { [_, folder] => folder.into(), _ => true }
    Target { rust: argv, module }; pair.0; 'outer: loop {}
}
use app::check;
mod tests { type Rows = u8; }
fn f() { for row in rows.map(str::len) { row as u8; } }
";
    let spans = SyntectHighlighter::new(None).highlight("rs", text);
    let colored = |line: usize, at: usize| {
        let span = spans[line].iter().find(|s| s.start <= at && at < s.end);
        span.and_then(|s| s.color).unwrap()
    };
    let at = |line: usize, word: &str| text.lines().nth(line).unwrap().find(word).unwrap();
    let (plain, variable, keyword) = (0xd3d0c8, 0xf2777a, 0xcc99cc);
    for (line, word, color) in [
        (0, "args", variable),
        (0, "impl", keyword),
        (1, "argv", variable),
        (1, "args", variable),
        (1, "argv {", variable),
        (1, "_,", variable),
        (1, "folder]", variable),
        (1, "folder.", variable),
        (1, "_ =>", variable),
        (1, "[", plain),
        (2, "rust", variable),
        (2, "argv", variable),
        (2, "module", variable),
        (2, "pair", variable),
        (4, "check", plain),
        (5, "tests", 0xffcc66),
        (5, "Rows", 0xffcc66),
        (6, "row", variable),
        (6, "in ", keyword),
        (6, "len", 0x66cccc),
        (6, "as ", keyword),
    ] {
        assert_eq!(
            colored(line, at(line, word)),
            color,
            "{word} on line {line}"
        );
    }
}

#[test]
fn dotenv_files_color_names_values_and_comments() {
    let colors = SyntectHighlighter::new(None);
    let text = "# note\nexport KEY=12 # why\nB=\"x\ny\"\nC=don't\nD=true\n";
    for name in [".env", ".env.example", ".env.staging", "prod.env"] {
        let lines = colors.highlight(name, text);
        let at = |line: usize, byte: usize| {
            let span = lines[line].iter().find(|s| s.start <= byte && byte < s.end);
            span.and_then(|s| s.color)
        };
        let (comment, key, value) = (at(0, 0), at(1, 7), at(1, 11));
        assert!(comment != key && key != value && value != comment, "{name}");
        assert_eq!(at(1, 15), comment, "{name}");
        // Every kind of value looks the same, over all its lines.
        for (line, byte) in [(2, 3), (3, 0), (4, 5), (5, 2)] {
            assert_eq!(at(line, byte), value, "{name} {line}");
        }
        for line in [2, 4, 5] {
            assert_eq!(at(line, 0), key, "{name} {line}");
        }
    }
}

#[test]
fn json_colors_its_quotes_like_strings_and_its_brackets_apart() {
    let colors = SyntectHighlighter::new(None);
    let color = |name: &str, text: &str, byte: usize| {
        let lines = colors.highlight(name, text);
        let span = lines[0].iter().find(|s| s.start <= byte && byte < s.end);
        span.and_then(|s| s.color)
    };
    let text = r#"{"k": ["v", {}]}"#;
    let json = |byte| color("a.json", text, byte);
    let (string, bracket, plain) = (json(2), json(0), json(4));
    assert!(string != bracket && bracket != plain && plain != string);
    for (byte, c) in text.bytes().enumerate() {
        match c {
            b'"' => assert_eq!(json(byte), string, "{byte}"),
            b'{' | b'}' | b'[' | b']' => assert_eq!(json(byte), bracket, "{byte}"),
            b':' | b',' => assert_eq!(json(byte), plain, "{byte}"),
            _ => {}
        }
    }
    // Other languages keep their brackets as they were.
    assert_eq!(color("a.ts", "f([1]);", 2), plain);
}

#[test]
fn dockerfiles_color_instructions_stages_flags_variables_and_heredocs() {
    let colors = SyntectHighlighter::new(None);
    let text = r#"# syntax=docker/dockerfile:1
FROM --platform=linux/amd64 debian:12 AS build
ENV KEY=value OTHER="a $KEY"
RUN echo "open \
  # note
  && make
RUN echo it's
from scratch
HEALTHCHECK --interval=5s CMD true
ONBUILD COPY a b
RUN <<EOF
FROM here
EOF
CMD ["x"]
"#;
    for name in [
        "Dockerfile",
        "Dockerfile.dev",
        "Containerfile",
        "a.dockerfile",
    ] {
        let lines = colors.highlight(name, text);
        let at = |line: usize, what: &str| {
            let byte = text.lines().nth(line).unwrap().find(what).unwrap();
            let span = lines[line].iter().find(|s| s.start <= byte && byte < s.end);
            span.and_then(|s| s.color)
        };
        let keyword = at(1, "FROM");
        let string = at(2, "\"");
        let comment = at(0, "#");
        assert!(keyword != string && string != comment && comment != keyword);
        for (line, what) in [
            (1, "AS"),
            (2, "ENV"),
            (3, "RUN"),
            (6, "RUN"),
            (7, "from"),
            (8, "HEALTHCHECK"),
            (8, "CMD"),
            (9, "ONBUILD"),
            (9, "COPY"),
            (10, "RUN"),
            (13, "CMD"),
        ] {
            assert_eq!(at(line, what), keyword, "{name} {line} {what}");
        }
        for (line, what) in [(1, "debian"), (11, "FROM"), (13, "\"x")] {
            assert_eq!(at(line, what), string, "{name} {line} {what}");
        }
        for (line, what) in [(1, "build"), (1, "--platform"), (2, "KEY"), (2, "$KEY")] {
            let color = at(line, what);
            assert!(color != string && color != keyword, "{name} {line} {what}");
        }
        // The rest of a command that goes on in the next line is no instruction.
        assert_ne!(at(5, "make"), keyword, "{name}");
    }
}

/// Here-strings and shifts look like the start of a heredoc that would never end.
#[test]
fn only_a_heredoc_colors_the_lines_after_it_in_a_dockerfile() {
    let colors = SyntectHighlighter::new(None);
    for (command, heredoc) in [
        ("RUN cat <<EOF", true),
        ("RUN cat<<-'EOF'", true),
        ("RUN cat <<< word", false),
        ("RUN cat <<<\"word\"", false),
        ("RUN echo $((1<<n))", false),
        ("RUN echo $(( 1 << n ))", false),
    ] {
        let lines = colors.highlight("Dockerfile", &format!("{command}\nUSER a\n"));
        let instruction = |line: usize| lines[line].first().and_then(|s| s.color);
        assert_eq!(instruction(1) != instruction(0), heredoc, "{command}");
    }
}

/// The color of `what` in line `line`, by the whole name of the file.
fn color_in(name: &str, text: &str, line: usize, what: &str) -> Option<u32> {
    let spans = SyntectHighlighter::new(None).highlight(name, text);
    let start = text.lines().nth(line).unwrap().find(what).unwrap();
    spans[line]
        .iter()
        .find(|s| s.start <= start && start < s.end)
        .unwrap()
        .color
}

const COMMENT: Option<u32> = Some(0x747369);
const STRING: Option<u32> = Some(0x99cc99);
const KEYWORD: Option<u32> = Some(0xcc99cc);

#[test]
fn powershell_colors_its_comments_strings_variables_and_commands() {
    let text = "<# a block\n if #>\nfunction Get-It($path) {\n  if ($n -eq 2) { throw \"no $path\" } # why\n  Join-Path $_ 'a $b'\n}\n$s = @\"\nif $n\n\"@\nreturn 1\n$u = 'it''s'; exit\n";
    for name in ["a.ps1", "a.psm1", "a.psd1", "A.PS1"] {
        let at = |line, what| color_in(name, text, line, what);
        assert_eq!(at(0, "block"), COMMENT, "{name}");
        assert_eq!(at(1, "if"), COMMENT, "{name}");
        assert_eq!(at(3, "why"), COMMENT, "{name}");
        for (line, what) in [
            (2, "function"),
            (3, "if"),
            (3, "throw"),
            (9, "return"),
            (10, "exit"),
        ] {
            assert_eq!(at(line, what), KEYWORD, "{name} {line} {what}");
        }
        for (line, what) in [(3, "no"), (4, "a $b"), (4, "$b"), (7, "if"), (10, "s'")] {
            assert_eq!(at(line, what), STRING, "{name} {line} {what}");
        }
        let variable = at(3, "n -eq");
        assert_eq!(at(3, "path\""), variable, "{name}");
        assert_eq!(at(7, "n"), variable, "{name}");
        assert_ne!(variable, STRING, "{name}");
        for (line, what) in [(2, "Get-It"), (4, "Join-Path")] {
            assert_ne!(at(line, what), at(3, "{"), "{name} {what}");
        }
    }
}

#[test]
fn inno_setup_colors_its_sections_directives_and_code() {
    let text = "; if a comment\n#define Id \"x\"\n[Setup]\nAppId={#Id}\n[Files]\nSource: \"a\\b\"; DestDir: \"{app}\"\n[Code]\nfunction F(I: Integer): String;\nbegin { begin }\n  Result := 'it''s'; // begin\n  (* begin\n  end *)\nend;\n[Run]\nFilename: \"{app}\"; Flags: nowait\n; end\n";
    let at = |line, what| color_in("a.iss", text, line, what);
    for (line, what) in [
        (0, "if"),
        (8, "begin }"),
        (9, "begin"),
        (10, "begin"),
        (11, "end"),
        (15, "end"),
    ] {
        assert_eq!(at(line, what), COMMENT, "{line} {what}");
    }
    for (line, what) in [(1, "define"), (7, "function"), (8, "begin {"), (12, "end")] {
        assert_eq!(at(line, what), KEYWORD, "{line} {what}");
    }
    for (line, what) in [(1, "\"x"), (5, "a\\b"), (9, "it"), (9, "s'")] {
        assert_eq!(at(line, what), STRING, "{line} {what}");
    }
    assert_eq!(at(2, "Setup"), at(13, "Run"));
    assert_eq!(at(3, "AppId"), at(5, "DestDir"));
    assert_eq!(at(3, "AppId"), at(14, "Flags"));
    assert_eq!(at(3, "Id}"), at(5, "app"));
    assert_ne!(at(5, "app"), STRING);
}

#[test]
fn a_script_without_a_suffix_is_colored_by_what_runs_it() {
    let body = "# c\nif true; then echo 'a'; fi\n";
    let long = format!("#!/bin/sh\n{}", body.repeat(40));
    let colors = SyntectHighlighter::new(None);
    for first in ["#!/bin/sh", "#!/usr/bin/env bash"] {
        let text = format!("{first}\n{body}");
        assert_eq!(color_in("flint", &text, 1, "c"), COMMENT, "{first}");
        assert_eq!(color_in("flint", &text, 2, "if"), KEYWORD, "{first}");
    }
    assert_eq!(
        colors.highlight("flint", &long),
        colors.highlight("flint.sh", &long)
    );
    // Without that line, or with a suffix that says otherwise, nothing changes.
    let plain = colors.highlight("flint", body);
    assert!(plain.iter().all(Vec::is_empty));
    let rust = "#!/bin/sh\nfn main() {}\n";
    assert_eq!(color_in("a.rs", rust, 1, "main"), Some(0x6699cc));
}

#[test]
fn batch_colors_its_labels_and_the_jumps_to_them() {
    let text = "@echo off\n:: a note\nREM goto :no\n:start\n  :sub-two arg\nif exist x (goto :start) else GOTO end\ncall :sub-two \"a\"\ncall other.bat\ngoto :eof\necho a:b\nset \"A=goto :no\"\ngoto %A%\n:end\n";
    for name in ["a.bat", "a.cmd"] {
        let at = |line, what| color_in(name, text, line, what);
        let label = Some(0x6699cc);
        for (line, what) in [
            (3, "start"),
            (4, "sub-two"),
            (5, "start"),
            (5, "end"),
            (6, "sub-two"),
            (8, "eof"),
            (12, "end"),
        ] {
            assert_eq!(at(line, what), label, "{name} {line} {what}");
        }
        for (line, what) in [
            (5, "if"),
            (5, "goto"),
            (5, "GOTO"),
            (6, "call"),
            (7, "call"),
        ] {
            assert_eq!(at(line, what), KEYWORD, "{name} {line} {what}");
        }
        assert_eq!(at(1, "a note"), COMMENT, "{name}");
        assert_eq!(at(2, "goto"), COMMENT, "{name}");
        for (line, what) in [(4, "arg"), (7, "other"), (9, "b"), (10, "goto"), (11, "A")] {
            assert_ne!(at(line, what), label, "{name} {line} {what}");
        }
    }
}
