//! The task list and worktrees that cannot be read.

use super::*;

#[test]
fn a_batch_disappears_only_when_complete_and_returns_with_new_work() {
    use crate::ui::terminals::TaskRow;
    use pr00fview_core::domain::task_list::{TaskList, TaskState};
    with_view(|v, _| {
        let project = Path::new("/w/api");
        let mut list = TaskList::default();
        list.add("first", Some("A"), None);
        list.add("second", Some("A"), Some("feat/x"));
        assert!(list.finish(1).is_some());
        assert!(list.report("feat/x"));
        v.assume_tasks(&[], project, list.clone());
        assert!(matches!(
            v.task_rows(project).as_slice(),
            [
                TaskRow::Batch(_),
                TaskRow::Task {
                    state: TaskState::Done,
                    ..
                },
                TaskRow::Task {
                    state: TaskState::Reported,
                    ..
                },
            ]
        ));

        assert!(list.finish(2).is_some());
        v.assume_tasks(&[], project, list.clone());
        assert!(v.task_rows(project).is_empty());

        list.add("another", Some("A"), None);
        v.assume_tasks(&[], project, list);
        let rows = v.task_rows(project);
        assert_eq!(rows[0], TaskRow::Batch("A".into()));
        assert_eq!(rows.len(), 4);
    });
}

fn one_task(_: &Path) -> io::Result<pr00fview_core::domain::task_list::TaskList> {
    static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    // Readable once, then never.
    if READS.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
        let mut list = pr00fview_core::domain::task_list::TaskList::default();
        list.add("kept", Some("1"), None);
        return Ok(list);
    }
    Err(io::ErrorKind::PermissionDenied.into())
}

#[test]
fn an_unreadable_task_list_keeps_what_was_read_and_says_so_once() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.tasks = one_task;
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        let project = PathBuf::from("/w/api");
        view.update(cx, |v, cx| {
            let places = [at("/w/api", "/w/api", "main")];
            v.assume_tasks(&places, &project, Default::default());
            v.load_tasks(cx);
        });
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            let wait = async || executor.timer(std::time::Duration::from_millis(20)).await;
            let rows = |v: &ReviewView| v.task_rows(Path::new("/w/api")).len();
            while view.update(cx, |v, _| rows(v)) == 0 {
                wait().await;
            }
            view.update(cx, |v, cx| v.load_tasks(cx));
            while view.update(cx, |v, _| v.notice.is_none()) {
                wait().await;
            }
            view.update(cx, |v, cx| {
                assert_eq!(rows(v), 2);
                v.notice = None;
                v.load_tasks(cx);
            });
            // Gives the next read time to happen: a slow machine cannot fail here.
            executor.timer(std::time::Duration::from_millis(200)).await;
            view.read_with(cx, |v, _| {
                assert_eq!(v.notice, None);
                assert_eq!(rows(v), 2);
            });
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
        stop_after(cx, 30_000, |_| {});
    });
    assert!(done.get(), "the script did not finish");
}

#[test]
fn a_failed_worktree_listing_keeps_the_places_and_is_said_once() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let repository = Arc::new(Failing::default());
        services.worktrees = repository.clone();
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        view.update(cx, |v, cx| {
            v.adopt_terminals(SavedList::default(), Box::new(FakeHost::default()), cx);
            v.terminals.sessions.create(Path::new("/w/api"));
            v.place_terminals(cx);
        });
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            let wait = async || executor.timer(std::time::Duration::from_millis(20)).await;
            let api = Path::new("/w/api");
            while view.update(cx, |v, _| v.place_of(api).is_none()) {
                wait().await;
            }
            let read = view.update(cx, |v, cx| {
                repository
                    .0
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                v.place_terminals(cx);
                v.place_of(api).cloned()
            });
            while view.update(cx, |v, _| v.notice.is_none()) {
                wait().await;
            }
            view.update(cx, |v, cx| {
                assert_eq!(v.place_of(api).cloned(), read);
                v.notice = None;
                v.place_terminals(cx);
            });
            // Gives the next read time to happen: a slow machine cannot fail here.
            executor.timer(std::time::Duration::from_millis(200)).await;
            view.read_with(cx, |v, _| assert_eq!(v.notice, None));
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
        stop_after(cx, 30_000, |_| {});
    });
    assert!(done.get(), "the script did not finish");
}
