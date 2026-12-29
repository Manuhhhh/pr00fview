
use super::super::theme::{self, Face};
use super::*;
use std::sync::Mutex;

static STORED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn record(name: &str, value: &str) -> std::io::Result<()> {
    STORED.lock().unwrap().push((name.into(), value.into()));
    Ok(())
}

#[test]
fn a_new_size_applies_at_once_and_is_stored() {
    gpui_platform::headless().run(|cx| {
        let mut services = services_with(
            Arc::new(|_| unreachable!()),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        services.save_preference = record;
        let root = PathBuf::from("typeface-workspace");
        let view = cx.new(|cx| test_view(services, &root, vec![], cx));
        view.update(cx, |v, cx| {
            v.change_typeface(Face::Text, |t| t.size = 20, cx);
            assert_eq!(theme::text_line(23.), 30.);
            v.change_typeface(Face::Text, |t| t.size = 20, cx);
        });
        let timer = cx.background_executor().timer(Duration::from_millis(300));
        cx.spawn(async move |cx| {
            let _view = view;
            timer.await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    theme::set(theme::Appearance::DEFAULT);
    assert_eq!(
        *STORED.lock().unwrap(),
        [(theme::APPEARANCE.to_string(), "text.size=20".to_string())]
    );
}
