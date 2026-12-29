
use super::super::editor_menu::Entry;
use super::*;

struct Blank;

impl gpui::Render for Blank {
    fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl gpui::IntoElement {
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
