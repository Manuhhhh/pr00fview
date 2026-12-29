
use super::super::extensions::External;
use super::gathered_panel::{later, many};
use super::*;
use pr00fview_core::{
    application::panel::Layout as PanelLayout,
    domain::panel::{Category, Mode},
};
use std::sync::Mutex;

type Log = Arc<Mutex<Vec<(String, bool)>>>;

/// One installed provider that lists a test only once it is allowed.
fn services(log: Log) -> Services {
    let mut services = services_with(
        Arc::new(|_| Err(io::Error::other("no Rust target"))),
        Arc::new(|_, _| Err("not under test".into())),
        Arc::new(|_, _, _| Ok(())),
        Arc::new(|_, _| Ok(())),
    );
    let (bound, allowed) = (log.clone(), log.clone());
    let granted = |log: &Log| log.lock().unwrap().last().is_some_and(|l| l.1);
    services.external = External {
        natives: Vec::new(),
        trust: Arc::new(|_| Some(false)),
        remember_trust: Arc::new(|_, _| Ok(())),
        appearances: Vec::new(),
        actions: Vec::new(),
        uninstall: Arc::new(|_| Ok(Vec::new())),
        add: Arc::new(|_| Ok(PathBuf::new())),
        fetch_link: Arc::new(|_| Err(io::ErrorKind::Unsupported.into())),
        check_releases: Arc::new(|| Ok(Default::default())),
        install_release: Arc::new(|_| Err(io::ErrorKind::Unsupported.into())),
        bundled: Default::default(),
        missing: Arc::new(|_| Default::default()),
        install: Arc::new(|_, _| Ok(())),
        linters: Vec::new(),
        lint: Arc::new(|_| Vec::new()),
        servers: Vec::new(),
        serve: Arc::new(|_| Vec::new()),
        panels: Vec::new(),
        viewers: Vec::new(),
        panel: Arc::new(|_, _, _| None),
        kill_servers: Arc::new(|| {}),
        names: vec![("demo".into(), "Demo tests".into())],
        runners: Default::default(),
        bind: Arc::new(move |_, _| {
            let rows = usize::from(granted(&bound));
            vec![many("demo", Category::Tests, rows, 0)]
        }),
        allowed: Arc::new(move |_| {
            granted(&allowed)
                .then(|| "demo".to_string())
                .into_iter()
                .collect()
        }),
        allow: Arc::new(move |_, id, allow| {
            log.lock().unwrap().push((id.to_owned(), allow));
            Ok(())
        }),
    };
    services
}

fn state(v: &ReviewView) -> (PanelLayout, Option<bool>) {
    let row = v.extension_rows().into_iter().find(|r| r.id == "demo");
    let row = row.expect("installed row");
    assert_eq!(row.name, "Demo tests");
    (v.panel_layout(), row.permission)
}

#[test]
fn permission_takes_two_presses_and_revoking_or_off_removes_the_tab() {
    let log = Log::default();
    let seen = Rc::new(RefCell::new(vec![]));
    let (report, calls) = (seen.clone(), log.clone());
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("installed-provider-workspace");
        let view = cx.new(|cx| test_view(services(log), &root, vec![], cx));
        view.update(cx, |v, cx| {
            v.load_extension_prefs(cx);
            v.new_draft(root.join("src/a.rs"), cx);
            v.load_panel(cx);
        });
        type Step = Box<dyn FnOnce(&mut ReviewView, &mut Context<ReviewView>)>;
        let steps: Vec<Step> = vec![
            Box::new(|v, cx| v.set_permission("demo", true, cx)),
            Box::new(|v, cx| v.set_permission("demo", true, cx)),
            Box::new(|v, cx| v.set_extension_mode("demo", Mode::Off, cx)),
            Box::new(|v, cx| v.set_extension_mode("demo", Mode::Auto, cx)),
            Box::new(|v, cx| v.set_permission("demo", false, cx)),
        ];
        // What has to be on screen before each step, and after the last one.
        type Ready = fn(&ReviewView) -> bool;
        let ready: [Ready; 6] = [
            |v| v.ext.local_flint.is_some(),
            |v| v.ext.confirming.is_some(),
            |v| v.panel_layout() == PanelLayout::List(Category::Tests),
            |v| v.panel_layout() == PanelLayout::Editor,
            |v| v.panel_layout() == PanelLayout::List(Category::Tests),
            |v| v.panel_layout() == PanelLayout::Editor && state(v).1 == Some(false),
        ];
        let driven = view.clone();
        cx.spawn(async move |cx| {
            let mut steps = steps.into_iter();
            for ready in ready {
                until(cx, "the last step shows", |cx| {
                    let v = driven.read(cx);
                    !v.ext.saving && !v.ext.pending && ready(v)
                })
                .await;
                cx.update(|cx| {
                    report.borrow_mut().push(state(driven.read(cx)));
                    match steps.next() {
                        Some(step) => driven.update(cx, step),
                        None => cx.quit(),
                    }
                });
            }
        })
        .detach();
        stop_after(cx, 30_000, |_| {});
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    let tab = PanelLayout::List(Category::Tests);
    let none = PanelLayout::Editor;
    assert_eq!(
        *seen.borrow(),
        vec![
            (none.clone(), Some(false)),
            // The first press only asks for confirmation.
            (none.clone(), Some(false)),
            (tab.clone(), Some(true)),
            (none.clone(), Some(true)),
            (tab, Some(true)),
            (none, Some(false)),
        ]
    );
    assert_eq!(
        *calls.lock().unwrap(),
        vec![("demo".to_string(), true), ("demo".to_string(), false)]
    );
}
