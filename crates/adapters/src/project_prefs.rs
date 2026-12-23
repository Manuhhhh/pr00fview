//! Per-project extension preferences.
//!
//! Stored under the user configuration directory, never inside the project: the
//! checkout (including `.pr00fview/`) is untrusted data. One file per project,
//! named by the SHA-256 of its canonical root:
//!
//! ```text
//! pr00fview-project-prefs 1
//! root /canonical/project/root
//! vitest on
//! vitest file tests/odd.ts
//! tla off
//! ```
//!
//! `Off` winning over everything else is applied by the core; this only stores.
use crate::{preferences, sha256::sha256_hex};
use pr00fview_core::domain::panel::Mode;
use std::{
    collections::HashMap,
    fs, io,
    path::{Component, Path, PathBuf},
};

const HEADER: &str = "pr00fview-project-prefs 1";

/// Stored choice of one integration in one project.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProviderPrefs {
    pub mode: Mode,
    /// Workspace-relative files outside the conventions (meaningful for `On`).
    pub manual_files: Vec<PathBuf>,
}

/// Everything stored for a project, plus what could not be read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectPrefs {
    pub settings: HashMap<String, ProviderPrefs>,
    /// Human-readable reasons why part of the stored data was ignored.
    pub problems: Vec<String>,
}

impl ProjectPrefs {
    /// Preference of `provider`, defaulting to `Auto` with no manual files.
    pub fn get(&self, provider: &str) -> ProviderPrefs {
        self.settings.get(provider).cloned().unwrap_or_default()
    }
}

/// Loads the preferences of `root` from the user configuration. Never fails.
pub fn load(root: &Path) -> ProjectPrefs {
    match preferences::config_dir() {
        Ok(config) => load_in(&config, root),
        Err(e) => ProjectPrefs {
            problems: vec![format!("Project preferences unavailable: {e}")],
            ..ProjectPrefs::default()
        },
    }
}

/// Stores `prefs` for `provider`, keeping the other providers' entries.
pub fn save(root: &Path, provider: &str, prefs: &ProviderPrefs) -> io::Result<()> {
    save_in(&preferences::config_dir()?, root, provider, prefs)
}

/// Stores only the mode of `provider`, keeping its manual files.
pub fn set_mode(root: &Path, provider: &str, mode: Mode) -> io::Result<()> {
    set_mode_in(&preferences::config_dir()?, root, provider, mode)
}

pub fn load_in(config_dir: &Path, root: &Path) -> ProjectPrefs {
    let root = canonical(root);
    let path = file_path(config_dir, &root);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return ProjectPrefs::default(),
        Err(e) => {
            return ProjectPrefs {
                problems: vec![format!("Cannot read project preferences: {e}")],
                ..ProjectPrefs::default()
            };
        }
    };
    parse(&bytes, &root)
}

pub fn save_in(
    config_dir: &Path,
    root: &Path,
    provider: &str,
    prefs: &ProviderPrefs,
) -> io::Result<()> {
    if provider.is_empty() || provider.contains(char::is_whitespace) {
        return Err(invalid("Invalid provider id"));
    }
    for file in &prefs.manual_files {
        check_relative(file).map_err(|m| invalid(&m))?;
    }
    let root = canonical(root);
    let path = file_path(config_dir, &root);
    // What cannot be read is not replaced, and what is not understood is kept aside.
    let mut current = match fs::read(&path) {
        Ok(bytes) => parse(&bytes, &root),
        Err(e) if e.kind() == io::ErrorKind::NotFound => ProjectPrefs::default(),
        Err(e) => return Err(e),
    };
    if !current.problems.is_empty() {
        preferences::set_aside(&path)?;
    }
    current.settings.insert(provider.to_string(), prefs.clone());
    let root_text = root.to_str().filter(|t| !t.contains('\n'));
    let root_text = root_text.ok_or_else(|| invalid("Project path cannot be stored"))?;
    let mut out = format!("{HEADER}\nroot {root_text}\n");
    let mut ids: Vec<_> = current.settings.keys().collect();
    ids.sort();
    for id in ids {
        let p = &current.settings[id];
        let mode = match p.mode {
            Mode::Auto => "auto",
            Mode::On => "on",
            Mode::Off => "off",
        };
        out.push_str(&format!("{id} {mode}\n"));
        for file in &p.manual_files {
            let text = file
                .to_str()
                .filter(|t| !t.contains('\n'))
                .ok_or_else(|| invalid("Manual file path cannot be stored"))?;
            out.push_str(&format!("{id} file {text}\n"));
        }
    }
    preferences::write_atomic(&path, out.as_bytes())
}

pub fn set_mode_in(config_dir: &Path, root: &Path, provider: &str, mode: Mode) -> io::Result<()> {
    let mut prefs = load_in(config_dir, root).get(provider);
    prefs.mode = mode;
    save_in(config_dir, root, provider, &prefs)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.to_string())
}

fn canonical(root: &Path) -> PathBuf {
    fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

fn file_path(config_dir: &Path, root: &Path) -> PathBuf {
    let key = sha256_hex(root.as_os_str().as_encoded_bytes());
    config_dir
        .join("pr00fview/projects")
        .join(format!("{key}.txt"))
}

fn check_relative(path: &Path) -> Result<(), String> {
    let shown = path.display();
    if path.as_os_str().is_empty() {
        return Err("Empty manual file path".into());
    }
    if path.is_absolute() {
        return Err(format!(
            "Manual file {shown} must be relative to the project"
        ));
    }
    if path
        .components()
        .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(format!("Manual file {shown} must stay inside the project"));
    }
    Ok(())
}

fn parse(bytes: &[u8], root: &Path) -> ProjectPrefs {
    let mut out = ProjectPrefs::default();
    let problem = |out: &mut ProjectPrefs, m: String| out.problems.push(m);
    let Ok(text) = std::str::from_utf8(bytes) else {
        problem(
            &mut out,
            "Project preferences are not valid text; using defaults".into(),
        );
        return out;
    };
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        problem(
            &mut out,
            "Project preferences have an unknown format or version; using defaults".into(),
        );
        return out;
    }
    if lines.next().and_then(|l| l.strip_prefix("root ")) != root.to_str() {
        problem(
            &mut out,
            "Project preferences belong to another location; using defaults".into(),
        );
        return out;
    }
    for line in lines.filter(|l| !l.trim().is_empty()) {
        let mut parts = line.splitn(2, ' ');
        let (id, rest) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        if let Some(file) = rest.strip_prefix("file ") {
            match check_relative(Path::new(file)) {
                Ok(()) => out
                    .settings
                    .entry(id.to_string())
                    .or_default()
                    .manual_files
                    .push(PathBuf::from(file)),
                Err(m) => problem(&mut out, m),
            }
            continue;
        }
        let mode = match rest {
            "auto" => Mode::Auto,
            "on" => Mode::On,
            "off" => Mode::Off,
            _ => {
                problem(
                    &mut out,
                    format!("Ignored unrecognised preference line: {line}"),
                );
                continue;
            }
        };
        out.settings.entry(id.to_string()).or_default().mode = mode;
    }
    out
}
