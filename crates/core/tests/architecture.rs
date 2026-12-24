//! Architecture guards for ADR-0001 and `odd/tasks/hexagonal-boundaries.md`.
//!
//! Runs in the suite: `cargo test --locked --offline --workspace`, or alone with
//! `cargo test --locked --offline -p pr00fview-core --test architecture`.
//!
//! Tradeoffs and limits:
//! - Crate edges are Cargo's resolved graph (`cargo tree --offline --locked`, normal, build and
//!   dev edges). Nothing is fetched or re-resolved.
//! - Paths come from a token scan, not a parser: comments and strings are skipped, spacing and
//!   line breaks do not matter, `use` groups and globs are expanded. Macro-generated paths and
//!   aliases (`use pr00fview_core as pc;`) are not seen.
//! - Checked roots only: `std::fs` and `std::process` (`std::io` and `std::path` stay allowed;
//!   `env`, `net` and `os` are not checked); `crate::` and `super::super::` into application or
//!   ports; in UI, `verify_core`, `pr00fview_core::application::verify` and
//!   `pr00fview_core::ports::check`; `gpui` in adapters. Local names such as `check` are never
//!   flagged. A bare root with nothing after it (`extern crate gpui;`) is not flagged either,
//!   since it looks like a local binding.
//! - Files come from a directory walk. Symlinks are skipped, not followed. `mod` declarations
//!   are not followed. Test code is not scanned.

use std::{
    env,
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

/// Package names as Cargo knows them. `crates/adapters` is `verify-core`.
const CORE: &str = "pr00fview-core";
const ADAPTERS: &str = "verify-core";
const APP: &str = "pr00fview";

/// Takes the full paths of one file and returns one description per violation.
type Rule = fn(&[Vec<String>]) -> Vec<String>;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

// ---- Crate edges ----

/// Packages that `cargo tree -p <package>` lists below the root, offline and locked.
fn deps(package: &str, extra: &[&str]) -> io::Result<Vec<String>> {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = Command::new(cargo)
        .current_dir(root())
        .args(["tree", "--offline", "--locked", "-p", package])
        .args(["-e", "normal,build,dev", "--prefix", "none"])
        .args(extra)
        .output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(io::Error::other(format!(
            "cargo tree -p {package}: {}",
            err.trim()
        )));
    }
    Ok(names_below_root(&String::from_utf8_lossy(&out.stdout)))
}

/// Package names on the lines after the root line, sorted, without repeats.
fn names_below_root(tree: &str) -> Vec<String> {
    let mut names: Vec<String> = tree
        .lines()
        .skip(1)
        .filter_map(|line| line.split_whitespace().next())
        .map(str::to_owned)
        .collect();
    names.sort();
    names.dedup();
    names
}

fn has(names: &[String], want: &str) -> bool {
    names.iter().any(|n| n == want)
}

#[test]
fn pr00fview_core_has_no_dependencies() -> io::Result<()> {
    let names = deps(CORE, &[])?;
    assert!(names.is_empty(), "{CORE} has dependencies: {names:?}");
    Ok(())
}

#[test]
fn adapters_depend_on_core_and_never_on_app_or_gpui() -> io::Result<()> {
    let direct = deps(ADAPTERS, &["--depth", "1"])?;
    assert!(has(&direct, CORE), "{ADAPTERS} lacks {CORE}: {direct:?}");
    let all = deps(ADAPTERS, &[])?;
    for banned in [APP, "gpui"] {
        assert!(!has(&all, banned), "{ADAPTERS} reaches {banned}: {all:?}");
    }
    Ok(())
}

#[test]
fn app_depends_on_core_and_adapters() -> io::Result<()> {
    let direct = deps(APP, &["--depth", "1"])?;
    for want in [CORE, ADAPTERS] {
        assert!(has(&direct, want), "{APP} lacks {want}: {direct:?}");
    }
    Ok(())
}

// ---- Source edges ----

/// Every `.rs` file under `dir`, sorted. Symlinks are skipped, never followed.
fn rust_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(current) = pending.pop() {
        for entry in fs::read_dir(current)? {
            let entry = entry?;
            let kind = entry.file_type()?; // does not follow links
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() && entry.path().extension() == Some(OsStr::new("rs")) {
                files.push(entry.path());
            }
        }
    }
    files.sort();
    Ok(files)
}

/// Runs `rule` on every `.rs` file under `dir` (relative to the workspace root). Fails when the
/// directory holds no files, so a moved directory cannot pass vacuously.
fn assert_clean(dir: &str, rule: Rule) -> io::Result<()> {
    let files = rust_files(&root().join(dir))?;
    assert!(!files.is_empty(), "no .rs files under {dir}");
    let mut found = Vec::new();
    for file in files {
        let source = fs::read_to_string(&file)?;
        let shown = file
            .strip_prefix(root())
            .unwrap_or(&file)
            .display()
            .to_string();
        found.extend(
            violations(rule, &source)
                .into_iter()
                .map(|v| format!("{shown}: {v}")),
        );
    }
    assert!(
        found.is_empty(),
        "architecture violations:\n{}",
        found.join("\n")
    );
    Ok(())
}

#[test]
fn core_does_not_touch_the_filesystem_or_processes() -> io::Result<()> {
    assert_clean("crates/core/src", std_fs_or_process)
}

#[test]
fn domain_does_not_import_application_or_ports() -> io::Result<()> {
    assert_clean("crates/core/src/domain", domain_outward)
}

#[test]
fn ui_does_not_touch_the_filesystem_processes_adapters_or_verification() -> io::Result<()> {
    assert_clean("crates/app/src/ui", ui_rule)
}

#[test]
fn adapter_sources_do_not_use_gpui() -> io::Result<()> {
    assert_clean("crates/adapters/src", gpui_rule)?;
    assert_clean("crates/adapters/tests", gpui_rule)
}

// ---- Rules over full paths ----

/// Each path that `keep` accepts, written as `a::b::c`.
fn flag(paths: &[Vec<String>], keep: impl Fn(&[String]) -> bool) -> Vec<String> {
    paths
        .iter()
        .filter(|p| keep(p))
        .map(|p| p.join("::"))
        .collect()
}

/// Whether `path` lies inside `prefix`. A bare name is not a path: it may be a local binding.
fn inside(path: &[String], prefix: &[&str]) -> bool {
    path.len() >= 2 && path.len() >= prefix.len() && path.iter().zip(prefix).all(|(s, p)| s == p)
}

/// `std` modules that touch the filesystem or spawn processes. `io` and `path` stay allowed.
fn std_fs_or_process(paths: &[Vec<String>]) -> Vec<String> {
    flag(paths, |p| {
        matches!(p, [first, m, ..]
            if first == "std" && matches!(m.as_str(), "fs" | "process" | "*"))
    })
}

fn outward(module: &str) -> bool {
    matches!(module, "application" | "ports" | "*")
}

/// Domain sits inside the use cases and the ports, so it may not reach either one.
fn domain_outward(paths: &[Vec<String>]) -> Vec<String> {
    flag(paths, |p| match p {
        [first, m, ..] if first == "crate" => outward(m),
        [first, second, m, ..] if first == "super" && second == "super" => outward(m),
        _ => false,
    })
}

/// Paths the UI must not name: the adapter crate and the verification modules.
const UI_BANNED: &[&[&str]] = &[
    &["verify_core"],
    &["pr00fview_core", "application", "verify"],
    &["pr00fview_core", "ports", "check"],
];

/// The UI renders a `Review`: no filesystem, no processes, no adapters, no verification.
fn ui_rule(paths: &[Vec<String>]) -> Vec<String> {
    let mut found = std_fs_or_process(paths);
    found.extend(flag(paths, |p| UI_BANNED.iter().any(|b| inside(p, b))));
    found
}

fn gpui_rule(paths: &[Vec<String>]) -> Vec<String> {
    flag(paths, |p| inside(p, &["gpui"]))
}

// ---- Tokens and paths ----

fn violations(rule: Rule, source: &str) -> Vec<String> {
    rule(&paths(&tokenize(source)))
}

/// Identifiers, `::`, one `"` per string literal, other punctuation one character each.
/// Comments, whitespace and character literals are dropped.
fn tokenize(src: &str) -> Vec<String> {
    let c: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let next = c.get(i + 1).copied();
        match c[i] {
            '/' if next == Some('/') => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            '/' if next == Some('*') => {
                i += 2;
                while i < c.len() && !(c[i] == '*' && c.get(i + 1) == Some(&'/')) {
                    i += 1;
                }
                i += 2;
            }
            '"' => {
                i += 1;
                while i < c.len() && c[i] != '"' {
                    i += if c[i] == '\\' { 2 } else { 1 };
                }
                i += 1;
                out.push("\"".to_string());
            }
            // Character literals such as '"', '{' or '\n': skipped so they cannot open a string.
            '\'' if c.get(i + 2) == Some(&'\'') => i += 3,
            '\'' if next == Some('\\') => {
                i += 2;
                while i < c.len() && c[i] != '\'' {
                    i += 1;
                }
                i += 1;
            }
            ch if ch.is_alphanumeric() || ch == '_' => {
                let start = i;
                while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                    i += 1;
                }
                out.push(c[start..i].iter().collect());
            }
            ':' if next == Some(':') => {
                out.push("::".to_string());
                i += 2;
            }
            ch => {
                if !ch.is_whitespace() {
                    out.push(ch.to_string());
                }
                i += 1;
            }
        }
    }
    out
}

/// Every path as its segments. `use` groups and globs expand: `use a::{b::c, *};` gives `a b c`
/// and `a *`. Inline paths such as `std::fs::read(..)` count too. `use` is a keyword, skipped.
fn paths(tokens: &[String]) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        i = if tokens[i] == "use" {
            i + 1
        } else {
            path_tree(tokens, i, &[], &mut out).max(i + 1)
        };
    }
    out
}

/// Parses the path, or group of paths, at `start` below `prefix`. Appends each full path to
/// `out` and returns the index just past it.
fn path_tree(
    tokens: &[String],
    start: usize,
    prefix: &[String],
    out: &mut Vec<Vec<String>>,
) -> usize {
    let mut path = prefix.to_vec();
    let mut i = start;
    loop {
        match tokens.get(i).map(String::as_str) {
            Some("{") => {
                i += 1;
                while i < tokens.len() && tokens[i] != "}" {
                    i = path_tree(tokens, i, &path, out);
                    if tokens.get(i).map(String::as_str) != Some(",") {
                        break;
                    }
                    i += 1;
                }
                return i + 1;
            }
            Some(seg) if seg == "*" || seg.starts_with(|c: char| c.is_alphabetic() || c == '_') => {
                path.push(seg.to_string());
                i += 1;
            }
            _ => return i,
        }
        if tokens.get(i).map(String::as_str) != Some("::") {
            out.push(path);
            return i;
        }
        i += 1;
    }
}

// ---- Negative controls: each rule flags what it forbids and nothing else ----

/// `rule` must flag every source in `flagged` and none in `clean`.
fn check_rule(rule: Rule, flagged: &[&str], clean: &[&str]) {
    let missed: Vec<&&str> = flagged
        .iter()
        .filter(|s| violations(rule, s).is_empty())
        .collect();
    let wrong: Vec<&&str> = clean
        .iter()
        .filter(|s| !violations(rule, s).is_empty())
        .collect();
    assert!(
        missed.is_empty() && wrong.is_empty(),
        "not flagged: {missed:?}\nwrongly flagged: {wrong:?}"
    );
}

#[test]
fn std_rule_flags_fs_and_process_however_written_and_allows_io_and_path() {
    check_rule(
        std_fs_or_process,
        &[
            "use std::fs;",
            "use std :: fs as f;",
            "use std::\n    process::Command;",
            "use std::{io, fs::{self, File}};",
            "use ::std::{\n  io,\n  process as p,\n};",
            "fn f() { let _ = std::fs::read(\"x\"); }",
            "use std::*;",
        ],
        &[
            "use std::{io::{self, Write}, path::{Path, PathBuf}};\nfn f(e: io::Error, p: &Path) {}",
            "// use std::fs;\n/* std::process::exit(1) */\nfn f() -> &'static str { \"std::fs\" }",
            "use std::fsx;\nuse std::processing;",
            "let c = '\"'; let d = '{'; use std::path::Path;",
        ],
    );
}

#[test]
fn domain_rule_flags_reaches_into_application_or_ports_and_allows_own_modules() {
    check_rule(
        domain_outward,
        &[
            "use crate::ports::files::FileReader;",
            "use super::super::application::review::load_review;",
            "use crate::{\n    domain::link,\n    ports::analysis::FunctionScanner,\n};",
            "use crate::*;",
            "fn f() { crate::application::verify::check(); }",
        ],
        &[
            "use crate::domain::symbols::RustFn;\nuse super::symbols::contains_word;\nuse super::verdict::{Status, Verdict};",
        ],
    );
}

#[test]
fn ui_rule_flags_adapter_verification_and_filesystem_paths_including_groups() {
    check_rule(
        ui_rule,
        &[
            "use verify_core::files::FsFiles;",
            "use pr00fview_core::application::verify::check_contracts;",
            "use pr00fview_core::application::{review, verify};",
            "use pr00fview_core::{application::verify};",
            "use pr00fview_core::ports::{check, files};",
            "use std::fs::read_to_string;",
        ],
        &["use gpui::{App, div};\nuse pr00fview_core::application::review::{LineMark, Review};"],
    );
}

#[test]
fn ui_local_check_and_verify_bindings_are_not_flagged() {
    check_rule(
        ui_rule,
        &[],
        &[
            "fn check() -> bool { true }\nfn verify(check: bool) -> bool { let verify = check; verify }",
            "use crate::ui::verify;\nlet v = app::check(); self::verify(v);",
        ],
    );
}

#[test]
fn gpui_rule_flags_gpui_paths_only() {
    check_rule(
        gpui_rule,
        &[
            "use gpui::App;",
            "use gpui::{App, px};",
            "fn f() { gpui::px(1.0); }",
        ],
        &["let gpui = 1; fn gpui_like() -> u8 { gpui }"],
    );
}

// ---- Helpers with their own tests ----

/// A scratch directory under the system temp dir, removed on drop without following links.
#[cfg(unix)]
struct TempDir(PathBuf);

#[cfg(unix)]
impl TempDir {
    fn new(tag: &str) -> io::Result<Self> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let path = env::temp_dir().join(format!(
            "pr00fview-arch-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

#[cfg(unix)]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
#[test]
fn rust_files_do_not_follow_symlinks() -> io::Result<()> {
    let dir = TempDir::new("walk")?;
    fs::write(dir.0.join("a.rs"), "")?;
    std::os::unix::fs::symlink(&dir.0, dir.0.join("loop"))?;
    std::os::unix::fs::symlink(dir.0.join("a.rs"), dir.0.join("link.rs"))?;
    assert_eq!(rust_files(&dir.0)?, vec![dir.0.join("a.rs")]);
    Ok(())
}

#[test]
fn cargo_tree_output_names_only_packages_below_the_root() {
    let tree = "pr00fview-core v0.1.0 (/x)\nsmol v2.0.2\nsmol v2.0.2 (*)\ntempfile v3.27.0";
    assert_eq!(names_below_root(tree), ["smol", "tempfile"]);
    assert!(names_below_root("pr00fview-core v0.1.0 (/x)").is_empty());
}
