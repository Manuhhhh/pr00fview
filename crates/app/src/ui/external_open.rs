//! Files opened from outside: by a file manager, or by `pr00fview <file>` while a window runs.
use super::{Activity, ReviewView, windows::WindowRef};
use gpui::Context;
use std::{
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

/// How often an opening looks whether the save it waits for is over.
const SAVING: Duration = Duration::from_millis(100);

/// Tells other processes the project a window shows, and whether it has just had the focus.
pub type Publish = Rc<dyn Fn(Option<&Path>, bool)>;

/// How a window is reached from other processes.
pub struct Instance {
    /// The files other processes ask this window to open.
    pub opened: smol::channel::Receiver<PathBuf>,
    pub publish: Publish,
}

impl ReviewView {
    /// Keeps `instance` told about this window and opens what arrives through it.
    pub(super) fn serve_instance(&mut self, instance: Instance, cx: &mut Context<Self>) {
        let Instance { opened, publish } = instance;
        publish(self.root.as_deref(), true);
        let mut shown = self.root.clone();
        cx.observe_self(move |v, _| {
            if v.root != shown {
                shown.clone_from(&v.root);
                publish(shown.as_deref(), false);
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while let Ok(first) = opened.recv().await {
                // An opening is dropped while a file is being written: wait for it.
                while this
                    .read_with(cx, |v, _| v.activity == Activity::Saving)
                    .unwrap_or(false)
                {
                    cx.background_executor().timer(SAVING).await;
                }
                let mut files = vec![first];
                files.extend(std::iter::from_fn(|| opened.try_recv().ok()));
                let done = this.update(cx, |v, cx| {
                    v.open_external(files, cx);
                    cx.activate(true);
                    for window in cx.windows() {
                        window.update(cx, |_, w, _| w.activate_window()).ok();
                    }
                });
                if done.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// Start-up with files: the project that holds them, or the last one, and then the files.
    pub(super) fn open_at_start(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.windows.waiting = files;
        self.open_last_workspace(cx);
    }

    /// Opens what waited for the project, once it is there or cannot be.
    pub(super) fn open_waiting(&mut self, cx: &mut Context<Self>) {
        let files = std::mem::take(&mut self.windows.waiting);
        self.open_external(files, cx);
    }

    /// Gives each file a window and shows the first. The project stays as it is.
    pub(super) fn open_external(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(first) = files.first().cloned() else {
            return;
        };
        for file in files {
            let window = WindowRef::File(file);
            if !self.windows.files.contains(&window) {
                self.windows.files.push(window);
            }
        }
        self.nav.settings = false;
        self.drop_git_view(cx);
        // The Only AI level reads a file over the session.
        if !self.only_ai() {
            self.leave_terminal(cx);
        }
        self.refocus = true;
        self.show_file(first, cx);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::ui::editor_regressions::{services_with, statement_check, test_view};
    use gpui::{App, AppContext as _, Entity};
    use pr00fview_core::{
        domain::statement::StatementState,
        ports::recent::{Recent, RecentWorkspaces},
    };
    use std::{cell::RefCell, io, sync::Arc};

    type Published = Rc<RefCell<Vec<(Option<PathBuf>, bool)>>>;

    fn listed(view: &ReviewView) -> Vec<PathBuf> {
        let files = view.windows.files.iter().filter_map(|w| match w {
            WindowRef::File(path) => Some(path.clone()),
            _ => None,
        });
        files.collect()
    }

    /// The last project opened, and after it one that holds the files of the tests.
    struct Recents;
    impl RecentWorkspaces for Recents {
        fn list(&self, _: Option<&Path>) -> Vec<Recent> {
            let entry = |root: &str| Recent {
                root: root.into(),
                name: root.into(),
                current: false,
            };
            vec![entry("other"), entry("/start")]
        }
        fn remember(&self, _: &Path) -> io::Result<()> {
            Ok(())
        }
        fn reorder(&self, _: &Path, _: &Path) -> io::Result<()> {
            Ok(())
        }
        fn forget(&self, _: &Path) -> io::Result<()> {
            Ok(())
        }
        fn name(&self, root: &Path) -> String {
            root.display().to_string()
        }
    }

    fn view(root: &Path, cx: &mut App) -> Entity<ReviewView> {
        let services = services_with(
            Arc::new(|_| Ok(super::super::empty_review())),
            Arc::new(|_, _| Ok(statement_check("t", StatementState::Unchanged))),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        let services = crate::ui::Services {
            recent: Arc::new(Recents),
            ..services
        };
        cx.new(|cx| test_view(services, root, Vec::new(), cx))
    }

    async fn pause(cx: &gpui::AsyncApp) {
        cx.background_executor()
            .timer(Duration::from_millis(300))
            .await;
    }

    #[test]
    fn files_sent_from_outside_are_opened_in_windows_of_their_own() {
        type Seen = (Vec<(Option<PathBuf>, bool)>, Option<PathBuf>, Vec<PathBuf>);
        let seen: Rc<RefCell<Option<Seen>>> = Rc::default();
        let report = seen.clone();
        gpui_platform::headless().run(move |cx| {
            let root = PathBuf::from("external-workspace");
            let (send, opened) = smol::channel::unbounded();
            let published = Published::default();
            let told = published.clone();
            let view = view(&root, cx);
            view.update(cx, |v, cx| {
                let publish = Rc::new(move |root: Option<&Path>, focused| {
                    told.borrow_mut()
                        .push((root.map(Path::to_path_buf), focused))
                });
                v.serve_instance(Instance { opened, publish }, cx);
            });
            cx.spawn(async move |cx| {
                send.try_send(root.join("notes.txt")).unwrap();
                pause(cx).await;
                send.try_send("/elsewhere/other.txt".into()).unwrap();
                pause(cx).await;
                cx.update(|cx| {
                    let v = view.read(cx);
                    assert_eq!(v.notice, None);
                    let shown = v.editor.as_ref().map(|d| d.path.clone());
                    *report.borrow_mut() = Some((published.borrow().clone(), shown, listed(v)));
                    cx.quit();
                });
            })
            .detach();
        });
        let other = PathBuf::from("/elsewhere/other.txt");
        let root = PathBuf::from("external-workspace");
        assert_eq!(
            seen.take(),
            Some((
                vec![(Some(root.clone()), true)],
                Some(other.clone()),
                vec![root.join("notes.txt"), other],
            )),
            "the project stays and both files have a window"
        );
    }

    #[test]
    fn at_start_the_files_open_after_the_project_that_holds_them() {
        let files = vec![PathBuf::from("/start/a.txt"), PathBuf::from("/start/b.txt")];
        type Seen = (Option<PathBuf>, Option<PathBuf>, Vec<PathBuf>);
        let seen: Rc<RefCell<Option<Seen>>> = Rc::default();
        let (report, asked) = (seen.clone(), files.clone());
        gpui_platform::headless().run(move |cx| {
            let view = view(Path::new("unused"), cx);
            view.update(cx, |v, cx| {
                v.root = None;
                v.open_at_start(asked, cx);
            });
            cx.spawn(async move |cx| {
                pause(cx).await;
                cx.update(|cx| {
                    let v = view.read(cx);
                    assert_eq!(v.notice, None);
                    let mut listed = listed(v);
                    listed.sort();
                    let shown = v.editor.as_ref().map(|d| d.path.clone());
                    *report.borrow_mut() = Some((v.root.clone(), shown, listed));
                    cx.quit();
                });
            })
            .detach();
        });
        assert_eq!(
            seen.take(),
            Some((Some("/start".into()), Some(files[0].clone()), files))
        );
    }
}
