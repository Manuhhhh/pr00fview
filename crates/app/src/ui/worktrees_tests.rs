//! The worktrees sheet, against a fake repository and a fake terminal service.
use super::*;
use crate::ui::ai::Starter;
use crate::ui::editor_regressions::{services_with, test_view};
use gpui::WindowHandle;
use pr00fview_core::domain::agent::Agent;
use pr00fview_core::{
    domain::terminal::{Sessions, TabState},
    ports::{
        terminal::{AgentCommand, Command, Link, SavedList, TerminalHost, Update},
        worktree::Worktrees as Port,
    },
};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering::Relaxed},
};

#[derive(Default)]
struct Repo {
    done: Mutex<Vec<String>>,
    /// What removing the worktree would lose now.
    loss: Mutex<Loss>,
    fails: bool,
    gone: AtomicBool,
    /// A terminal switched the branch of the agent's worktree.
    switched: AtomicBool,
    /// Git still lists folders that were deleted.
    stale: bool,
}

impl Repo {
    fn note(&self, what: String) {
        self.done.lock().unwrap().push(what);
    }
    fn done(&self) -> Vec<String> {
        std::mem::take(&mut self.done.lock().unwrap())
    }
}

fn tree(folder: &str, branch: &str, main: bool) -> Worktree {
    Worktree {
        folder: folder.into(),
        branch: Some(branch.into()),
        main,
        ..Worktree::default()
    }
}

impl Port for Repo {
    fn list(&self, base: &Path) -> io::Result<Vec<Worktree>> {
        let agent = tree("/w/web-worktrees/agent", "agent", false);
        if self.gone.load(Relaxed) {
            return match base.starts_with(&agent.folder) {
                true => Err(io::ErrorKind::NotFound.into()),
                false => Ok(vec![tree("/w/web", "main", true)]),
            };
        }
        let mut all = vec![tree("/w/web", "main", true), agent];
        if self.switched.load(Relaxed) {
            all[1].branch = Some("fix/other".into());
        }
        if self.stale {
            let missing = |folder: &str, branch: Option<&str>| Worktree {
                folder: folder.into(),
                branch: branch.map(Into::into),
                missing: true,
                ..Worktree::default()
            };
            all.push(missing("/tmp/verify", None));
            all.push(missing("/w/web-worktrees/old", Some("old")));
        }
        Ok(all)
    }
    fn starts(&self, _: &Path) -> io::Result<Vec<String>> {
        Ok(vec![
            "refs/heads/main".into(),
            "refs/remotes/origin/x".into(),
        ])
    }
    fn plan(&self, _: &Path, branch: &str, start: Option<&str>) -> Result<Plan, CreateError> {
        if branch == "agent" {
            return Err(CreateError::BranchTaken(branch.into()));
        }
        Ok(Plan {
            branch: branch.into(),
            folder: Path::new("/w/web-worktrees").join(branch),
            start: start.unwrap_or("HEAD").into(),
            hook: true,
        })
    }
    fn create(&self, _: &Path, plan: &Plan, hooks: bool) -> Result<Option<String>, CreateError> {
        self.note(format!("create {} at {} {hooks}", plan.branch, plan.start));
        match self.fails {
            false => Ok(None),
            true => Err(CreateError::Halfway {
                reason: "disk full".into(),
                left: Left {
                    folder: None,
                    branch: Some(plan.branch.clone()),
                    start: plan.start.clone(),
                    files: 0,
                },
            }),
        }
    }
    fn undo(&self, _: &Path, left: &Left) -> Result<(), RemoveError> {
        self.note(format!("undo {}", left.branch.as_ref().unwrap()));
        Ok(())
    }
    fn loss(&self, from: &Path, folder: &Path) -> Result<Loss, RemoveError> {
        match from.starts_with(folder) {
            true => Err(RemoveError::Open),
            false => Ok(self.loss.lock().unwrap().clone()),
        }
    }
    fn remove(&self, from: &Path, folder: &Path, _: &Loss) -> Result<(), RemoveError> {
        self.note(format!(
            "remove {} from {}",
            folder.display(),
            from.display()
        ));
        if self.fails {
            return Err(RemoveError::Git("in use".into()));
        }
        self.gone.store(true, Relaxed);
        Ok(())
    }
    fn merged(&self, _: &Path, _: &str) -> io::Result<bool> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn unwatched(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn private_files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(vec![".env".into(), "web/.env".into()])
    }
    fn copy(&self, _: &Path, folder: &Path, file: &Path) -> io::Result<()> {
        self.note(format!("copy {} to {}", file.display(), folder.display()));
        Ok(())
    }
}

#[derive(Clone, Default)]
struct Host(Arc<Mutex<Vec<Command>>>, Arc<Mutex<Vec<Update>>>);

impl TerminalHost for Host {
    fn send(&self, command: Command) {
        self.0.lock().unwrap().push(command);
    }
    fn poll(&self) -> Vec<Update> {
        std::mem::take(&mut self.1.lock().unwrap())
    }
}

type Step = Box<dyn FnOnce(&mut ReviewView, &mut Window, &mut Context<ReviewView>)>;

fn step(f: impl FnOnce(&mut ReviewView, &mut Window, &mut Context<ReviewView>) + 'static) -> Step {
    Box::new(f)
}

/// Runs each step on a window over `/w/web`, with a terminal in the worktree of `agent`, and
/// draws after it and lets what it started land.
fn run(repo: Arc<Repo>, host: Host, steps: Vec<Step>) {
    let ran = Arc::new(Mutex::new(0));
    let (count, total) = (ran.clone(), steps.len());
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("unused"))),
            Arc::new(|_, _| Err("unused".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        services.worktrees = repo;
        let open = cx.open_window(Default::default(), move |_, cx| {
            cx.new(|cx| {
                let mut v = test_view(services, Path::new("/w/web"), vec![], cx);
                v.folder_trusted = false;
                let mut sessions = Sessions::default();
                let id = sessions.create(Path::new("/w/web-worktrees/agent"));
                let tab = sessions.get(id).unwrap().active_tab().id;
                sessions.set_state(tab, TabState::Live);
                let list = SavedList {
                    sessions,
                    visible: None,
                    close_without_asking: false,
                };
                v.adopt_terminals(list, Box::new(host.clone()), cx);
                let mut waiting = host.1.lock().unwrap();
                waiting.push(Update::Link(Link::Connected));
                waiting.push(Update::Snapshot(vec![(tab, TabState::Live)]));
                drop(waiting);
                v.poll_terminals(cx);
                v
            })
        });
        cx.spawn(async move |cx| {
            let window: WindowHandle<ReviewView> = open.await.expect("window");
            for step in steps {
                window.update(cx, step).expect("view");
                gpui::AnyWindowHandle::from(window)
                    .update(cx, |_, w, cx| {
                        w.refresh();
                        w.draw(cx).clear(cx);
                    })
                    .unwrap();
                cx.background_executor()
                    .timer(Duration::from_millis(350))
                    .await;
                *count.lock().unwrap() += 1;
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert_eq!(*ran.lock().unwrap(), total, "a step failed");
}

fn name(text: &'static str) -> Step {
    step(move |v, w, cx| {
        v.open_worktrees(w, cx);
        let field = v.nav.field(Field::Worktree).clone();
        field.update(cx, |input, cx| input.type_text(text, cx));
    })
}

fn sheet(v: &ReviewView) -> &Sheet {
    v.worktrees.open.as_ref().expect("the sheet is open")
}

#[test]
fn a_branch_switched_in_a_terminal_is_named_without_choosing_it_again() {
    let repo = Arc::new(Repo::default());
    let switching = repo.clone();
    let named = |v: &mut ReviewView| v.branch_of(Path::new("/w/web-worktrees/agent"));
    run(
        repo,
        Host::default(),
        vec![
            step(move |v, _, cx| {
                v.poll_outside(cx);
            }),
            step(move |v, _, cx| {
                assert_eq!(named(v).as_deref(), Some("agent"));
                switching.switched.store(true, Relaxed);
                v.poll_outside(cx);
            }),
            step(move |v, _, _| assert_eq!(named(v).as_deref(), Some("fix/other"))),
        ],
    );
}

#[test]
fn a_worktree_opens_with_its_terminal_its_files_and_its_agent() {
    let (repo, host) = (Arc::new(Repo::default()), Host::default());
    let (done, asked) = (repo.clone(), host.clone());
    run(
        repo,
        host,
        vec![
            name("fix"),
            step(move |v, w, cx| {
                assert!(matches!(&sheet(v).plan, Some(Ok(plan)) if plan.branch == "fix"));
                // Nothing is copied unless it is chosen, and nothing was created by looking.
                assert!(sheet(v).private.iter().all(|(_, on)| !on));
                assert!(done.done().is_empty());
                let open = v.worktrees.open.as_mut().unwrap();
                open.private[0].1 = true;
                open.agent = Some(Starter::Terminal(Agent::ClaudeCode));
                v.start_worktree_at(Some("refs/remotes/origin/x".into()), cx);
                // The start changed: what was planned before is not what gets created.
                v.create_worktree(w, cx);
                assert!(!sheet(v).busy);
            }),
            step(|v, w, cx| {
                asked_nothing_behind(v, w, cx);
                assert!(v.worktrees_key("enter", w, cx));
                assert!(sheet(v).busy);
            }),
            step(move |v, _, _| {
                assert!(v.worktrees.open.is_none());
                let session = v.terminals.sessions.all().last().unwrap();
                assert_eq!(session.cwd, Path::new("/w/web-worktrees/fix"));
                assert_eq!(session.name, "fix");
                assert!(v.terminals.shown && v.terminals.selected == Some(session.id));
                let sent = asked.0.lock().unwrap();
                let launched =
                    |c: &Command| matches!(c, Command::Launch { cwd, .. } if cwd.ends_with("fix"));
                assert_eq!(sent.iter().filter(|c| launched(c)).count(), 1);
                assert!(sent.contains(&Command::Paste("claude".into())));
            }),
        ],
    );
}

#[test]
fn a_worktree_starts_its_integrated_agent_in_the_created_folder() {
    let host = Host::default();
    let asked = host.clone();
    run(
        Arc::new(Repo::default()),
        host,
        vec![
            name("fix"),
            step(|v, w, cx| {
                v.worktrees.open.as_mut().unwrap().agent = Some(Starter::Integrated(Agent::Pi));
                v.create_worktree(w, cx);
            }),
            step(move |v, _, _| {
                let tab = v.terminals.current_tab().unwrap().id;
                let sent = asked.0.lock().unwrap();
                assert!(
                    sent.iter().any(|c| matches!(c,
                        Command::Agent(AgentCommand::StartProfile {
                            agent: Agent::Pi, cwd, tab: t, first: None, resume: None, ..
                        }) if *t == tab && cwd == Path::new("/w/web-worktrees/fix")
                    )),
                    "{sent:?}"
                );
                assert!(!sent.iter().any(|c| matches!(c, Command::Paste(_))));
            }),
        ],
    );
}

#[test]
fn the_default_agent_is_preselected_and_started_by_every_way_to_a_new_session() {
    let (repo, host) = (Arc::new(Repo::default()), Host::default());
    let asked = host.clone();
    let pasted = move || {
        let sent = std::mem::take(&mut *asked.0.lock().unwrap());
        let lines = sent.into_iter().filter_map(|c| match c {
            Command::Paste(line) => Some(line),
            _ => None,
        });
        lines.collect::<Vec<_>>()
    };
    let (first, second, third) = (pasted.clone(), pasted.clone(), pasted);
    run(
        repo,
        host,
        vec![
            step(|_, _, _| {
                crate::ui::load_preferences(|name| match name {
                    "default-agent" => Ok("pi".into()),
                    _ => Err(io::ErrorKind::NotFound.into()),
                });
            }),
            step(move |v, w, cx| {
                // The panel under the code, with no session chosen, makes one.
                v.terminals.selected = None;
                v.open_dock(w, cx);
                assert_eq!(first(), ["pi"]);
                v.close_dock(w, cx);
                v.open_dock(w, cx);
                assert_eq!(first(), [""; 0]);
            }),
            name("fix"),
            step(move |v, _, _| {
                assert_eq!(sheet(v).agent, Some(Starter::Terminal(Agent::Pi)));
                assert_eq!(second(), [""; 0]);
            }),
            step(move |v, w, cx| {
                // A worktree without a session gets one; going back to it starts nothing.
                let Some(Ok(rows)) = &sheet(v).rows else {
                    panic!("no list");
                };
                let mut tree = rows[0].tree.clone();
                tree.folder = "/w/web-worktrees/bare".into();
                v.visit_worktree(&tree, w, cx);
                assert_eq!(third(), ["pi"]);
                v.visit_worktree(&tree, w, cx);
                assert_eq!(third(), [""; 0]);
            }),
        ],
    );
}

/// The keys of the form are its own, and the others reach nothing behind it.
fn asked_nothing_behind(v: &mut ReviewView, w: &mut Window, cx: &mut Context<ReviewView>) {
    assert!(!v.worktrees_key("a", w, cx));
    let field = v.nav.field(Field::Worktree).focus_handle(cx);
    w.focus(&v.focus, cx);
    assert!(v.worktrees_key("a", w, cx));
    w.focus(&field, cx);
}

#[test]
fn without_trust_the_hook_does_not_run_and_what_a_failure_left_can_be_removed() {
    let repo = Arc::new(Repo {
        fails: true,
        ..Repo::default()
    });
    let (created, undone) = (repo.clone(), repo.clone());
    run(
        repo,
        Host::default(),
        vec![
            name("agent"),
            step(|v, w, cx| {
                assert!(matches!(&sheet(v).plan, Some(Err(_))));
                v.create_worktree(w, cx);
                assert!(!sheet(v).busy);
            }),
            name("fix"),
            step(|v, w, cx| v.create_worktree(w, cx)),
            step(move |v, _, cx| {
                assert_eq!(created.done(), ["create fix at HEAD false"]);
                assert_eq!(sheet(v).error.as_deref(), Some("disk full"));
                assert_eq!(v.terminals.sessions.len(), 1);
                v.undo_worktree(cx);
            }),
            step(move |v, _, _| {
                assert_eq!(undone.done(), ["undo fix"]);
                assert!(sheet(v).left.is_none() && sheet(v).error.is_none());
            }),
        ],
    );
}

/// The service says the processes of every tab it was asked to close are gone.
fn told_closed(host: &Host) -> Step {
    let host = host.clone();
    step(move |v, _, cx| {
        let tabs: Vec<u64> = (host.0.lock().unwrap().iter())
            .filter_map(|c| match c {
                Command::Close { tab } => Some(*tab),
                _ => None,
            })
            .collect();
        assert!(!tabs.is_empty(), "nothing was closed");
        let closed = tabs.into_iter().map(Update::Closed);
        host.1.lock().unwrap().extend(closed);
        v.poll_terminals(cx);
    })
}

fn ask_remove() -> Step {
    step(|v, _, cx| {
        let Some(Ok(rows)) = &sheet(v).rows else {
            panic!("no list");
        };
        assert!(rows.len() == 2 && rows[0].tree.main);
        let tree = rows[1].tree.clone();
        v.ask_remove_worktree(tree, cx);
    })
}

#[test]
fn a_removal_is_asked_first_ends_its_terminals_and_is_dropped_when_something_changed() {
    let (repo, host) = (Arc::new(Repo::default()), Host::default());
    let ignored = |file: &str| Loss {
        branch: Some("agent".into()),
        ignored: vec![file.into()],
        ..Loss::default()
    };
    *repo.loss.lock().unwrap() = ignored(".env");
    let (changed, kept, removed) = (repo.clone(), repo.clone(), repo.clone());
    let closed = |host: &Host| {
        let sent = host.0.lock().unwrap();
        sent.iter().any(|c| matches!(c, Command::Close { .. }))
    };
    let (before, after, told) = (host.clone(), host.clone(), host.clone());
    let early = removed.clone();
    run(
        repo,
        host,
        vec![
            step(|v, w, cx| v.open_worktrees(w, cx)),
            ask_remove(),
            step(move |v, w, cx| {
                let removal = sheet(v).removing.as_ref().expect("the question");
                assert_eq!(removal.loss, ignored(".env"));
                // Enter does not answer it.
                assert!(v.worktrees_key("enter", w, cx) && !sheet(v).busy);
                *changed.loss.lock().unwrap() = ignored("other");
                v.remove_worktree(cx);
            }),
            step(move |v, _, _| {
                assert!(sheet(v).error.is_some() && !sheet(v).busy);
                assert!(kept.done().is_empty() && !closed(&before));
                assert_eq!(v.terminals.sessions.len(), 1);
            }),
            ask_remove(),
            step(|v, _, cx| v.remove_worktree(cx)),
            step(move |v, _, _| {
                // The folder stays while the processes of its terminals may still run.
                assert!(early.done().is_empty() && sheet(v).busy);
            }),
            told_closed(&told),
            step(move |v, _, _| {
                assert_eq!(
                    removed.done(),
                    ["remove /w/web-worktrees/agent from /w/web"]
                );
                assert!(closed(&after) && v.terminals.sessions.is_empty());
                assert!(sheet(v).error.is_none() && !sheet(v).busy);
            }),
        ],
    );
}

#[test]
fn a_worktree_with_changes_is_not_even_asked_about_and_one_of_the_list_opens_its_terminal() {
    let repo = Arc::new(Repo::default());
    *repo.loss.lock().unwrap() = Loss {
        branch: Some("agent".into()),
        changed: vec!["mine.txt".into()],
        ..Loss::default()
    };
    run(
        repo,
        Host::default(),
        vec![
            step(|v, w, cx| v.open_worktrees(w, cx)),
            ask_remove(),
            step(|v, w, cx| {
                assert!(sheet(v).removing.is_none());
                assert!(sheet(v).error.as_ref().unwrap().contains("mine.txt"));
                // It goes to the terminal that is already there.
                let tree = tree("/w/web-worktrees/agent", "agent", false);
                v.visit_worktree(&tree, w, cx);
                assert!(v.worktrees.open.is_none() && v.terminals.diff.open);
                let first = v.terminals.sessions.all()[0].id;
                assert_eq!(v.terminals.selected, Some(first));
                assert_eq!(v.terminals.sessions.len(), 1);
                // From its terminal the list is that of the same repository.
                v.open_worktrees(w, cx);
                assert_eq!(sheet(v).base, Path::new("/w/web-worktrees/agent"));
                assert!(v.worktrees_key("escape", w, cx) && v.worktrees.open.is_none());
            }),
        ],
    );
}

#[test]
fn removing_the_one_it_was_opened_from_leaves_the_list_working() {
    let host = Host::default();
    let told = host.clone();
    run(
        Arc::new(Repo::default()),
        host,
        vec![
            step(|v, w, cx| {
                let tree = tree("/w/web-worktrees/agent", "agent", false);
                v.visit_worktree(&tree, w, cx);
                v.open_worktrees(w, cx);
                assert_eq!(sheet(v).base, Path::new("/w/web-worktrees/agent"));
            }),
            ask_remove(),
            step(|v, _, cx| v.remove_worktree(cx)),
            told_closed(&told),
            step(|v, w, cx| {
                assert_eq!(sheet(v).base, Path::new("/w/web"));
                assert!(matches!(&sheet(v).rows, Some(Ok(rows)) if rows.len() == 1));
                assert!(v.worktrees_key("escape", w, cx) && v.worktrees.open.is_none());
                // Its terminal is gone: the keys go to the window.
                assert!(v.focus.is_focused(w));
            }),
        ],
    );
}

#[test]
fn a_worktree_stays_until_its_closed_terminals_are_told_gone() {
    let (repo, host) = (Arc::new(Repo::default()), Host::default());
    let (first, again, offline, last) = (repo.clone(), repo.clone(), repo.clone(), repo.clone());
    let (resent, told, link, back) = (host.clone(), host.clone(), host.clone(), host.clone());
    let says = |host: Host, link: Link| {
        step(move |v, _, cx| {
            host.1.lock().unwrap().push(Update::Link(link));
            v.poll_terminals(cx);
        })
    };
    let remove = || step(|v, _, cx| v.remove_worktree(cx));
    let wait = || step(|_, _, _| std::thread::sleep(ENDING));
    run(
        repo,
        host,
        vec![
            step(|v, w, cx| v.open_worktrees(w, cx)),
            ask_remove(),
            remove(),
            wait(),
            step(move |v, _, _| {
                assert!(first.done().is_empty() && !sheet(v).busy);
                let why = sheet(v).error.as_ref().expect("the reason");
                assert!(why.contains("confirm"), "{why}");
                assert!(v.terminals.sessions.is_empty());
            }),
            // Without a listed terminal the next try waits all the same, and asks again.
            ask_remove(),
            remove(),
            step(move |v, _, _| {
                assert!(again.done().is_empty() && sheet(v).busy);
                let sent = resent.0.lock().unwrap();
                let closes = sent.iter().filter(|c| matches!(c, Command::Close { .. }));
                assert_eq!(closes.count(), 2);
            }),
            wait(),
            says(link, Link::Reconnecting),
            ask_remove(),
            remove(),
            step(move |v, _, _| {
                assert!(offline.done().is_empty() && !sheet(v).busy);
                assert!(sheet(v).error.is_some());
            }),
            says(back, Link::Connected),
            ask_remove(),
            remove(),
            told_closed(&told),
            step(move |v, _, _| {
                assert_eq!(last.done().len(), 1);
                assert!(sheet(v).error.is_none() && !sheet(v).busy);
            }),
        ],
    );
}

#[test]
fn what_fails_after_the_sheet_is_closed_is_told() {
    let failing = || {
        Arc::new(Repo {
            fails: true,
            ..Repo::default()
        })
    };
    let repo = failing();
    let done = repo.clone();
    let host = Host::default();
    let told = host.clone();
    run(
        repo,
        host,
        vec![
            step(|v, w, cx| v.open_worktrees(w, cx)),
            ask_remove(),
            step(|v, w, cx| {
                v.remove_worktree(cx);
                v.close_worktrees(w, cx);
            }),
            told_closed(&told),
            step(move |v, _, _| {
                // It was confirmed: closing the sheet does not take that back.
                assert_eq!(done.done().len(), 1);
                let told = v.notice.as_ref().expect("the reason").to_string();
                assert!(told.contains("in use") && told.contains("agent"), "{told}");
                assert!(v.worktrees.open.is_none());
            }),
        ],
    );

    let repo = failing();
    let undone = repo.clone();
    run(
        repo,
        Host::default(),
        vec![
            name("fix"),
            step(|v, w, cx| {
                v.create_worktree(w, cx);
                v.close_worktrees(w, cx);
            }),
            step(|v, w, cx| {
                let told = v.notice.as_ref().expect("the reason").to_string();
                assert!(told.contains("disk full") && told.contains("fix"), "{told}");
                v.open_worktrees(w, cx);
            }),
            step(|v, _, cx| {
                assert_eq!(sheet(v).error.as_deref(), Some("disk full"));
                v.undo_worktree(cx);
            }),
            step(move |v, w, cx| {
                assert_eq!(undone.done(), ["create fix at HEAD false", "undo fix"]);
                // It is offered once.
                v.close_worktrees(w, cx);
                v.open_worktrees(w, cx);
                assert!(sheet(v).left.is_none() && sheet(v).error.is_none());
            }),
        ],
    );
}

#[test]
fn a_deleted_folder_without_a_branch_is_not_listed() {
    let repo = Arc::new(Repo {
        stale: true,
        ..Repo::default()
    });
    run(
        repo,
        Host::default(),
        vec![
            name(""),
            step(|v, _, _| {
                let Some(Ok(rows)) = &sheet(v).rows else {
                    panic!("not listed");
                };
                let folders: Vec<_> = rows.iter().map(|r| r.tree.folder.clone()).collect();
                // The one with a branch stays: that branch is taken until Git forgets it.
                assert_eq!(
                    folders,
                    ["/w/web", "/w/web-worktrees/agent", "/w/web-worktrees/old"].map(PathBuf::from)
                );
            }),
        ],
    );
}

#[test]
fn the_diff_of_a_worktree_of_the_open_project_is_not_warned_about() {
    let agent = Path::new("/w/web-worktrees/agent");
    run(
        Arc::new(Repo::default()),
        Host::default(),
        vec![
            step(move |v, _, cx| v.check_diff_kin(agent, cx)),
            step(move |v, _, cx| {
                assert!(!v.diff_elsewhere(agent, Path::new("/w/web")));
                // A project that lists no such worktree: the warning is of use there.
                v.root = Some("/x/other".into());
                v.check_diff_kin(agent, cx);
            }),
            step(move |v, _, _| assert!(v.diff_elsewhere(agent, Path::new("/x/other")))),
        ],
    );
}
