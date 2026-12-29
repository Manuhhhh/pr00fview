//! The editor following what the explorer moves. The file operations are faked.
use super::super::search_tests::wait_for;
use super::*;
use crate::ui::editor_regressions::plain_view;
use std::{cell::RefCell, rc::Rc};

#[test]
fn a_moved_file_keeps_its_draft_and_undo_brings_it_back() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("explorer-workspace");
        let view = cx.new(|cx| plain_view(&root, "theorem", cx));
        view.update(cx, |v, cx| {
            v.open_document(None, root.join("a.txt"), None, cx)
        });
        cx.spawn(async move |cx| {
            wait_for(&view, cx, "the editor to open", |v| v.editor.is_some()).await;
            view.update(cx, |v, cx| {
                let editor = v.editor.as_ref().unwrap().editor.clone();
                editor.update(cx, |e, cx| e.type_text("-- ", cx));
                // Deleting it would ask first, naming the unsaved changes.
                v.ask_delete("a.txt".into(), false, cx);
                report
                    .borrow_mut()
                    .push(format!("{:?}", v.discard.take().unwrap()));
                v.move_into("a.txt".into(), "sub".into(), cx);
            });
            for path in ["sub/a.txt", "a.txt"] {
                wait_for(&view, cx, path, |v| {
                    v.editor.as_ref().is_some_and(|d| {
                        d.path.strip_prefix(v.root.as_ref().unwrap()) == Ok(Path::new(path))
                    })
                })
                .await;
                view.update(cx, |v, cx| {
                    let draft = v.editor.as_ref().unwrap();
                    report.borrow_mut().push(format!(
                        "{} {} {}",
                        draft
                            .path
                            .strip_prefix(v.root.as_ref().unwrap())
                            .unwrap()
                            .display(),
                        draft.editor.read(cx).text(),
                        draft.editor.read(cx).modified(),
                    ));
                    v.undo_file_operation(cx);
                });
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        [
            r#"Delete { path: "a.txt", folder: false, unsaved: true }"#,
            "sub/a.txt -- theorem true",
            "a.txt -- theorem true",
        ]
    );
}

#[test]
fn each_file_operation_is_announced_and_the_notice_leaves_by_itself() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("explorer-workspace");
        let view = cx.new(|cx| plain_view(&root, "theorem", cx));
        cx.spawn(async move |cx| {
            let shown = |v: &ReviewView| {
                let toasts = &v.nav.explorer.toasts;
                toasts.iter().map(|t| t.text.clone()).collect::<Vec<_>>()
            };
            view.update(cx, |v, cx| v.move_into("a.txt".into(), "sub".into(), cx));
            wait_for(&view, cx, "the move to be announced", |v| {
                !v.nav.explorer.toasts.is_empty()
            })
            .await;
            view.update(cx, |v, cx| {
                report.borrow_mut().push(shown(v));
                v.move_into("sub".into(), "sub/inner".into(), cx);
                report.borrow_mut().push(shown(v));
            });
            wait_for(&view, cx, "the notices to leave", |v| {
                v.nav.explorer.toasts.is_empty()
            })
            .await;
            view.update(cx, |v, _| report.borrow_mut().push(shown(v)));
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    let moved = "Moved a.txt to sub/";
    let refused = "Could not do that: a folder cannot go into itself";
    let seen = seen.borrow();
    let english = |line: &str| {
        line.replace("Se movió a.txt a sub/", moved).replace(
            "No se pudo completar: una carpeta no puede ir dentro de sí misma",
            refused,
        )
    };
    let seen: Vec<Vec<String>> = seen
        .iter()
        .map(|all| all.iter().map(|line| english(line)).collect())
        .collect();
    assert_eq!(
        seen,
        [
            vec![moved.to_string()],
            vec![moved.into(), refused.into()],
            vec![]
        ]
    );
}
