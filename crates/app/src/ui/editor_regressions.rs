use super::review_session::Evidence;
use super::*;
use crate::ui::windows::WindowRef;
#[path = "execution/tests.rs"]
mod execution;
#[path = "key_tests.rs"]
mod key_tests;
#[path = "lsp/tests.rs"]
pub(crate) mod language_servers;
#[path = "lint/tests.rs"]
mod lint_runs;
#[path = "terminals/session_tests/mod.rs"]
mod terminal_sessions;
use pr00fview_core::domain::activation::Scope;
use pr00fview_core::domain::explorer::Done;
use pr00fview_core::domain::verdict::{Status, grade};
use pr00fview_core::ports::explorer::{Explorer, Failure};
use pr00fview_core::{
    application::standing::CacheNote,
    domain::{
        link::Linked,
        statement::{StatementReport, accept_theorem, revoke_theorem},
        symbols::{RustFn, Theorem},
    },
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::Duration,
};

mod backdrops;
mod extension_settings;
mod gathered_panel;
mod installed_providers;
mod kept_drafts;
mod native_lean;
mod native_switches;
mod no_worktrees;
mod open_drafts;
mod outside_changes;
mod right_click_menu;
mod slow_rejudge;
mod statement_review;
/// T2 acceptance: the TypeScript example opened end to end with the real Vitest and TLA-ts
/// providers and the real per-project preference store (in a temporary config directory).
/// Nothing here starts a process: the providers only read files, the tool check only looks
/// for `node_modules/.bin/<tool>`, and the file list is walked by the test, not by `git`.
mod t2_acceptance;
mod typefaces;
mod workspace_selector;

struct NoSounds;

impl pr00fview_core::ports::sound::Sounds for NoSounds {
    fn play(&self, _: &Path) -> io::Result<()> {
        Ok(())
    }
}

/// Images and videos without files or programs. A playback counts itself as running until
/// it is dropped.
#[derive(Default)]
pub(super) struct FakeMedia {
    pub(super) running: Arc<std::sync::atomic::AtomicUsize>,
}

struct FakePlayback(Arc<std::sync::atomic::AtomicUsize>);

impl Drop for FakePlayback {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

impl pr00fview_core::ports::media::Playback for FakePlayback {
    fn poll(&mut self) -> pr00fview_core::ports::media::Progress {
        pr00fview_core::ports::media::Progress {
            picture: None,
            millis: 100,
            ended: false,
            silent: None,
            failed: None,
        }
    }
}

fn dot() -> pr00fview_core::ports::picture::Picture {
    pr00fview_core::ports::picture::Picture {
        width: 1,
        height: 1,
        bgra: vec![0; 4],
    }
}

impl pr00fview_core::ports::media::MediaFiles for FakeMedia {
    fn image(&self, _: &Path) -> io::Result<pr00fview_core::ports::media::Image> {
        Ok(pr00fview_core::ports::media::Image {
            frames: vec![pr00fview_core::ports::media::Still {
                picture: dot(),
                delay: Default::default(),
            }],
            cut: false,
        })
    }

    fn probe(&self, _: &Path) -> io::Result<pr00fview_core::ports::media::Video> {
        Ok(pr00fview_core::ports::media::Video {
            width: 1,
            height: 1,
            fps: 10.,
            millis: 5_000,
            start_millis: 0,
            audio: true,
        })
    }

    fn still(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::media::Video,
        _: u64,
    ) -> io::Result<pr00fview_core::ports::picture::Picture> {
        Ok(dot())
    }

    fn play(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::media::Video,
        _: u64,
    ) -> io::Result<Box<dyn pr00fview_core::ports::media::Playback>> {
        self.running
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(Box::new(FakePlayback(self.running.clone())))
    }
}

/// Statement services for tests that do not look at statements.
struct NoPictures;

impl pr00fview_core::ports::picture::Pictures for NoPictures {
    fn load(&self, _: &Path) -> io::Result<pr00fview_core::ports::picture::Picture> {
        Err(io::ErrorKind::NotFound.into())
    }
}

pub(super) fn no_statements() -> StatementServices {
    StatementServices {
        check: Arc::new(|_, _| Err("not under test".into())),
        accept: Arc::new(|_, _, _| Err("not under test".into())),
        accept_one: Arc::new(|_, _, _, _| Err("not under test".into())),
        undo: Arc::new(|_, _| Err("not under test".into())),
        revoke_one: Arc::new(|_, _, _, _| Err("not under test".into())),
        clear_all: Arc::new(|_, _, _| Err("not under test".into())),
    }
}

pub(super) fn statement_check(name: &str, state: StatementState) -> StatementCheck {
    StatementCheck {
        names: vec![name.into()],
        report: StatementReport {
            theorems: vec![state],
            removed: Vec::new(),
        },
        unconfirmed: Vec::new(),
        snapshot: vec![(name.into(), "stmt".into())],
        baseline: None,
        can_undo: false,
    }
}

fn target_at(root: &Path, file: &str) -> Target {
    Target {
        rust: root.join(file),
        lean: vec![],
        module: file.into(),
    }
}

/// A review of one function with one contract called `theorem`.
fn review_with(theorem: &str) -> Review {
    Review {
        source: "fn f() {}".into(),
        linked: vec![Linked {
            function: RustFn {
                name: "f".into(),
                line: 1,
            },
            contracts: vec![Theorem {
                name: theorem.into(),
                line: 1,
                statement: "stmt".into(),
                has_sorry: false,
            }],
        }],
        source_spans: vec![Default::default()],
        statement_spans: vec![vec![vec![]]],
        shared_names: Vec::new(),
        unread: Vec::new(),
    }
}

pub(super) fn test_view(
    services: Services,
    root: &Path,
    targets: Vec<Target>,
    cx: &mut Context<ReviewView>,
) -> ReviewView {
    ReviewView {
        update: Default::default(),
        panel: Default::default(),
        gathered: Default::default(),
        ext: Default::default(),
        lint: Default::default(),
        lsp: Default::default(),
        editing: Default::default(),
        new_terminal: Default::default(),
        execution: Default::default(),
        nav: Navigator::new(cx),
        chat: super::chat::Chat::new(cx),
        terminals: terminals::Terminals::new(cx),
        task_popups: Default::default(),
        notes: notes::Notes::new(cx),
        worktrees: Default::default(),
        find: find::Find::new(cx),
        menus: Default::default(),
        selector: Default::default(),
        saving_language: false,
        unsaved: Default::default(),
        persisting: false,
        readings: Vec::new(),
        layout: Layout::default(),
        side: Default::default(),
        services: Arc::new(services),
        root: Some(root.to_path_buf()),
        targets,
        current: None,
        notice: None,
        session: Default::default(),
        review: empty_review(),
        lines: Vec::new(),
        line_styles: Vec::new(),
        statement_styles: Vec::new(),
        colors: false,
        env_shown: false,
        surfaces: Default::default(),
        markdown: Default::default(),
        media: Default::default(),
        states: ReviewStates::default(),
        activity: Activity::Idle,
        missing: None,
        analysed: HashMap::new(),
        mono: "monospace",
        selected: 0,
        view: View::Both,
        focus: cx.focus_handle(),
        editor: None,
        discard: None,
        highlight_epoch: 0,
        refocus: false,
        window_titled: "Pr00fview".into(),
        folder_trusted: true,
        contracts: ListState::new(0, ListAlignment::Top, px(300.)),
        function_at: Vec::new(),
        statements: StatementsView::default(),
        confirm_clear: false,
        modal_choice: 0,
        windows: Default::default(),
        kept: Default::default(),
        statement_filter: StatementFilter::default(),
        visible: Vec::new(),
        filtered: false,
    }
}

/// A folder without review targets, whose only file reads `content`.
pub(super) fn plain_view(root: &Path, content: &str, cx: &mut Context<ReviewView>) -> ReviewView {
    let mut services = services_with(
        Arc::new(|_| unreachable!()),
        Arc::new(|_, _| Err("not under test".into())),
        Arc::new(|_, _, _| Ok(())),
        Arc::new(|_, _| Ok(())),
    );
    services.navigation = Arc::new(MemoryProject(std::sync::Mutex::new(content.into())));
    test_view(services, root, vec![], cx)
}

/// A folder without a repository.
struct NoGit;

impl pr00fview_core::ports::pull_request::PullRequests for NoGit {
    fn repository(
        &self,
        _: &Path,
    ) -> Result<
        pr00fview_core::ports::pull_request::Repository,
        pr00fview_core::ports::pull_request::PrError,
    > {
        Err(pr00fview_core::ports::pull_request::PrError::Unsupported)
    }
    fn default_branch(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::pull_request::Repository,
    ) -> Result<String, pr00fview_core::ports::pull_request::PrError> {
        Err(pr00fview_core::ports::pull_request::PrError::Unsupported)
    }
    fn list(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::pull_request::Repository,
        _: pr00fview_core::ports::pull_request::PrFilter,
        _: usize,
    ) -> Result<
        pr00fview_core::ports::pull_request::Listing,
        pr00fview_core::ports::pull_request::PrError,
    > {
        Err(pr00fview_core::ports::pull_request::PrError::Unsupported)
    }
    fn find_open(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::pull_request::Repository,
        _: &str,
        _: &str,
    ) -> Result<
        Option<pr00fview_core::ports::pull_request::PullRequest>,
        pr00fview_core::ports::pull_request::PrError,
    > {
        Err(pr00fview_core::ports::pull_request::PrError::Unsupported)
    }
    fn create(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::pull_request::Repository,
        _: &pr00fview_core::ports::pull_request::NewPull,
    ) -> Result<
        pr00fview_core::ports::pull_request::PullRequest,
        pr00fview_core::ports::pull_request::PrError,
    > {
        Err(pr00fview_core::ports::pull_request::PrError::Unsupported)
    }

    fn checks(
        &self,
        _: &std::path::Path,
        _: &pr00fview_core::ports::pull_request::Repository,
        _: u64,
    ) -> Result<
        pr00fview_core::domain::feedback::Checks,
        pr00fview_core::ports::pull_request::PrError,
    > {
        Err(pr00fview_core::ports::pull_request::PrError::Unsupported)
    }

    fn discussion(
        &self,
        _: &std::path::Path,
        _: &pr00fview_core::ports::pull_request::Repository,
        _: u64,
    ) -> Result<
        pr00fview_core::domain::feedback::Discussion,
        pr00fview_core::ports::pull_request::PrError,
    > {
        Err(pr00fview_core::ports::pull_request::PrError::Unsupported)
    }
}

impl pr00fview_core::ports::git::GitWrite for NoGit {
    fn stage(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::git::Status,
        _: &[pr00fview_core::ports::git::Entry],
    ) -> Result<(), pr00fview_core::ports::git::WriteError> {
        Ok(())
    }

    fn unstage(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::git::Status,
        _: &[pr00fview_core::ports::git::Entry],
    ) -> Result<(), pr00fview_core::ports::git::WriteError> {
        Ok(())
    }

    fn stage_block(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::git::Status,
        _: &pr00fview_core::ports::git::Entry,
        _: &pr00fview_core::ports::git::Block,
    ) -> Result<(), pr00fview_core::ports::git::WriteError> {
        Ok(())
    }

    fn unstage_block(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::git::Status,
        _: &pr00fview_core::ports::git::Entry,
        _: &pr00fview_core::ports::git::Block,
    ) -> Result<(), pr00fview_core::ports::git::WriteError> {
        Ok(())
    }

    fn commit(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::git::Status,
        _: &str,
    ) -> Result<String, pr00fview_core::ports::git::WriteError> {
        Ok(String::new())
    }

    fn publish(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::git::Status,
    ) -> Result<(), pr00fview_core::ports::git::WriteError> {
        Ok(())
    }

    fn create_branch(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::git::Status,
        _: &str,
    ) -> Result<(), pr00fview_core::ports::git::WriteError> {
        Ok(())
    }

    fn fetch(
        &self,
        _: &Path,
        _: &str,
        _: &str,
    ) -> Result<(), pr00fview_core::ports::git::WriteError> {
        Ok(())
    }

    fn remote_head(
        &self,
        _: &Path,
        _: &str,
        _: &str,
    ) -> Result<Option<String>, pr00fview_core::ports::git::WriteError> {
        Ok(None)
    }
}

impl pr00fview_core::ports::git::GitRead for NoGit {
    fn status(&self, _: &Path) -> io::Result<pr00fview_core::ports::git::Status> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn patch(&self, _: &Path, _: &pr00fview_core::ports::git::Entry) -> io::Result<String> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn sides(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::git::Entry,
    ) -> io::Result<Option<pr00fview_core::ports::git::Sides>> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn history(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::git::Query,
    ) -> io::Result<pr00fview_core::ports::git::History> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn show(&self, _: &Path, _: &str) -> io::Result<pr00fview_core::ports::git::Commit> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn commit_files(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::git::Compared,
    ) -> io::Result<pr00fview_core::ports::git::CommitFiles> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn commit_patch(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::git::Compared,
        _: &pr00fview_core::ports::git::Entry,
    ) -> io::Result<String> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn commit_sides(
        &self,
        _: &Path,
        _: &pr00fview_core::ports::git::Compared,
        _: &pr00fview_core::ports::git::Entry,
    ) -> io::Result<Option<pr00fview_core::ports::git::Sides>> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn proposal(
        &self,
        _: &Path,
        _: &str,
        _: &str,
        _: usize,
    ) -> io::Result<Option<pr00fview_core::ports::git::Proposal>> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// Says every move happened; nothing exists to create, copy or delete.
struct FakeExplorer;

impl Explorer for FakeExplorer {
    fn empty_folders(&self, _: &Path) -> Vec<PathBuf> {
        vec![]
    }
    fn folder(&self, _: &Path, _: &Path) -> Result<PathBuf, Failure> {
        Err(Failure::Missing)
    }
    fn create(&self, _: &Path, _: &Path, _: bool) -> Result<Done, Failure> {
        Err(Failure::Missing)
    }
    fn relocate(&self, _: &Path, from: &Path, to: &Path) -> Result<Done, Failure> {
        Ok(Done::Moved {
            from: from.into(),
            to: to.into(),
        })
    }
    fn move_into(&self, _: &Path, _: &Path, _: &Path) -> Result<Done, Failure> {
        Err(Failure::Missing)
    }
    fn copy(&self, _: &Path, _: &Path, _: &Path) -> Result<Done, Failure> {
        Err(Failure::Missing)
    }
    fn trash(&self, _: &Path, _: &Path) -> Result<Done, Failure> {
        Err(Failure::Missing)
    }
    fn undo(&self, _: &Path, _: &Done) -> Result<(), Failure> {
        Ok(())
    }
}

pub(super) fn services_with(
    load: Load,
    check: CheckStatements,
    accept: AcceptStatements,
    undo: UndoStatements,
) -> Services {
    Services {
        external: Default::default(),
        extensions: None,
        execution: None,
        providers: Arc::default(),
        load_prefs: Arc::new(|_| Default::default()),
        activation: None,
        updates: None,
        save_prefs: Arc::new(|_, _, _, _| Ok(())),
        tool_status: Arc::new(|_, _| None),
        read_text: Arc::new(|_, _| Err(io::ErrorKind::NotFound.into())),
        declarations: |_| Default::default(),
        functions: |_| vec![],
        explain: |_| None,
        markdown: |_| vec![],
        past_sessions: |_| vec![],
        save_attachment: |_, _| Err(std::io::ErrorKind::Unsupported.into()),
        save_language: |_| Ok(()),
        save_preference: |_, _| Ok(()),
        worker_instructions: || Ok(None),
        orchestrator_instructions: || Ok(None),
        save_prompt: |_| Err(io::ErrorKind::Unsupported.into()),
        tasks: |_| Ok(Default::default()),
        ai_choices: |_| Ok(String::new()),
        installed: |_| false,
        profiles: || Ok(Vec::new()),
        profiles_file: || Err(std::io::ErrorKind::Unsupported.into()),
        default_profile: || Err(std::io::ErrorKind::Unsupported.into()),
        edit_profiles: |_| Ok(Default::default()),
        agent_models: |_| Ok(Vec::new()),
        media: Arc::new(FakeMedia::default()),
        pictures: Arc::new(NoPictures),
        sounds: Arc::new(NoSounds),
        recent: Arc::new(workspace_selector::FakeRecent::default()),
        drafts: Arc::new(FakeDrafts::default()),
        notes: Arc::new(FakeNotes::default()),
        navigation: Arc::new(MemoryProject::default()),
        git: Arc::new(NoGit),
        git_write: Arc::new(NoGit),
        worktrees: Arc::new(NoGit),
        pulls: Arc::new(NoGit),
        explorer: Arc::new(FakeExplorer),
        discover: Arc::new(|_| Ok(vec![])),
        load_first: load.clone(),
        load,
        availability: Arc::new(|_| None),
        verify: Arc::new(|_| unreachable!("verification is not under test")),
        refresh: Arc::new(|_| None),
        read_disk: Arc::new(|_| Err(io::ErrorKind::NotFound.into())),
        save: Arc::new(|_, _, _, _| Ok(())),
        highlight: Arc::new(|_, _| Vec::new()),
        statements: StatementServices {
            check,
            accept,
            accept_one: Arc::new(|_, _, _, _| Err("not under test".into())),
            undo,
            revoke_one: Arc::new(|_, _, _, _| Err("not under test".into())),
            clear_all: Arc::new(|_, _, _| Err("not under test".into())),
        },
    }
}

/// How long a step waits for its condition before the test fails.
pub(super) const DEADLINE: Duration = Duration::from_secs(10);

/// Returns once `ready` holds, letting the app run meanwhile. Fails naming `what` otherwise.
pub(super) async fn until(
    cx: &mut gpui::AsyncApp,
    what: &str,
    mut ready: impl FnMut(&mut App) -> bool,
) {
    let executor = cx.background_executor().clone();
    let deadline = std::time::Instant::now() + DEADLINE;
    loop {
        // What the step before announced is delivered first.
        executor.timer(Duration::from_millis(5)).await;
        if cx.update(&mut ready) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting until {what}"
        );
    }
}

/// Runs `step` once `ready` holds.
pub(super) fn when(
    cx: &mut App,
    what: &'static str,
    ready: impl FnMut(&mut App) -> bool + 'static,
    step: impl FnOnce(&mut App) + 'static,
) {
    cx.spawn(async move |cx| {
        until(cx, what, ready).await;
        cx.update(step);
    })
    .detach();
}

/// The open file is loaded and nothing is being opened or saved.
pub(super) fn opened(v: &ReviewView) -> bool {
    v.activity == Activity::Idle && !v.open_pending() && v.editor.is_some()
}

/// Ends the app after `ms` so a test cannot hang; `finish` runs first.
pub(super) fn stop_after(cx: &mut App, ms: u64, finish: impl FnOnce(&mut App) + 'static) {
    let timer = cx.background_executor().timer(Duration::from_millis(ms));
    cx.spawn(async move |cx| {
        timer.await;
        cx.update(|cx| {
            finish(cx);
            cx.quit();
        });
    })
    .detach();
}

/// Four functions: `f0` has only `a` (unchanged), `f1` has `b` (changed) and `c` (unchanged),
/// `f2` has `d` (new), `f3` has no contract.
fn review_for_filter() -> Review {
    let theorem = |name: &str| Theorem {
        name: name.into(),
        line: 1,
        statement: "stmt".into(),
        has_sorry: false,
    };
    let function = |i: usize| RustFn {
        name: format!("f{i}"),
        line: i + 1,
    };
    let contracts: [Vec<Theorem>; 4] = [
        vec![theorem("a")],
        vec![theorem("b"), theorem("c")],
        vec![theorem("d")],
        vec![],
    ];
    Review {
        source: "fn f0() {}\nfn f1() {}\nfn f2() {}\nfn f3() {}".into(),
        source_spans: vec![Default::default(); 4],
        statement_spans: contracts.iter().map(|c| vec![vec![]; c.len()]).collect(),
        shared_names: Vec::new(),
        unread: Vec::new(),
        linked: contracts
            .into_iter()
            .enumerate()
            .map(|(i, contracts)| Linked {
                function: function(i),
                contracts,
            })
            .collect(),
    }
}

fn filter_check(b: StatementState) -> StatementCheck {
    use StatementState::*;
    let mut check = statement_check("a", Unchanged);
    check.names = ["a", "b", "c", "d"].map(String::from).to_vec();
    check.report.theorems = vec![Unchanged, b, Unchanged, New];
    check.snapshot = check
        .names
        .iter()
        .map(|n| (n.clone(), "stmt".to_string()))
        .collect();
    check.baseline = Some(Vec::new());
    check
}

type Step = Box<dyn FnOnce(&Entity<ReviewView>, &mut App)>;

#[derive(Default)]
pub(super) struct MemoryProject(std::sync::Mutex<String>);

impl Navigation for MemoryProject {
    fn files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(vec![])
    }
    fn search(
        &self,
        _: &Path,
        _: &[PathBuf],
        _: &str,
    ) -> Vec<pr00fview_core::ports::navigation::Hit> {
        unreachable!()
    }
    fn read(&self, _: &Path, _: &Path) -> io::Result<String> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn changes(&self, _: &Path) -> io::Result<Vec<pr00fview_core::ports::navigation::Change>> {
        Ok(vec![])
    }
    fn diff(&self, _: &Path, _: &pr00fview_core::ports::navigation::Change) -> io::Result<String> {
        unreachable!()
    }
}

/// One thing done to the open file; `false` asks to be called again.
pub(super) type FileStep =
    Box<dyn FnMut(&mut ReviewView, &MemoryProject, &mut Context<ReviewView>) -> bool>;

/// Opens `Proof.lean` of a fake project over `root`, then runs `steps` one per notification.
pub(super) fn with_open_file(root: PathBuf, initial: &str, watch: bool, steps: Vec<FileStep>) {
    let files = Arc::new(MemoryProject::default());
    *files.0.lock().unwrap() = initial.into();
    let finished = Rc::new(RefCell::new(false));
    let report = finished.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| unreachable!()),
            Arc::new(|_, _| unreachable!()),
            Arc::new(|_, _, _| unreachable!()),
            Arc::new(|_, _| unreachable!()),
        );
        services.navigation = files.clone();
        let text = files.clone();
        services.read_disk = Arc::new(move |_| Ok(text.0.lock().unwrap().clone()));
        let disk = files.clone();
        services.save = Arc::new(move |_, _, before, edited| {
            let mut text = disk.0.lock().unwrap();
            if *text != before {
                return Err(SaveError::ChangedOnDisk);
            }
            *text = edited.into();
            Ok(())
        });
        let view = cx.new(|cx| test_view(services, &root, vec![], cx));
        view.update(cx, |v, cx| {
            if watch {
                v.watch_disk(cx);
            }
            v.open_document(None, root.join("Proof.lean"), None, cx)
        });
        let driven = view.clone();
        cx.spawn(async move |cx| {
            let mut steps = steps.into_iter();
            let mut step = steps.next();
            for _ in 0..500 {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(10))
                    .await;
                let done = driven.update(cx, |v, cx| match &mut step {
                    Some(run) if v.editor.is_some() => run(v, &files, cx),
                    _ => false,
                });
                if done {
                    step = steps.next();
                }
                if step.is_none() {
                    *report.borrow_mut() = true;
                    break;
                }
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
        stop_after(cx, 8000, move |_| drop(view));
    });
    assert!(*finished.borrow(), "a step never became true");
}

type Kept = Vec<pr00fview_core::ports::drafts::Unsaved>;

#[derive(Default)]
pub(super) struct FakeNotes(
    std::sync::Mutex<std::collections::HashMap<PathBuf, Vec<pr00fview_core::domain::note::Note>>>,
);

impl pr00fview_core::ports::notes::Notes for FakeNotes {
    fn load(&self, root: &Path) -> io::Result<Vec<pr00fview_core::domain::note::Note>> {
        let kept = self.0.lock().unwrap();
        Ok(kept.get(root).cloned().unwrap_or_default())
    }

    fn save(&self, root: &Path, notes: &[pr00fview_core::domain::note::Note]) -> io::Result<()> {
        self.0.lock().unwrap().insert(root.into(), notes.to_vec());
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct FakeDrafts(std::sync::Mutex<std::collections::HashMap<PathBuf, Kept>>);

impl pr00fview_core::ports::drafts::Drafts for FakeDrafts {
    fn load(&self, root: &Path) -> io::Result<Kept> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(root)
            .cloned()
            .unwrap_or_default())
    }

    fn save(
        &self,
        root: &Path,
        drafts: &[pr00fview_core::ports::drafts::Unsaved],
    ) -> io::Result<()> {
        self.0.lock().unwrap().insert(root.into(), drafts.to_vec());
        Ok(())
    }
}
