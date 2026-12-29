//! Composition root: parses the command line, wires the adapters into the use cases,
//! and opens the window. Holds no logic of its own.
// The terminal gets a copy marked as a console program: see `ci/package-windows.ps1`.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
mod agents;
mod cli;
mod command_wait;
mod commands;
mod language;
mod reading;
mod shell;
mod ui;

// Declared with a path: this file is the crate root, so they would otherwise sit beside it.
#[path = "main/dispatch.rs"]
mod dispatch;
#[path = "main/extensions.rs"]
mod extensions;
#[path = "main/highlighting.rs"]
mod highlighting;
#[path = "main/services.rs"]
mod services;
#[path = "main/statements.rs"]
mod statements;

use extensions::install_extension;
use pr00fview_core::{
    application::save::SaveError,
    ports::terminal::{Command, SavedList, TerminalHost},
};
use std::{
    path::{Path, PathBuf},
    process,
    sync::{Arc, Mutex},
    time::Duration,
};
use verify_core::{files::save_workspace_file, project_prefs, verify::Run};
// What only the test modules below reach through `super::*`.
#[cfg(test)]
pub(crate) use extensions::built_in_palettes;
#[cfg(test)]
use {
    highlighting::Switched,
    pr00fview_core::application::workspace::Target,
    statements::{
        accept_target_statement, accept_target_statements, baseline_key, check_target_statements,
        clear_target_statements, revoke_target_statement, undo_target_statements,
    },
    verify_core::{
        baseline::FsBaseline, external, files::ProjectFiles, highlight::SyntectHighlighter, verify,
    },
};

/// A run that takes longer is killed and every theorem fails.
const RUN_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Lines of Rust source colored before a file is shown; the window colors the rest afterwards.
/// A screenful and some margin: the file opens at its top.
const FIRST_SCREEN_LINES: usize = 120;

/// Saves a file of the open project inside it, and one opened on its own inside its folder.
fn save_document(
    root: Option<&Path>,
    path: &Path,
    opened: &str,
    edited: &str,
) -> Result<(), SaveError> {
    // A bare name has no folder to speak of until it is made absolute.
    let path = &std::path::absolute(path).map_err(SaveError::Write)?;
    let folder = root.filter(|root| path.starts_with(root)).or(path.parent());
    let folder = folder.ok_or_else(|| SaveError::Write(std::io::ErrorKind::NotFound.into()))?;
    save_workspace_file(folder, path, opened, edited)
}

/// Makes this window reachable by the files opened while it runs.
#[cfg(unix)]
fn instance(env: &verify_core::terminal::Env) -> Option<ui::Instance> {
    let (window, opened) = verify_core::instance::Window::listen(env)
        .map_err(|e| eprintln!("pr00fview: files will open in a new window: {e}"))
        .ok()?;
    let publish = std::rc::Rc::new(move |root: Option<&Path>, focused| {
        if let Err(e) = window.publish(root, focused) {
            eprintln!("pr00fview: this window cannot be found by new files: {e}");
        }
    });
    Some(ui::Instance { opened, publish })
}

/// Windows would need a named pipe limited to the user: every launch opens a window.
#[cfg(not(unix))]
fn instance(_: &verify_core::terminal::Env) -> Option<ui::Instance> {
    None
}

/// The last run, with the workspace root it ran in.
type LastRun = Arc<Mutex<Option<(PathBuf, Run)>>>;

fn main() {
    // The hidden mode that keeps the terminals running; the window starts it.
    if std::env::args_os()
        .skip(1)
        .eq([verify_core::terminal::SERVICE_ARGUMENT])
    {
        process::exit(match verify_core::terminal::serve_for_user() {
            Ok(()) => 0,
            Err(_) => 1,
        });
    }
    let mut args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let welcome_asked = cli::welcome(&mut args);
    let files = cli::files(&args, Path::is_file);
    let Some(mut mode) = files.map(cli::Mode::Open).or_else(|| cli::parse(args)) else {
        eprintln!("{}", cli::USAGE);
        process::exit(2);
    };
    match mode {
        cli::Mode::Help => return println!("{}", cli::USAGE),
        cli::Mode::Version => return println!("pr00fview {}", env!("CARGO_PKG_VERSION")),
        _ => {}
    }
    if let cli::Mode::Install(folder) = &mode {
        process::exit(install_extension(folder));
    }
    dispatch::agent_modes(&mode);
    let env: verify_core::terminal::Env = std::env::vars_os().collect();
    if let cli::Mode::Open(files) = &mut mode {
        for file in files.iter_mut() {
            if let Ok(real) = file.canonicalize() {
                *file = real;
            }
        }
        // A running window takes them: only what none took needs a new one.
        #[cfg(unix)]
        {
            *files = verify_core::instance::deliver(&env, files);
            if files.is_empty() {
                return;
            }
        }
    }
    if welcome_asked {
        ui::ask_how_to_personalize();
    }
    // Asked before anything is written, so that a first run still looks like one.
    if verify_core::preferences::first_run() {
        let welcome = pr00fview_core::domain::agent::WELCOME_PREFERENCE;
        if verify_core::preferences::save_preference(welcome, "pending").is_ok() {
            ui::ask_how_to_personalize();
        }
    }
    // The execution port takes an absolute workspace, including for a CLI-opened project.
    if let cli::Mode::Workspace(Some(root)) = &mut mode
        && let Ok(absolute) = std::path::absolute(&*root)
    {
        *root = absolute;
    }
    let open = match &mode {
        cli::Mode::Workspace(root) => root.as_deref(),
        _ => None,
    };
    let (services, palettes, icons) = services::wire(open);
    if let Ok(code) = verify_core::preferences::language() {
        language::Language::from_code(&code).select();
    }
    for problem in ui::set_palettes(palettes) {
        eprintln!("pr00fview: extension ignored: {problem}");
    }
    ui::load_preferences(verify_core::preferences::preference);
    let built_in = verify_core::icons::built_in();
    let shown = built_in
        .iter()
        .flat_map(|(_, set)| set.always_shown.clone());
    ui::set_always_shown(shown.collect());
    ui::set_file_icons(icons, built_in);
    ui::run(mode, services, terminals(), instance(&env));
}

/// The stored terminal list and its service.
fn terminals() -> (SavedList, Box<dyn TerminalHost>) {
    let (list, host) = verify_core::terminal::start_for_user();
    // With nothing listed the service is not asked, and the buttons of the declared
    // commands come from it.
    if list.sessions.is_empty() && verify_core::command_store::any() {
        host.send(Command::Connect);
    }
    (list, host)
}

/// The stored extension preferences of `root`, with the reasons part of them was ignored.
fn load_prefs(root: &Path) -> (ui::Prefs, Vec<String>) {
    let stored = project_prefs::load(root);
    let prefs = stored
        .settings
        .into_iter()
        .map(|(id, p)| (id, (p.mode, p.manual_files)))
        .collect();
    (prefs, stored.problems)
}

/// Why `provider`'s local tool is missing under the package `root`, if it is. Only looks for
/// `node_modules/.bin/<tool>`: never PATH, never a download, never a process.
fn tool_status(root: &Path, provider: &str) -> Option<String> {
    let tool = match provider {
        "vitest" => "vitest",
        "tla-ts" => "tla",
        _ => return None,
    };
    let bin = root.join("node_modules/.bin").join(tool);
    (!bin.exists()).then(|| {
        language::localize!(
            "falta {tool} local: no está en {}",
            "local {tool} not found: not in {}",
            bin.display()
        )
    })
}

/// Real server processes against a closing window. Here, at the composition root, because
/// the interface may touch neither files nor processes, its tests included.
#[cfg(all(test, target_os = "linux"))]
#[path = "main/server_processes.rs"]
mod server_processes;
/// What the tests in `ui` need from the outside world, so that `ui` itself stays free of the
/// filesystem and the adapters: a folder with a local launcher; a copy of the TypeScript sample
/// project in a
/// temporary directory, the real providers and the real per-project preference store over a
/// temporary configuration directory. Only T3 installs executable test doubles.
#[cfg(test)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[path = "main/t2_support.rs"]
mod t2_support;
#[cfg(test)]
#[path = "main/tests.rs"]
mod tests;
