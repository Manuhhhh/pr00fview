//! The editor following what the explorer moves. The file operations are faked.
use super::*;
use crate::ui::editor_regressions::plain_view;
use std::{cell::RefCell, rc::Rc};

#[test]
fn a_moved_file_keeps_its_draft_and_undo_brings_it_back() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    Application::headless().run(move |cx| {
        let root = PathBuf::from("explorer-workspace");
        let view = cx.new(|cx| plain_view(&root, "theorem", cx));
        view.update(cx, |v, cx| {
            v.open_document(None, root.join("a.txt"), None, cx)
        });
        cx.spawn(async move |cx| {
            let timers = cx.background_executor().clone();
            let pause = || timers.timer(Duration::from_millis(250));
            pause().await;
            view.update(cx, |v, cx| {
                let editor = v.editor.as_ref().unwrap().editor.clone();
                editor.update(cx, |e, cx| e.type_text("-- ", cx));
                // Deleting it would ask first, naming the unsaved changes.
                v.ask_delete("a.txt".into(), false, cx);
                report
                    .borrow_mut()
                    .push(format!("{:?}", v.discard.take().unwrap()));
                v.move_into("a.txt".into(), "sub".into(), cx);
            })
            .unwrap();
            for _ in 0..2 {
                pause().await;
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
                })
                .unwrap();
            }
            cx.update(|cx| cx.quit()).unwrap();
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
    Application::headless().run(move |cx| {
        let root = PathBuf::from("explorer-workspace");
        let view = cx.new(|cx| plain_view(&root, "theorem", cx));
        cx.spawn(async move |cx| {
            let timers = cx.background_executor().clone();
            let pause = || timers.timer(Duration::from_millis(250));
            let shown = |v: &ReviewView| {
                let toasts = &v.nav.explorer.toasts;
                toasts.iter().map(|t| t.text.clone()).collect::<Vec<_>>()
            };
            pause().await;
            view.update(cx, |v, cx| v.move_into("a.txt".into(), "sub".into(), cx))
                .unwrap();
            pause().await;
            view.update(cx, |v, cx| {
                report.borrow_mut().push(shown(v));
                v.move_into("sub".into(), "sub/inner".into(), cx);
                report.borrow_mut().push(shown(v));
            })
            .unwrap();
            timers
                .timer(TOAST_LIFETIME + Duration::from_millis(500))
                .await;
            view.update(cx, |v, _| report.borrow_mut().push(shown(v)))
                .unwrap();
            cx.update(|cx| cx.quit()).unwrap();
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
