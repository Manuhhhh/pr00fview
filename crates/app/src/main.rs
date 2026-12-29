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

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process,
    sync::{Arc, Mutex, PoisonError, RwLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use pr00fview_core::application::{
    review::load_review,
    save::SaveError,
    standing::{CacheNote, RunSummary},
    statements::{
        StatementCheck, accept_statement, accept_statements, check_statements, clear_statements,
        revoke_statement, undo_statements,
    },
    workspace::{Target, discover},
};
use pr00fview_core::{
    domain::{
        activation::{Activation, data_id},
        highlight::{LineSpans, fit},
        remote::extension_link,
    },
    ports::terminal::{Command, SavedList, TerminalHost},
    ports::{files::FileReader, highlight::Highlighter},
};
use verify_core::{
    baseline::FsBaseline,
    extension_releases, extension_repository, extension_watch, external,
    files::{FsFiles, ProjectFiles, save_workspace_file},
    highlight::{SyntectHighlighter, extensions_dir, install},
    lean::LeanScanner,
    native_lsp::{self, NativeTool},
    project_prefs,
    rust::RustScanner,
    verify::{self, CacheOutcome, Run, check_blocking_cached},
};

/// A run that takes longer is killed and every theorem fails.
const RUN_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Lines of Rust source colored before a file is shown; the window colors the rest afterwards.
/// A screenful and some margin: the file opens at its top.
const FIRST_SCREEN_LINES: usize = 120;

/// Colors only the first `lines` lines of any text but Lean statements, which are short. The
/// grammar state of that prefix is remembered, so coloring the whole file next costs only the
/// remaining lines.
/// Leaves a language uncolored while its native coloring is switched off.
struct Switched(Arc<dyn Highlighter + Send + Sync>);

/// The grammars in use, replaced as a whole when the installed extensions change.
struct Grammars(RwLock<Arc<SyntectHighlighter>>);

impl Grammars {
    /// Those of `off` are left out.
    fn new(off: BTreeSet<String>) -> Self {
        let first = SyntectHighlighter::without(extensions_dir(), off);
        Self(RwLock::new(Arc::new(first)))
    }

    fn current(&self) -> Arc<SyntectHighlighter> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Reads them again, and gives what puts them in use: the window calls it for the last
    /// ones it asked for. What is being colored meanwhile ends with the ones it began with.
    fn fresh(self: &Arc<Self>, off: BTreeSet<String>) -> Arc<dyn Fn() + Send + Sync> {
        let fresh = Arc::new(SyntectHighlighter::without(extensions_dir(), off));
        fresh.highlight("rs", "");
        let all = self.clone();
        Arc::new(move || {
            *all.0.write().unwrap_or_else(PoisonError::into_inner) = fresh.clone();
        })
    }
}

impl Highlighter for Grammars {
    fn highlight(&self, name: &str, text: &str) -> Vec<LineSpans> {
        self.current().highlight(name, text)
    }
}

impl Highlighter for Switched {
    fn highlight(&self, name: &str, text: &str) -> Vec<LineSpans> {
        if !ui::colored(name) {
            return text.lines().map(|_| Vec::new()).collect();
        }
        self.0.highlight(ui::read_as(name), text)
    }
}

struct TopOnly<'a> {
    inner: &'a dyn Highlighter,
    lines: usize,
}

impl Highlighter for TopOnly<'_> {
    fn highlight(&self, extension: &str, text: &str) -> Vec<LineSpans> {
        if extension == "lean" {
            return self.inner.highlight(extension, text);
        }
        let end = text
            .split_inclusive('\n')
            .take(self.lines)
            .map(str::len)
            .sum();
        self.inner.highlight(extension, &text[..end])
    }
}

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
    // No wildcard: a new mode must say whether AI off refuses it.
    let asks_agents = match mode {
        cli::Mode::Agents
        | cli::Mode::Tell(..)
        | cli::Mode::Spawn(..)
        | cli::Mode::Report(_)
        | cli::Mode::Wait
        | cli::Mode::Status(_)
        | cli::Mode::Close(_)
        | cli::Mode::TaskAdd { .. }
        | cli::Mode::TaskList(_)
        | cli::Mode::TaskDone(_)
        | cli::Mode::Command(_)
        | cli::Mode::Worktrees
        | cli::Mode::RemoveWorktree(_) => true,
        cli::Mode::Help
        | cli::Mode::Version
        | cli::Mode::Workspace(_)
        | cli::Mode::Files(_)
        | cli::Mode::Open(_)
        | cli::Mode::Install(_) => false,
    };
    if asks_agents && let Some(code) = agents::refused_without_ai() {
        process::exit(code);
    }
    match &mode {
        cli::Mode::Agents => process::exit(agents::list()),
        cli::Mode::Tell(to, text) => process::exit(agents::tell(*to, text)),
        cli::Mode::Spawn(branch, task, id) => process::exit(agents::spawn(branch, task, *id)),
        cli::Mode::Report(text) => process::exit(agents::report(text)),
        cli::Mode::Wait => process::exit(agents::wait()),
        cli::Mode::Status(target) => process::exit(agents::status(target.as_deref())),
        cli::Mode::Worktrees => process::exit(agents::worktree_list()),
        cli::Mode::RemoveWorktree(target) => process::exit(agents::worktree_remove(target)),
        cli::Mode::Close(target) => process::exit(agents::close(target.as_deref())),
        cli::Mode::TaskAdd {
            title,
            batch,
            branch,
            after,
        } => process::exit(agents::task_add(
            title,
            batch.as_deref(),
            branch.as_deref(),
            after,
        )),
        cli::Mode::TaskList(view) => process::exit(agents::task_list(view)),
        cli::Mode::TaskDone(id) => process::exit(agents::task_done(*id)),
        cli::Mode::Command(command) => process::exit(match command {
            cli::CommandMode::Set {
                label,
                command,
                overrides,
                kind,
                allow_args,
            } => agents::command_set(label, command, *overrides, *kind, *allow_args),
            cli::CommandMode::Run {
                label,
                wait,
                verbose,
                args,
            } => agents::command_run(label, *wait, *verbose, args),
            cli::CommandMode::Once {
                line,
                wait,
                verbose,
            } => agents::command_once(line, *wait, *verbose),
            cli::CommandMode::Stop(id) => agents::command_stop(*id),
            cli::CommandMode::List { all } => agents::command_list(*all),
        }),
        _ => {}
    }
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
    let (activation, _) = verify_core::activation::load(open);
    // Grammars load on the first review, on the background executor, not here.
    let grammars = Arc::new(Grammars::new(switched_off(&activation)));
    // Load the grammars while the window opens: the first file then waits less for them.
    // `OnceLock` makes a review that arrives meanwhile wait for the same load, not repeat it.
    let warm = grammars.clone();
    std::thread::spawn(move || {
        warm.highlight("rs", "");
    });
    let colors = Arc::new(Switched(grammars.clone()));
    let typing_colors = colors.clone();
    let last: LastRun = Arc::default();
    let (verify_last, refresh_last) = (last.clone(), last);
    // One list for all the reloads: closing the window ends every program of it.
    let processes = external::ServerProcesses::default();
    let extensions = load_extensions(&processes, &activation);
    let services = ui::Services {
        external: extensions.external,
        execution: extensions.execution,
        extensions: Some(ui::ExtensionSource {
            seen: extensions.stamp,
            off: extensions.off,
            stamp: Arc::new(extension_stamp),
            load: Arc::new(move |activation| {
                let mut loaded = load_extensions(&processes, activation);
                loaded.grammars = Some(grammars.fresh(loaded.off.clone()));
                loaded
            }),
        }),
        providers: Arc::new(vec![
            Box::new(verify_core::vitest::Vitest),
            Box::new(verify_core::tla::TlaTs),
            Box::new(verify_core::rust_tests::RustTests),
            Box::new(verify_core::blood_contracts::BloodEffects),
            Box::new(verify_core::blood_contracts::BloodRefinements),
            Box::new(verify_core::blood_tests::BloodTests),
            Box::new(verify_core::bun::Bun),
        ]),
        load_prefs: Arc::new(load_prefs),
        updates: Some(ui::Updates {
            check: Arc::new(|| verify_core::update::check(env!("CARGO_PKG_VERSION"))),
            install: Arc::new(verify_core::update::install),
        }),
        activation: Some(ui::Activations {
            load: Arc::new(verify_core::activation::load),
            set: Arc::new(verify_core::activation::set),
        }),
        save_prefs: Arc::new(|root, provider, mode, manual| {
            project_prefs::save(
                root,
                provider,
                &project_prefs::ProviderPrefs {
                    mode,
                    manual_files: manual.to_vec(),
                },
            )
        }),
        tool_status: Arc::new(tool_status),
        read_text: Arc::new(|root, rel| ProjectFiles::new(root).read(rel)),
        save_language: verify_core::preferences::save_language,
        save_preference: verify_core::preferences::save_preference,
        worker_instructions: verify_core::terminal::agents::worker_instructions,
        orchestrator_instructions: verify_core::terminal::agents::orchestrator_instructions,
        save_prompt: verify_core::terminal::agents::save_task,
        tasks: verify_core::task_list::load,
        ai_choices: verify_core::preferences::ai_choices,
        installed: verify_core::terminal::agents::installed,
        profiles: verify_core::profiles::load,
        profiles_file: verify_core::profiles::file,
        default_profile: verify_core::profiles::default_name,
        edit_profiles: |change| {
            use verify_core::profiles::Failed;
            match verify_core::profiles::edit(change) {
                Ok(stored) => Ok((stored.profiles, stored.default)),
                Err(Failed::Refused(why)) => Err(ui::EditFailure::Refused(why)),
                Err(Failed::Io(e)) => Err(ui::EditFailure::Io(e)),
            }
        },
        agent_models: verify_core::terminal::agent_models,
        media: Arc::new(verify_core::media::LocalMedia::default()),
        pictures: Arc::new(verify_core::picture::LocalPictures),
        sounds: Arc::new(verify_core::sound::LocalSounds),
        recent: Arc::new(verify_core::recent::UserRecent::for_user()),
        drafts: Arc::new(verify_core::drafts::UserDrafts::for_user()),
        notes: Arc::new(verify_core::notes::UserNotes::for_user()),
        navigation: Arc::new(verify_core::navigation::Project),
        git: Arc::new(verify_core::navigation::Project),
        git_write: Arc::new(verify_core::navigation::Project),
        worktrees: Arc::new(verify_core::navigation::Project),
        pulls: Arc::new(verify_core::github::GitHub::default()),
        explorer: Arc::new(verify_core::explorer::LocalExplorer),
        declarations: verify_core::lean::scan,
        functions: verify_core::rust::parse_functions,
        explain: |text| verify_core::reading::parse_reading(text).map(reading::describe),
        markdown: verify_core::markdown::parse,
        past_sessions: verify_core::claude_sessions::for_user,
        save_attachment: verify_core::attachments::save,
        discover: Arc::new(|root| match discover(&FsFiles, root) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && root.is_dir() => Ok(Vec::new()),
            result => result,
        }),
        load: Arc::new({
            let colors = colors.clone();
            move |target| load_review(&FsFiles, &RustScanner, &LeanScanner, &*colors, target)
        }),
        load_first: Arc::new(move |target| {
            let top = TopOnly {
                inner: &*colors,
                lines: FIRST_SCREEN_LINES,
            };
            load_review(&FsFiles, &RustScanner, &LeanScanner, &top, target)
        }),
        availability: Arc::new(verify::missing),
        verify: Arc::new(move |root| {
            let run = check_blocking_cached(root, Some(RUN_TIMEOUT));
            let summary = RunSummary {
                finished_at: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs()),
                cache: match run.cache_outcome() {
                    CacheOutcome::Hit => CacheNote::Hit,
                    CacheOutcome::Miss => CacheNote::Miss,
                    CacheOutcome::Disabled(why) => CacheNote::Disabled(why.clone()),
                },
                error: run.diagnostics.error.clone(),
            };
            let verdicts = run.verdicts_at(root);
            *verify_last.lock().unwrap_or_else(PoisonError::into_inner) =
                Some((root.to_path_buf(), run));
            ui::Verification { verdicts, summary }
        }),
        refresh: Arc::new(move |root| {
            let last = refresh_last.lock().unwrap_or_else(PoisonError::into_inner);
            match &*last {
                Some((ran_in, run)) if ran_in == root => Some(run.verdicts_at(root)),
                _ => None,
            }
        }),
        read_disk: Arc::new(|path| std::fs::read_to_string(path)),
        save: Arc::new(save_document),
        highlight: Arc::new(move |extension, text| {
            fit(text, typing_colors.highlight(extension, text))
        }),
        statements: ui::StatementServices {
            check: Arc::new(check_target_statements),
            accept: Arc::new(accept_target_statements),
            accept_one: Arc::new(accept_target_statement),
            undo: Arc::new(undo_target_statements),
            revoke_one: Arc::new(revoke_target_statement),
            clear_all: Arc::new(clear_target_statements),
        },
    };
    if let Ok(code) = verify_core::preferences::language() {
        language::Language::from_code(&code).select();
    }
    for problem in ui::set_palettes(extensions.palettes) {
        eprintln!("pr00fview: extension ignored: {problem}");
    }
    ui::load_preferences(verify_core::preferences::preference);
    let built_in = verify_core::icons::built_in();
    let shown = built_in
        .iter()
        .flat_map(|(_, set)| set.always_shown.clone());
    ui::set_always_shown(shown.collect());
    ui::set_file_icons(extensions.icons, built_in);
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

/// The baseline key of a target: its Rust path relative to the workspace root.
fn baseline_key(root: &Path, target: &Target) -> Result<PathBuf, String> {
    target
        .rust
        .strip_prefix(root)
        .map(Path::to_path_buf)
        .map_err(|_| format!("{} is outside the workspace", target.rust.display()))
}

/// Compares the target's theorem statements with the ones accepted in `root`.
fn check_target_statements(root: &Path, target: &Target) -> Result<StatementCheck, String> {
    let key = baseline_key(root, target)?;
    check_statements(&FsFiles, &LeanScanner, &FsBaseline::new(root), target, &key)
}

/// Stores `check`'s snapshot as the accepted statements of the target.
fn accept_target_statements(
    root: &Path,
    target: &Target,
    check: &StatementCheck,
) -> Result<(), String> {
    let key = baseline_key(root, target)?;
    accept_statements(&FsBaseline::new(root), &key, check)
}

/// Stores only `name` from `check`, unless the baseline changed since the check.
fn accept_target_statement(
    root: &Path,
    target: &Target,
    check: &StatementCheck,
    name: &str,
) -> Result<(), String> {
    let key = baseline_key(root, target)?;
    accept_statement(&FsBaseline::new(root), &key, check, name)
}

/// Takes only `name` out of the accepted statements, unless the baseline changed since the check.
fn revoke_target_statement(
    root: &Path,
    target: &Target,
    check: &StatementCheck,
    name: &str,
) -> Result<(), String> {
    let key = baseline_key(root, target)?;
    revoke_statement(&FsBaseline::new(root), &key, check, name)
}

/// Removes every accepted statement of the target, unless the baseline changed since the check.
fn clear_target_statements(
    root: &Path,
    target: &Target,
    check: &StatementCheck,
) -> Result<(), String> {
    let key = baseline_key(root, target)?;
    clear_statements(&FsBaseline::new(root), &key, check)
}

/// Restores the statements accepted before the last acceptance of the target (one level).
fn undo_target_statements(root: &Path, target: &Target) -> Result<(), String> {
    let key = baseline_key(root, target)?;
    undo_statements(&FsBaseline::new(root), &key)
}

/// What the folders of the installed extensions hold now.
fn extension_stamp() -> extension_watch::Stamp {
    let places = [extensions_dir(), external::directory().ok()];
    extension_watch::stamp(&places.into_iter().flatten().collect::<Vec<_>>())
}

/// The folders of the data extensions that are not on.
fn switched_off(activation: &Activation) -> BTreeSet<String> {
    let packs = verify_core::appearance::installed(extensions_dir().as_deref());
    let folders = packs.into_iter().map(|p| p.folder);
    folders
        .filter(|folder| !activation.active(&data_id(folder)))
        .collect()
}

/// Everything the installed extensions bring, but their grammars. Runs nothing from them.
fn load_extensions(
    processes: &external::ServerProcesses,
    activation: &Activation,
) -> ui::LoadedExtensions {
    // Taken first: what changes while the rest is read counts as a change.
    let stamp = extension_stamp();
    let (dir, off) = (extensions_dir(), switched_off(activation));
    let added = installed_providers();
    let (palettes, mut problems) = verify_core::palettes::all_without(dir.as_deref(), &off);
    let (mut icons, more) = verify_core::icons::load_without(dir.as_deref(), &off);
    problems.extend(more);
    for folder in [external::directory().ok(), dir] {
        let (logos, more) = verify_core::icons::logos(folder.as_deref());
        icons.logos.extend(logos);
        // A file of icons that cannot be read was told above.
        let told = |problem: &String| problems.contains(problem);
        let more: Vec<_> = more.into_iter().filter(|p| !told(p)).collect();
        problems.extend(more);
    }
    for problem in problems {
        eprintln!("pr00fview: extension ignored: {problem}");
    }
    ui::LoadedExtensions {
        stamp,
        off: off.clone(),
        external: ui::External {
            natives: native_extensions(),
            appearances: appearance_extensions(),
            actions: verify_core::actions::built_in(),
            add: Arc::new(add_extension),
            fetch_link: Arc::new(|link| {
                let found = extension_repository::fetch(link)?;
                Ok((
                    found.offer()?,
                    Arc::new(move || found.install(&add_extension)),
                ))
            }),
            check_releases: Arc::new(extension_releases::check),
            install_release: Arc::new(extension_releases::install),
            uninstall: Arc::new({
                move |folder| {
                    let dir = extensions_dir().ok_or(std::io::ErrorKind::NotFound)?;
                    verify_core::appearance::uninstall(&dir, folder)?;
                    Ok(verify_core::palettes::all_without(Some(&dir), &off).0)
                }
            }),
            ..external_services(added.clone(), processes.clone())
        },
        execution: Some(Arc::new(external::Runs::new(
            added,
            Arc::new(verify_core::execution::LocalExecution),
        ))),
        palettes,
        icons,
        grammars: None,
    }
}

/// The installed extensions of data, which can only be removed.
fn appearance_extensions() -> Vec<ui::AppearanceInfo> {
    verify_core::appearance::installed(extensions_dir().as_deref())
        .into_iter()
        .map(|p| ui::AppearanceInfo {
            folder: p.folder,
            palettes: p.palettes,
            icons: p.icons,
            coloring: p.coloring,
            actions: p.actions,
        })
        .collect()
}

/// What ships with Pr00fview, from the manifests compiled into it.
fn native_extensions() -> Vec<ui::NativeInfo> {
    external::natives()
        .into_iter()
        .map(|n| ui::NativeInfo {
            id: n.id,
            name: n.name,
            category: n.category,
            suffixes: n.suffixes,
        })
        .collect()
}

/// The providers installed by the user. Listing them runs nothing from them.
fn installed_providers() -> Arc<Vec<external::Installed>> {
    let (installed, problems) = match external::directory() {
        Ok(directory) => external::installed(&directory),
        Err(_) => Default::default(),
    };
    for problem in problems {
        eprintln!("pr00fview: ignored extension: {problem}");
    }
    Arc::new(installed)
}

/// What the interface needs to list, allow and start them.
fn external_services(
    installed: Arc<Vec<external::Installed>>,
    processes: external::ServerProcesses,
) -> ui::External {
    let names = installed
        .iter()
        .filter(|i| i.category.is_some())
        .map(|i| (i.id.clone(), i.name.clone()))
        .collect();
    let runners = installed.iter().filter(|i| i.runs);
    let runners = runners.map(|i| i.id.clone()).collect();
    let mut linters: Vec<ui::LinterInfo> = installed
        .iter()
        .filter(|i| i.is_linter())
        .map(|i| ui::LinterInfo {
            id: i.id.clone(),
            name: i.name.clone(),
            suffixes: i.suffixes().to_vec(),
        })
        .collect();
    let mut servers: Vec<ui::ServerInfo> = installed
        .iter()
        .filter(|i| i.language.is_some())
        .map(|i| ui::ServerInfo {
            id: i.id.clone(),
            name: i.name.clone(),
            suffixes: i.suffixes().to_vec(),
        })
        .collect();
    let viewers = installed
        .iter()
        .filter(|i| i.viewer)
        .map(|i| ui::ViewerInfo {
            id: i.id.clone(),
            name: i.name.clone(),
            suffixes: i.suffixes().to_vec(),
        })
        .collect();
    let shipped = external::natives().into_iter();
    let shipped = shipped.filter_map(|n| Some((n.id, n.name, n.panel?, Vec::new(), (false, true))));
    let added = installed.iter();
    let added = added.filter_map(|i| {
        let (panel, creates) = (i.panel.clone()?, i.creates.clone());
        Some((
            i.id.clone(),
            i.name.clone(),
            panel,
            creates,
            (i.header, false),
        ))
    });
    let panels = shipped
        .chain(added)
        .map(
            |(id, name, icon, creates, (header, built_in))| ui::PanelInfo {
                id,
                name,
                icon,
                creates,
                header,
                built_in,
            },
        )
        .collect();
    // An installed program keeps its id: the built-in tool of that id steps aside.
    let free = |tools: &'static [NativeTool]| -> Vec<&'static NativeTool> {
        let free = |n: &&NativeTool| installed.iter().all(|i| i.id != n.id);
        tools.iter().filter(free).collect()
    };
    let (launched, checking) = (free(&native_lsp::SERVERS), free(&native_lsp::LINTERS));
    let suffixes = |n: &NativeTool| n.suffixes.iter().map(|&s| s.to_owned()).collect();
    servers.extend(launched.iter().map(|n| ui::ServerInfo {
        id: n.id.into(),
        name: n.name.into(),
        suffixes: suffixes(n),
    }));
    linters.extend(checking.iter().map(|n| ui::LinterInfo {
        id: n.id.into(),
        name: n.name.into(),
        suffixes: suffixes(n),
    }));
    let natives = Arc::new([launched.clone(), checking.clone()].concat());
    let (linting, serving) = (installed.clone(), installed.clone());
    let killing = processes.clone();
    let (opening, started) = (installed.clone(), processes.clone());
    let (bound, checked, granted) = (installed.clone(), installed.clone(), installed);
    let bundled = natives.iter().map(|n| n.id.to_owned()).collect();
    let (looked, known, allowing) = (natives.clone(), natives.clone(), natives.clone());
    ui::External {
        natives: Vec::new(),
        actions: Vec::new(),
        names,
        runners,
        linters,
        servers,
        bundled,
        missing: Arc::new(move |root| {
            let path = native_lsp::search_path();
            looked
                .iter()
                .filter(|n| n.find(root, path.as_deref()).is_none())
                .map(|n| (n.id.to_owned(), n.install_command()))
                .collect()
        }),
        install: Arc::new(move |root, id| {
            known
                .iter()
                .find(|n| n.id == id)
                .ok_or(std::io::ErrorKind::NotFound)?
                .install(root)
        }),
        serve: Arc::new(move |root| {
            let grants = external::grants(root);
            let grant = |id: &str| grants.get(id).map(String::as_str);
            serving
                .iter()
                .filter_map(|i| external::bind_server(i, root, grant(&i.id), &processes))
                .chain(
                    launched
                        .iter()
                        .map(|n| n.bind(root, grant(n.id), &processes)),
                )
                .collect()
        }),
        panels,
        viewers,
        panel: Arc::new(move |root, id, file| {
            if id == verify_core::sql::ID {
                return verify_core::sql::program(root);
            }
            let (root, found) = (root?, opening.iter().find(|i| i.id == id)?);
            let grants = external::grants(root);
            let grant = grants.get(id).map(String::as_str);
            match file {
                Some(path) => external::bind_viewer(found, root, path, grant, &started),
                None => external::bind_panel(found, root, grant, &started),
            }
        }),
        kill_servers: Arc::new(move || killing.kill_all()),
        lint: Arc::new(move |root| {
            let grants = external::grants(root);
            let grant = |id: &str| grants.get(id).map(String::as_str);
            linting
                .iter()
                .filter_map(|i| external::bind_linter(i, root, grant(&i.id)))
                .chain(checking.iter().map(|n| n.bind_linter(root, grant(n.id))))
                .collect()
        }),
        bind: Arc::new(move |root, cancel| {
            let grants = external::grants(root);
            bound
                .iter()
                .filter_map(|i| {
                    let grant = grants.get(&i.id).map(String::as_str);
                    external::bind(i, root, grant, cancel.clone())
                })
                .collect()
        }),
        allowed: Arc::new(move |root| {
            let grants = external::grants(root);
            let path = native_lsp::search_path();
            let native = natives.iter().filter(|n| {
                grants.get(n.id).is_some_and(|grant| {
                    n.find(root, path.as_deref())
                        .and_then(|program| n.digest(&program).ok())
                        .as_ref()
                        == Some(grant)
                })
            });
            checked
                .iter()
                .filter(|i| {
                    let grant = grants.get(&i.id).map(String::as_str);
                    external::permits(i, grant).unwrap_or(false)
                })
                .map(|i| i.id.clone())
                .chain(native.map(|n| n.id.to_owned()))
                .collect()
        }),
        allow: Arc::new(move |root, id, allow| {
            let native = allowing.iter().find(|n| n.id == id && allow);
            let grant = match native {
                Some(n) => {
                    let path = native_lsp::search_path();
                    let program = n
                        .find(root, path.as_deref())
                        .ok_or(std::io::ErrorKind::NotFound)?;
                    Some(n.digest(&program)?)
                }
                None => granted
                    .iter()
                    .find(|i| i.id == id && allow)
                    .map(|_| external::ALLOWED.to_owned()),
            };
            external::set_grant(root, id, grant.as_deref())
        }),
        trust: Arc::new(verify_core::trust::answer),
        remember_trust: Arc::new(verify_core::trust::remember),
        ..ui::External::default()
    }
}

/// Copies the extension in `folder` where its kind lives. Runs nothing from it.
fn add_extension(folder: &std::path::Path) -> std::io::Result<PathBuf> {
    let installed = if folder.join(external::MANIFEST).exists() {
        external::install(folder, &external::directory()?)?
    } else {
        let dir = extensions_dir().ok_or_else(|| {
            std::io::Error::other("cannot find the extensions directory; set PR00FVIEW_EXTENSIONS")
        })?;
        install(folder, &dir)?
    };
    // One that was there before may have come from a repository.
    if let Err(e) = extension_releases::forget(&installed) {
        eprintln!("pr00fview: the releases of the extensions cannot be read: {e}");
    }
    Ok(installed)
}

/// `pr00fview --install <folder or link>`: the exit code, with errors on stderr. A folder that
/// exists is never read as a link.
fn install_extension(folder: &std::path::Path) -> i32 {
    let link = folder.to_str().filter(|_| !folder.exists());
    let done = match link.and_then(extension_link) {
        Some(link) => extension_repository::install(&link, &add_extension),
        None if link.is_some_and(|text| text.contains("://")) => Err(std::io::Error::other(
            "not a link to a GitHub repository or to one of its folders",
        )),
        None => add_extension(folder).map(|installed| vec![installed]),
    };
    match done {
        Ok(installed) => {
            for one in installed {
                println!("Installed {}", one.display());
            }
            0
        }
        Err(e) => {
            eprintln!("pr00fview: cannot install {}: {e}", folder.display());
            1
        }
    }
}

/// The built-in themes, for the interface tests: only this module reaches the adapters.
#[cfg(test)]
pub(crate) fn built_in_palettes() -> (Vec<pr00fview_core::domain::palette::Palette>, Vec<String>) {
    verify_core::palettes::all(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use verify::{LEAN_SPEC, REQUIRED, RUST_SOURCE};

    #[test]
    fn a_file_outside_the_project_is_saved_in_its_own_folder() {
        let dir = std::env::temp_dir().join(format!("pr00fview-loose-{}", process::id()));
        let (root, outside) = (dir.join("project"), dir.join("other"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let (inside, loose) = (root.join("a.txt"), outside.join("b.txt"));
        for file in [&inside, &loose] {
            std::fs::write(file, "old").unwrap();
        }
        let saved = [
            save_document(Some(&root), &inside, "old", "new"),
            save_document(Some(&root), &loose, "old", "new"),
            save_document(None, &loose, "new", "newer"),
        ];
        let read = |file| std::fs::read_to_string(file).unwrap();
        let found = (read(&inside), read(&loose));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(saved.iter().all(Result::is_ok), "{saved:?}");
        assert_eq!(found, ("new".into(), "newer".into()));
    }

    #[test]
    fn a_file_named_without_a_folder_is_saved_where_it_is() {
        // A bare name is relative to the working folder, which a test must not change.
        let name = format!("pr00fview-bare-{}.txt", process::id());
        let file = Path::new(&name);
        std::fs::write(file, "old").unwrap();
        let saved = save_document(None, file, "old", "new");
        let found = std::fs::read_to_string(file);
        std::fs::remove_file(file).unwrap();
        assert!(saved.is_ok(), "{saved:?}");
        assert_eq!(found.unwrap(), "new");
    }

    #[test]
    fn verification_needs_the_four_inputs_and_the_toolchain() {
        assert_eq!(
            REQUIRED,
            [
                "src/sim/grid_index.rs",
                "verification/GridBounds.lean",
                "verification/check.sh",
                "verification/extract.sh",
                ".aeneas"
            ]
        );
    }

    /// The colors Settings offers to replace are the ones the built-in theme really emits.
    #[test]
    fn switched_off_rust_coloring_leaves_rust_plain_and_lean_colored() {
        // The switches belong to the process and other tests move them, so another runs.
        if std::env::var_os("PR00FVIEW_COLORING_TEST").is_none() {
            let name = "tests::switched_off_rust_coloring_leaves_rust_plain_and_lean_colored";
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name])
                .env("PR00FVIEW_COLORING_TEST", "1")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{said}");
            return;
        }
        let colors = Switched(Arc::new(SyntectHighlighter::new(None)));
        let colored = |name, text| colors.highlight(name, text).iter().any(|l| !l.is_empty());
        assert!(colored("a.rs", "fn a() {}"));
        ui::set_coloring("rust", false);
        assert!(!colored("a.rs", "fn a() {}"));
        assert!(colored("a.lean", "theorem a : True := trivial"));
        ui::set_coloring("rust", true);

        // A page is a template only while Angular is on, and never plain text.
        let (page, bound) = ("a.html", "<a *ngIf=\"b()\">c</a>");
        let template = colors.highlight(page, bound);
        assert_eq!(template, colors.highlight("a.component.html", bound));
        ui::set_coloring("angular", false);
        assert!(colored(page, bound) && colors.highlight(page, bound) != template);
        ui::set_coloring("typescript", false);
        assert!(!colored("a.ts", "let a = 1") && colored("a.jsx", "let a = 1"));
        // JavaScript never depended on it, and keeps its colors.
        for name in ["a.js", "a.mjs", "a.cjs", "a.mts", "a.cts"] {
            assert!(colored(name, "let a = 1"), "{name}");
        }
    }

    #[test]
    fn every_built_in_syntax_color_can_be_chosen() {
        use ui::{SYNTAX, SYNTAX_PLAIN};
        let code = "#[derive(Debug)]\n/// Doc\nfn f<'a, T: Clone>(x: &'a T) -> u8 {\n\
                    let s = \"a\\n\"; let c = 'x'; self.y = 1 + 2.5; // end\n\
                    match x { Some(v) if !v => true, _ => panic!(\"{}\", MAX) }\n}\n";
        let spans = SyntectHighlighter::new(None).highlight("rs", code);
        let offered = |c: u32| c == SYNTAX_PLAIN || SYNTAX.iter().any(|(_, o)| *o == c);
        let colors: Vec<u32> = spans
            .into_iter()
            .flatten()
            .filter_map(|s| s.color)
            .collect();
        assert!(colors.len() > 10);
        for color in colors {
            assert!(offered(color), "{color:06x}");
        }
    }

    fn statement_target(root: &Path) -> Target {
        Target {
            rust: root.join("src/a.rs"),
            lean: vec![root.join("verification/Spec.lean")],
            module: "a".into(),
        }
    }

    #[test]
    fn statements_are_checked_accepted_and_rechecked_through_the_baseline() {
        use pr00fview_core::domain::statement::StatementState;

        let root = std::env::temp_dir().join(format!("pr00fview-stmts-{}", process::id()));
        std::fs::create_dir_all(root.join("verification")).unwrap();
        let lean = root.join("verification/Spec.lean");
        std::fs::write(&lean, "theorem t : 1 = 1 := by rfl\n").unwrap();
        let target = statement_target(&root);
        let states =
            |root: &Path| check_target_statements(root, &target).map(|c| c.report.theorems);
        let before = states(&root);
        let check = check_target_statements(&root, &target).unwrap();
        let accepted = accept_target_statements(&root, &target, &check);
        let after = states(&root);
        std::fs::write(&lean, "theorem t : 1 = 2 := by rfl\n").unwrap();
        let edited = states(&root);
        let second = check_target_statements(&root, &target).unwrap();
        let accepted_again = accept_target_statements(&root, &target, &second);
        let reaccepted = states(&root);
        let undone = undo_target_statements(&root, &target);
        let after_undo = states(&root);
        let undone_again = undo_target_statements(&root, &target);
        let outside = check_target_statements(&root.join("elsewhere"), &target);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(before, Ok(vec![StatementState::NoBaseline]));
        assert_eq!(accepted, Ok(()));
        assert_eq!(after, Ok(vec![StatementState::Unchanged]));
        assert_eq!(edited, Ok(vec![StatementState::Changed]));
        assert!(!check.can_undo && second.can_undo);
        assert_eq!(accepted_again, Ok(()));
        assert_eq!(reaccepted, Ok(vec![StatementState::Unchanged]));
        assert_eq!(undone, Ok(()));
        assert_eq!(after_undo, Ok(vec![StatementState::Changed]));
        assert!(undone_again.unwrap_err().contains("nothing to undo"));
        assert!(outside.unwrap_err().contains("outside the workspace"));
    }

    #[test]
    fn one_theorem_is_accepted_through_the_baseline_and_a_stale_check_is_refused() {
        use pr00fview_core::domain::statement::StatementState;

        let root = std::env::temp_dir().join(format!("pr00fview-one-{}", process::id()));
        std::fs::create_dir_all(root.join("verification")).unwrap();
        let lean = root.join("verification/Spec.lean");
        std::fs::write(
            &lean,
            "theorem a : 1 = 1 := by rfl\ntheorem b : 2 = 2 := by rfl\n",
        )
        .unwrap();
        let target = statement_target(&root);
        let first = check_target_statements(&root, &target).unwrap();
        let stale = first.clone();
        let accepted = accept_target_statement(&root, &target, &first, "a");
        let after = check_target_statements(&root, &target).map(|c| c.report.theorems);
        let refused = accept_target_statement(&root, &target, &stale, "b");
        let unchanged = check_target_statements(&root, &target).map(|c| c.report.theorems);
        let outside = accept_target_statement(&root.join("elsewhere"), &target, &first, "a");
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(accepted, Ok(()));
        assert_eq!(
            after,
            Ok(vec![StatementState::Unchanged, StatementState::New])
        );
        assert!(refused.unwrap_err().contains("la base cambió"));
        assert_eq!(unchanged, after);
        assert!(outside.unwrap_err().contains("outside the workspace"));
    }

    #[test]
    fn acceptances_are_revoked_and_cleared_through_the_baseline_and_undone() {
        use pr00fview_core::domain::statement::StatementState::{New, NoBaseline, Unchanged};

        let root = std::env::temp_dir().join(format!("pr00fview-revoke-{}", process::id()));
        std::fs::create_dir_all(root.join("verification")).unwrap();
        std::fs::write(
            root.join("verification/Spec.lean"),
            "theorem a : 1 = 1 := by rfl\ntheorem b : 2 = 2 := by rfl\n",
        )
        .unwrap();
        let target = statement_target(&root);
        let check = |root: &Path| check_target_statements(root, &target).unwrap();
        let states = |root: &Path| check(root).report.theorems;
        accept_target_statements(&root, &target, &check(&root)).unwrap();
        let both = states(&root);
        let stale = check(&root);
        let revoked = revoke_target_statement(&root, &target, &stale, "a");
        let after_revoke = states(&root);
        let refused = revoke_target_statement(&root, &target, &stale, "b");
        let undone_revoke = undo_target_statements(&root, &target);
        let after_undo = states(&root);
        let cleared = clear_target_statements(&root, &target, &check(&root));
        let after_clear = check(&root);
        let undone_clear = undo_target_statements(&root, &target);
        let after_undo_clear = states(&root);
        let cleared_again = clear_target_statements(&root, &target, &check(&root));
        let none_left = {
            undo_target_statements(&root, &target).unwrap();
            // Back to no baseline: clearing is an error.
            let first = FsBaseline::new(&root);
            let key = baseline_key(&root, &target).unwrap();
            pr00fview_core::ports::statements::StatementBaseline::clear(&first, &key).unwrap();
            clear_target_statements(&root, &target, &check(&root))
        };
        let outside = revoke_target_statement(&root.join("elsewhere"), &target, &stale, "a");
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(both, vec![Unchanged, Unchanged]);
        assert_eq!(revoked, Ok(()));
        assert_eq!(after_revoke, vec![New, Unchanged]);
        assert!(refused.unwrap_err().contains("la base cambió"));
        assert_eq!(undone_revoke, Ok(()));
        assert_eq!(after_undo, vec![Unchanged, Unchanged]);
        assert_eq!(cleared, Ok(()));
        assert_eq!(after_clear.report.theorems, vec![NoBaseline, NoBaseline]);
        assert!(after_clear.can_undo && after_clear.baseline.is_none());
        assert_eq!(undone_clear, Ok(()));
        assert_eq!(after_undo_clear, vec![Unchanged, Unchanged]);
        assert_eq!(cleared_again, Ok(()));
        assert_eq!(none_left.unwrap_err(), "no hay aceptaciones que quitar");
        assert!(outside.unwrap_err().contains("outside the workspace"));
    }

    #[test]
    fn availability_names_the_first_missing_item_in_a_disposable_root() {
        let root = std::env::temp_dir().join(format!("pr00fview-avail-{}", process::id()));
        std::fs::create_dir_all(root.join("src/sim")).unwrap();
        std::fs::write(root.join(RUST_SOURCE), "").unwrap();
        let missing = verify::missing(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(missing.as_deref(), Some(LEAN_SPEC));
    }
}

/// What the TypeScript acceptance tests in `ui` need from the outside world, so that `ui` itself
/// stays free of the filesystem and the adapters: a copy of the TypeScript sample project in a
/// temporary directory, the real providers and the real per-project preference store over a
/// temporary configuration directory. Only T3 installs executable test doubles.
#[cfg(test)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod t2_support {
    use super::*;
    use pr00fview_core::domain::panel::Mode;
    use std::sync::atomic::{AtomicU32, Ordering};
    use verify_core::project_prefs::ProviderPrefs;

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    /// A copy of the T0 sample project and a configuration directory, both in a fresh temp
    /// directory that is removed on drop.
    pub(crate) struct Example {
        base: PathBuf,
    }

    impl Example {
        pub(crate) fn new() -> Self {
            let n = COUNTER.fetch_add(1, Ordering::SeqCst);
            let base = std::env::temp_dir().join(format!(
                "pr00fview-t2-acceptance-{}-{n}",
                std::process::id()
            ));
            let sample = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../adapters/tests/fixtures/typescript-t0/project");
            #[cfg_attr(not(unix), allow(unused_mut))]
            let mut folder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
            folder.create(&base).unwrap();
            copy_tree(&sample, &base.join("project"));
            std::fs::create_dir_all(base.join("config")).unwrap();
            Self { base }
        }

        pub(crate) fn root(&self) -> PathBuf {
            self.base.join("project")
        }

        fn config(&self) -> PathBuf {
            self.base.join("config")
        }

        /// Every file of the copy, relative to its root (walked here, not listed by `git`).
        pub(crate) fn files(&self) -> Vec<PathBuf> {
            let mut found = Vec::new();
            walk(&self.root(), Path::new(""), &mut found);
            found.sort();
            found
        }

        pub(crate) fn read(&self, rel: &str) -> String {
            std::fs::read_to_string(self.root().join(rel)).unwrap()
        }

        pub(crate) fn append(&self, rel: &str, text: &str) {
            let mut all = self.read(rel);
            all.push_str(text);
            std::fs::write(self.root().join(rel), all).unwrap();
        }

        /// Exercise both real adapters without Node or a package installation.
        pub(crate) fn install_replay_tools(&self, services: &mut ui::Services) {
            let bin = self.root().join("node_modules/.bin");
            std::fs::create_dir_all(&bin).unwrap();
            let vitest = include_str!("../../adapters/tests/fixtures/typescript-t0/captured/vitest-run-partial-one-file.json")
                .replace("<project>", self.root().canonicalize().unwrap().to_str().unwrap());
            let tla = include_str!(
                "../../adapters/tests/fixtures/typescript-t0/captured/tla-invariant-violated.txt"
            )
            .replace("<project>/", "");
            for (name, output, destination, code) in [
                ("vitest", vitest, r#"> "${3#--outputFile=}""#, 0),
                ("tla", tla, "", 12),
            ] {
                let tool = bin.join(name);
                let output = output.trim_end_matches('\n');
                let script = format!(
                    "#!/bin/sh\necho run >> \"$0.calls\"\n/bin/cat {destination} <<'REPORT'\n{output}\nREPORT\nexit {code}\n"
                );
                std::fs::write(tool.with_extension("calls"), "").unwrap();
                std::fs::write(&tool, script).unwrap();
                #[cfg(unix)]
                {
                    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o700);
                    std::fs::set_permissions(tool, mode).unwrap();
                }
            }
            services.execution = Some(Arc::new(verify_core::execution::LocalExecution));
        }

        pub(crate) fn launches(&self) -> (usize, usize) {
            let count = |name| {
                self.read(&format!("node_modules/.bin/{name}.calls"))
                    .lines()
                    .count()
            };
            (count("vitest"), count("tla"))
        }

        /// `base` with the real providers, preference store, tool check, file reader and
        /// navigation (reading only: its `files` would run `git`, so it is never asked).
        pub(crate) fn services(&self, base: ui::Services) -> ui::Services {
            let (load_from, save_to) = (self.config(), self.config());
            ui::Services {
                providers: Arc::new(vec![
                    Box::new(verify_core::vitest::Vitest),
                    Box::new(verify_core::tla::TlaTs),
                ]),
                activation: None,
                updates: None,
                load_prefs: Arc::new(move |root| {
                    let stored = project_prefs::load_in(&load_from, root);
                    let prefs: ui::Prefs = stored
                        .settings
                        .into_iter()
                        .map(|(id, p)| (id, (p.mode, p.manual_files)))
                        .collect();
                    (prefs, stored.problems)
                }),
                save_prefs: Arc::new(move |root, provider, mode, manual| {
                    project_prefs::save_in(
                        &save_to,
                        root,
                        provider,
                        &ProviderPrefs {
                            mode,
                            manual_files: manual.to_vec(),
                        },
                    )
                }),
                tool_status: Arc::new(tool_status),
                read_text: Arc::new(|root, rel| ProjectFiles::new(root).read(rel)),
                navigation: Arc::new(verify_core::navigation::Project),
                git: Arc::new(verify_core::navigation::Project),
                git_write: Arc::new(verify_core::navigation::Project),
                worktrees: Arc::new(verify_core::navigation::Project),
                ..base
            }
        }

        /// What the temporary configuration directory holds for `provider`.
        pub(crate) fn stored(&self, provider: &str) -> (Mode, Vec<PathBuf>) {
            let p = project_prefs::load_in(&self.config(), &self.root()).get(provider);
            (p.mode, p.manual_files)
        }
    }

    impl Drop for Example {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    fn copy_tree(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    fn walk(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(root.join(dir)).unwrap() {
            let entry = entry.unwrap();
            let rel = dir.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                walk(root, &rel, out);
            } else {
                out.push(rel);
            }
        }
    }
}

/// Real server processes against a closing window. Here, at the composition root, because
/// the interface may touch neither files nor processes, its tests included.
#[cfg(all(test, target_os = "linux"))]
mod server_processes {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, time::Duration};

    /// Starts a child and never answers past what its argument says.
    const SERVER: &str = r#"#!/usr/bin/env python3
import json, os, subprocess, sys, time
if sys.argv[1] == "probe":
    sys.exit(0)
open("pid", "w").write(str(os.getpid()))
child = subprocess.Popen(["sleep", "60"])
open("child", "w").write(str(child.pid))
while sys.argv[1] == "hover":
    length = 0
    while True:
        line = sys.stdin.buffer.readline()
        if line == b"\r\n":
            break
        length = int(line.split(b":")[1])
    message = json.loads(sys.stdin.buffer.read(length))
    if message.get("method") == "initialize":
        body = json.dumps({"jsonrpc": "2.0", "id": message["id"], "result": {}}).encode()
        sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
        sys.stdout.buffer.flush()
    if message.get("method") == "textDocument/hover":
        open("asked", "w").write("1")
        break
time.sleep(60)
"#;

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Closing {
        DuringHandshake,
        WithARequestInFlight,
        RightAfterRevoking,
    }

    fn gone(pid: &str) -> bool {
        match fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => stat
                .rsplit(')')
                .next()
                .is_some_and(|rest| rest.trim().starts_with('Z')),
            Err(_) => true,
        }
    }

    /// Another test may still hold the copy open for writing through a fork, which makes
    /// running it fail with "Text file busy". Once it ran, no writer is left.
    fn runnable(program: &std::path::Path) {
        while std::process::Command::new(program)
            .arg("probe")
            .status()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::ExecutableFileBusy)
        {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Looks at the processes as soon as the app is over.
    fn close(closing: Closing) {
        let dir =
            std::env::temp_dir().join(format!("pr00fview-lsp-{}-{closing:?}", std::process::id()));
        let (source, providers, root) = (dir.join("source"), dir.join("installed"), dir.join("ws"));
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&root).unwrap();
        let mode = match closing {
            Closing::DuringHandshake => "handshake",
            _ => "hover",
        };
        let manifest = format!(
            r#"{{"manifest":1,"protocol":1,"id":"real","name":"Real","category":"lsp",
"language":"demo","detect":{{"file_suffixes":[".demo"]}},"command":["run.py","{mode}"]}}"#
        );
        fs::write(source.join(external::MANIFEST), manifest).unwrap();
        fs::write(source.join("run.py"), SERVER).unwrap();
        fs::set_permissions(source.join("run.py"), fs::Permissions::from_mode(0o755)).unwrap();
        external::install(&source, &providers).unwrap();
        let installed = external::installed(&providers).0.remove(0);
        runnable(&installed.folder.join("run.py"));
        let grant = external::digest(&installed).unwrap();
        let processes = external::ServerProcesses::default();
        let killing = processes.clone();
        let services = ui::External {
            servers: vec![ui::ServerInfo {
                id: "real".into(),
                name: "Real".into(),
                suffixes: vec![".demo".into()],
            }],
            serve: Arc::new(move |root| {
                external::bind_server(&installed, root, Some(&grant), &processes)
                    .into_iter()
                    .collect()
            }),
            allowed: Arc::new(|_| ["real".to_owned()].into_iter().collect()),
            kill_servers: Arc::new(move || killing.kill_all()),
            ..Default::default()
        };
        ui::close_window(
            services,
            root.clone(),
            closing == Closing::RightAfterRevoking,
        );
        let pid = |name: &str| fs::read_to_string(root.join(name)).unwrap();
        assert_eq!(
            root.join("asked").exists(),
            closing != Closing::DuringHandshake
        );
        assert!(
            gone(&pid("pid")),
            "{closing:?}: the server outlived the app"
        );
        let child = pid("child");
        for _ in 0..500 {
            if gone(&child) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            gone(&child),
            "{closing:?}: its child {child:?} outlived the app: {:?}; server {:?}",
            fs::read_to_string(format!("/proc/{child}/stat")),
            fs::read_to_string(format!("/proc/{}/stat", pid("pid"))),
        );
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn closing_the_window_during_the_handshake_kills_the_server() {
        close(Closing::DuringHandshake);
    }

    #[test]
    fn closing_the_window_with_a_request_in_flight_kills_the_server() {
        close(Closing::WithARequestInFlight);
    }

    #[test]
    fn closing_the_window_right_after_revoking_kills_the_server() {
        close(Closing::RightAfterRevoking);
    }
}
