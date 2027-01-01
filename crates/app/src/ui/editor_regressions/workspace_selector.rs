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
        Err(io::Error::other("read only"))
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

#[test]
fn workspace_failed_move_reloads_the_persisted_order() {
    run(
        Some("/open"),
        |v, cx| {
            listed(v);
            v.move_workspace(1, 0, cx);
            assert_eq!(v.selector.entries[0].root, Path::new("/other"));
        },
        |v, _| {
            assert_eq!(v.selector.entries[0].root, Path::new("/open"));
            assert!(v.notice.as_ref().unwrap().contains("read only"));
        },
    );
}

#[test]
fn workspace_save_from_close_keeps_the_project_and_saves_the_draft() {
    run(
        Some("/open"),
        |v, cx| {
            v.new_draft("/open/a.rs".into(), cx);
            v.editor
                .as_ref()
                .unwrap()
                .editor
                .clone()
                .update(cx, |e, cx| e.type_text("edit", cx));
            listed(v);
            let view = cx.entity();
            cx.defer(move |cx| {
                view.update(cx, |v, cx| {
                    v.forget_workspace(0, cx);
                    assert!(matches!(
                        v.discard,
                        Some(Pending::CloseWorkspace { unsaved: true, .. })
                    ));
                    v.save_from_modal(cx);
                })
            });
        },
        |v, cx| {
            assert_eq!(v.root.as_deref(), Some(Path::new("/open")));
            assert!(v.discard.is_none());
            assert!(v.unsaved_file(cx).is_none());
            assert_eq!(v.editor.as_ref().unwrap().editor.read(cx).text(), "edit");
        },
    );
}
