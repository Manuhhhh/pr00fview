use super::*;

#[test]
fn mention_at_caret_leaves_surrounding_text_and_email_alone() {
    for (draft, typed) in [
        ("á @src/rest después", "@src/rest"),
        ("\n@", "@"),
        ("see @\"my docs", "@\"my docs"),
    ] {
        let caret = draft.find("rest").unwrap_or(draft.len());
        assert_eq!(&draft[token(draft, caret).unwrap()], typed);
    }
    for draft in ["a@work", "a@b.com", "@@foo", "@done ", "@\"my docs\""] {
        assert_eq!(token(draft, draft.len()), None);
    }
}

#[test]
fn completion_preserves_punctuation_and_following_words() {
    for tail in [", next", ". Next", ");", "…", "!", ":read"] {
        let mut draft = format!("see @li{tail}");
        let range = token(&draft, "see @li".len()).unwrap();
        draft.replace_range(range, &mention("src/lib.rs"));
        assert_eq!(draft, format!("see @src/lib.rs{tail}"));
    }
    let draft = "see @\"my d and more";
    assert_eq!(
        &draft[token(draft, "see @\"my d".len()).unwrap()],
        "@\"my d"
    );
}

#[cfg(target_os = "linux")]
mod headless {
    use super::*;
    use crate::ui::editor_regressions::{plain_view, until};
    use pr00fview_core::ports::navigation::{Change, Hit, Navigation};
    use std::{io, path::Path, sync::Arc};

    struct Names;

    impl Navigation for Names {
        fn files(&self, root: &Path) -> io::Result<Vec<PathBuf>> {
            if root != Path::new("worktree") {
                return Ok(Vec::new());
            }
            Ok(vec![
                "../outside".into(),
                "docs/a.md".into(),
                "docs/my notes.md".into(),
                "src/lib.rs".into(),
            ])
        }
        fn search(&self, _: &Path, _: &[PathBuf], _: &str) -> Vec<Hit> {
            unreachable!()
        }
        fn read(&self, _: &Path, _: &Path) -> io::Result<String> {
            panic!("a mention must not read the file")
        }
        fn changes(&self, _: &Path) -> io::Result<Vec<Change>> {
            Ok(vec![])
        }
        fn diff(&self, _: &Path, _: &Change) -> io::Result<String> {
            unreachable!()
        }
    }

    #[test]
    fn project_files_complete_the_draft_and_leave_enter_for_sending() {
        gpui_platform::headless().run(move |cx| {
            let view = cx.new(|cx| {
                let mut v = plain_view(Path::new("other"), "", cx);
                Arc::get_mut(&mut v.services).unwrap().navigation = Arc::new(Names);
                v.chat.project = Some("worktree".into());
                v
            });
            let input = view.read(cx).chat.composer.clone();
            input.update(cx, |e, cx| e.type_text("see @", cx));
            cx.spawn(async move |cx| {
                until(cx, "the worktree names arrive", |cx| {
                    view.read(cx)
                        .chat
                        .mentions
                        .as_ref()
                        .is_some_and(|m| m.rows.len() == 3)
                })
                .await;
                view.update(cx, |v, cx| {
                    assert!(v.mention_list(&input, cx).is_some());
                    assert!(v.mention_key(&input, "down", cx));
                    assert!(v.mention_key(&input, "enter", cx));
                    assert_eq!(input.read(cx).text().trim(), "see @\"docs/my notes.md\"");
                    assert!(!v.mention_key(&input, "enter", cx));
                });
                input.update(cx, |e, cx| e.type_text("@LIB", cx));
                until(cx, "the case-insensitive match", |cx| {
                    view.read(cx)
                        .chat
                        .mentions
                        .as_ref()
                        .is_some_and(|m| m.rows.len() == 1)
                })
                .await;
                view.update(cx, |v, cx| {
                    assert!(v.mention_list(&input, cx).is_some());
                    assert!(v.mention_key(&input, "escape", cx));
                    assert!(v.mention_list(&input, cx).is_none());
                    assert!(!v.mention_key(&input, "enter", cx));
                    assert!(input.read(cx).text().ends_with("@LIB"));
                });
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }
}
