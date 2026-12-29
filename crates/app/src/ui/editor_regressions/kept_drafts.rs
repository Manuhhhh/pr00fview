//! Drafts kept on disk and the window a file takes.

use super::*;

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
