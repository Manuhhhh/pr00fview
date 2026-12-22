//! Which comparison the Git panel opens. The repository is faked.
use super::*;
use crate::ui::editor_regressions::plain_view;
use proofview_core::ports::git::{Entry, GitRead, Group, Status};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct FakeGit(Mutex<Vec<(Group, &'static str)>>);

impl GitRead for FakeGit {
    fn status(&self, _: &Path) -> io::Result<Status> {
        let entries = self.0.lock().unwrap();
        Ok(Status {
            branch: Some("main".into()),
            entries: entries
                .iter()
                .map(|&(group, path)| Entry {
                    group,
                    path: path.into(),
                    old_path: None,
                    status: 'M',
                    lines: Some((1, 1)),
                })
                .collect(),
        })
    }

    fn patch(&self, _: &Path, entry: &Entry) -> io::Result<String> {
        Ok(format!("+{:?} {}\n", entry.group, entry.path.display()))
    }
}

/// The line the centre shows, or `-` with the code on screen.
fn shown(v: &ReviewView) -> String {
    match v.git_view_shown() {
        true => v.nav.git.view.as_ref().unwrap().lines.join("|"),
        false => "-".into(),
    }
}

#[test]
fn the_git_panel_opens_the_last_selected_change_or_the_first_one() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    Application::headless().run(move |cx| {
        let git = Arc::new(FakeGit::default());
        *git.0.lock().unwrap() = vec![(Group::Staged, "a.rs"), (Group::Unstaged, "b.rs")];
        let view = cx.new(|cx| {
            let mut v = plain_view(&PathBuf::from("git-workspace"), "x", cx);
            Arc::get_mut(&mut v.services).unwrap().git = git.clone();
            v
        });
        cx.spawn(async move |cx| {
            let timers = cx.background_executor().clone();
            let pause = || timers.timer(Duration::from_millis(100));
            macro_rules! step {
                ($action:expr) => {{
                    view.update(cx, $action).unwrap();
                    pause().await;
                    view.update(cx, |v, _| report.borrow_mut().push(shown(v)))
                        .unwrap();
                }};
            }
            step!(|v, cx| {
                v.nav.panel = Some(Panel::Git);
                v.open_git(cx);
            });
            step!(|v, cx| v.open_change(1, cx));
            step!(|v, _| v.nav.panel = None);
            step!(|v, cx| {
                v.nav.panel = Some(Panel::Git);
                v.open_git(cx);
            });
            git.0.lock().unwrap().pop();
            step!(|v, cx| v.load_changes(cx));
            step!(|v, cx| v.close_git_view(cx));
            // Reading again never reopens what the user closed.
            step!(|v, cx| v.load_changes(cx));
            cx.update(|cx| cx.quit()).unwrap();
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        [
            "+Staged a.rs",
            "+Unstaged b.rs",
            "-",
            "+Unstaged b.rs",
            "+Staged a.rs",
            "-",
            "-",
        ]
    );
}
