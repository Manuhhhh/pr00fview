//! Wires the concrete adapters into what the window needs.
use super::{
    FIRST_SCREEN_LINES, LastRun, RUN_TIMEOUT,
    extensions::{extension_stamp, load_extensions, switched_off},
    highlighting::{Grammars, Switched, TopOnly},
    load_prefs, save_document,
    statements::{
        accept_target_statement, accept_target_statements, check_target_statements,
        clear_target_statements, revoke_target_statement, undo_target_statements,
    },
    tool_status,
};
use crate::{reading, ui};
use pr00fview_core::{
    application::{
        review::load_review,
        standing::{CacheNote, RunSummary},
        workspace::discover,
    },
    domain::{highlight::fit, icons::IconSet, palette::Palette},
    ports::{files::FileReader, highlight::Highlighter},
};
use std::{
    path::Path,
    sync::{Arc, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};
use verify_core::{
    external,
    files::{FsFiles, ProjectFiles},
    lean::LeanScanner,
    project_prefs,
    rust::RustScanner,
    verify::{self, CacheOutcome, check_blocking_cached},
};

/// The services, with the palettes and icons of the extensions loaded for `open`.
pub(super) fn wire(open: Option<&Path>) -> (ui::Services, Vec<Palette>, IconSet) {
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
    (services, extensions.palettes, extensions.icons)
}
