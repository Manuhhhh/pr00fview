use super::review_session::Evidence;
use super::*;
use crate::ui::windows::WindowRef;
#[path = "execution/tests.rs"]
mod execution;
#[path = "lsp/tests.rs"]
pub(crate) mod language_servers;

#[path = "key_tests.rs"]
mod key_tests;
#[path = "lint/tests.rs"]
mod lint_runs;
#[path = "terminals/session_tests.rs"]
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
mod no_worktrees {
    use super::{NoGit, Path, PathBuf, io};
    use pr00fview_core::ports::worktree::*;

    impl Worktrees for NoGit {
        fn list(&self, _: &Path) -> io::Result<Vec<Worktree>> {
            Err(io::ErrorKind::Unsupported.into())
        }
        fn starts(&self, _: &Path) -> io::Result<Vec<String>> {
            Err(io::ErrorKind::Unsupported.into())
        }
        fn plan(&self, _: &Path, _: &str, _: Option<&str>) -> Result<Plan, CreateError> {
            Err(CreateError::NoStart)
        }
        fn create(&self, _: &Path, _: &Plan, _: bool) -> Result<Option<String>, CreateError> {
            Err(CreateError::NoStart)
        }
        fn undo(&self, _: &Path, _: &Left) -> Result<(), RemoveError> {
            Err(RemoveError::Unknown)
        }
        fn loss(&self, _: &Path, _: &Path) -> Result<Loss, RemoveError> {
            Err(RemoveError::Unknown)
        }
        fn remove(&self, _: &Path, _: &Path, _: &Loss) -> Result<(), RemoveError> {
            Err(RemoveError::Unknown)
        }
        fn merged(&self, _: &Path, _: &str) -> io::Result<bool> {
            Err(io::ErrorKind::Unsupported.into())
        }
        fn unwatched(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
            Err(io::ErrorKind::Unsupported.into())
        }
        fn private_files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
            Err(io::ErrorKind::Unsupported.into())
        }
        fn copy(&self, _: &Path, _: &Path, _: &Path) -> io::Result<()> {
            Err(io::ErrorKind::Unsupported.into())
        }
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

#[test]
fn a_slow_statement_answer_never_replaces_a_newer_file() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("statements-stale-workspace");
        let targets = vec![
            target_at(&root, "src/slow.rs"),
            target_at(&root, "src/fast.rs"),
        ];
        let (release, held) = std::sync::mpsc::channel();
        let held = std::sync::Mutex::new(held);
        let services = services_with(
            Arc::new(|_| Ok(review_with("t"))),
            Arc::new(move |_, target| {
                if target.module == "src/slow.rs" {
                    held.lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(10))
                        .expect("the newer answer was shown");
                    Ok(statement_check("slow", StatementState::Changed))
                } else {
                    Ok(statement_check("fast", StatementState::Unchanged))
                }
            }),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        let mut switched = false;
        cx.observe(&view, move |entity, cx| {
            if !switched && entity.read(cx).current == Some(0) {
                switched = true;
                entity.update(cx, |v, cx| v.open_target(1, cx));
            }
            // The slow answer is let out only once the newer one is on screen.
            let shown = matches!(&entity.read(cx).statements,
                StatementsView::Ready(ready) if ready.check.names == ["fast"]);
            if shown {
                let _ = release.send(());
            }
        })
        .detach();
        let finished = view.clone();
        stop_after(cx, 1500, move |cx| {
            let v = finished.read(cx);
            let names = match &v.statements {
                StatementsView::Ready(ready) => Some(ready.check.names.clone()),
                _ => None,
            };
            *report.borrow_mut() = Some((v.current, names));
        });
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        Some((Some(1), Some(vec!["fast".to_string()]))),
        "the answer for the file left behind must be dropped"
    );
}

#[test]
fn accepting_writes_the_shown_snapshot_rechecks_and_leaves_review_states_alone() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    let accepted = Arc::new(AtomicBool::new(false));
    let written = Arc::new(std::sync::Mutex::new(Vec::new()));
    let writes = written.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("statements-accept-workspace");
        let flag = accepted.clone();
        let services = services_with(
            Arc::new(|_| Ok(review_with("t"))),
            Arc::new(move |_, _| {
                let state = if flag.load(Ordering::SeqCst) {
                    StatementState::Unchanged
                } else {
                    StatementState::New
                };
                Ok(statement_check("t", state))
            }),
            Arc::new(move |_, _, check| {
                writes.lock().unwrap().push(check.clone());
                accepted.store(true, Ordering::SeqCst);
                Ok(())
            }),
            Arc::new(|_, _| Err("not under test".into())),
        );
        let targets = vec![target_at(&root, "src/a.rs")];
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        let mut before = None;
        let record = report.clone();
        cx.observe(&view, move |entity, cx| {
            let v = entity.read(cx);
            let states = review_states(&v.review, &[]);
            match v.statements.state_of("t") {
                Some(StatementState::New) if before.is_none() => {
                    before = Some(states);
                    entity.update(cx, |v, cx| v.start_accept(cx));
                }
                Some(StatementState::Unchanged) if before.is_some() => {
                    *record.borrow_mut() = Some((before.take() == Some(states), v.notice.clone()));
                    cx.quit();
                }
                _ => {}
            }
        })
        .detach();
        stop_after(cx, 5000, |_| {});
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        Some((true, Some("Aceptado 1 enunciado".to_string())))
    );
    assert_eq!(
        *written.lock().unwrap(),
        vec![statement_check("t", StatementState::New)],
        "accept stores exactly the check that was shown"
    );
}

#[test]
fn undoing_returns_to_the_pre_accept_states_rechecks_and_leaves_review_states_alone() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    let accepted = Arc::new(AtomicBool::new(false));
    let undone = Arc::new(AtomicUsize::new(0));
    let undo_calls = undone.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("statements-undo-workspace");
        let (on_check, on_accept, on_undo) = (accepted.clone(), accepted.clone(), accepted);
        let services = services_with(
            Arc::new(|_| Ok(review_with("t"))),
            Arc::new(move |_, _| {
                let mut check = statement_check("t", StatementState::New);
                if on_check.load(Ordering::SeqCst) {
                    check = statement_check("t", StatementState::Unchanged);
                    check.can_undo = true;
                }
                Ok(check)
            }),
            Arc::new(move |_, _, _| {
                on_accept.store(true, Ordering::SeqCst);
                Ok(())
            }),
            Arc::new(move |_, _| {
                undo_calls.fetch_add(1, Ordering::SeqCst);
                on_undo.store(false, Ordering::SeqCst);
                Ok(())
            }),
        );
        let targets = vec![target_at(&root, "src/a.rs")];
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        let (mut before, mut accepting, mut undoing) = (None, false, false);
        let record = report.clone();
        cx.observe(&view, move |entity, cx| {
            let v = entity.read(cx);
            let states = review_states(&v.review, &[]);
            match v.statements.state_of("t") {
                Some(StatementState::New) if before.is_none() => {
                    before = Some(states);
                    entity.update(cx, |v, cx| v.start_accept(cx));
                }
                Some(StatementState::Unchanged) if before.is_some() && !accepting => {
                    accepting = true;
                    entity.update(cx, |v, cx| v.start_undo(cx));
                }
                Some(StatementState::New) if accepting && !undoing => {
                    undoing = true;
                    *record.borrow_mut() = Some((before.take() == Some(states), v.notice.clone()));
                    cx.quit();
                }
                _ => {}
            }
        })
        .detach();
        stop_after(cx, 5000, |_| {});
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        Some((true, Some("Aceptación deshecha".to_string())))
    );
    assert_eq!(undone.load(Ordering::SeqCst), 1);
}

#[test]
fn saved_evidence_stays_stale_until_rechecked_even_after_workspace_changes() {
    let summaries = Rc::new(RefCell::new(Vec::new()));
    let observed = summaries.clone();
    let verify_calls = Arc::new(AtomicUsize::new(0));
    let counted = verify_calls.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("editor-test-workspace");
        let other = PathBuf::from("other-test-workspace");
        let cached = grade("a.spec", Vec::new());
        let run = || RunSummary {
            finished_at: 60,
            cache: CacheNote::Miss,
            error: Some("recorded diagnostic".into()),
        };
        let load_a: Load = Arc::new(|_| {
            Ok(Review {
                source: "A".into(),
                ..empty_review()
            })
        });
        let mut services = Arc::new(Services {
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
            discover: Arc::new(|root| {
                Ok(vec![Target {
                    rust: root.join("src/a.rs"),
                    lean: vec![],
                    module: "a".into(),
                }])
            }),
            load: load_a.clone(),
            load_first: load_a,
            availability: Arc::new(|_| None),
            verify: Arc::new({
                let cached = cached.clone();
                move |_| {
                    counted.fetch_add(1, Ordering::Relaxed);
                    Verification {
                        verdicts: vec![cached.clone()],
                        summary: run(),
                    }
                }
            }),
            refresh: Arc::new({
                let root = root.clone();
                let cached = cached.clone();
                // The original run matches disk bytes A again after saving B then A.
                move |opened| (opened == root).then(|| vec![cached.clone()])
            }),
            read_disk: Arc::new(|_| Err(io::ErrorKind::NotFound.into())),
            save: Arc::new(|_, _, _, _| Ok(())),
            highlight: Arc::new(|_, _| Vec::new()),
            statements: no_statements(),
        });
        Arc::get_mut(&mut services).unwrap().external.trust = Arc::new(|_| Some(true));
        let view = cx.new(|cx| {
            let mut evidence = Evidence::default();
            evidence.record_run(Verification {
                verdicts: vec![cached],
                summary: run(),
            });
            evidence.invalidate_after_save();
            ReviewView {
                chat: super::chat::Chat::new(cx),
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
                services,
                root: Some(root.clone()),
                targets: vec![],
                current: None,
                notice: None,
                session: ReviewSession::with_evidence(evidence),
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
        });
        let timeout = cx.background_executor().timer(Duration::from_secs(5));
        cx.spawn(async move |cx| {
            timeout.await;
            cx.update(|cx| cx.quit());
        })
        .detach();
        let first_root = root.clone();
        cx.observe(&view, move |entity, cx| {
            let v = entity.read(cx);
            if v.activity != Activity::Idle || v.open_pending() || v.session.rejudging() {
                return;
            }
            // A project opens no file by itself.
            if v.current.is_none() {
                if !v.targets.is_empty() {
                    entity.update(cx, |v, cx| v.open_target(0, cx));
                }
                return;
            }
            let step = observed.borrow().len();
            let expected = match step {
                0 => (1, &root, 1),
                1 => (2, &other, 2),
                2 => (3, &root, 3),
                3 => (3, &root, 4),
                4 => (4, &root, 5),
                _ => return,
            };
            if (
                v.session.workspace(),
                v.root.as_ref(),
                v.session.verdict_epoch(),
            ) != (expected.0, Some(expected.1), expected.2)
            {
                return;
            }
            let visible = v.session.visible(v.activity, false);
            observed.borrow_mut().push((
                visible.first().map(|verdict| verdict.status()),
                v.session
                    .evidence()
                    .run
                    .as_ref()
                    .and_then(|run| run.error.clone()),
            ));
            match step {
                0 => entity.update(cx, |v, cx| v.open_workspace(other.clone(), cx)),
                1 | 3 => entity.update(cx, |v, cx| v.open_workspace(root.clone(), cx)),
                2 => entity.update(cx, |v, cx| v.start_verify(cx)),
                _ => cx.quit(),
            }
        })
        .detach();
        view.update(cx, |v, cx| v.open_workspace(first_root, cx));
        // Own the view until the app quits, even if the watchdog ends the test.
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    let snapshots = summaries.borrow();
    assert_eq!(snapshots.len(), 5, "workspace sequence did not finish");
    let diagnostic = || Some("recorded diagnostic".to_string());
    assert_eq!(
        snapshots.as_slice(),
        &[
            (Some(Status::Stale), diagnostic()),
            (None, None),
            (Some(Status::Stale), diagnostic()),
            (Some(Status::Proved), diagnostic()),
            (Some(Status::Proved), None),
        ]
    );
    assert_eq!(verify_calls.load(Ordering::Relaxed), 1);
}

/// A review of one function with a contract per name.
fn review_with_all(names: &[&str]) -> Review {
    let mut review = review_with(names[0]);
    review.linked[0].contracts = names
        .iter()
        .enumerate()
        .map(|(i, n)| Theorem {
            name: (*n).into(),
            line: i + 1,
            statement: "stmt".into(),
            has_sorry: false,
        })
        .collect();
    review.statement_spans = vec![vec![vec![]; names.len()]];
    review
}

/// Two current theorems: `t` changed, `u` new; the baseline holds `t`, `u0` and `gone`.
fn two_pending_check() -> StatementCheck {
    let mut check = statement_check("t", StatementState::Changed);
    check.names = vec!["t".into(), "u".into()];
    check.report.theorems = vec![StatementState::Changed, StatementState::New];
    check.report.removed = vec!["gone".into()];
    check.snapshot = vec![("t".into(), "new".into()), ("u".into(), "stmt".into())];
    check.baseline = Some(vec![
        ("t".into(), "old".into()),
        ("gone".into(), "g".into()),
    ]);
    check
}

#[test]
fn accepting_one_writes_only_that_change_rechecks_and_leaves_review_states_alone() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    let accepted = Arc::new(AtomicBool::new(false));
    let written = Arc::new(std::sync::Mutex::new(Vec::new()));
    let writes = written.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("statements-accept-one-workspace");
        let flag = accepted.clone();
        let mut services = services_with(
            Arc::new(|_| Ok(review_with_all(&["t", "u"]))),
            Arc::new(move |_, _| {
                let mut check = two_pending_check();
                if flag.load(Ordering::SeqCst) {
                    // `t` was accepted; `u` and `gone` are still pending.
                    check.report.theorems[0] = StatementState::Unchanged;
                }
                Ok(check)
            }),
            Arc::new(|_, _, _| Err("accept all is not under test".into())),
            Arc::new(|_, _| Err("not under test".into())),
        );
        services.statements.accept_one = Arc::new(move |_, _, check, name| {
            let entries = accept_theorem(check.baseline.as_deref(), &check.snapshot, name)?;
            writes.lock().unwrap().push((name.to_string(), entries));
            accepted.store(true, Ordering::SeqCst);
            Ok(())
        });
        let targets = vec![target_at(&root, "src/a.rs")];
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        let mut before = None;
        let record = report.clone();
        cx.observe(&view, move |entity, cx| {
            let v = entity.read(cx);
            let states = review_states(&v.review, &[]);
            match (v.statements.state_of("t"), v.statements.state_of("u")) {
                (Some(StatementState::Changed), Some(StatementState::New)) if before.is_none() => {
                    before = Some(states);
                    entity.update(cx, |v, cx| v.start_accept_one("t".into(), cx));
                }
                (Some(StatementState::Unchanged), other) if before.is_some() => {
                    *record.borrow_mut() = Some((
                        before.take() == Some(states),
                        other,
                        v.notice.clone(),
                        v.statements.removed_offered(),
                    ));
                    cx.quit();
                }
                _ => {}
            }
        })
        .detach();
        stop_after(cx, 5000, |_| {});
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        Some((
            true,
            Some(StatementState::New),
            Some("Aceptado t".to_string()),
            vec!["gone".to_string()]
        ))
    );
    assert_eq!(
        *written.lock().unwrap(),
        vec![(
            "t".to_string(),
            vec![
                ("t".to_string(), "new".to_string()),
                ("gone".to_string(), "g".to_string())
            ]
        )],
        "only `t` changes; `u` is not added and `gone` stays"
    );
}

/// Two accepted theorems: `t` unchanged, `u` changed; the baseline holds both.
fn two_accepted_check() -> StatementCheck {
    let mut check = statement_check("t", StatementState::Unchanged);
    check.names = vec!["t".into(), "u".into()];
    check.report.theorems = vec![StatementState::Unchanged, StatementState::Changed];
    check.snapshot = vec![("t".into(), "a".into()), ("u".into(), "new".into())];
    check.baseline = Some(vec![("t".into(), "a".into()), ("u".into(), "b".into())]);
    check
}

#[test]
fn revoking_one_writes_only_that_removal_rechecks_and_leaves_the_rest_alone() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    let revoked = Arc::new(AtomicBool::new(false));
    let written = Arc::new(std::sync::Mutex::new(Vec::new()));
    let writes = written.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("statements-revoke-workspace");
        let flag = revoked.clone();
        let mut services = services_with(
            Arc::new(|_| Ok(review_with_all(&["t", "u"]))),
            Arc::new(move |_, _| {
                let mut check = two_accepted_check();
                if flag.load(Ordering::SeqCst) {
                    check.report.theorems[0] = StatementState::New;
                    check.baseline = Some(vec![("u".into(), "b".into())]);
                }
                Ok(check)
            }),
            Arc::new(|_, _, _| Err("accept all is not under test".into())),
            Arc::new(|_, _| Err("not under test".into())),
        );
        services.statements.revoke_one = Arc::new(move |_, _, check, name| {
            let entries = revoke_theorem(check.baseline.as_deref(), name)?;
            writes.lock().unwrap().push((name.to_string(), entries));
            revoked.store(true, Ordering::SeqCst);
            Ok(())
        });
        let targets = vec![target_at(&root, "src/a.rs")];
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        let mut before = None;
        let record = report.clone();
        cx.observe(&view, move |entity, cx| {
            let v = entity.read(cx);
            let states = review_states(&v.review, &[]);
            match (v.statements.state_of("t"), v.statements.state_of("u")) {
                (Some(StatementState::Unchanged), Some(StatementState::Changed))
                    if before.is_none() =>
                {
                    before = Some(states);
                    entity.update(cx, |v, cx| v.start_revoke("t".into(), cx));
                }
                (Some(StatementState::New), other) if before.is_some() => {
                    *record.borrow_mut() =
                        Some((before.take() == Some(states), other, v.notice.clone()));
                    cx.quit();
                }
                _ => {}
            }
        })
        .detach();
        stop_after(cx, 5000, |_| {});
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        Some((
            true,
            Some(StatementState::Changed),
            Some("Aceptación de t quitada".to_string())
        ))
    );
    assert_eq!(
        *written.lock().unwrap(),
        vec![("t".to_string(), vec![("u".to_string(), "b".to_string())])],
        "only `t` leaves the baseline"
    );
}

#[test]
fn clearing_needs_two_presses_and_both_removals_are_undone_by_start_undo() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    // 0 = accepted, 1 = cleared.
    let phase = Arc::new(AtomicUsize::new(0));
    let cleared = Arc::new(AtomicUsize::new(0));
    let clear_calls = cleared.clone();
    let total = cleared.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("statements-clear-workspace");
        let (on_check, on_clear, on_undo) = (phase.clone(), phase.clone(), phase);
        let mut services = services_with(
            Arc::new(|_| Ok(review_with_all(&["t", "u"]))),
            Arc::new(move |_, _| {
                let mut check = two_accepted_check();
                if on_check.load(Ordering::SeqCst) == 1 {
                    check.report.theorems = vec![StatementState::NoBaseline; 2];
                    check.baseline = None;
                    check.can_undo = true;
                }
                Ok(check)
            }),
            Arc::new(|_, _, _| Err("accept all is not under test".into())),
            Arc::new(move |_, _| {
                on_undo.store(0, Ordering::SeqCst);
                Ok(())
            }),
        );
        services.statements.clear_all = Arc::new(move |_, _, _| {
            clear_calls.fetch_add(1, Ordering::SeqCst);
            on_clear.store(1, Ordering::SeqCst);
            Ok(())
        });
        let targets = vec![target_at(&root, "src/a.rs")];
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        let (mut presses, mut before, mut undoing) = (None, None, false);
        let record = report.clone();
        let calls = cleared;
        cx.observe(&view, move |entity, cx| {
            let v = entity.read(cx);
            let states = review_states(&v.review, &[]);
            match v.statements.state_of("t") {
                Some(StatementState::Unchanged) if presses.is_none() => {
                    before = Some(states);
                    let first = entity.update(cx, |v, cx| {
                        v.press_clear(cx);
                        (calls.load(Ordering::SeqCst), v.confirm_clear)
                    });
                    presses = Some(first);
                    entity.update(cx, |v, cx| v.press_clear(cx));
                }
                Some(StatementState::NoBaseline) if !undoing => {
                    undoing = true;
                    entity.update(cx, |v, cx| v.start_undo(cx));
                }
                Some(StatementState::Unchanged) if undoing => {
                    *record.borrow_mut() = Some((
                        presses.take(),
                        before.take() == Some(states),
                        v.confirm_clear,
                    ));
                    cx.quit();
                }
                _ => {}
            }
        })
        .detach();
        stop_after(cx, 5000, |_| {});
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        Some((Some((0, true)), true, false)),
        "the first press only arms; nothing is written until the second"
    );
    assert_eq!(total.load(Ordering::SeqCst), 1, "cleared exactly once");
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

#[test]
fn the_pending_filter_shows_only_pending_functions_follows_accepts_and_leaves_states_alone() {
    let seen = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = seen.clone();
    let accepted = Arc::new(AtomicBool::new(false));
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("statements-filter-workspace");
        let flag = accepted.clone();
        let mut services = services_with(
            Arc::new(|_| Ok(review_for_filter())),
            Arc::new(move |_, _| {
                Ok(filter_check(if flag.load(Ordering::SeqCst) {
                    StatementState::Unchanged
                } else {
                    StatementState::Changed
                }))
            }),
            Arc::new(|_, _, _| Err("not under test".into())),
            Arc::new(|_, _| Err("not under test".into())),
        );
        let done = accepted.clone();
        services.statements.accept_one = Arc::new(move |_, _, _, _| {
            done.store(true, Ordering::SeqCst);
            Ok(())
        });
        let targets = vec![target_at(&root, "src/a.rs")];
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        let mut stage = 0;
        let mut states_before = None;
        let record = log.clone();
        cx.observe(&view, move |entity, cx| {
            let line = |v: &ReviewView, what: &str| {
                format!(
                    "{what}: visible={:?} items={} selected={} footer={:?}",
                    v.visible,
                    v.contracts.item_count(),
                    v.selected,
                    selection_text(v.filtered, &v.visible, v.selected, v.review.linked.len()),
                )
            };
            let v = entity.read(cx);
            match stage {
                0 if v.statements.state_of("b") == Some(StatementState::Changed) => {
                    stage = 1;
                    states_before = Some(review_states(&v.review, &[]));
                    record.borrow_mut().push(line(v, "all"));
                    entity.update(cx, |v, cx| {
                        v.set_statement_filter(StatementFilter::Pending, cx)
                    });
                }
                1 if v.statement_filter == StatementFilter::Pending => {
                    stage = 2;
                    record.borrow_mut().push(line(v, "pending"));
                    entity.update(cx, |v, cx| {
                        v.move_selection(1, cx);
                        v.move_selection(1, cx); // at the end: stays
                    });
                    record.borrow_mut().push(line(entity.read(cx), "down"));
                    entity.update(cx, |v, cx| v.move_selection(-1, cx));
                    record.borrow_mut().push(line(entity.read(cx), "up"));
                    // A function the filter hides can still be selected, e.g. from the Rust pane.
                    entity.update(cx, |v, cx| v.select(0, View::Lean, cx));
                    record.borrow_mut().push(line(entity.read(cx), "hidden"));
                    entity.update(cx, |v, cx| v.select(1, View::Rust, cx));
                    entity.update(cx, |v, cx| v.start_accept_one("b".into(), cx));
                }
                2 if v.statements.state_of("b") == Some(StatementState::Unchanged) => {
                    stage = 3;
                    record.borrow_mut().push(line(v, "accepted"));
                    record.borrow_mut().push(format!(
                        "states untouched: {}",
                        states_before.take() == Some(review_states(&v.review, &[]))
                    ));
                    entity.update(cx, |v, cx| v.set_statement_filter(StatementFilter::All, cx));
                    record.borrow_mut().push(line(entity.read(cx), "all again"));
                    cx.quit();
                }
                _ => {}
            }
        })
        .detach();
        stop_after(cx, 5000, |_| {});
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        [
            "all: visible=[0, 1, 2, 3] items=4 selected=0 footer=Some(\"Función 1 de 4\")",
            // `f0` is hidden, so the selection moves to the nearest visible function.
            "pending: visible=[1, 2] items=2 selected=1 footer=Some(\"Función 1 de 2 (filtrado)\")",
            "down: visible=[1, 2] items=2 selected=2 footer=Some(\"Función 2 de 2 (filtrado)\")",
            "up: visible=[1, 2] items=2 selected=1 footer=Some(\"Función 1 de 2 (filtrado)\")",
            "hidden: visible=[1, 2] items=2 selected=0 footer=Some(\"Función – de 2 (filtrado)\")",
            // `b` was accepted: `f1` has nothing pending any more and the selection moves on.
            "accepted: visible=[2] items=1 selected=2 footer=Some(\"Función 1 de 1 (filtrado)\")",
            "states untouched: true",
            "all again: visible=[0, 1, 2, 3] items=4 selected=2 footer=Some(\"Función 3 de 4\")",
        ]
    );
}

type Step = Box<dyn FnOnce(&Entity<ReviewView>, &mut App)>;

/// Opens target 0 of a two-file workspace and runs `steps` at 300 ms intervals.
fn with_open_draft(steps: Vec<Step>) {
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("draft-workspace");
        let targets = vec![target_at(&root, "src/a.rs"), target_at(&root, "src/b.rs")];
        let services = services_with(
            Arc::new(|_| Ok(review_with("t"))),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.spawn(async move |cx| {
            for step in steps {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                cx.update(|cx| step(&view, cx));
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn clicking_a_theorem_reveals_rust_and_repeat_clicks_keep_the_preview() {
    with_open_draft(vec![Box::new(|view, cx| {
        view.update(cx, |v, cx| {
            v.view = View::Lean;
            let key = summary::Key::Linked {
                target: 0,
                function: 0,
                contract: 0,
            };
            for _ in 0..2 {
                v.activate_theorem(&key, 0, cx);
                assert!(v.view == View::Both);
                assert!(v.nav.catalog.preview.contains(&key));
                let editor = &v.editor.as_ref().unwrap().editor;
                assert!(editor.read(cx).has_selection());
                editor.update(cx, |e, cx| e.deselect(cx));
            }
        });
    })]);
}

#[test]
fn a_theorem_follows_a_moved_definition_without_replacing_the_draft() {
    with_open_draft(vec![
        Box::new(|view, cx| {
            view.update(cx, |v, cx| {
                Arc::get_mut(&mut v.services).unwrap().functions = |text| {
                    assert_eq!(text, "// edited\nfn f() {}");
                    vec![RustFn {
                        name: "f".into(),
                        line: 2,
                    }]
                };
                v.editor
                    .as_ref()
                    .unwrap()
                    .editor
                    .update(cx, |e, cx| e.type_text("// edited\n", cx));
            });
        }),
        Box::new(|view, cx| {
            view.update(cx, |v, cx| {
                v.activate_theorem(
                    &summary::Key::Linked {
                        target: 0,
                        function: 0,
                        contract: 0,
                    },
                    0,
                    cx,
                )
            });
        }),
        Box::new(|view, cx| {
            let v = view.read(cx);
            let editor = v.editor.as_ref().unwrap().editor.clone();
            assert!(v.draft_modified(cx) && v.discard.is_none());
            assert_eq!(editor.read(cx).text(), "// edited\nfn f() {}");
            editor.update(cx, |e, cx| e.type_text("replacement", cx));
            assert_eq!(editor.read(cx).text(), "// edited\nreplacement");
        }),
    ]);
}

#[test]
fn a_definition_jump_rechecks_links_before_replacing_the_open_file() {
    with_open_draft(vec![
        Box::new(|view, cx| {
            view.update(cx, |v, cx| {
                let mut theorem = v.review.linked[0].contracts[0].clone();
                theorem.statement = "changed".into();
                v.open_at(1, Some(Jump::Definition(theorem)), cx);
            });
        }),
        Box::new(|view, cx| {
            view.update(cx, |v, cx| {
                assert_eq!(v.current, Some(0));
                v.nav.catalog.all = true;
                let theorem = v.review.linked[0].contracts[0].clone();
                v.open_at(1, Some(Jump::Definition(theorem)), cx);
            });
        }),
        Box::new(|view, cx| {
            let v = view.read(cx);
            assert_eq!(v.current, Some(1));
            assert!(v.editor.as_ref().unwrap().editor.read(cx).has_selection());
            let mut ambiguous = v.review.clone();
            ambiguous.linked.push(v.review.linked[0].clone());
            assert!(catalog::definition(&ambiguous, &v.review.linked[0].contracts[0]).is_none());
        }),
    ]);
}

/// A discard accepted for a file that then cannot be read is not owed to a later one.
#[test]
fn a_failed_open_never_makes_the_next_one_drop_the_draft() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("draft-workspace");
        let targets = ["src/a.rs", "src/bad.rs", "src/b.rs"]
            .map(|path| target_at(&root, path))
            .to_vec();
        let services = services_with(
            Arc::new(|t| {
                if t.rust.ends_with("src/bad.rs") {
                    Err(io::Error::other("unreadable"))
                } else {
                    Ok(review_with("t"))
                }
            }),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        let view = cx.new(|cx| test_view(services, &root, targets, cx));
        view.update(cx, |v, cx| v.open_target(0, cx));
        cx.spawn(async move |cx| {
            let wait = || cx.background_executor().timer(Duration::from_millis(300));
            wait().await;
            cx.update(|cx| {
                let draft = view.read(cx).editor.as_ref().unwrap().editor.clone();
                draft.update(cx, |e, cx| e.type_text("// edited\n", cx));
            });
            wait().await;
            cx.update(|cx| {
                view.update(cx, |v, cx| {
                    v.windows.replacing = true;
                    v.open_target(1, cx);
                });
            });
            wait().await;
            cx.update(|cx| view.update(cx, |v, cx| v.open_target(2, cx)));
            wait().await;
            cx.update(|cx| {
                let v = view.read(cx);
                *report.borrow_mut() = Some(v.unsaved_file(cx));
                cx.quit();
            });
        })
        .detach();
    });
    assert_eq!(
        seen.borrow_mut().take().expect("observed"),
        Some(PathBuf::from("draft-workspace/src/a.rs"))
    );
}

#[test]
fn each_open_file_keeps_its_draft_and_closing_an_edited_one_asks() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = |seen: &Rc<RefCell<Vec<String>>>| {
        let seen = seen.clone();
        move |view: &Entity<ReviewView>, cx: &mut App| {
            let v = view.read(cx);
            let text = v
                .editor
                .as_ref()
                .map(|d| d.editor.read(cx).text().to_owned());
            seen.borrow_mut().push(format!(
                "current={:?} windows={} text={text:?} asking={}",
                v.current,
                v.windows.files.len(),
                v.discard.is_some(),
            ));
        }
    };
    let (first, second, third, fourth) =
        (report(&seen), report(&seen), report(&seen), report(&seen));
    with_open_draft(vec![
        Box::new(|view, cx| {
            let draft = view.read(cx).editor.as_ref().unwrap().editor.clone();
            draft.update(cx, |e, cx| e.type_text("// edited\n", cx));
        }),
        // Its own step, as in the app: the edit is delivered before the next open.
        Box::new(|view, cx| view.update(cx, |v, cx| v.request_open_target(1, cx))),
        Box::new(move |view, cx| {
            first(view, cx);
            view.update(cx, |v, cx| v.request_open_target(0, cx));
        }),
        Box::new(move |view, cx| {
            second(view, cx);
            let path = view.read(cx).editor.as_ref().unwrap().path.clone();
            view.update(cx, |v, cx| {
                v.close_file(crate::ui::windows::WindowRef::File(path), cx)
            });
        }),
        Box::new(move |view, cx| {
            third(view, cx);
            view.update(cx, |v, cx| v.confirm_discard(cx));
        }),
        Box::new(move |view, cx| fourth(view, cx)),
    ]);
    let edited = "text=Some(\"// edited\\nfn f() {}\")";
    assert_eq!(
        *seen.borrow(),
        [
            "current=Some(1) windows=2 text=Some(\"fn f() {}\") asking=false".to_owned(),
            format!("current=Some(0) windows=2 {edited} asking=false"),
            format!("current=Some(0) windows=2 {edited} asking=true"),
            "current=Some(1) windows=1 text=Some(\"fn f() {}\") asking=false".to_owned(),
        ]
    );
}

#[test]
fn discarding_asks_first_and_only_the_confirmation_restores_the_saved_text() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (a, b, c) = (seen.clone(), seen.clone(), seen.clone());
    with_open_draft(vec![
        Box::new(move |view, cx| {
            let draft = view.read(cx).editor.as_ref().unwrap().editor.clone();
            draft.update(cx, |e, cx| e.type_text("x", cx));
            view.update(cx, |v, cx| v.ask(Pending::Discard, cx));
            a.borrow_mut().push(format!(
                "asked: {:?} {:?}",
                view.read(cx).discard,
                draft.read(cx).text()
            ));
        }),
        Box::new(move |view, cx| {
            // «Cancelar» (window-less path): the answer is dropped, the text stays.
            view.update(cx, |v, _| v.discard = None);
            let draft = view.read(cx).editor.as_ref().unwrap().editor.clone();
            b.borrow_mut()
                .push(format!("cancelled: {:?}", draft.read(cx).text()));
            view.update(cx, |v, cx| v.ask(Pending::Discard, cx));
            view.update(cx, |v, cx| v.confirm_discard(cx));
            let editor = draft.read(cx);
            c.borrow_mut().push(format!(
                "confirmed: {:?} modified={} discard={:?}",
                editor.text(),
                editor.modified(),
                view.read(cx).discard
            ));
        }),
    ]);
    assert_eq!(
        *seen.borrow(),
        [
            "asked: Some(Discard) \"xfn f() {}\"",
            "cancelled: \"xfn f() {}\"",
            "confirmed: \"fn f() {}\" modified=false discard=None"
        ]
    );
}

#[test]
fn theorem_search_must_match_the_same_contract_as_pending() {
    gpui_platform::headless().run(|cx| {
        let services = services_with(
            Arc::new(|_| unreachable!()),
            Arc::new(|_, _| unreachable!()),
            Arc::new(|_, _, _| unreachable!()),
            Arc::new(|_, _| unreachable!()),
        );
        let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
        view.update(cx, |v, cx| {
            let mut review = review_for_filter();
            review.linked[1].contracts[0].statement = "∀ n, n ≥ 0".into();
            v.show_review(Some(0), review);
            v.statements = StatementsView::from_result(Ok(filter_check(StatementState::Changed)));
            v.set_statement_filter(StatementFilter::Pending, cx);
            v.search_theorems("C", cx);
            assert!(v.visible.is_empty());
            v.search_theorems("≥ 0", cx);
            assert_eq!(v.visible, [1]);
            v.search_theorems("", cx);
            assert_eq!(v.visible, [1, 2]);
        });
        stop_after(cx, 10, |_| {});
    });
}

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

#[test]
fn workspace_text_is_editable_and_saved_without_rust_analysis() {
    let files = Arc::new(MemoryProject::default());
    *files.0.lock().unwrap() = "theorem".into();
    let disk = files.clone();
    let saved = Rc::new(RefCell::new(false));
    let report = saved.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("demo");
        let mut services = services_with(
            Arc::new(|_| unreachable!()),
            Arc::new(|_, _| unreachable!()),
            Arc::new(|_, _, _| unreachable!()),
            Arc::new(|_, _| unreachable!()),
        );
        services.navigation = disk.clone();
        services.save = Arc::new(move |root, path, before, edited| {
            assert_eq!(path, root.unwrap().join("Proof.lean"));
            let mut text = disk.0.lock().unwrap();
            assert_eq!(*text, before);
            *text = edited.into();
            Ok(())
        });
        let view = cx.new(|cx| test_view(services, &root, vec![], cx));
        let mut edited = false;
        cx.observe(&view, move |entity, cx| {
            let v = entity.read(cx);
            let Some(draft) = v.editor.as_ref() else {
                return;
            };
            if !edited {
                edited = true;
                draft
                    .editor
                    .clone()
                    .update(cx, |e, cx| e.type_text("-- ", cx));
                entity.update(cx, |v, cx| v.save(cx));
            } else if v.notice.as_deref() == Some(SAVED_NOTICE) {
                *report.borrow_mut() = v.current.is_none()
                    && v.review.linked.is_empty()
                    && v.session.evidence().needs_run
                    && !v.draft_modified(cx);
                cx.quit();
            }
        })
        .detach();
        view.update(cx, |v, cx| {
            v.open_document(None, root.join("Proof.lean"), None, cx)
        });
        stop_after(cx, 5000, move |_| drop(view));
    });
    assert!(*saved.borrow());
    assert_eq!(*files.0.lock().unwrap(), "-- theorem");
}

#[test]
fn the_panel_is_only_the_editor_when_no_theorem_pane_is_available() {
    use pr00fview_core::{application::panel::Layout as PanelLayout, domain::panel::Category};
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("panel-layout-workspace");
        let services = || {
            services_with(
                Arc::new(|_| Ok(review_with("t"))),
                Arc::new(|_, _| Ok(statement_check("t", StatementState::Unchanged))),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            )
        };
        let observe = |view: &ReviewView| {
            report
                .borrow_mut()
                .push((view.has_theorems(), view.panel_layout()));
        };
        // A Rust-only folder: nothing to show beside the code.
        let rust_only =
            cx.new(|cx| test_view(services(), &root, vec![target_at(&root, "src/a.rs")], cx));
        observe(rust_only.read(cx));
        // Lean specs found by the catalog scan, without a linked contract.
        let catalog = cx.new(|cx| test_view(services(), &root, vec![], cx));
        catalog.update(cx, |v, _| v.nav.has_lean = true);
        observe(catalog.read(cx));
        // A linked Lean contract for the open file.
        let mut linked = target_at(&root, "src/b.rs");
        linked.lean = vec!["v/B.lean".into()];
        let contract = cx.new(|cx| test_view(services(), &root, vec![linked], cx));
        contract.update(cx, |v, _| v.current = Some(0));
        observe(contract.read(cx));
        stop_after(cx, 50, |_| {});
        cx.on_app_quit(move |_| {
            let _ = (&rust_only, &catalog, &contract);
            async {}
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        vec![
            (false, PanelLayout::Editor),
            (true, PanelLayout::List(Category::Theorems)),
            (true, PanelLayout::List(Category::Theorems)),
        ]
    );
}

mod gathered_panel {
    use super::*;
    use pr00fview_core::{
        application::panel::Layout as PanelLayout,
        domain::panel::{Category, Declaration, Identity, Relation, Scope},
        ports::{
            extension::{Detection, Discovery, Inventory, Provider, ProviderError},
            files::FileReader,
        },
    };

    struct Fake {
        id: &'static str,
        category: Category,
        result: Result<Vec<Declaration>, String>,
        delay: u64,
    }

    impl Provider for Fake {
        fn id(&self) -> &str {
            self.id
        }
        fn category(&self) -> Category {
            self.category
        }
        fn detect(&self, _inventory: &Inventory) -> Result<Vec<Detection>, ProviderError> {
            Ok(vec![Detection {
                root: PathBuf::new(),
                reason: "test".into(),
                files: vec![],
            }])
        }
        fn discover(
            &self,
            _detection: &Detection,
            file: &Path,
            _reader: &dyn FileReader,
        ) -> Result<Discovery, ProviderError> {
            std::thread::sleep(Duration::from_millis(self.delay));
            match &self.result {
                Ok(found) => Ok(Discovery {
                    declarations: found.iter().map(|d| place(d.clone(), file)).collect(),
                    warnings: vec![],
                }),
                Err(message) => Err(ProviderError(message.clone())),
            }
        }
    }

    /// `gather` derives relations from paths and links, so the fake places each declaration
    /// where the relation it was written with comes out the same for the open `file`.
    fn place(mut d: Declaration, file: &Path) -> Declaration {
        let sibling = |name: String| file.with_file_name(name);
        let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        match d.relation {
            Relation::DeclaredHere => d.identity.path = file.to_path_buf(),
            Relation::Explicit => {
                d.identity.path = sibling("linked-model.rs".into());
                d.links = vec![file.to_path_buf()];
            }
            Relation::Possible => d.identity.path = sibling(format!("{stem}.test.rs")),
            Relation::Unlinked => d.identity.path = PathBuf::from("elsewhere/unrelated.rs"),
        }
        d
    }

    fn found(id: &'static str, category: Category) -> Box<dyn Provider> {
        let declaration = Declaration {
            identity: Identity {
                provider: id.into(),
                root: PathBuf::new(),
                path: PathBuf::from("src/a.rs"),
                key: "k".into(),
            },
            label: "k".into(),
            line: 1,
            relation: Relation::DeclaredHere,
            links: vec![],
        };
        Box::new(Fake {
            id,
            category,
            result: Ok(vec![declaration]),
            delay: 0,
        })
    }

    fn failing(id: &'static str, category: Category) -> Box<dyn Provider> {
        Box::new(Fake {
            id,
            category,
            result: Err("cannot read".into()),
            delay: 0,
        })
    }

    fn with_providers(providers: Vec<Box<dyn Provider>>) -> Services {
        Services {
            providers: Arc::new(providers),
            ..services_with(
                Arc::new(|_| Ok(review_with("t"))),
                Arc::new(|_, _| Err("not under test".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            )
        }
    }

    #[test]
    fn without_an_open_file_the_project_is_still_listed() {
        let seen = Rc::new(RefCell::new(None));
        let report = seen.clone();
        gpui_platform::headless().run(move |cx| {
            let services = with_providers(vec![found("tests", Category::Tests)]);
            let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
            view.update(cx, |v, cx| {
                v.ext.pending = false;
                v.load_panel(cx);
            });
            let after = view.clone();
            later(cx, 300, move |cx| {
                after.update(cx, |v, cx| {
                    let in_file = v.rows(Category::Tests).len();
                    v.choose_scope(Scope::Project, cx);
                    let in_project = v.rows(Category::Tests).len();
                    *report.borrow_mut() = Some((v.current_category(), in_file, in_project));
                });
            });
            stop_after(cx, 500, |_| {});
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
        assert_eq!(*seen.borrow(), Some((Some(Category::Tests), 0, 1)));
    }

    /// Opens a file in a view, gathers, and reports the layout once the answer had time to land.
    /// `meanwhile` runs right after `load_panel`, before any answer.
    fn layout_after(
        providers: Vec<Box<dyn Provider>>,
        lean: bool,
        meanwhile: fn(&mut ReviewView),
    ) -> PanelLayout {
        let seen = Rc::new(RefCell::new(None));
        let report = seen.clone();
        gpui_platform::headless().run(move |cx| {
            let root = PathBuf::from("gathered-panel-workspace");
            let view = cx.new(|cx| test_view(with_providers(providers), &root, vec![], cx));
            view.update(cx, |v, cx| {
                v.nav.has_lean = lean;
                v.new_draft(root.join("src/a.rs"), cx);
                v.load_panel(cx);
                meanwhile(v);
            });
            let finished = view.clone();
            stop_after(cx, 400, move |cx| {
                *report.borrow_mut() = Some(finished.read(cx).panel_layout());
            });
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
        seen.borrow_mut().take().expect("layout observed")
    }

    #[test]
    fn a_failing_provider_keeps_its_tab_and_hides_nothing() {
        let layout = layout_after(
            vec![
                failing("vitest", Category::Tests),
                found("tla", Category::Properties),
            ],
            true,
            |_| {},
        );
        assert_eq!(
            layout,
            PanelLayout::Tabs(vec![
                Category::Tests,
                Category::Properties,
                Category::Theorems
            ])
        );
    }

    #[test]
    fn declarations_and_lean_make_tests_and_theorems_tabs() {
        let layout = layout_after(vec![found("vitest", Category::Tests)], true, |_| {});
        assert_eq!(
            layout,
            PanelLayout::Tabs(vec![Category::Tests, Category::Theorems])
        );
    }

    #[test]
    fn an_answer_after_the_epoch_changed_is_dropped() {
        let layout = layout_after(vec![found("vitest", Category::Tests)], false, |v| {
            v.session.begin_gather();
        });
        assert_eq!(layout, PanelLayout::Editor);
    }

    #[test]
    fn an_answer_after_the_project_changed_is_dropped() {
        let layout = layout_after(vec![found("vitest", Category::Tests)], false, |v| {
            v.session.bump_workspace();
        });
        assert_eq!(layout, PanelLayout::Editor);
    }

    #[test]
    fn without_providers_the_layout_is_the_lean_one() {
        assert_eq!(layout_after(vec![], false, |_| {}), PanelLayout::Editor);
        assert_eq!(
            layout_after(vec![], true, |_| {}),
            PanelLayout::List(Category::Theorems)
        );
    }

    pub(super) fn many(
        id: &'static str,
        category: Category,
        n: usize,
        delay: u64,
    ) -> Box<dyn Provider> {
        let declarations = (0..n)
            .map(|i| Declaration {
                identity: Identity {
                    provider: id.into(),
                    root: PathBuf::new(),
                    path: PathBuf::from("src/a.rs"),
                    key: format!("k{i}"),
                },
                label: format!("k{i}"),
                line: i + 1,
                relation: Relation::DeclaredHere,
                links: vec![],
            })
            .collect();
        Box::new(Fake {
            id,
            category,
            result: Ok(declarations),
            delay,
        })
    }

    /// Runs `step` after `ms` while the app keeps running.
    pub(super) fn later(cx: &mut App, ms: u64, step: impl FnOnce(&mut App) + 'static) {
        let timer = cx.background_executor().timer(Duration::from_millis(ms));
        cx.spawn(async move |cx| {
            timer.await;
            cx.update(step);
        })
        .detach();
    }

    /// Opens `src/a.rs` with a draft and gathers. `script` runs at 500 ms; the app quits at
    /// `quit` ms, so follow-up steps scheduled with `later` must land before that.
    fn scripted(
        providers: Vec<Box<dyn Provider>>,
        quit: u64,
        script: impl FnOnce(&Entity<ReviewView>, &mut App) + 'static,
    ) {
        gpui_platform::headless().run(move |cx| {
            let root = PathBuf::from("gathered-panel-workspace");
            let view = cx.new(|cx| test_view(with_providers(providers), &root, vec![], cx));
            view.update(cx, |v, cx| {
                v.new_draft(root.join("src/a.rs"), cx);
                v.load_panel(cx);
            });
            let scripted = view.clone();
            later(cx, 500, move |cx| script(&scripted, cx));
            stop_after(cx, quit, |_| {});
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
    }

    #[test]
    fn the_tab_label_names_the_category_and_its_own_count() {
        use super::super::panel::tab_label;
        assert_eq!(tab_label(Category::Tests, 3), "Tests 3");
        assert_eq!(
            tab_label(Category::Properties, 0),
            format!("{} 0", tr("Propiedades", "Properties"))
        );
        assert_eq!(
            tab_label(Category::Theorems, 12),
            format!("{} 12", tr("Teoremas", "Theorems"))
        );
    }

    #[test]
    fn only_a_relation_from_another_file_has_a_badge() {
        use super::super::panel::relation_text;
        assert_eq!(relation_text(Relation::DeclaredHere), None);
        assert_eq!(relation_text(Relation::Unlinked), None);
        let explicit = relation_text(Relation::Explicit).expect("badge");
        let possible = relation_text(Relation::Possible).expect("badge");
        assert_ne!(explicit, possible);
        // The glyph alone tells them apart too.
        assert_ne!(explicit.chars().next(), possible.chars().next());
    }

    #[test]
    fn the_notice_lists_failed_tools_and_not_partial_readings() {
        use super::super::panel::notice_line;
        use pr00fview_core::application::panel::{Failure, Gathered};
        let mut g = Gathered::default();
        assert_eq!(notice_line(&g), None);
        // A partial reading is not shown; a tool that failed is.
        g.warnings.push(("tla".into(), "dynamic case".into()));
        assert_eq!(notice_line(&g), None);
        g.failures.push(Failure {
            provider: "vitest".into(),
            message: "not installed".into(),
        });
        assert_eq!(notice_line(&g).as_deref(), Some("vitest: not installed"));
    }

    #[test]
    fn the_tab_choice_survives_opening_another_file() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let report = seen.clone();
        scripted(
            vec![
                found("vitest", Category::Tests),
                found("tla", Category::Properties),
            ],
            1200,
            move |view, cx| {
                view.update(cx, |v, cx| {
                    v.choose_tab(Category::Properties, cx);
                    let root = v.root.clone().unwrap();
                    v.open_document(None, root.join("src/b.rs"), None, cx);
                });
                let view = view.clone();
                later(cx, 400, move |cx| {
                    let v = view.read(cx);
                    report.borrow_mut().push((
                        v.current_category(),
                        v.editor
                            .as_ref()
                            .is_some_and(|d| d.path.ends_with("src/b.rs")),
                    ));
                });
            },
        );
        assert_eq!(*seen.borrow(), vec![(Some(Category::Properties), true)]);
    }

    #[test]
    fn opening_another_file_drops_the_previous_declarations_until_the_new_answer() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let report = seen.clone();
        scripted(
            vec![many("vitest", Category::Tests, 2, 250)],
            1500,
            move |view, cx| {
                let landed = view.read(cx).gathered.categories();
                report.borrow_mut().push(landed);
                view.update(cx, |v, cx| {
                    let root = v.root.clone().unwrap();
                    v.open_document(None, root.join("src/b.rs"), None, cx);
                });
                let (early, late) = (view.clone(), view.clone());
                let (a, b) = (report.clone(), report.clone());
                later(cx, 100, move |cx| {
                    a.borrow_mut().push(early.read(cx).gathered.categories())
                });
                later(cx, 600, move |cx| {
                    b.borrow_mut().push(late.read(cx).gathered.categories())
                });
            },
        );
        assert_eq!(
            *seen.borrow(),
            vec![vec![Category::Tests], vec![], vec![Category::Tests]]
        );
    }

    #[test]
    fn choosing_a_tab_leaves_the_draft_alone() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let report = seen.clone();
        scripted(
            vec![
                found("vitest", Category::Tests),
                found("tla", Category::Properties),
            ],
            800,
            move |view, cx| {
                let draft = view.read(cx).editor.as_ref().unwrap().editor.clone();
                draft.update(cx, |e, cx| e.type_text("-- ", cx));
                let snapshot = |v: &ReviewView, cx: &App| {
                    let editor = v.editor.as_ref().unwrap().editor.read(cx);
                    (editor.text().to_string(), v.draft_modified(cx))
                };
                report.borrow_mut().push(snapshot(view.read(cx), cx));
                view.update(cx, |v, cx| v.choose_tab(Category::Properties, cx));
                report.borrow_mut().push(snapshot(view.read(cx), cx));
            },
        );
        let seen = seen.borrow();
        assert!(seen[0].1 && seen[0].0.starts_with("-- "));
        assert_eq!(seen[0], seen[1]);
    }

    #[test]
    fn the_selected_row_is_kept_per_tab() {
        let seen = Rc::new(RefCell::new(None));
        let report = seen.clone();
        scripted(
            vec![
                many("vitest", Category::Tests, 3, 0),
                many("tla", Category::Properties, 3, 0),
            ],
            800,
            move |view, cx| {
                view.update(cx, |v, cx| {
                    v.choose_tab(Category::Tests, cx);
                    v.pick_row(Category::Tests, 2, cx);
                    v.choose_tab(Category::Properties, cx);
                    v.pick_row(Category::Properties, 1, cx);
                    v.choose_tab(Category::Tests, cx);
                });
                let v = view.read(cx);
                *report.borrow_mut() = Some((
                    v.panel.selected(Category::Tests),
                    v.panel.selected(Category::Properties),
                    v.current_category(),
                ));
            },
        );
        assert_eq!(
            seen.borrow_mut().take(),
            Some((2, 1, Some(Category::Tests)))
        );
    }

    #[test]
    fn on_a_provider_tab_the_arrows_move_its_rows_and_the_lean_actions_are_off() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let report = seen.clone();
        scripted(
            vec![many("vitest", Category::Tests, 3, 0)],
            800,
            move |view, cx| {
                view.update(cx, |v, cx| {
                    v.nav.has_lean = true;
                    v.choose_tab(Category::Tests, cx);
                });
                report
                    .borrow_mut()
                    .push((view.read(cx).lean_actions_on(), 0));
                for step in [1, 1, 1, -1] {
                    view.update(cx, |v, cx| v.step_provider_row(step, cx));
                    let v = view.read(cx);
                    report
                        .borrow_mut()
                        .push((v.lean_actions_on(), v.panel.selected(Category::Tests)));
                }
                view.update(cx, |v, cx| v.choose_tab(Category::Theorems, cx));
                report
                    .borrow_mut()
                    .push((view.read(cx).lean_actions_on(), 0));
            },
        );
        // Clamped at the last row; Lean actions return with the Theorems tab.
        assert_eq!(
            *seen.borrow(),
            [
                (false, 0),
                (false, 1),
                (false, 2),
                (false, 2),
                (false, 1),
                (true, 0)
            ]
        );
    }

    #[test]
    fn the_provider_footer_counts_its_declarations_and_the_lean_one_stays_separate() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let report = seen.clone();
        scripted(
            vec![many("vitest", Category::Tests, 3, 0)],
            800,
            move |view, cx| {
                view.update(cx, |v, _| v.nav.has_lean = true);
                let v = view.read(cx);
                report.borrow_mut().push((
                    v.tab_count(Category::Tests),
                    v.provider_tab(),
                    v.tab_count(Category::Theorems),
                ));
                view.update(cx, |v, cx| v.choose_tab(Category::Theorems, cx));
                report
                    .borrow_mut()
                    .push((0, view.read(cx).provider_tab(), 0));
            },
        );
        assert_eq!(
            *seen.borrow(),
            vec![(3, Some(Category::Tests), 0), (0, None, 0)]
        );
    }

    fn labeled(
        id: &'static str,
        category: Category,
        rows: &[(&str, Relation)],
    ) -> Box<dyn Provider> {
        let declarations = rows
            .iter()
            .enumerate()
            .map(|(i, (label, relation))| Declaration {
                identity: Identity {
                    provider: id.into(),
                    root: PathBuf::new(),
                    path: PathBuf::from("src/b.rs"),
                    key: format!("{label}{i}"),
                },
                label: (*label).into(),
                line: i + 1,
                relation: *relation,
                links: vec![],
            })
            .collect();
        Box::new(Fake {
            id,
            category,
            result: Ok(declarations),
            delay: 0,
        })
    }

    pub(super) fn type_in_search(view: &Entity<ReviewView>, text: &str, cx: &mut App) {
        let input = view
            .read(cx)
            .nav
            .field(super::super::Field::Theorems)
            .clone();
        input.update(cx, |e, cx| e.type_text(text, cx));
    }

    fn shown(view: &Entity<ReviewView>, cx: &App) -> String {
        let v = view.read(cx);
        v.nav
            .field(super::super::Field::Theorems)
            .read(cx)
            .text()
            .to_string()
    }

    pub(super) fn labels(v: &ReviewView, category: Category) -> Vec<String> {
        v.rows(category).iter().map(|d| d.label.clone()).collect()
    }

    pub(super) type Step = Box<dyn FnOnce(&Entity<ReviewView>, &mut App)>;

    /// Runs one step per app update, so the input's change events land between steps.
    pub(super) fn steps(cx: &mut App, view: &Entity<ReviewView>, list: Vec<Step>) {
        for (i, step) in list.into_iter().enumerate() {
            let view = view.clone();
            later(cx, 60 * (i as u64 + 1), move |cx| step(&view, cx));
        }
    }

    pub(super) fn tab(category: Category) -> Step {
        Box::new(move |view, cx| view.update(cx, |v, cx| v.choose_tab(category, cx)))
    }

    pub(super) fn typing(text: &'static str) -> Step {
        Box::new(move |view, cx| type_in_search(view, text, cx))
    }

    #[test]
    fn each_tab_keeps_its_own_search_text_and_filters_only_its_rows() {
        type Seen = (String, String, String, String, Option<Vec<String>>);
        let seen: Rc<RefCell<Vec<Seen>>> = Rc::default();
        let tests = [
            ("alpha", Relation::DeclaredHere),
            ("Beta", Relation::DeclaredHere),
        ];
        let providers = vec![
            labeled("vitest", Category::Tests, &tests),
            labeled(
                "tla",
                Category::Properties,
                &[("x1", Relation::DeclaredHere)],
            ),
        ];
        let report = seen.clone();
        scripted(providers, 1500, move |view, cx| {
            let note = |report: Rc<RefCell<Vec<Seen>>>| -> Step {
                Box::new(move |view, cx| {
                    let v = view.read(cx);
                    report.borrow_mut().push((
                        shown(view, cx),
                        v.panel.query(Category::Tests).to_string(),
                        v.panel.query(Category::Properties).to_string(),
                        v.nav.theorem_query.clone(),
                        v.provider_tab().map(|c| labels(v, c)),
                    ));
                })
            };
            view.update(cx, |v, _| v.nav.has_lean = true);
            steps(
                cx,
                view,
                vec![
                    tab(Category::Tests),
                    typing("BE"),
                    note(report.clone()),
                    tab(Category::Properties),
                    note(report.clone()),
                    typing("y"),
                    tab(Category::Theorems),
                    typing("Zz"),
                    note(report.clone()),
                    tab(Category::Tests),
                    note(report.clone()),
                    tab(Category::Theorems),
                    note(report),
                ],
            );
        });
        let row = |a: &str, b: &str, c: &str, d: &str, e: Option<&[&str]>| -> Seen {
            (
                a.into(),
                b.into(),
                c.into(),
                d.into(),
                e.map(|l| l.iter().map(|s| s.to_string()).collect()),
            )
        };
        assert_eq!(
            *seen.borrow(),
            vec![
                row("BE", "BE", "", "", Some(&["Beta"])),
                row("", "BE", "", "", Some(&["x1"])),
                row("Zz", "BE", "y", "zz", None),
                row("BE", "BE", "y", "zz", Some(&["Beta"])),
                row("Zz", "BE", "y", "zz", None),
            ]
        );
    }

    #[test]
    fn the_filter_also_matches_the_provider_id_and_keeps_the_selection_on_visible_rows() {
        let seen: Rc<RefCell<Vec<usize>>> = Rc::default();
        let providers = vec![labeled(
            "vitest",
            Category::Tests,
            &[("a", Relation::DeclaredHere), ("b", Relation::DeclaredHere)],
        )];
        let report = seen.clone();
        scripted(providers, 1200, move |view, cx| {
            let (r1, r2, r3) = (report.clone(), report.clone(), report);
            steps(
                cx,
                view,
                vec![
                    typing("VITE"),
                    Box::new(move |view, cx| {
                        r1.borrow_mut()
                            .push(view.read(cx).rows(Category::Tests).len());
                        view.update(cx, |v, cx| v.step_provider_row(1, cx));
                    }),
                    Box::new(move |view, cx| {
                        r2.borrow_mut()
                            .push(view.read(cx).selected_row(Category::Tests));
                        view.update(cx, |v, _| v.panel.select(Category::Tests, 1));
                    }),
                    typing("zz"),
                    Box::new(move |view, cx| {
                        let v = view.read(cx);
                        r3.borrow_mut().push(v.rows(Category::Tests).len());
                        r3.borrow_mut().push(v.selected_row(Category::Tests));
                    }),
                ],
            );
        });
        assert_eq!(*seen.borrow(), vec![2, 1, 0, 0]);
    }

    #[test]
    fn the_scope_changes_the_counts_and_clamps_the_selection() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let report = seen.clone();
        scripted(
            vec![labeled(
                "vitest",
                Category::Tests,
                &[
                    ("a", Relation::DeclaredHere),
                    ("b", Relation::Unlinked),
                    ("c", Relation::Unlinked),
                ],
            )],
            800,
            move |view, cx| {
                report
                    .borrow_mut()
                    .push((view.read(cx).tab_count(Category::Tests), 0));
                view.update(cx, |v, cx| v.choose_scope(Scope::Project, cx));
                view.update(cx, |v, _| v.panel.select(Category::Tests, 2));
                let v = view.read(cx);
                report.borrow_mut().push((
                    v.tab_count(Category::Tests),
                    v.selected_row(Category::Tests),
                ));
                view.update(cx, |v, cx| v.choose_scope(Scope::File, cx));
                let v = view.read(cx);
                report.borrow_mut().push((
                    v.tab_count(Category::Tests),
                    v.selected_row(Category::Tests),
                ));
            },
        );
        assert_eq!(*seen.borrow(), vec![(1, 0), (3, 2), (1, 0)]);
    }

    #[test]
    fn an_empty_file_scope_offers_the_project_and_the_button_switches_to_it() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let report = seen.clone();
        scripted(
            vec![labeled(
                "vitest",
                Category::Tests,
                &[("a", Relation::Unlinked), ("b", Relation::Unlinked)],
            )],
            800,
            move |view, cx| {
                let v = view.read(cx);
                report.borrow_mut().push((
                    v.offers_project(Category::Tests),
                    v.rows(Category::Tests).len(),
                ));
                view.update(cx, |v, cx| v.choose_scope(Scope::Project, cx));
                let v = view.read(cx);
                report.borrow_mut().push((
                    v.offers_project(Category::Tests),
                    v.rows(Category::Tests).len(),
                ));
            },
        );
        assert_eq!(*seen.borrow(), vec![(true, 0), (false, 2)]);
    }

    #[test]
    fn enter_opens_the_selected_filtered_row_without_changing_tab_or_scope() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let report = seen.clone();
        let providers = vec![labeled(
            "vitest",
            Category::Tests,
            &[("one", Relation::Possible), ("two", Relation::Possible)],
        )];
        scripted(providers, 1500, move |view, cx| {
            steps(
                cx,
                view,
                vec![
                    typing("two"),
                    Box::new(|view, cx| view.update(cx, |v, cx| v.open_selected_row(cx))),
                    Box::new(move |view, cx| {
                        let v = view.read(cx);
                        report.borrow_mut().push((
                            v.editor
                                .as_ref()
                                .is_some_and(|d| d.path.ends_with("src/a.test.rs")),
                            v.current_category(),
                            v.panel.scope(),
                            v.panel.query(Category::Tests).to_string(),
                        ));
                    }),
                ],
            );
        });
        assert_eq!(
            *seen.borrow(),
            vec![(true, Some(Category::Tests), Scope::File, "two".into())]
        );
    }

    #[test]
    fn the_scope_and_each_tab_query_survive_opening_another_file() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let report = seen.clone();
        let providers = vec![
            labeled("vitest", Category::Tests, &[("k1", Relation::Unlinked)]),
            labeled(
                "tla",
                Category::Properties,
                &[("p1", Relation::DeclaredHere)],
            ),
        ];
        scripted(providers, 2000, move |view, cx| {
            steps(
                cx,
                view,
                vec![
                    Box::new(|view, cx| {
                        view.update(cx, |v, cx| v.choose_scope(Scope::Project, cx))
                    }),
                    tab(Category::Properties),
                    typing("p"),
                    tab(Category::Tests),
                    typing("k"),
                    Box::new(|view, cx| {
                        view.update(cx, |v, cx| {
                            let root = v.root.clone().unwrap();
                            v.open_document(None, root.join("src/b.rs"), None, cx);
                        })
                    }),
                    Box::new(|_, _| {}),
                    Box::new(|_, _| {}),
                    Box::new(|_, _| {}),
                    Box::new(|_, _| {}),
                    Box::new(|_, _| {}),
                    Box::new(|_, _| {}),
                    Box::new(move |view, cx| {
                        let text = shown(view, cx);
                        let v = view.read(cx);
                        report.borrow_mut().push((
                            v.panel.scope(),
                            v.panel.query(Category::Properties).to_string(),
                            v.panel.query(Category::Tests).to_string(),
                            text,
                            v.rows(Category::Tests).len(),
                        ));
                    }),
                ],
            );
        });
        assert_eq!(
            *seen.borrow(),
            vec![(Scope::Project, "p".into(), "k".into(), "k".into(), 1)]
        );
    }

    // ── Settings → Extensions ──────────────────────────────────────────────────────────
    use super::super::extensions::integration_rows;
    use pr00fview_core::domain::panel::Mode;

    type SaveLog = Arc<std::sync::Mutex<Vec<(String, Mode, Vec<PathBuf>)>>>;

    thread_local! {
        /// What `save_prefs` received in the test running on this thread.
        static SAVES: SaveLog = Arc::default();
    }

    fn prefs_services(
        providers: Vec<Box<dyn Provider>>,
        prefs: Prefs,
        fail_save: bool,
    ) -> Services {
        let log = SAVES.with(|s| s.clone());
        Services {
            load_prefs: Arc::new(move |_| (prefs.clone(), vec![])),
            activation: None,
            updates: None,
            save_prefs: Arc::new(move |_, id, mode, manual| {
                log.lock()
                    .unwrap()
                    .push((id.to_owned(), mode, manual.to_vec()));
                if fail_save {
                    Err(io::Error::other("disk full"))
                } else {
                    Ok(())
                }
            }),
            tool_status: Arc::new(|_, id| Some(format!("local {id} not found"))),
            ..with_providers(providers)
        }
    }

    /// Opens `src/a.rs` like a workspace does (prefs first), then runs `script` at 500 ms.
    fn drive(
        services: Services,
        lean: bool,
        quit: u64,
        script: impl FnOnce(&Entity<ReviewView>, &mut App) + 'static,
    ) {
        gpui_platform::headless().run(move |cx| {
            let root = PathBuf::from("gathered-panel-workspace");
            let view = cx.new(|cx| test_view(services, &root, vec![], cx));
            view.update(cx, |v, cx| {
                v.nav.has_lean = lean;
                v.load_extension_prefs(cx);
                v.new_draft(root.join("src/a.rs"), cx);
                v.load_panel(cx);
            });
            let scripted = view.clone();
            later(cx, 500, move |cx| script(&scripted, cx));
            stop_after(cx, quit, |_| {});
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
    }

    fn off() -> Prefs {
        Prefs::from([("vitest".to_string(), (Mode::Off, vec![]))])
    }

    fn observe<T: 'static>(
        services: Services,
        lean: bool,
        read: impl Fn(&ReviewView) -> T + 'static,
    ) -> T {
        let seen = Rc::new(RefCell::new(None));
        let report = seen.clone();
        drive(services, lean, 700, move |view, cx| {
            *report.borrow_mut() = Some(read(view.read(cx)));
        });
        seen.borrow_mut().take().expect("observed")
    }

    fn vitest() -> Vec<Box<dyn Provider>> {
        vec![found("vitest", Category::Tests)]
    }

    fn saves() -> Vec<(String, Mode, Vec<PathBuf>)> {
        SAVES.with(|s| s.lock().unwrap().clone())
    }

    #[test]
    fn a_stored_off_removes_the_tab_and_the_layout_returns_to_lean() {
        let on = observe(prefs_services(vitest(), Prefs::new(), false), true, |v| {
            v.panel_layout()
        });
        let disabled = observe(prefs_services(vitest(), off(), false), true, |v| {
            v.panel_layout()
        });
        assert_eq!(
            on,
            PanelLayout::Tabs(vec![Category::Tests, Category::Theorems])
        );
        assert_eq!(disabled, PanelLayout::List(Category::Theorems));
    }

    #[test]
    fn switching_off_then_auto_takes_the_tab_away_and_brings_it_back() {
        let seen = Rc::new(RefCell::new(vec![]));
        let report = seen.clone();
        drive(
            prefs_services(vitest(), Prefs::new(), false),
            false,
            1800,
            move |view, cx| {
                report.borrow_mut().push(view.read(cx).panel_layout());
                view.update(cx, |v, cx| v.set_extension_mode("vitest", Mode::Off, cx));
                let (view, report) = (view.clone(), report.clone());
                later(cx, 400, move |cx| {
                    report.borrow_mut().push(view.read(cx).panel_layout());
                    view.update(cx, |v, cx| v.set_extension_mode("vitest", Mode::Auto, cx));
                    later(cx, 500, move |cx| {
                        report.borrow_mut().push(view.read(cx).panel_layout());
                    });
                });
            },
        );
        assert_eq!(
            *seen.borrow(),
            vec![
                PanelLayout::List(Category::Tests),
                PanelLayout::Editor,
                PanelLayout::List(Category::Tests)
            ]
        );
        assert_eq!(
            saves(),
            vec![
                ("vitest".into(), Mode::Off, vec![]),
                ("vitest".into(), Mode::Auto, vec![])
            ]
        );
    }

    #[test]
    fn a_manual_file_is_saved_with_the_mode_and_can_be_removed() {
        drive(
            prefs_services(vitest(), Prefs::new(), false),
            false,
            1500,
            |view, cx| {
                view.update(cx, |v, cx| {
                    v.set_extension_mode("vitest", Mode::On, cx);
                    v.use_open_file("vitest", cx);
                });
                let view = view.clone();
                later(cx, 300, move |cx| {
                    view.update(cx, |v, cx| v.drop_manual_file("vitest", 0, cx));
                });
            },
        );
        let manual = vec![PathBuf::from("src/a.rs")];
        let last = saves().last().cloned();
        assert!(saves().contains(&("vitest".into(), Mode::On, manual)));
        assert_eq!(last, Some(("vitest".into(), Mode::On, vec![])));
    }

    #[test]
    fn a_failing_save_keeps_the_choice_and_shows_a_notice() {
        let seen = Rc::new(RefCell::new(None));
        let report = seen.clone();
        drive(
            prefs_services(vitest(), Prefs::new(), true),
            false,
            1200,
            move |view, cx| {
                view.update(cx, |v, cx| v.set_extension_mode("vitest", Mode::Off, cx));
                let view = view.clone();
                later(cx, 300, move |cx| {
                    let v = view.read(cx);
                    *report.borrow_mut() = Some((v.ext.settings["vitest"].0, v.notice.clone()));
                });
            },
        );
        let (mode, notice) = seen.borrow_mut().take().expect("observed");
        assert_eq!(mode, Mode::Off);
        assert!(notice.unwrap().contains("disk full"));
    }

    #[test]
    fn an_answer_from_before_a_mode_change_is_dropped() {
        let slow: Vec<Box<dyn Provider>> = vec![many("vitest", Category::Tests, 1, 300)];
        let layout = observe(prefs_services(slow, Prefs::new(), false), false, |v| {
            v.panel_layout()
        });
        // The slow gather started before the change below; its late answer must not win.
        assert_eq!(layout, PanelLayout::List(Category::Tests));
        let slow: Vec<Box<dyn Provider>> = vec![many("vitest", Category::Tests, 1, 600)];
        let seen = Rc::new(RefCell::new(None));
        let report = seen.clone();
        drive(
            prefs_services(slow, Prefs::new(), false),
            false,
            1800,
            move |view, cx| {
                view.update(cx, |v, cx| {
                    v.load_panel(cx);
                    v.set_extension_mode("vitest", Mode::Off, cx);
                });
                let view = view.clone();
                later(cx, 900, move |cx| {
                    *report.borrow_mut() = Some(view.read(cx).panel_layout());
                });
            },
        );
        assert_eq!(seen.borrow_mut().take(), Some(PanelLayout::Editor));
    }

    #[test]
    fn auto_without_detections_shows_no_tab() {
        /// Detects nothing: Auto must add no tab.
        struct NoSignals;
        impl Provider for NoSignals {
            fn id(&self) -> &str {
                "vitest"
            }
            fn category(&self) -> Category {
                Category::Tests
            }
            fn detect(&self, _: &Inventory) -> Result<Vec<Detection>, ProviderError> {
                Ok(vec![])
            }
            fn discover(
                &self,
                _: &Detection,
                _: &Path,
                _: &dyn FileReader,
            ) -> Result<Discovery, ProviderError> {
                unreachable!("nothing was detected")
            }
        }
        let none: Vec<Box<dyn Provider>> = vec![Box::new(NoSignals)];
        let layout = observe(prefs_services(none, Prefs::new(), false), false, |v| {
            v.panel_layout()
        });
        assert_eq!(layout, PanelLayout::Editor);
    }

    #[test]
    fn a_test_extension_left_unset_is_on() {
        let mode = observe(prefs_services(vitest(), Prefs::new(), false), false, |v| {
            v.ext.settings.get("vitest").map(|p| p.0)
        });
        assert_eq!(mode, Some(Mode::On));
    }

    #[test]
    fn the_rows_show_the_detection_reason_and_the_missing_tool() {
        let rows = observe(prefs_services(vitest(), Prefs::new(), false), false, |v| {
            integration_rows(
                &["vitest".to_string()],
                &v.ext.settings,
                &v.ext.detections,
                &v.ext.tools,
            )
        });
        assert_eq!(rows[0].reason.as_deref(), Some("test"));
        assert_eq!(
            rows[0].tool_missing.as_deref(),
            Some("local vitest not found")
        );
    }

    #[test]
    fn the_extensions_section_is_offered_with_a_workspace_open() {
        let seen = Rc::new(RefCell::new(None));
        let report = seen.clone();
        drive(
            prefs_services(vitest(), Prefs::new(), false),
            false,
            700,
            move |view, cx| {
                *report.borrow_mut() =
                    Some(view.update(cx, |v, _| !v.listed_extensions("").is_empty()));
            },
        );
        assert_eq!(seen.borrow_mut().take(), Some(true));
    }
}

/// T2 acceptance: the TypeScript example opened end to end with the real Vitest and TLA-ts
/// providers and the real per-project preference store (in a temporary config directory).
/// Nothing here starts a process: the providers only read files, the tool check only looks
/// for `node_modules/.bin/<tool>`, and the file list is walked by the test, not by `git`.
mod t2_acceptance {
    use super::super::extensions::integration_rows;
    use super::super::panel::notice_line;
    use super::gathered_panel::{labels, later, steps, tab, typing};
    use super::*;
    use crate::t2_support::Example;
    use pr00fview_core::{
        application::panel::Layout as PanelLayout,
        domain::panel::{Category, Mode, Relation, Scope},
    };

    /// Opens the example like a workspace does (preferences first, then the file) and runs
    /// `script` once everything had time to land. `quit` bounds the run.
    fn open_example(
        example: &Example,
        file: &'static str,
        quit: u64,
        script: impl FnOnce(&Entity<ReviewView>, &mut App) + 'static,
    ) {
        let services = example.services(services_with(
            Arc::new(|_| Err(io::Error::other("no Rust target in this example"))),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        ));
        let (root, files) = (example.root(), example.files());
        gpui_platform::headless().run(move |cx| {
            let view = cx.new(|cx| test_view(services, &root, vec![], cx));
            view.update(cx, |v, cx| {
                v.nav.files = Arc::new(files);
                v.load_extension_prefs(cx);
                v.open_document(None, root.join(file), None, cx);
            });
            let scripted = view.clone();
            later(cx, 600, move |cx| script(&scripted, cx));
            stop_after(cx, quit, |_| {});
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
    }

    fn observe<T: 'static>(
        example: &Example,
        read: impl FnOnce(&Entity<ReviewView>, &mut App) -> T + 'static,
    ) -> T {
        let seen = Rc::new(RefCell::new(None));
        let report = seen.clone();
        open_example(example, "src/counter.ts", 1200, move |view, cx| {
            *report.borrow_mut() = Some(read(view, cx));
        });
        seen.borrow_mut().take().expect("observed")
    }

    /// What the panel shows for the open file under the current scope.
    #[derive(Debug, PartialEq)]
    struct Shown {
        layout: PanelLayout,
        tests: Vec<String>,
        properties: Vec<String>,
        counts: (usize, usize),
    }

    fn shown(v: &ReviewView) -> Shown {
        Shown {
            layout: v.panel_layout(),
            tests: labels(v, Category::Tests),
            properties: labels(v, Category::Properties),
            counts: (
                v.tab_count(Category::Tests),
                v.tab_count(Category::Properties),
            ),
        }
    }

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    fn notice(v: &ReviewView) -> String {
        let partial = v.gathered.warnings.iter();
        partial
            .map(|(provider, warning)| format!("{provider}: {warning}"))
            .chain(notice_line(&v.gathered))
            .collect::<Vec<_>>()
            .join(" · ")
    }

    const TESTS_AND_PROPERTIES: fn() -> PanelLayout =
        || PanelLayout::Tabs(vec![Category::Tests, Category::Properties]);

    /// Criterion: the example opens without Node installed (no `node_modules`) with a Tests and
    /// a Properties tab and no Theorems tab (no Lean here). The counts follow the scope.
    #[test]
    fn the_example_opens_with_tests_and_properties_and_counts_follow_the_scope() {
        let example = Example::new();
        assert!(!example.root().join("node_modules").exists());
        let (file, relation, project) = observe(&example, |view, cx| {
            view.update(cx, |v, _| {
                let file = shown(v);
                let relation = v.rows(Category::Properties)[0].relation;
                v.panel.set_scope(Scope::Project);
                (file, relation, shown(v))
            })
        });
        assert_eq!(
            file,
            Shown {
                layout: TESTS_AND_PROPERTIES(),
                tests: strings(&["incrementa de 0 a 1", "omitido", "pendiente"]),
                properties: strings(&["small · count < 3"]),
                counts: (3, 1),
            }
        );
        assert_eq!(relation, Relation::Possible);
        assert_eq!(
            project,
            Shown {
                layout: TESTS_AND_PROPERTIES(),
                tests: strings(&[
                    "incrementa de 0 a 1",
                    "omitido",
                    "pendiente",
                    "igual",
                    "igual"
                ]),
                properties: strings(&[
                    "small · count < 3",
                    "small · count <= 3",
                    "small · count < 3",
                    "positive · count >= 0",
                    "tiny · count < 1",
                    "ok · n >= 0"
                ]),
                counts: (5, 6),
            }
        );
    }

    /// Dynamic names and unsupported syntax are partial readings: the providers report them,
    /// with no invented rows for them.
    #[test]
    fn dynamic_cases_and_unreadable_syntax_are_partial_readings_without_invented_rows() {
        let example = Example::new();
        let (file, project) = observe(&example, |view, cx| {
            view.update(cx, |v, _| {
                let file = (notice(v), shown(v));
                v.panel.set_scope(Scope::Project);
                (file, (notice(v), shown(v)))
            })
        });
        for (line, rows) in [file, project] {
            assert!(
                line.contains("vitest: src/dup.test.ts:4 dynamic case name not read"),
                "{line}"
            );
            assert!(
                line.contains("tla-ts: src/bad.tla.ts:1 property not read"),
                "{line}"
            );
            assert!(
                !rows.tests.iter().any(|t| t.contains("dinamico")),
                "{:?}",
                rows.tests
            );
            assert!(!rows.properties.iter().any(|t| t.contains('x')));
        }
    }

    /// Each tab filters only its own rows; the search also works over the project.
    #[test]
    fn search_filters_the_rows_of_each_tab_on_its_own() {
        let example = Example::new();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let report = seen.clone();
        open_example(&example, "src/counter.ts", 2000, move |view, cx| {
            view.update(cx, |v, cx| v.choose_scope(Scope::Project, cx));
            let at = |view: &Entity<ReviewView>, cx: &mut App| {
                let v = view.read(cx);
                (labels(v, Category::Tests), labels(v, Category::Properties))
            };
            let (a, b, c) = (report.clone(), report.clone(), report);
            steps(
                cx,
                view,
                vec![
                    typing("pend"),
                    Box::new(move |view, cx| a.borrow_mut().push(at(view, cx))),
                    tab(Category::Properties),
                    typing("tiny"),
                    Box::new(move |view, cx| b.borrow_mut().push(at(view, cx))),
                    tab(Category::Tests),
                    Box::new(move |view, cx| c.borrow_mut().push(at(view, cx))),
                ],
            );
        });
        assert_eq!(
            *seen.borrow(),
            vec![
                (
                    strings(&["pendiente"]),
                    strings(&[
                        "small · count < 3",
                        "small · count <= 3",
                        "small · count < 3",
                        "positive · count >= 0",
                        "tiny · count < 1",
                        "ok · n >= 0"
                    ])
                ),
                (strings(&["pendiente"]), strings(&["tiny · count < 1"])),
                (strings(&["pendiente"]), strings(&["tiny · count < 1"])),
            ]
        );
    }

    /// Picking a row opens its file at its line when the draft is clean (the editor is checked
    /// the way a user would: the line the cursor selected is the one a typed marker replaces).
    #[test]
    fn choosing_a_row_opens_its_file_at_its_line() {
        let example = Example::new();
        let seen = Rc::new(RefCell::new(None));
        let report = seen.clone();
        open_example(&example, "src/counter.ts", 2000, move |view, cx| {
            view.update(cx, |v, cx| {
                v.choose_scope(Scope::Project, cx);
                v.pick_row(Category::Tests, 4, cx);
            });
            let view = view.clone();
            later(cx, 400, move |cx| {
                let v = view.read(cx);
                let draft = v.editor.as_ref().expect("a file is open");
                let (path, before) = (draft.path.clone(), draft.editor.read(cx).text().to_owned());
                let editor = draft.editor.clone();
                editor.update(cx, |e, cx| e.type_text("@@", cx));
                let after = editor.read(cx).text().to_owned();
                *report.borrow_mut() =
                    Some((path, before, after.lines().position(|l| l.contains("@@"))));
            });
        });
        let (path, before, marked) = seen.borrow_mut().take().expect("observed");
        assert_eq!(path, example.root().join("src/dup.test.ts"));
        assert!(before.starts_with("import { expect, it } from 'vitest'"));
        // The last «igual» is declared on line 3, so the marker lands on index 2.
        assert_eq!(marked, Some(2));
    }

    /// With a modified draft the row asks first: the draft, its file and the disk stay as they were.
    #[test]
    fn choosing_a_row_of_the_open_file_keeps_the_draft_without_asking() {
        let example = Example::new();
        let before = example.read("src/counter.ts");
        let seen = Rc::new(RefCell::new(None));
        let report = seen.clone();
        open_example(&example, "src/counter.ts", 2000, move |view, cx| {
            let editor = view.read(cx).editor.as_ref().unwrap().editor.clone();
            editor.update(cx, |e, cx| e.type_text("// draft\n", cx));
            view.update(cx, |v, cx| {
                v.choose_scope(Scope::Project, cx);
                v.pick_row(Category::Tests, 3, cx);
            });
            let view = view.clone();
            later(cx, 400, move |cx| {
                let v = view.read(cx);
                let draft = v.editor.as_ref().unwrap();
                *report.borrow_mut() = Some((
                    draft.path.clone(),
                    draft.editor.read(cx).text().to_owned(),
                    draft.editor.read(cx).modified(),
                    v.discard.is_some(),
                ));
            });
        });
        let (path, text, modified, asking) = seen.borrow_mut().take().expect("observed");
        assert_eq!(path, example.root().join("src/counter.ts"));
        assert_eq!(text, format!("// draft\n{before}"));
        assert!(modified && !asking);
        assert_eq!(example.read("src/counter.ts"), before);
    }

    /// The tool-missing line of both integrations is the real local-tool check (never PATH,
    /// never a process). There is nothing else to observe about processes: no code path of this
    /// scenario has one to start, so this asserts the row text only.
    #[test]
    fn the_rows_say_which_local_tool_is_missing() {
        let example = Example::new();
        let rows = observe(&example, |view, cx| {
            let v = view.read(cx);
            integration_rows(
                &["vitest".to_string(), "tla-ts".to_string()],
                &v.ext.settings,
                &v.ext.detections,
                &v.ext.tools,
            )
        });
        let root = example.root();
        for (row, tool) in rows.iter().zip(["vitest", "tla"]) {
            let id = row.id.as_str();
            let expected = crate::tool_status(&root, id).expect("no local tool in the example");
            assert_eq!(row.tool_missing.as_deref(), Some(expected.as_str()));
            assert!(expected.contains(&format!("node_modules/.bin/{tool}")));
            // Test extensions are on unless switched off; the rest stay automatic.
            let default = if id == "vitest" { Mode::On } else { Mode::Auto };
            assert_eq!(row.mode, default);
        }
        assert_eq!(
            rows[0].reason.as_deref(),
            Some("vitest in package.json devDependencies")
        );
        assert!(
            rows[1]
                .reason
                .as_deref()
                .unwrap()
                .ends_with("(separate model)")
        );
    }

    fn after_a_mode_change(example: &Example, mode: Mode) -> (Shown, Option<(Mode, Vec<PathBuf>)>) {
        let seen = Rc::new(RefCell::new(None));
        let report = seen.clone();
        open_example(example, "src/counter.ts", 1800, move |view, cx| {
            view.update(cx, |v, cx| v.set_extension_mode("vitest", mode, cx));
            let view = view.clone();
            later(cx, 500, move |cx| {
                let v = view.read(cx);
                *report.borrow_mut() = Some((shown(v), v.ext.settings.get("vitest").cloned()));
            });
        });
        seen.borrow_mut().take().expect("observed")
    }

    /// Switching Vitest off leaves only Properties, stores the choice in the (temporary)
    /// configuration directory and a new workspace over it starts with Vitest off.
    #[test]
    fn turning_vitest_off_leaves_properties_and_reopening_respects_it() {
        let example = Example::new();
        let (off, mode) = after_a_mode_change(&example, Mode::Off);
        assert_eq!(off.layout, PanelLayout::List(Category::Properties));
        assert!(off.tests.is_empty());
        assert_eq!(off.properties, strings(&["small · count < 3"]));
        assert_eq!(mode, Some((Mode::Off, vec![])));
        assert_eq!(example.stored("vitest").0, Mode::Off);
        assert_eq!(example.stored("tla-ts").0, Mode::Auto);
        // A new view, loaded only from the stored preference.
        let reopened = observe(&example, |view, cx| {
            let v = view.read(cx);
            (shown(v), v.ext.settings.get("vitest").map(|p| p.0))
        });
        assert_eq!(reopened.0.layout, PanelLayout::List(Category::Properties));
        assert!(reopened.0.tests.is_empty());
        assert_eq!(reopened.1, Some(Mode::Off));
        // Back to Automatic: the Tests tab returns and the stored choice follows.
        let (auto, mode) = after_a_mode_change(&example, Mode::Auto);
        assert_eq!(auto.layout, TESTS_AND_PROPERTIES());
        assert_eq!(auto.tests.len(), 3);
        assert_eq!(mode.map(|m| m.0), Some(Mode::Auto));
        assert_eq!(example.stored("vitest").0, Mode::Auto);
    }

    /// With the mode On a plain `.ts` file chosen by hand is read as a TLA-ts model; with Auto
    /// plain TypeScript never activates. A boolean export is appended to the temp copy so the
    /// model has something to list (the original `counter.ts` has no property).
    #[test]
    fn a_plain_ts_file_is_a_model_only_when_chosen_in_on_mode() {
        let example = Example::new();
        example.append(
            "src/counter.ts",
            "\nexport const nonneg = () => count >= 0\n",
        );
        let auto = observe(&example, |view, cx| {
            let v = view.read(cx);
            (labels(v, Category::Properties), notice(v))
        });
        assert_eq!(auto.0, strings(&["small · count < 3"]));
        assert!(!auto.1.contains("src/counter.ts"), "{}", auto.1);

        let seen = Rc::new(RefCell::new(None));
        let report = seen.clone();
        open_example(&example, "src/counter.ts", 2200, move |view, cx| {
            view.update(cx, |v, cx| {
                v.set_extension_mode("tla-ts", Mode::On, cx);
                v.use_open_file("tla-ts", cx);
            });
            let view = view.clone();
            later(cx, 600, move |cx| {
                let v = view.read(cx);
                let row = v
                    .rows(Category::Properties)
                    .iter()
                    .find(|d| d.identity.path.ends_with("counter.ts"))
                    .map(|d| (d.label.clone(), d.relation));
                *report.borrow_mut() = Some((row, labels(v, Category::Properties), notice(v)));
            });
        });
        let (row, listed, line) = seen.borrow_mut().take().expect("observed");
        assert_eq!(
            row,
            Some(("nonneg · count >= 0".into(), Relation::DeclaredHere))
        );
        assert!(listed.contains(&"small · count < 3".to_string()));
        assert!(
            line.contains("src/counter.ts: result applies to the whole model"),
            "{line}"
        );
        assert_eq!(
            example.stored("tla-ts"),
            (Mode::On, vec![PathBuf::from("src/counter.ts")])
        );
    }
}

mod native_lean {
    use super::gathered_panel::{later, many};
    use super::*;
    use pr00fview_core::{
        application::panel::Layout as PanelLayout,
        domain::{
            panel::{Category, Mode},
            symbols::Theorem,
        },
    };

    fn services(mode: Mode, manual: &[&str]) -> Services {
        let manual: Vec<PathBuf> = manual.iter().map(PathBuf::from).collect();
        let prefs = super::super::extensions::Prefs::from([("lean".to_string(), (mode, manual))]);
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("no Rust target"))),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        // Any provider makes the app read the stored preferences.
        services.providers = Arc::new(vec![many("vitest", Category::Tests, 0, 0)]);
        services.load_prefs = Arc::new(move |_| (prefs.clone(), vec![]));
        services.declarations = |_| pr00fview_core::domain::symbols::LeanScan {
            theorems: {
                vec![Theorem {
                    name: "t".into(),
                    line: 1,
                    statement: ": True".into(),
                    has_sorry: false,
                }]
            },
            unsupported: vec![],
        };
        services
    }

    /// A project whose only file is `A.lean`, listing the whole project's theorems.
    fn open(
        services: Services,
        targets: bool,
        script: impl FnOnce(&Entity<ReviewView>, &mut App) + 'static,
    ) {
        gpui_platform::headless().run(move |cx| {
            let root = PathBuf::from("native-lean-workspace");
            let targets = if targets {
                let mut target = target_at(&root, "src/b.rs");
                target.lean = vec![root.join("A.lean")];
                vec![target]
            } else {
                vec![]
            };
            let linked = !targets.is_empty();
            let view = cx.new(|cx| test_view(services, &root, targets, cx));
            view.update(cx, |v, cx| {
                v.current = linked.then_some(0);
                v.nav.files = Arc::new(vec!["A.lean".into()]);
                v.nav.has_lean = true;
                v.nav.catalog.all = true;
                v.load_extension_prefs(cx);
            });
            let scripted = view.clone();
            later(cx, 300, move |cx| script(&scripted, cx));
            stop_after(cx, 900, |_| {});
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
    }

    fn observe<T: 'static>(
        services: Services,
        targets: bool,
        read: impl FnOnce(&ReviewView) -> T + 'static,
    ) -> T {
        let seen = Rc::new(RefCell::new(None));
        let report = seen.clone();
        open(services, targets, move |view, cx| {
            *report.borrow_mut() = Some(read(view.read(cx)));
        });
        seen.borrow_mut().take().expect("observed")
    }

    fn state(v: &ReviewView) -> (PanelLayout, bool, usize) {
        (
            v.panel_layout(),
            v.using_catalog(),
            v.nav.catalog.visible.len(),
        )
    }

    #[test]
    fn automatic_lists_a_pure_lean_project() {
        assert_eq!(
            observe(services(Mode::Auto, &[]), false, state),
            (PanelLayout::List(Category::Theorems), true, 1)
        );
    }

    #[test]
    fn the_catalog_says_where_reading_stopped() {
        let mut fake = services(Mode::Auto, &[]);
        fake.declarations = |_| pr00fview_core::domain::symbols::LeanScan {
            theorems: vec![],
            unsupported: vec![pr00fview_core::domain::symbols::Unsupported {
                line: 3,
                reason: "unterminated string",
                stops: true,
            }],
        };
        let gaps = observe(fake, false, |v| {
            v.nav
                .catalog
                .unread
                .iter()
                .map(|gap| (gap.path.clone(), gap.line, gap.stops))
                .collect::<Vec<_>>()
        });
        assert_eq!(gaps, [(PathBuf::from("A.lean"), 3, true)]);
    }

    #[test]
    fn a_pinned_file_window_cannot_be_closed() {
        let seen = Rc::new(RefCell::new(vec![]));
        let report = seen.clone();
        let mut fake = services(Mode::Auto, &[]);
        fake.load_first = Arc::new(|_| Ok(review_with("t")));
        open(fake, true, move |view, cx| {
            view.update(cx, |v, cx| v.open_target(0, cx));
            let view = view.clone();
            later(cx, 200, move |cx| {
                view.update(cx, |v, cx| {
                    let path = v.editor.as_ref().expect("open file").path.clone();
                    let window = crate::ui::windows::WindowRef::File(path.clone());
                    v.toggle_pin(window.clone(), cx);
                    v.close_file(window.clone(), cx);
                    report.borrow_mut().push(v.windows.files.len());
                    v.toggle_pin(window.clone(), cx);
                    v.close_file(window, cx);
                    report.borrow_mut().push(v.windows.files.len());
                });
                cx.quit();
            });
        });
        assert_eq!(*seen.borrow(), [1, 0]);
    }

    #[test]
    fn terminals_leave_the_draft_alone_and_outlive_a_project_change() {
        let seen = Rc::new(RefCell::new(vec![]));
        let report = seen.clone();
        let mut fake = services(Mode::Auto, &[]);
        fake.load_first = Arc::new(|_| Ok(review_with("t")));
        open(fake, true, move |view, cx| {
            view.update(cx, |v, cx| v.open_target(0, cx));
            let view = view.clone();
            later(cx, 200, move |cx| {
                view.update(cx, |v, cx| {
                    let editor = v.editor.as_ref().expect("open file").editor.clone();
                    editor.update(cx, |e, cx| e.type_text("draft", cx));
                    let text = |cx: &App| editor.read(cx).text().to_string();
                    let before = text(cx);

                    v.add_terminal(cx);
                    let second = v.add_terminal(cx);
                    let tab = v.terminals.sessions.open_tab(second).expect("session");
                    // One of several tabs closes at once; only the last one asks.
                    v.close_tab(tab, cx);
                    assert!(v.terminals.sessions.tab(tab).is_none());
                    report
                        .borrow_mut()
                        .push((v.terminals.shown, text(cx) == before));

                    // Asking for a file goes back to the code and keeps the draft.
                    v.request_open_target(0, cx);
                    report
                        .borrow_mut()
                        .push((v.terminals.shown, text(cx) == before));

                    v.open_workspace(PathBuf::from("another-project"), cx);
                    report
                        .borrow_mut()
                        .push((v.terminals.sessions.len() == 2, text(cx) == before));
                });
            });
        });
        assert_eq!(*seen.borrow(), [(true, true), (false, true), (true, true)]);
    }

    #[test]
    fn find_steps_through_the_matches_and_replace_changes_only_the_selected_one() {
        let seen = Rc::new(RefCell::new(vec![]));
        let report = seen.clone();
        let mut fake = services(Mode::Auto, &[]);
        fake.load_first = Arc::new(|_| Ok(review_with("t")));
        open(fake, true, move |view, cx| {
            view.update(cx, |v, cx| v.open_target(0, cx));
            let view = view.clone();
            later(cx, 200, move |cx| {
                view.update(cx, |v, cx| {
                    let editor = v.editor.as_ref().expect("open file").editor.clone();
                    editor.update(cx, |e, cx| e.type_text("zzfoo zzbar ZZFOO\n", cx));
                    v.find.open = true;
                    v.find
                        .query
                        .update(cx, |input, cx| input.type_text("zzfoo", cx));
                    v.find
                        .with
                        .update(cx, |input, cx| input.type_text("new", cx));
                    let at = |cx: &App| editor.read(cx).selection();
                    let head =
                        |cx: &App| editor.read(cx).text().lines().next().unwrap().to_string();

                    v.find_step(false, cx);
                    report.borrow_mut().push((at(cx), head(cx)));
                    v.find_step(false, cx);
                    report.borrow_mut().push((at(cx), head(cx)));
                    v.find_step(true, cx);
                    report.borrow_mut().push((at(cx), head(cx)));
                    v.find_replace(cx);
                    report.borrow_mut().push((at(cx), head(cx)));
                });
            });
        });
        let original = "zzfoo zzbar ZZFOO".to_string();
        assert_eq!(
            *seen.borrow(),
            [
                (0..5, original.clone()),
                (12..17, original.clone()),
                (0..5, original),
                (10..15, "new zzbar ZZFOO".to_string()),
            ]
        );
    }

    #[test]
    fn coming_back_from_a_terminal_reports_a_changed_file_and_keeps_the_draft() {
        let seen = Rc::new(RefCell::new(None));
        let report = seen.clone();
        let mut fake = services(Mode::Auto, &[]);
        fake.load_first = Arc::new(|_| Ok(review_with("t")));
        // The later reload finds what a program in the terminal wrote.
        fake.load = Arc::new(|_| {
            let mut review = review_with("t");
            review.source = "written by an agent".into();
            Ok(review)
        });
        open(fake, true, move |view, cx| {
            view.update(cx, |v, cx| v.open_target(0, cx));
            let view = view.clone();
            later(cx, 200, move |cx| {
                view.update(cx, |v, cx| {
                    let editor = v.editor.as_ref().expect("open file").editor.clone();
                    editor.update(cx, |e, cx| e.type_text("draft", cx));
                    v.add_terminal(cx);
                });
                let view = view.clone();
                // A step of its own: the edit is announced when the previous one ends.
                later(cx, 100, move |cx| {
                    view.update(cx, |v, cx| v.leave_terminal(cx));
                    let view = view.clone();
                    later(cx, 200, move |cx| {
                        let v = view.read(cx);
                        let editor = &v.editor.as_ref().expect("open file").editor;
                        *report.borrow_mut() = Some((
                            editor.read(cx).text().contains("draft"),
                            v.session.review_outdated(),
                            v.notice.is_some(),
                        ));
                    });
                });
            });
        });
        assert_eq!(*seen.borrow(), Some((true, true, true)));
    }

    #[test]
    fn off_leaves_a_pure_lean_project_with_the_editor() {
        assert_eq!(
            observe(services(Mode::Off, &[]), false, state),
            (PanelLayout::Editor, false, 0)
        );
    }

    #[test]
    fn off_keeps_the_linked_contracts_of_a_mixed_project() {
        assert_eq!(
            observe(services(Mode::Off, &[]), true, state),
            (PanelLayout::List(Category::Theorems), false, 0)
        );
    }

    #[test]
    fn switching_off_and_back_clears_and_reloads_the_list() {
        let seen = Rc::new(RefCell::new(vec![]));
        let report = seen.clone();
        open(services(Mode::Auto, &[]), false, move |view, cx| {
            view.update(cx, |v, cx| v.set_extension_mode("lean", Mode::Off, cx));
            report.borrow_mut().push(state(view.read(cx)));
            view.update(cx, |v, cx| v.set_extension_mode("lean", Mode::Auto, cx));
            let (view, report) = (view.clone(), report.clone());
            later(cx, 300, move |cx| {
                report.borrow_mut().push(state(view.read(cx)));
            });
        });
        assert_eq!(
            *seen.borrow(),
            vec![
                (PanelLayout::Editor, false, 0),
                (PanelLayout::List(Category::Theorems), true, 1)
            ]
        );
    }

    #[test]
    fn on_adds_hand_picked_files_without_repeating_a_declaration_file() {
        let services = services(Mode::On, &["A.lean", "hidden/B.lean"]);
        assert_eq!(observe(services, false, |v| v.nav.catalog.visible.len()), 2);
    }

    #[test]
    fn declaring_the_built_ins_changes_no_existing_row_and_lists_the_rest() {
        let natives = |id: &str, name: &str, category: &str| NativeInfo {
            id: id.into(),
            name: name.into(),
            category: category.into(),
            suffixes: Vec::new(),
        };
        let plain = services(Mode::Auto, &[]);
        let before = observe(plain, false, |v| v.extension_rows());
        let mut declared = services(Mode::Auto, &[]);
        declared.external.natives = vec![
            natives("vitest", "Vitest", "tests"),
            natives("lean", "Lean", "catalog"),
            natives("monochrome", "Monochrome", "palette"),
        ];
        let (after, lines) = observe(declared, false, |v| (v.extension_rows(), v.native_lines()));
        assert_eq!(before, after);
        assert!(after.iter().all(|r| r.permission.is_none()));
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with("Monochrome · "), "{lines:?}");

        // An installed program may already use one of these ids: it is never shown as ours.
        let mut taken = services(Mode::Auto, &[]);
        taken.external.natives = vec![natives("vitest", "Vitest", "tests")];
        taken.external.names = vec![("vitest".into(), "Third party".into())];
        let (rows, lines) = observe(taken, false, |v| (v.extension_rows(), v.native_lines()));
        assert!(rows.iter().any(|r| r.name == "Third party"), "{rows:?}");
        assert!(
            rows.iter()
                .all(|r| r.name != "Vitest" || r.permission.is_none())
        );
        assert_eq!(
            lines.len(),
            1,
            "the built-in one is still listed: {lines:?}"
        );
    }

    #[test]
    fn settings_show_lean_with_its_detection_reason() {
        let rows = observe(services(Mode::Auto, &[]), false, |v| v.extension_rows());
        let lean = rows.iter().find(|r| r.id == "lean").expect("Lean row");
        assert_eq!(lean.name, "Lean");
        assert!(lean.reason.as_deref().is_some_and(|r| r.contains(".lean")));
        assert_eq!(lean.tool_missing, None);
    }
}

mod installed_providers {
    use super::super::extensions::External;
    use super::gathered_panel::{later, many};
    use super::*;
    use pr00fview_core::{
        application::panel::Layout as PanelLayout,
        domain::panel::{Category, Mode},
    };
    use std::sync::Mutex;

    type Log = Arc<Mutex<Vec<(String, bool)>>>;

    /// One installed provider that lists a test only once it is allowed.
    fn services(log: Log) -> Services {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("no Rust target"))),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        let (bound, allowed) = (log.clone(), log.clone());
        let granted = |log: &Log| log.lock().unwrap().last().is_some_and(|l| l.1);
        services.external = External {
            natives: Vec::new(),
            trust: Arc::new(|_| Some(false)),
            remember_trust: Arc::new(|_, _| Ok(())),
            appearances: Vec::new(),
            actions: Vec::new(),
            uninstall: Arc::new(|_| Ok(Vec::new())),
            add: Arc::new(|_| Ok(PathBuf::new())),
            fetch_link: Arc::new(|_| Err(io::ErrorKind::Unsupported.into())),
            check_releases: Arc::new(|| Ok(Default::default())),
            install_release: Arc::new(|_| Err(io::ErrorKind::Unsupported.into())),
            bundled: Default::default(),
            missing: Arc::new(|_| Default::default()),
            install: Arc::new(|_, _| Ok(())),
            linters: Vec::new(),
            lint: Arc::new(|_| Vec::new()),
            servers: Vec::new(),
            serve: Arc::new(|_| Vec::new()),
            panels: Vec::new(),
            viewers: Vec::new(),
            panel: Arc::new(|_, _, _| None),
            kill_servers: Arc::new(|| {}),
            names: vec![("demo".into(), "Demo tests".into())],
            runners: Default::default(),
            bind: Arc::new(move |_, _| {
                let rows = usize::from(granted(&bound));
                vec![many("demo", Category::Tests, rows, 0)]
            }),
            allowed: Arc::new(move |_| {
                granted(&allowed)
                    .then(|| "demo".to_string())
                    .into_iter()
                    .collect()
            }),
            allow: Arc::new(move |_, id, allow| {
                log.lock().unwrap().push((id.to_owned(), allow));
                Ok(())
            }),
        };
        services
    }

    fn state(v: &ReviewView) -> (PanelLayout, Option<bool>) {
        let row = v.extension_rows().into_iter().find(|r| r.id == "demo");
        let row = row.expect("installed row");
        assert_eq!(row.name, "Demo tests");
        (v.panel_layout(), row.permission)
    }

    #[test]
    fn permission_takes_two_presses_and_revoking_or_off_removes_the_tab() {
        let log = Log::default();
        let seen = Rc::new(RefCell::new(vec![]));
        let (report, calls) = (seen.clone(), log.clone());
        gpui_platform::headless().run(move |cx| {
            let root = PathBuf::from("installed-provider-workspace");
            let view = cx.new(|cx| test_view(services(log), &root, vec![], cx));
            view.update(cx, |v, cx| {
                v.load_extension_prefs(cx);
                v.new_draft(root.join("src/a.rs"), cx);
                v.load_panel(cx);
            });
            type Step = Box<dyn FnOnce(&mut ReviewView, &mut Context<ReviewView>)>;
            let steps: Vec<Step> = vec![
                Box::new(|v, cx| v.set_permission("demo", true, cx)),
                Box::new(|v, cx| v.set_permission("demo", true, cx)),
                Box::new(|v, cx| v.set_extension_mode("demo", Mode::Off, cx)),
                Box::new(|v, cx| v.set_extension_mode("demo", Mode::Auto, cx)),
                Box::new(|v, cx| v.set_permission("demo", false, cx)),
            ];
            for (i, step) in steps.into_iter().enumerate() {
                let (view, report) = (view.clone(), report.clone());
                later(cx, 200 * (i as u64 + 1), move |cx| {
                    report.borrow_mut().push(state(view.read(cx)));
                    view.update(cx, step);
                });
            }
            let finished = view.clone();
            stop_after(cx, 1400, move |cx| {
                report.borrow_mut().push(state(finished.read(cx)));
            });
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
        let tab = PanelLayout::List(Category::Tests);
        let none = PanelLayout::Editor;
        assert_eq!(
            *seen.borrow(),
            vec![
                (none.clone(), Some(false)),
                // The first press only asks for confirmation.
                (none.clone(), Some(false)),
                (tab.clone(), Some(true)),
                (none.clone(), Some(true)),
                (tab, Some(true)),
                (none, Some(false)),
            ]
        );
        assert_eq!(
            *calls.lock().unwrap(),
            vec![("demo".to_string(), true), ("demo".to_string(), false)]
        );
    }
}

mod workspace_selector {
    use std::sync::Mutex;

    use pr00fview_core::ports::recent::{Recent, RecentWorkspaces};
    use pr00fview_core::ports::worktree::Worktree;

    use super::super::menubar::MenuKey;
    use super::gathered_panel::later;
    use super::*;

    #[derive(Default)]
    pub(super) struct FakeRecent {
        roots: Vec<PathBuf>,
        remembered: Arc<Mutex<Vec<PathBuf>>>,
        forgotten: Arc<Mutex<Vec<PathBuf>>>,
    }

    impl RecentWorkspaces for FakeRecent {
        fn list(&self, current: Option<&Path>) -> Vec<Recent> {
            self.roots
                .iter()
                .map(|root| Recent {
                    root: root.clone(),
                    name: self.name(root),
                    current: current == Some(root),
                })
                .collect()
        }
        fn remember(&self, root: &Path) -> io::Result<()> {
            self.remembered.lock().unwrap().push(root.to_path_buf());
            Ok(())
        }
        fn reorder(&self, _: &Path, _: &Path) -> io::Result<()> {
            Ok(())
        }
        fn forget(&self, root: &Path) -> io::Result<()> {
            self.forgotten.lock().unwrap().push(root.to_path_buf());
            Ok(())
        }
        fn name(&self, root: &Path) -> String {
            format!("name of {}", root.display())
        }
    }

    #[test]
    fn removing_a_recent_folder_takes_only_that_one_off_the_list() {
        run(
            Some("/open"),
            |v, cx| {
                v.selector.entries = FakeRecent {
                    roots: vec!["/open".into(), "/other".into()],
                    ..FakeRecent::default()
                }
                .list(Some(Path::new("/open")));
                v.forget_workspace(1, cx);
                assert!(v.discard.is_none());
                let left: Vec<_> = v.selector.entries.iter().map(|e| e.root.clone()).collect();
                assert_eq!(left, [PathBuf::from("/open")]);
            },
            |_, _| {},
        );
    }

    #[test]
    fn removing_the_open_project_asks_and_leaves_the_window_without_one() {
        let forgotten = Log::default();
        let seen = forgotten.clone();
        run(
            Some("/open"),
            move |v, cx| {
                Arc::get_mut(&mut v.services).unwrap().recent = Arc::new(FakeRecent {
                    roots: vec!["/open".into(), "/other".into()],
                    forgotten,
                    ..FakeRecent::default()
                });
                v.new_draft(PathBuf::from("/open/a.rs"), cx);
                let editor = v.editor.as_ref().expect("draft").editor.clone();
                editor.update(cx, |e, cx| e.type_text("edit", cx));
                v.targets = vec![];
                listed(v);
                let view = cx.entity();
                cx.defer(move |cx| {
                    view.update(cx, |v, cx| {
                        v.forget_workspace(0, cx);
                        let asked = v.discard.clone().expect("a question");
                        assert!(matches!(
                            &asked,
                            Pending::CloseWorkspace { unsaved: true, .. }
                        ));
                        assert!(asked.body("").contains("name of /open"));
                        // Nothing happens until it is answered.
                        assert_eq!(v.root, Some(PathBuf::from("/open")));
                        assert!(v.editor.is_some());
                        // An opening still on its way does not bring a project back.
                        v.open_workspace("/other".into(), cx);
                        v.confirm_discard(cx);
                        assert!(v.root.is_none() && v.editor.is_none());
                    })
                });
            },
            move |v, _| {
                assert!(v.root.is_none() && v.selector.entries.iter().all(|e| !e.current));
                assert!(v.windows.files.is_empty() && v.discard.is_none());
                assert_eq!(*seen.lock().unwrap(), [PathBuf::from("/open")]);
            },
        );
    }

    type Log = Arc<Mutex<Vec<PathBuf>>>;

    /// A window on `/open` whose recent list is `/open` and `/other`. `script` runs at once
    /// and `read` after the background work settled.
    fn run(
        root: Option<&str>,
        script: impl FnOnce(&mut ReviewView, &mut Context<ReviewView>) + 'static,
        settled: impl FnOnce(&mut ReviewView, &mut Context<ReviewView>) + 'static,
    ) -> Log {
        let log = Log::default();
        let remembered = log.clone();
        let root = root.map(PathBuf::from);
        gpui_platform::headless().run(move |cx| {
            let mut services = services_with(
                Arc::new(|_| Ok(review_with("t"))),
                Arc::new(|_, _| Err("not under test".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            services.recent = Arc::new(FakeRecent {
                roots: vec!["/open".into(), "/other".into()],
                remembered,
                ..FakeRecent::default()
            });
            let view = cx.new(|cx| {
                let mut view = test_view(services, Path::new("/open"), vec![], cx);
                view.root = root;
                view
            });
            view.update(cx, script);
            let after = view.clone();
            later(cx, 300, move |cx| after.update(cx, settled));
            stop_after(cx, 700, |_| {});
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
        log
    }

    /// The selector as it is once its list has been read.
    fn listed(v: &mut ReviewView) {
        v.selector.open = true;
        v.selector.entries = v.services.recent.list(v.root.as_deref());
    }

    #[test]
    fn start_up_without_a_path_opens_the_last_workspace() {
        let opened = run(
            None,
            |v, cx| v.open_last_workspace(cx),
            |v, _| {
                assert_eq!(v.root, Some(PathBuf::from("/open")));
                assert!(v.selector.entries.iter().any(|e| e.current));
            },
        );
        assert_eq!(*opened.lock().unwrap(), [PathBuf::from("/open")]);
    }

    #[test]
    fn the_contract_files_of_an_opened_project_are_listed_whatever_git_says() {
        run(
            None,
            |v, cx| {
                Arc::get_mut(&mut v.services).unwrap().discover = Arc::new(|root| {
                    Ok(vec![Target {
                        rust: root.join("src/ignored.rs"),
                        lean: vec![],
                        module: "ignored".into(),
                    }])
                });
                v.open_workspace("/chosen".into(), cx);
            },
            |v, _| assert!(v.nav.files.contains(&PathBuf::from("src/ignored.rs"))),
        );
    }

    #[test]
    fn opening_a_project_opens_no_file_and_keeps_the_folders_folded() {
        run(
            None,
            |v, cx| {
                Arc::get_mut(&mut v.services).unwrap().discover = Arc::new(|root| {
                    Ok(vec![Target {
                        rust: root.join("benches/speed.rs"),
                        lean: vec![],
                        module: "speed".into(),
                    }])
                });
                v.open_workspace("/chosen".into(), cx);
            },
            |v, _| {
                assert_eq!(v.root, Some(PathBuf::from("/chosen")));
                assert_eq!(v.current, None);
                assert!(v.editor.is_none());
                assert!(v.nav.files.contains(&PathBuf::from("benches/speed.rs")));
                assert!(!v.nav.folder_open(Path::new("benches")));
                assert!(!v.open_pending());
            },
        );
    }

    #[test]
    fn a_folder_chosen_before_the_list_arrives_is_not_replaced() {
        run(
            None,
            |v, cx| {
                v.open_last_workspace(cx);
                v.open_workspace("/chosen".into(), cx);
            },
            |v, _| assert_eq!(v.root, Some(PathBuf::from("/chosen"))),
        );
    }

    #[test]
    fn choosing_another_workspace_asks_before_dropping_an_edited_draft() {
        run(
            Some("/open"),
            |v, cx| {
                v.new_draft(PathBuf::from("/open/a.rs"), cx);
                let editor = v.editor.as_ref().expect("draft").editor.clone();
                editor.update(cx, |e, cx| e.type_text("edit", cx));
                listed(v);
                // The edit is reported after this update; confirm once it arrived, as a
                // person would.
                let view = cx.entity();
                cx.defer(move |cx| {
                    view.update(cx, |v, cx| {
                        v.choose_workspace(1, cx);
                        assert!(matches!(v.discard, Some(Pending::OpenWorkspace(_))));
                        assert_eq!(v.root, Some(PathBuf::from("/open")));
                        v.confirm_discard(cx);
                    })
                });
            },
            |v, _| assert_eq!(v.root, Some(PathBuf::from("/other"))),
        );
    }

    #[test]
    fn choosing_the_open_workspace_changes_nothing() {
        let opened = run(
            Some("/open"),
            |v, cx| {
                listed(v);
                v.choose_workspace(0, cx);
            },
            |v, _| assert_eq!(v.root, Some(PathBuf::from("/open"))),
        );
        assert!(opened.lock().unwrap().is_empty());
    }

    #[test]
    fn the_arrows_and_enter_open_a_worktree_and_escape_opens_none() {
        let opened = run(
            Some("/open"),
            |v, cx| {
                v.selector.open = true;
                v.selector.here = Some(0);
                v.selector.trees = ["/open", "/other"]
                    .map(|folder| Worktree {
                        folder: folder.into(),
                        ..Worktree::default()
                    })
                    .into();
                assert!(v.selector_key(MenuKey::Close, cx));
                assert!(!v.selector_key(MenuKey::Step(1), cx));
                assert!(!v.selector_key(MenuKey::Step(1), cx));
                assert!(!v.selector_key(MenuKey::Swallow, cx));
                assert!(v.selector_key(MenuKey::Run, cx));
            },
            |v, _| assert_eq!(v.root, Some(PathBuf::from("/other"))),
        );
        assert_eq!(*opened.lock().unwrap(), [PathBuf::from("/other")]);
    }
}

#[test]
fn a_zoom_or_wrap_choice_is_stored_and_the_last_one_stays() {
    static STORED: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());
    gpui_platform::headless().run(|cx| {
        let view = cx.new(|cx| {
            let mut view = plain_view(&PathBuf::from("preferences-workspace"), "", cx);
            let services = Arc::get_mut(&mut view.services).unwrap();
            services.save_preference = |name, value| {
                STORED.lock().unwrap().push((name.into(), value.into()));
                Ok(())
            };
            view
        });
        view.update(cx, |v, cx| {
            v.apply_zoom(settings::Zoom::In, cx);
            v.apply_zoom(settings::Zoom::In, cx);
            v.choose_wrap(true, cx);
        });
        stop_after(cx, 500, |_| {
            settings::set_zoom(settings::DEFAULT_ZOOM);
            settings::set_wrapped(false);
        });
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    let stored = STORED.lock().unwrap();
    let last = |name: &str| {
        stored
            .iter()
            .rev()
            .find(|(stored, _)| stored == name)
            .map(|(_, value)| value.as_str())
    };
    assert_eq!((last("zoom"), last("wrap")), (Some("120"), Some("on")));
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

fn draft_text(v: &ReviewView, cx: &Context<ReviewView>) -> String {
    v.editor.as_ref().unwrap().editor.read(cx).text().to_owned()
}

#[test]
fn an_outside_change_reloads_a_clean_file_and_keeps_the_cursor() {
    with_open_file(
        PathBuf::from("demo"),
        "one\ntwo\n",
        false,
        vec![
            Box::new(|v, files, cx| {
                let editor = v.editor.as_ref().unwrap().editor.clone();
                editor.update(cx, |e, cx| e.go_to_in(1, 1..1, cx));
                *files.0.lock().unwrap() = "zero\ntwelve\n".into();
                v.recheck_disk(cx);
                true
            }),
            Box::new(|v, _, cx| {
                if draft_text(v, cx) != "zero\ntwelve\n" {
                    return false;
                }
                let editor = v.editor.as_ref().unwrap().editor.clone();
                editor.update(cx, |e, cx| e.type_text("|", cx));
                assert_eq!(draft_text(v, cx), "zero\nt|welve\n");
                true
            }),
        ],
    );
}

#[test]
fn saving_over_an_outside_change_asks_and_only_then_overwrites() {
    let edit = |v: &mut ReviewView, files: &MemoryProject, cx: &mut Context<ReviewView>| {
        let editor = v.editor.as_ref().unwrap().editor.clone();
        editor.update(cx, |e, cx| e.type_text("mine ", cx));
        *files.0.lock().unwrap() = "theirs".into();
        v.save(cx);
        true
    };
    with_open_file(
        PathBuf::from("demo"),
        "text",
        false,
        vec![
            Box::new(edit),
            Box::new(|v, files, cx| {
                let Some(Pending::Overwrite { theirs: seen, .. }) = v.discard.clone() else {
                    return false;
                };
                assert_eq!(seen, "theirs");
                assert_eq!(*files.0.lock().unwrap(), "theirs");
                // Another change while the question is open is asked about again.
                *files.0.lock().unwrap() = "newer".into();
                v.confirm_discard(cx);
                true
            }),
            Box::new(|v, files, cx| {
                let Some(Pending::Overwrite { theirs: seen, .. }) = v.discard.clone() else {
                    return false;
                };
                assert_eq!(seen, "newer");
                assert_eq!(*files.0.lock().unwrap(), "newer");
                v.confirm_discard(cx);
                true
            }),
            Box::new(|v, files, cx| {
                if v.notice.as_deref() != Some(SAVED_NOTICE) {
                    return false;
                }
                assert_eq!(*files.0.lock().unwrap(), "mine text");
                assert!(!v.draft_modified(cx));
                true
            }),
        ],
    );
}

/// Opens a second file beside `Proof.lean`, edits `edited` and closes it, then runs `rest`.
fn closing_an_edit_of(edited: &'static str, rest: Vec<FileStep>) {
    let window = move || WindowRef::File(PathBuf::from("demo").join(edited));
    let mut steps: Vec<FileStep> = vec![
        Box::new(move |v, _, cx| {
            if edited == "Proof.lean" {
                let editor = v.editor.as_ref().unwrap().editor.clone();
                editor.update(cx, |e, cx| e.type_text("mine ", cx));
            }
            true
        }),
        // Its own step, as in the app: the edit is delivered before the next open.
        Box::new(|v, _, cx| {
            v.windows.beside = true;
            v.open_document(None, PathBuf::from("demo/Other.lean"), None, cx);
            true
        }),
        Box::new(move |v, _, cx| {
            let draft = v.editor.as_ref().unwrap();
            if !draft.path.ends_with("Other.lean") {
                return false;
            }
            assert_eq!(v.windows.files.len(), 2);
            if edited == "Other.lean" {
                let editor = draft.editor.clone();
                editor.update(cx, |e, cx| e.type_text("mine ", cx));
            }
            v.close_file(window(), cx);
            assert_eq!(v.discard, Some(Pending::CloseFile(window())));
            // Enter saves.
            assert_eq!(v.modal_choice, SAVE_CHOICE);
            true
        }),
    ];
    steps.extend(rest);
    with_open_file(PathBuf::from("demo"), "text", false, steps);
}

/// The edit was written, its window is gone and `left` is on screen.
fn saved_and_closed(left: &'static str) -> FileStep {
    Box::new(move |v, files, cx| {
        if v.windows.files.len() != 1 || !v.editor.as_ref().unwrap().path.ends_with(left) {
            return false;
        }
        assert_eq!(*files.0.lock().unwrap(), "mine text");
        assert_eq!((&v.discard, v.unsaved_file(cx)), (&None, None));
        true
    })
}

#[test]
fn saving_from_the_close_question_writes_the_file_and_closes_it() {
    for (edited, left) in [("Other.lean", "Proof.lean"), ("Proof.lean", "Other.lean")] {
        closing_an_edit_of(
            edited,
            vec![
                Box::new(|v, _, cx| {
                    v.save_and_close(cx);
                    true
                }),
                saved_and_closed(left),
            ],
        );
    }
}

#[test]
fn a_close_that_would_overwrite_asks_again_and_keeps_the_window_until_then() {
    for (edited, left) in [("Other.lean", "Proof.lean"), ("Proof.lean", "Other.lean")] {
        closing_an_edit_of(
            edited,
            vec![
                Box::new(|v, files, cx| {
                    *files.0.lock().unwrap() = "theirs".into();
                    v.save_and_close(cx);
                    true
                }),
                Box::new(move |v, files, cx| {
                    let Some(Pending::Overwrite { path, .. }) = &v.discard else {
                        return false;
                    };
                    assert!(path.ends_with(edited));
                    assert_eq!(*files.0.lock().unwrap(), "theirs");
                    assert_eq!(v.windows.files.len(), 2);
                    v.confirm_discard(cx);
                    true
                }),
                saved_and_closed(left),
            ],
        );
    }
}

#[test]
fn an_outside_change_is_noticed_without_leaving_the_window() {
    with_open_file(
        PathBuf::from("demo"),
        "before",
        true,
        vec![
            Box::new(|_, files, _| {
                *files.0.lock().unwrap() = "after".into();
                true
            }),
            Box::new(|v, _, cx| draft_text(v, cx) == "after"),
        ],
    );
}

#[test]
fn taking_their_version_clears_the_kept_draft_notice() {
    with_open_file(
        PathBuf::from("demo"),
        "text",
        false,
        vec![
            Box::new(|v, files, cx| {
                let editor = v.editor.as_ref().unwrap().editor.clone();
                editor.update(cx, |e, cx| e.type_text("mine ", cx));
                *files.0.lock().unwrap() = "theirs".into();
                true
            }),
            // A later turn, so the edit's own change event has been delivered.
            Box::new(|v, _, cx| {
                v.recheck_disk(cx);
                true
            }),
            Box::new(|v, _, cx| {
                if v.notice.is_none() {
                    return false;
                }
                v.ask(Pending::Discard, cx);
                v.confirm_discard(cx);
                true
            }),
            Box::new(|v, _, cx| {
                v.recheck_disk(cx);
                true
            }),
            Box::new(|v, _, cx| {
                if draft_text(v, cx) != "theirs" {
                    return false;
                }
                assert_eq!(v.notice, None);
                true
            }),
        ],
    );
}

#[test]
fn an_outside_change_reloads_the_theorem_list_of_an_open_lean_file() {
    let files = Arc::new(MemoryProject::default());
    *files.0.lock().unwrap() = "a".into();
    let counts = Rc::new(RefCell::new((0, 0)));
    let report = counts.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("demo");
        let mut services = services_with(
            Arc::new(|_| unreachable!()),
            Arc::new(|_, _| unreachable!()),
            Arc::new(|_, _, _| unreachable!()),
            Arc::new(|_, _| unreachable!()),
        );
        services.navigation = files.clone();
        // One theorem per line of the file.
        services.declarations = |text| pr00fview_core::domain::symbols::LeanScan {
            theorems: {
                text.lines()
                    .enumerate()
                    .map(|(i, name)| pr00fview_core::domain::symbols::Theorem {
                        name: name.into(),
                        line: i + 1,
                        statement: String::new(),
                        has_sorry: false,
                    })
                    .collect()
            },
            unsupported: vec![],
        };
        let view = cx.new(|cx| test_view(services, &root, vec![], cx));
        view.update(cx, |v, cx| {
            v.nav.has_lean = true;
            v.open_document(None, root.join("Proof.lean"), None, cx)
        });
        let driven = view.clone();
        cx.spawn(async move |cx| {
            let wait = std::time::Duration::from_millis(300);
            cx.background_executor().timer(wait).await;
            driven.update(cx, |v, cx| {
                report.borrow_mut().0 = v.nav.catalog.visible.len();
                *files.0.lock().unwrap() = "a\nb".into();
                v.recheck_disk(cx);
            });
            cx.background_executor().timer(wait).await;
            driven.update(cx, |v, _| {
                report.borrow_mut().1 = v.nav.catalog.visible.len()
            });
            cx.update(|cx| cx.quit());
        })
        .detach();
        stop_after(cx, 4000, move |_| drop(view));
    });
    assert_eq!(*counts.borrow(), (1, 2));
}

mod typefaces {
    use super::super::theme::{self, Face};
    use super::*;
    use std::sync::Mutex;

    static STORED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

    fn record(name: &str, value: &str) -> std::io::Result<()> {
        STORED.lock().unwrap().push((name.into(), value.into()));
        Ok(())
    }

    #[test]
    fn a_new_size_applies_at_once_and_is_stored() {
        gpui_platform::headless().run(|cx| {
            let mut services = services_with(
                Arc::new(|_| unreachable!()),
                Arc::new(|_, _| Err("not under test".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            services.save_preference = record;
            let root = PathBuf::from("typeface-workspace");
            let view = cx.new(|cx| test_view(services, &root, vec![], cx));
            view.update(cx, |v, cx| {
                v.change_typeface(Face::Text, |t| t.size = 20, cx);
                assert_eq!(theme::text_line(23.), 30.);
                v.change_typeface(Face::Text, |t| t.size = 20, cx);
            });
            let timer = cx.background_executor().timer(Duration::from_millis(300));
            cx.spawn(async move |cx| {
                let _view = view;
                timer.await;
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        theme::set(theme::Appearance::DEFAULT);
        assert_eq!(
            *STORED.lock().unwrap(),
            [(theme::APPEARANCE.to_string(), "text.size=20".to_string())]
        );
    }
}

mod backdrops {
    use super::super::theme::{self, Face};
    use super::*;
    use pr00fview_core::ports::picture::{Picture, Pictures};
    use std::{cell::RefCell, rc::Rc, thread::ThreadId};

    /// Answers any path ending in `.png` with one pixel and records the reading thread.
    #[derive(Default)]
    struct FakePictures(std::sync::Mutex<Vec<ThreadId>>);

    impl Pictures for FakePictures {
        fn load(&self, path: &Path) -> io::Result<Picture> {
            self.0.lock().unwrap().push(std::thread::current().id());
            if path.extension().is_some_and(|e| e == "png") {
                Ok(Picture {
                    width: 1,
                    height: 1,
                    bgra: vec![0, 0, 0, 255],
                })
            } else {
                Err(io::ErrorKind::NotFound.into())
            }
        }
    }

    /// The warning on screen and each face's error after choosing `path` for the text views.
    fn chosen(path: &'static str) -> (Option<String>, Option<String>, Vec<bool>) {
        let pictures = Arc::new(FakePictures::default());
        let seen = Rc::new(RefCell::new(None));
        let (reader, out) = (pictures.clone(), seen.clone());
        gpui_platform::headless().run(move |cx| {
            let mut services = services_with(
                Arc::new(|_| unreachable!()),
                Arc::new(|_, _| Err("not under test".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            services.pictures = reader;
            let root = PathBuf::from("backdrop-workspace");
            let view = cx.new(|cx| test_view(services, &root, vec![], cx));
            view.update(cx, |v, cx| v.choose_image(Face::Text, Path::new(path), cx));
            let timer = cx.background_executor().timer(Duration::from_millis(300));
            cx.spawn(async move |cx| {
                timer.await;
                cx.update(|cx| {
                    let v = view.read(cx);
                    let error = v.nav.look.backdrops[0].error.clone();
                    *out.borrow_mut() = Some((v.warning_text(), error));
                    cx.quit()
                });
            })
            .detach();
        });
        assert_eq!(
            theme::current().backdrop(Face::Text).image.as_deref(),
            Some(path)
        );
        theme::set(theme::Appearance::DEFAULT);
        let ui = std::thread::current().id();
        let reads = pictures.0.lock().unwrap();
        let (warning, error) = seen.borrow_mut().take().unwrap();
        (warning, error, reads.iter().map(|t| *t == ui).collect())
    }

    /// Opening a workspace starts its navigation anew; the images belong to the window.
    #[test]
    fn opening_a_workspace_keeps_the_background_images() {
        let seen = Rc::new(RefCell::new(None));
        let out = seen.clone();
        gpui_platform::headless().run(move |cx| {
            let mut services = services_with(
                Arc::new(|_| unreachable!()),
                Arc::new(|_, _| Err("not under test".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            services.pictures = Arc::new(FakePictures::default());
            let root = PathBuf::from("backdrop-workspace");
            let view = cx.new(|cx| test_view(services, &root, vec![], cx));
            view.update(cx, |v, cx| {
                v.choose_image(Face::Terminal, Path::new("/pictures/a.png"), cx);
                // Before the image has been read, as at startup.
                v.setup_navigation(cx);
            });
            let timer = cx.background_executor().timer(Duration::from_millis(300));
            cx.spawn(async move |cx| {
                timer.await;
                cx.update(|cx| {
                    let read = view.read(cx).terminal_backdrop().is_some();
                    view.update(cx, |v, cx| v.setup_navigation(cx));
                    let kept = view.read(cx).terminal_backdrop().is_some();
                    *out.borrow_mut() = Some((read, kept));
                    cx.quit()
                });
            })
            .detach();
        });
        theme::set(theme::Appearance::DEFAULT);
        assert_eq!(seen.borrow_mut().take(), Some((true, true)));
    }

    #[test]
    fn an_image_is_read_off_the_ui_thread() {
        assert_eq!(chosen("/pictures/a.png"), (None, None, vec![false]));
    }

    #[test]
    fn an_image_that_cannot_be_read_leaves_a_warning() {
        let (warning, error, reads) = chosen("/pictures/gone.jpg");
        assert_eq!(warning, error);
        assert!(warning.unwrap().contains("/pictures/gone.jpg"));
        assert_eq!(reads, [false]);
    }
}

#[test]
fn a_file_takes_the_window_on_screen_unless_asked_beside_or_it_is_edited() {
    fn open(v: &mut ReviewView, name: &str, beside: bool, cx: &mut Context<ReviewView>) {
        v.windows.beside = beside;
        v.open_document(None, PathBuf::from("demo").join(name), None, cx);
    }
    /// Waits for `name` to be on screen, then the bar must hold `names`.
    fn bar(v: &ReviewView, name: &str, names: &[&str]) -> bool {
        if !v.editor.as_ref().is_some_and(|d| d.path.ends_with(name)) {
            return false;
        }
        let listed: Vec<_> = v
            .windows
            .files
            .iter()
            .map(|w| match w {
                crate::ui::windows::WindowRef::File(p) => {
                    p.file_name().unwrap().to_string_lossy().into_owned()
                }
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(listed, names);
        true
    }
    with_open_file(
        PathBuf::from("demo"),
        "one\n",
        false,
        vec![
            Box::new(|v, _, cx| {
                open(v, "b", false, cx);
                true
            }),
            // Swapped in place.
            Box::new(|v, _, cx| {
                if !bar(v, "b", &["b"]) {
                    return false;
                }
                open(v, "c", true, cx);
                true
            }),
            // Asked beside.
            Box::new(|v, _, cx| {
                if !bar(v, "c", &["b", "c"]) {
                    return false;
                }
                let editor = v.editor.as_ref().unwrap().editor.clone();
                editor.update(cx, |e, cx| e.type_text("draft", cx));
                true
            }),
            Box::new(|v, _, cx| {
                open(v, "d", false, cx);
                true
            }),
            // An edited file keeps its window.
            Box::new(|v, _, cx| {
                if !bar(v, "d", &["b", "c", "d"]) {
                    return false;
                }
                let pinned = v.windows.files[2].clone();
                v.toggle_pin(pinned, cx);
                open(v, "e", false, cx);
                true
            }),
            // So does a pinned one.
            Box::new(|v, _, cx| {
                if !bar(v, "e", &["b", "c", "d", "e"]) {
                    return false;
                }
                open(v, "b", false, cx);
                true
            }),
            // A file with a window is only switched to, and it is the one replaced next.
            Box::new(|v, _, cx| {
                if !bar(v, "b", &["b", "c", "d", "e"]) {
                    return false;
                }
                open(v, "f", false, cx);
                true
            }),
            Box::new(|v, _, _| bar(v, "f", &["f", "c", "d", "e"])),
        ],
    );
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

#[test]
fn an_unsaved_edit_is_written_down_and_comes_back_in_its_window() {
    use pr00fview_core::ports::drafts::Drafts;
    let store = Arc::new(FakeDrafts::default());
    let seen = store.clone();
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| unreachable!()),
            Arc::new(|_, _| unreachable!()),
            Arc::new(|_, _, _| unreachable!()),
            Arc::new(|_, _| unreachable!()),
        );
        services.drafts = store.clone();
        let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
        view.update(cx, |v, cx| {
            let root = v.root.clone().unwrap();
            let unsaved = pr00fview_core::ports::drafts::Unsaved {
                path: root.join("a.txt"),
                baseline: "old\n".into(),
                text: "new\n".into(),
            };
            v.restore_drafts(vec![unsaved.clone()], cx);
            assert_eq!(
                v.windows.files,
                [crate::ui::windows::WindowRef::File(unsaved.path.clone())]
            );
            assert_eq!(v.unsaved_file(cx), Some(unsaved.path.clone()));

            let editor = v.windows.parked[0].editor.clone();
            editor.update(cx, |e, cx| e.type_text("very ", cx));
            v.flush_drafts(cx);
            let kept = seen.load(&root).unwrap();
            assert_eq!(kept[0].baseline, "old\n");
            assert_eq!(kept[0].text, "very new\n");

            // Undone back to the text on disk, there is nothing left to keep.
            editor.update(cx, |e, cx| {
                e.undo(cx);
                e.undo(cx);
            });
            v.flush_drafts(cx);
            assert_eq!(seen.load(&root).unwrap(), []);
            finished.set(true);
        });
        stop_after(cx, 50, |_| {});
    });
    assert!(done.get());
}

/// Runs `script` on a window over `demo` holding one restored, unsaved draft of `path`.
fn with_kept_draft(
    path: &str,
    script: impl FnOnce(&mut ReviewView, PathBuf, &mut Context<ReviewView>) + 'static,
    later: impl FnOnce(&mut ReviewView, &App) + 'static,
) {
    let path = PathBuf::from(path);
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| unreachable!()),
            Arc::new(|_, _| unreachable!()),
            Arc::new(|_, _, _| unreachable!()),
            Arc::new(|_, _| unreachable!()),
        );
        let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
        view.update(cx, |v, cx| {
            let unsaved = pr00fview_core::ports::drafts::Unsaved {
                path: path.clone(),
                baseline: "old\n".into(),
                text: "new\n".into(),
            };
            v.restore_drafts(vec![unsaved], cx);
            script(v, path, cx);
        });
        stop_after(cx, 100, move |cx| view.update(cx, |v, cx| later(v, cx)));
    });
}

#[test]
fn the_last_window_of_an_edited_file_is_never_taken_over() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    with_kept_draft(
        "demo/a.txt",
        |v, path, cx| {
            use crate::ui::windows::WindowRef;
            let staged =
                WindowRef::Diff((pr00fview_core::ports::git::Group::Staged, "a.txt".into()));
            // Only the comparison of what is staged is left to reach the draft.
            v.windows.files.clear();
            v.list_window(staged.clone(), cx);
            v.list_window(WindowRef::File("demo/b.txt".into()), cx);
            assert_eq!(v.windows.files.len(), 2);
            assert_eq!(v.unsaved_file(cx), Some(path));
        },
        move |_, _| finished.set(true),
    );
    assert!(done.get());
}

#[test]
fn a_kept_draft_is_shown_even_when_its_file_can_no_longer_be_read() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    // Outside the workspace, so reading it fails.
    with_kept_draft(
        "gone/a.txt",
        |v, path, cx| v.open_document(None, path, None, cx),
        move |v, cx| {
            let draft = v.editor.as_ref().expect("the draft on screen");
            assert_eq!(draft.editor.read(cx).text(), "new\n");
            assert!(v.notice.is_some());
            finished.set(true);
        },
    );
    assert!(done.get());
}

#[test]
fn a_discard_holds_when_the_next_file_can_only_be_shown_from_its_draft() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    with_kept_draft(
        "gone/a.txt",
        |v, path, cx| {
            let other = pr00fview_core::ports::drafts::Unsaved {
                path: "demo/b.txt".into(),
                baseline: "old\n".into(),
                text: "discarded\n".into(),
            };
            v.restore_drafts(vec![other], cx);
            v.editor = v.windows.parked.pop();
            v.windows.replacing = true;
            v.open_document(None, path, None, cx);
        },
        move |v, _| {
            assert!(v.draft_of(Path::new("demo/b.txt")).is_none());
            finished.set(true);
        },
    );
    assert!(done.get());
}

#[test]
fn drafts_are_kept_again_once_the_workspace_reads_them() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    with_kept_draft(
        "demo/a.txt",
        |v, path, cx| {
            let root = v.root.clone().unwrap();
            v.drafts_unread(&root, &io::ErrorKind::PermissionDenied.into());
            // Opened again, and this time they are read.
            let kept = v.services.drafts.load(&root).unwrap();
            v.restore_drafts(kept, cx);
            let draft = v.draft_of(&path).unwrap().editor.clone();
            draft.update(cx, |e, cx| e.type_text("very ", cx));
            v.flush_drafts(cx);
            assert_eq!(v.services.drafts.load(&root).unwrap().len(), 1);
        },
        move |_, _| finished.set(true),
    );
    assert!(done.get());
}

#[test]
fn drafts_discarded_during_their_first_write_stay_discarded() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    with_kept_draft(
        "demo/a.txt",
        |v, _, cx| {
            // As before the first write has answered.
            v.kept.last = None;
            v.keep_drafts(cx);
            v.forget_drafts(v.root.clone().unwrap(), cx);
            v.windows.parked.clear();
        },
        move |v, _| {
            let root = v.root.clone().unwrap();
            assert_eq!(v.services.drafts.load(&root).unwrap(), []);
            finished.set(true);
        },
    );
    assert!(done.get());
}

mod native_switches {
    use super::*;
    use crate::ui::{navigation::Panel, preferences_view::Category, windows::WindowRef};
    use pr00fview_core::domain::panel::Mode;

    #[test]
    fn settings_open_as_a_window_of_the_file_bar() {
        gpui_platform::headless().run(move |cx| {
            let root = PathBuf::from("demo");
            let services = services_with(
                Arc::new(|_| Err(io::Error::other("unused"))),
                Arc::new(|_, _| Err("unused".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            let view = cx.new(|cx| test_view(services, &root, vec![], cx));
            view.update(cx, |v, cx| {
                v.show_settings_window(cx);
                v.show_settings_window(cx);
                assert!(v.settings_shown());
                assert_eq!(v.windows.files, [WindowRef::Settings]);
                v.close_file(WindowRef::Settings, cx);
                assert!(!v.settings_shown());
                assert!(v.windows.files.is_empty());
            });
            stop_after(cx, 50, |_| {});
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
    }

    #[test]
    fn the_settings_button_shows_the_categories_and_a_category_opens_the_window() {
        gpui_platform::headless().run(move |cx| {
            let services = services_with(
                Arc::new(|_| Err(io::Error::other("unused"))),
                Arc::new(|_, _| Err("unused".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
            view.update(cx, |v, cx| {
                v.toggle_settings(cx);
                assert!(v.nav.shows(Panel::Settings));
                assert!(v.windows.files.is_empty(), "no page until a category");
                v.choose_category(Category::Ai, cx);
                assert!(v.settings_shown());
                assert!(v.nav.category == Category::Ai);
                // Pressed again, only the bar goes away.
                v.toggle_settings(cx);
                assert!(v.settings_shown());
                assert!(v.nav.open_panel().is_none());
                v.toggle_settings(cx);
                assert!(v.nav.shows(Panel::Settings));
                // Closing the window brings the bar of before back.
                v.close_file(WindowRef::Settings, cx);
                assert!(v.nav.shows(Panel::Files));
            });
            stop_after(cx, 50, |_| {});
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
    }

    #[test]
    fn an_own_extension_is_installed_from_its_folder_and_a_prompt_creates_one() {
        let chosen: Arc<std::sync::Mutex<Vec<PathBuf>>> = Arc::default();
        let installed = chosen.clone();
        gpui_platform::headless().run(move |cx| {
            let mut services = services_with(
                Arc::new(|_| Err(io::Error::other("unused"))),
                Arc::new(|_, _| Err("unused".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            services.external.add = Arc::new(move |folder| {
                installed.lock().unwrap().push(folder.to_owned());
                Ok(PathBuf::from("/installed/mine"))
            });
            let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
            view.update(cx, |v, cx| {
                v.copy_extension_prompt(cx);
                assert!(v.nav.banner.is_some());
                assert!(crate::ui::own_extensions::prompt().contains(
                    "https://raw.githubusercontent.com/Manuhhhh/pr00fview/main/skills/\
                     pr00fview-extension/SKILL.md"
                ));
                v.add_extension("/mine".into(), cx);
            });
            let after = view.clone();
            super::gathered_panel::later(cx, 200, move |cx| {
                let notice = after.read(cx).notice.clone().unwrap_or_default();
                assert!(notice.contains("/installed/mine"), "{notice}");
            });
            stop_after(cx, 400, |_| {});
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
        assert_eq!(*chosen.lock().unwrap(), [PathBuf::from("/mine")]);
    }

    #[test]
    fn a_link_shows_what_it_brings_and_only_then_installs_it() {
        use super::gathered_panel::later;
        use crate::ui::{navigation::Field, own_extensions::Found};
        use pr00fview_core::domain::remote::{Offer, OfferedExtension};
        fn write(text: &str, v: &mut ReviewView, w: &mut Window, cx: &mut Context<ReviewView>) {
            v.ask_extension_link(w, cx);
            let field = v.nav.field(Field::ExtensionLink).clone();
            field.update(cx, |f, cx| f.type_text(text, cx));
        }
        fn found(v: &ReviewView) -> &Found {
            &v.ext.linking.as_ref().expect("the window is open").found
        }
        let calls: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
        let log = calls.clone();
        gpui_platform::headless().run(move |cx| {
            let mut services = services_with(
                Arc::new(|_| Err(io::Error::other("unused"))),
                Arc::new(|_, _| Err("unused".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            services.external.appearances = vec![crate::ui::AppearanceInfo {
                folder: "here".into(),
                palettes: true,
                icons: false,
                coloring: false,
                actions: Vec::new(),
            }];
            services.external.fetch_link = Arc::new(move |link| {
                let (log, name) = (log.clone(), link.repository.clone());
                log.lock().unwrap().push(format!("fetch {name}"));
                let folder = name.strip_prefix("o/").unwrap_or_default().to_owned();
                if folder == "gone" {
                    return Err(io::Error::other("nothing there"));
                }
                let offer = Offer {
                    title: "Tools".into(),
                    extensions: vec![OfferedExtension {
                        name: folder.clone(),
                        folder,
                        brings: vec!["icons"],
                        runs: false,
                        logo: None,
                    }],
                    ..Offer::default()
                };
                let install = move || {
                    log.lock().unwrap().push(format!("install {name}"));
                    Ok(vec!["/installed/one".into()])
                };
                Ok((offer, Arc::new(install) as _))
            });
            let open = cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx))
            });
            cx.spawn(async move |cx| {
                let window = open.await.expect("window");
                let at = move |cx: &mut App,
                               millis,
                               step: fn(
                    &mut ReviewView,
                    &mut Window,
                    &mut Context<ReviewView>,
                )| {
                    later(cx, millis, move |cx| {
                        window.update(cx, step).unwrap();
                    });
                };
                cx.update(|cx| {
                    at(cx, 1, |v, w, cx| {
                        write("https://example.org/o/r", v, w, cx);
                        v.confirm_link(w, cx);
                        assert!(v.ext.linking.as_ref().unwrap().bad);
                        write("https://github.com/o/ne", v, w, cx);
                    });
                    // What is still being typed is not looked up.
                    at(cx, 100, |v, w, cx| {
                        assert!(matches!(found(v), Found::Loading));
                        v.confirm_link(w, cx);
                        assert!(v.ext.linking.is_some() && !v.ext.downloading);
                        write("https://github.com/o/gone", v, w, cx);
                    });
                    at(cx, 700, |v, w, cx| {
                        assert!(matches!(found(v), Found::Failed(why) if why == "nothing there"));
                        write("https://github.com/o/here", v, w, cx);
                    });
                    at(cx, 1400, |v, w, cx| {
                        assert!(matches!(found(v), Found::Offer(..)));
                        // It is there already: nothing to install.
                        v.confirm_link(w, cx);
                        assert!(v.ext.linking.is_some() && !v.ext.downloading);
                        write("https://github.com/o/new", v, w, cx);
                    });
                    at(cx, 2100, |v, w, cx| {
                        assert!(matches!(found(v), Found::Offer(s, _) if s.offer.title == "Tools"));
                        v.confirm_link(w, cx);
                        assert!(v.ext.linking.is_none() && v.ext.downloading);
                    });
                    at(cx, 2300, |v, w, cx| {
                        let said = v.notice.clone().unwrap_or_default();
                        assert!(
                            said.contains("/installed/one") && !v.ext.downloading,
                            "{said}"
                        );
                        write("https://github.com/o/closed", v, w, cx);
                    });
                    at(cx, 2400, |v, w, cx| v.close_link(w, cx));
                    stop_after(cx, 3000, |_| {});
                });
            })
            .detach();
        });
        assert_eq!(
            *calls.lock().unwrap(),
            [
                "fetch o/gone",
                "fetch o/here",
                "fetch o/new",
                "install o/new"
            ]
        );
    }

    #[test]
    fn a_later_release_is_offered_on_its_extension_and_gone_once_installed() {
        use super::gathered_panel::later;
        use pr00fview_core::domain::remote::{NewerRelease, ReleaseCheck};
        let installed: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
        let asked = installed.clone();
        gpui_platform::headless().run(move |cx| {
            let mut services = services_with(
                Arc::new(|_| Err(io::Error::other("unused"))),
                Arc::new(|_, _| Err("unused".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            let pack = |folder: &str| crate::ui::AppearanceInfo {
                folder: folder.into(),
                palettes: true,
                icons: false,
                coloring: false,
                actions: Vec::new(),
            };
            services.external.appearances = vec![pack("mine"), pack("other")];
            services.external.check_releases = Arc::new(|| {
                Ok(ReleaseCheck {
                    repositories: 1,
                    newer: vec![NewerRelease {
                        repository: "o/r".into(),
                        tag: "v1.1.0".into(),
                        installed: vec!["/extensions/mine".into()],
                    }],
                    problems: Vec::new(),
                })
            });
            // The first try fails: the release is still offered.
            services.external.install_release = Arc::new(move |newer| {
                let mut asked = asked.lock().unwrap();
                asked.push(newer.tag.clone());
                match asked.len() {
                    1 => Err(io::Error::other("no network")),
                    _ => Ok(()),
                }
            });
            let offered = |v: &ReviewView| -> Vec<String> {
                let listed = v.listed_extensions("").into_iter();
                let listed = listed.filter(|e| v.newer_release(e).is_some());
                listed.map(|e| e.id).collect()
            };
            let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
            view.update(cx, |v, cx| {
                assert!(offered(v).is_empty());
                v.check_releases(true, cx);
            });
            let press = move |v: &mut ReviewView, cx: &mut Context<ReviewView>| {
                let newer = v.ext.newer[0].clone();
                v.update_extensions(&newer, cx);
                v.update_extensions(&newer, cx);
            };
            let first = view.clone();
            later(cx, 200, move |cx| {
                first.update(cx, |v, cx| {
                    let said = v.notice.clone().unwrap_or_default();
                    assert!(said.contains("o/r v1.1.0"), "{said}");
                    assert_eq!(offered(v), ["mine"]);
                    press(v, cx);
                    // Neither belongs to the project that is open.
                    v.enter_workspace(Some("other".into()), Vec::new(), cx);
                    assert_eq!(offered(v), ["mine"]);
                    assert!(v.ext.downloading);
                });
            });
            let second = view.clone();
            later(cx, 400, move |cx| {
                second.update(cx, |v, cx| {
                    let said = v.notice.clone().unwrap_or_default();
                    assert!(said.contains("no network"), "{said}");
                    assert_eq!(offered(v), ["mine"]);
                    press(v, cx);
                });
            });
            later(cx, 600, move |cx| {
                let v = view.read(cx);
                let said = v.notice.clone().unwrap_or_default();
                assert!(said.contains("v1.1.0") && !v.ext.downloading, "{said}");
                assert!(offered(v).is_empty());
            });
            stop_after(cx, 800, |_| {});
        });
        assert_eq!(installed.lock().unwrap().len(), 2, "one download at a time");
    }

    #[test]
    fn the_arrow_hides_the_checks_and_brings_them_back_beside_the_code() {
        gpui_platform::headless().run(|cx| {
            let mut services = services_with(
                Arc::new(|_| Err(io::Error::other("unused"))),
                Arc::new(|_, _| Err("unused".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            services.external.names = vec![("tests".into(), "Tests".into())];
            let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
            view.update(cx, |v, cx| {
                v.ext.pending = false;
                for (from, to) in [
                    (View::Both, View::Rust),
                    (View::Rust, View::Both),
                    // The checks alone, as key 3 leaves them.
                    (View::Lean, View::Rust),
                ] {
                    v.view = from;
                    v.toggle_checks(cx);
                    assert!(v.shown_view() == to);
                }
            });
            stop_after(cx, 50, move |_| drop(view));
        });
    }

    #[test]
    fn without_an_open_file_the_checks_stay_beside_when_something_checks() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let report = seen.clone();
        gpui_platform::headless().run(move |cx| {
            let services = |external: super::super::extensions::External| {
                let mut services = services_with(
                    Arc::new(|_| Err(io::Error::other("unused"))),
                    Arc::new(|_, _| Err("unused".into())),
                    Arc::new(|_, _, _| Ok(())),
                    Arc::new(|_, _| Ok(())),
                );
                services.external = external;
                services
            };
            let checker = super::super::extensions::External {
                names: vec![("tests".into(), "Tests".into())],
                ..Default::default()
            };
            let nothing =
                cx.new(|cx| test_view(services(Default::default()), Path::new("demo"), vec![], cx));
            let checked = cx.new(|cx| test_view(services(checker), Path::new("demo"), vec![], cx));
            for view in [&nothing, &checked] {
                view.update(cx, |v, _| {
                    v.ext.pending = false;
                    report.borrow_mut().push(v.shown_view() == View::Both);
                });
            }
            stop_after(cx, 50, |_| {});
            cx.on_app_quit(move |_| {
                let _ = (&nothing, &checked);
                async {}
            })
            .detach();
        });
        assert_eq!(*seen.borrow(), [false, true]);
    }

    #[test]
    fn a_folder_picker_that_fails_says_so() {
        let done = Rc::new(std::cell::Cell::new(false));
        let finished = done.clone();
        gpui_platform::headless().run(move |cx| {
            let services = services_with(
                Arc::new(|_| Err(io::Error::other("unused"))),
                Arc::new(|_, _| Err("unused".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
            view.update(cx, |v, cx| {
                v.picked_extension(Err("no portal".into()), cx);
                assert!(v.notice.as_deref().is_some_and(|n| n.contains("no portal")));
            });
            finished.set(true);
            stop_after(cx, 50, |_| {});
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
        assert!(done.get());
    }

    #[test]
    fn closing_the_side_bar_slides_and_then_settles() {
        let done = Rc::new(std::cell::Cell::new(false));
        let finished = done.clone();
        gpui_platform::headless().run(move |cx| {
            let services = services_with(
                Arc::new(|_| Err(io::Error::other("unused"))),
                Arc::new(|_, _| Err("unused".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
            view.update(cx, |v, cx| {
                // What is there at first does not move.
                v.follow_side(cx);
                assert!(!v.side.sliding);
                v.nav.close_panel();
                v.follow_side(cx);
                assert!(v.side.sliding && !v.side.open);
            });
            let after = view.clone();
            super::gathered_panel::later(cx, 500, move |cx| {
                assert!(!after.read(cx).side.sliding);
                finished.set(true);
            });
            stop_after(cx, 700, |_| {});
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
        assert!(done.get());
    }

    #[test]
    fn the_side_panel_lists_extensions_matching_the_search() {
        gpui_platform::headless().run(move |cx| {
            let root = PathBuf::from("demo");
            let mut services = services_with(
                Arc::new(|_| Err(io::Error::other("unused"))),
                Arc::new(|_, _| Err("unused".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            services.external.natives = vec![crate::ui::NativeInfo {
                id: "rust".into(),
                name: "Rust".into(),
                category: "coloring".into(),
                suffixes: vec![],
            }];
            let view = cx.new(|cx| test_view(services, &root, vec![], cx));
            view.update(cx, |v, _| {
                let names = |query| {
                    let found = v.listed_extensions(query);
                    found.into_iter().map(|e| e.name).collect::<Vec<_>>()
                };
                assert_eq!(names(""), ["Lean", "Rust"]);
                assert_eq!(names("COLOREADO"), ["Rust"]);
                assert!(names("nothing").is_empty());
                assert_eq!(v.listed_categories(), ["catalog", "coloring"]);
            });
            stop_after(cx, 50, |_| {});
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
    }

    #[test]
    fn only_built_in_extensions_that_are_always_on_are_fixed() {
        gpui_platform::headless().run(move |cx| {
            let root = PathBuf::from("demo");
            let mut services = services_with(
                Arc::new(|_| Err(io::Error::other("unused"))),
                Arc::new(|_, _| Err("unused".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            let ids = [
                "rust",
                "dotenv",
                "file-icons",
                "markdown",
                "monochrome",
                "themes",
            ];
            services.external.natives = ids
                .map(|id| crate::ui::NativeInfo {
                    id: id.into(),
                    name: id.into(),
                    category: "icons".into(),
                    suffixes: vec![],
                })
                .into();
            // An installed pack may be called like a built-in one: it can be removed.
            services.external.appearances = vec![crate::ui::AppearanceInfo {
                folder: "themes".into(),
                palettes: true,
                icons: false,
                coloring: false,
                actions: vec![],
            }];
            let view = cx.new(|cx| test_view(services, &root, vec![], cx));
            view.update(cx, |v, _| {
                let fixed: Vec<_> = v
                    .listed_extensions("")
                    .into_iter()
                    .filter(|e| e.fixed())
                    .map(|e| (e.id, e.built_in))
                    .collect();
                assert_eq!(
                    fixed,
                    ids[1..]
                        .iter()
                        .map(|id| ((*id).into(), true))
                        .collect::<Vec<_>>()
                );
            });
            stop_after(cx, 50, |_| {});
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
    }

    #[test]
    fn a_language_is_one_entry_that_answers_for_its_parts() {
        gpui_platform::headless().run(move |cx| {
            let root = PathBuf::from("demo");
            let mut services = services_with(
                Arc::new(|_| Err(io::Error::other("unused"))),
                Arc::new(|_, _| Err("unused".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            services.external.natives = vec![crate::ui::NativeInfo {
                id: "rust".into(),
                name: "Rust".into(),
                category: "coloring".into(),
                suffixes: vec![],
            }];
            services.external.servers = vec![crate::ui::ServerInfo {
                id: "rust-lsp".into(),
                name: "rust-analyzer".into(),
                suffixes: vec![".rs".into()],
            }];
            let view = cx.new(|cx| test_view(services, &root, vec![], cx));
            view.update(cx, |v, _| {
                let names = |query| {
                    let found = v.listed_extensions(query);
                    found.into_iter().map(|e| e.name).collect::<Vec<_>>()
                };
                assert_eq!(names(""), ["Lean", "Rust"]);
                assert_eq!(names("analyzer"), ["Rust"]);
                assert_eq!(v.listed_categories(), ["catalog", "coloring", "lsp"]);
            });
            stop_after(cx, 50, |_| {});
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
    }

    #[test]
    fn switching_the_native_contracts_off_hides_them() {
        gpui_platform::headless().run(move |cx| {
            let root = PathBuf::from("demo");
            let target = Target {
                lean: vec![root.join("a.lean")],
                ..target_at(&root, "src/a.rs")
            };
            let services = services_with(
                Arc::new(|_| Err(io::Error::other("unused"))),
                Arc::new(|_, _| Err("unused".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            let view = cx.new(|cx| test_view(services, &root, vec![target], cx));
            view.update(cx, |v, _| {
                v.current = Some(0);
                assert!(v.contracts_shown());
                v.ext
                    .settings
                    .insert("native-aeneas".into(), (Mode::Off, vec![]));
                assert!(!v.contracts_shown());
            });
            stop_after(cx, 50, |_| {});
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
    }
}

#[test]
fn an_outside_change_reloads_the_clean_files_waiting_in_other_windows() {
    with_open_file(
        PathBuf::from("demo"),
        "before",
        true,
        vec![
            Box::new(|v, _, cx| {
                let clean = v.make_draft("demo/clean".into(), "old".into(), None, cx);
                let edited = v.make_draft("demo/edited".into(), "old".into(), None, cx);
                edited.editor.update(cx, |e, cx| e.type_text("mine ", cx));
                v.windows.parked.extend([clean, edited]);
                true
            }),
            Box::new(|v, _, cx| {
                let text = |at: usize| v.windows.parked[at].editor.read(cx).text().to_owned();
                if text(0) != "before" {
                    return false;
                }
                assert_eq!(text(1), "mine old");
                true
            }),
        ],
    );
}

#[test]
fn an_extension_is_off_until_it_is_turned_on_here_or_everywhere() {
    gpui_platform::headless().run(|cx| {
        let mut services = services_with(
            Arc::new(|_| Ok(empty_review())),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| unreachable!()),
            Arc::new(|_, _| unreachable!()),
        );
        services.activation = Some(crate::ui::Activations {
            load: Arc::new(|_| Default::default()),
            set: Arc::new(|_, _, _| Ok(())),
        });
        let view = cx.new(|cx| test_view(services, Path::new("/activation"), vec![], cx));
        // Quitting before the loop runs would leave it running.
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(100));
        cx.spawn(async move |cx| {
            timer.await;
            cx.update(move |cx| {
                view.update(cx, |v, cx| {
                    assert!(!v.active("bun") && !v.native_contracts_enabled());
                    v.set_activation(vec!["bun".into()], Scope::Project, cx);
                    assert_eq!(
                        v.extension_mode("bun"),
                        pr00fview_core::domain::panel::Mode::Auto
                    );
                    v.set_activation(vec!["bun".into()], Scope::Off, cx);
                    // Dragged or right-clicked to another list it is on there.
                    v.place(vec!["bun".into()], Scope::Global, cx);
                    assert!(v.active("bun"));
                    v.place(vec!["bun".into()], Scope::Off, cx);
                    assert_eq!(
                        v.extension_mode("bun"),
                        pr00fview_core::domain::panel::Mode::Off
                    );
                });
                cx.quit();
            });
        })
        .detach();
    });
}

#[test]
fn a_later_release_is_offered_then_restart_and_a_refused_one_stays_offered() {
    gpui_platform::headless().run(|cx| {
        let mut services = services_with(
            Arc::new(|_| Ok(empty_review())),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| unreachable!()),
            Arc::new(|_, _| unreachable!()),
        );
        services.updates = Some(crate::ui::Updates {
            check: Arc::new(|| Ok(Some("v9.0.0".into()))),
            install: Arc::new(|_| Err(std::io::Error::other("unsigned"))),
        });
        let view = cx.new(|cx| test_view(services, Path::new("/updates"), vec![], cx));
        view.update(cx, |v, cx| v.check_update(cx));
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(100));
        cx.spawn(async move |cx| {
            timer.await;
            cx.update(|cx| view.update(cx, |v, cx| v.press_update(cx)));
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(100));
            timer.await;
            cx.update(move |cx| {
                view.update(cx, |v, cx| {
                    assert!(v.update_button(cx).is_some());
                    assert!(v.notice.as_ref().is_some_and(|n| n.contains("unsigned")));
                });
                cx.quit();
            });
        })
        .detach();
    });
}

mod right_click_menu {
    use super::super::editor_menu::Entry;
    use super::*;

    struct Blank;

    impl gpui::Render for Blank {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::Empty
        }
    }

    #[test]
    fn select_all_selects_the_whole_file_and_closes_the_menu() {
        gpui_platform::headless().run(|cx| {
            let services = services_with(
                Arc::new(|_| Ok(review_with("t"))),
                Arc::new(|_, _| Err("not under test".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            let view = cx.new(|cx| {
                let mut view = test_view(services, Path::new("/open"), vec![], cx);
                let text = "one\ntwo ñ\n".to_owned();
                view.editor = Some(view.make_draft("/open/a.txt".into(), text, None, cx));
                view
            });
            let open = cx.open_window(Default::default(), |_, cx| cx.new(|_| Blank));
            cx.spawn(async move |cx| {
                let window = open.await.expect("window");
                window
                    .update(cx, |_, window, cx| {
                        view.update(cx, |v, cx| {
                            v.open_editor_menu(1, Default::default(), cx);
                            assert!(v.editor_menu_open());
                            v.choose_editor_entry(Entry::SelectAll, window, cx);
                            assert!(!v.editor_menu_open());
                            let editor = v.editor.as_ref().unwrap().editor.read(cx);
                            assert_eq!(editor.selection(), 0.."one\ntwo ñ\n".len());
                            assert_eq!(editor.text(), "one\ntwo ñ\n");
                        });
                    })
                    .unwrap();
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }
}

#[test]
fn the_ai_page_stores_each_switch_and_edits_the_instructions_within_their_limit() {
    use super::ai::For;
    use super::preferences_view::Category;
    use pr00fview_core::domain::agent::AiFeature;
    static STORED: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());
    gpui_platform::headless().run(|cx| {
        let view = cx.new(|cx| {
            let mut view = plain_view(&PathBuf::from("ai-workspace"), "", cx);
            let services = Arc::get_mut(&mut view.services).unwrap();
            services.save_preference = |name, value| {
                STORED.lock().unwrap().push((name.into(), value.into()));
                Ok(())
            };
            services.worker_instructions = || Ok(Some("Skip reviews.".into()));
            services.orchestrator_instructions = || Ok(Some("Ask first.".into()));
            services.ai_choices = |changes| {
                for (feature, on) in changes {
                    let chosen = format!("{feature:?}={on}");
                    STORED.lock().unwrap().push(("choice".into(), chosen));
                }
                Ok(String::new())
            };
            view
        });
        view.update(cx, |v, cx| v.choose_category(Category::Ai, cx));
        let shown = view.clone();
        let timer = cx.background_executor().timer(Duration::from_millis(400));
        cx.spawn(async move |cx| {
            timer.await;
            cx.update(|cx| {
                shown.update(cx, |v, cx| {
                    assert_eq!(
                        v.instructions_text(For::Workers, cx).as_deref(),
                        Some("Skip reviews.")
                    );
                    // Reading them writes nothing.
                    assert!(STORED.lock().unwrap().is_empty());
                    v.type_instructions(For::Workers, " Be brief.", cx);
                    let shown = v.instructions_text(For::Orchestrators, cx);
                    assert_eq!(shown.as_deref(), Some("Ask first."));
                    v.type_instructions(For::Orchestrators, " Then plan.", cx);
                    v.toggle_feature(AiFeature::Close, cx);
                });
            });
            // The box tells of its change once an update ends.
            cx.update(|cx| {
                shown.update(cx, |v, cx| {
                    v.type_instructions(For::Workers, &"x".repeat(16 * 1024), cx);
                });
            });
        })
        .detach();
        stop_after(cx, 1500, |_| {});
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    let stored = STORED.lock().unwrap();
    let of = |name: &str| {
        let found = stored.iter().filter(|(n, _)| n == name);
        found.map(|(_, value)| value.clone()).collect::<Vec<_>>()
    };
    assert_eq!(of("choice"), ["Close=false"]);
    // What is over the limit is not written.
    assert!(of("worker-instructions.md").iter().all(|t| t.len() < 100));
    assert_eq!(
        of("worker-instructions.md").last().unwrap(),
        "Skip reviews. Be brief."
    );
    assert_eq!(
        of("orchestrator-instructions.md").last().unwrap(),
        "Ask first. Then plan."
    );
}

mod slow_rejudge {
    use super::gathered_panel::later;
    use super::*;
    use std::sync::{Mutex, mpsc};

    type Seen = Vec<(bool, Option<Status>, usize)>;

    /// A project with a proved run and a `refresh` that answers only when released.
    fn with_blocked_refresh(
        script: impl FnOnce(
            Entity<ReviewView>,
            mpsc::Sender<()>,
            Rc<RefCell<Seen>>,
            Arc<AtomicUsize>,
            &mut App,
        ) + 'static,
    ) -> Seen {
        let seen = Rc::new(RefCell::new(Seen::new()));
        let report = seen.clone();
        gpui_platform::headless().run(move |cx| {
            let (release, gate) = mpsc::channel::<()>();
            let gate = Mutex::new(gate);
            let calls = Arc::new(AtomicUsize::new(0));
            let counted = calls.clone();
            let mut services = services_with(
                Arc::new(|_| Ok(review_with("t"))),
                Arc::new(|_, _| Err("not under test".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            services.refresh = Arc::new(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
                let _ = gate.lock().unwrap().recv_timeout(Duration::from_secs(1));
                Some(vec![grade("a.spec", Vec::new())])
            });
            let root = PathBuf::from("slow-rejudge-workspace");
            let targets = vec![target_at(&root, "src/a.rs")];
            let view = cx.new(|cx| test_view(services, &root, targets, cx));
            view.update(cx, |v, _| {
                v.session.record_run(Verification {
                    verdicts: vec![grade("a.spec", Vec::new())],
                    summary: RunSummary {
                        finished_at: 60,
                        cache: CacheNote::Miss,
                        error: None,
                    },
                });
            });
            script(view.clone(), release, report, calls, cx);
            stop_after(cx, 900, |_| {});
            cx.on_app_quit(move |_| {
                let _ = &view;
                async {}
            })
            .detach();
        });
        seen.take()
    }

    fn look(view: &Entity<ReviewView>, calls: &AtomicUsize, seen: &RefCell<Seen>, cx: &App) {
        let v = view.read(cx);
        let visible = v.session.visible(v.activity, false);
        seen.borrow_mut().push((
            v.editor.is_some(),
            visible.first().map(|verdict| verdict.status()),
            calls.load(Ordering::SeqCst),
        ));
    }

    #[test]
    fn a_file_is_shown_before_its_verdicts_are_judged_again() {
        let seen = with_blocked_refresh(|view, release, seen, calls, cx| {
            view.update(cx, |v, cx| v.open_target(0, cx));
            later(cx, 150, move |cx| {
                look(&view, &calls, &seen, cx);
                release.send(()).unwrap();
                later(cx, 150, move |cx| {
                    look(&view, &calls, &seen, cx);
                    // A disk recheck does not wait either.
                    view.update(cx, |v, cx| v.recheck_disk(cx));
                    later(cx, 150, move |cx| {
                        look(&view, &calls, &seen, cx);
                        release.send(()).unwrap();
                        later(cx, 150, move |cx| look(&view, &calls, &seen, cx));
                    });
                });
            });
        });
        assert_eq!(
            seen,
            [
                (true, Some(Status::Stale), 1),
                (true, Some(Status::Proved), 1),
                (true, Some(Status::Stale), 2),
                (true, Some(Status::Proved), 2),
            ]
        );
    }

    #[test]
    fn rejudgements_asked_meanwhile_run_once() {
        let seen = with_blocked_refresh(|view, release, seen, calls, cx| {
            view.update(cx, |v, cx| v.open_target(0, cx));
            later(cx, 100, move |cx| {
                view.update(cx, |v, cx| v.open_target(0, cx));
                later(cx, 100, move |cx| {
                    view.update(cx, |v, cx| v.open_target(0, cx));
                    later(cx, 100, move |cx| {
                        look(&view, &calls, &seen, cx);
                        // The overtaken answer is dropped: still not current.
                        release.send(()).unwrap();
                        later(cx, 150, move |cx| {
                            look(&view, &calls, &seen, cx);
                            release.send(()).unwrap();
                            later(cx, 150, move |cx| look(&view, &calls, &seen, cx));
                        });
                    });
                });
            });
        });
        assert_eq!(
            seen,
            [
                (true, Some(Status::Stale), 1),
                (true, Some(Status::Stale), 2),
                (true, Some(Status::Proved), 2),
            ]
        );
    }
}
