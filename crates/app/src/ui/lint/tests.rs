use super::*;
use pr00fview_core::{
    domain::diagnostic::{Diagnostic, Severity},
    ports::{files::FileReader, lint::Linter},
};
use std::sync::atomic::AtomicUsize;

use crate::ui::lint::LinterInfo;

struct Fake(Arc<AtomicUsize>);

impl Linter for Fake {
    fn name(&self) -> &str {
        "Fake"
    }
    fn handles(&self, file: &Path) -> bool {
        file.extension().is_some_and(|e| e == "demo")
    }
    fn lint(
        &self,
        file: &Path,
        reader: &dyn FileReader,
        _: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<Diagnostic>, String> {
        self.0.fetch_add(1, Ordering::Relaxed);
        assert_eq!(file, Path::new("a.demo"));
        assert_eq!(reader.read(file).unwrap(), b"one\ntwo\n");
        Ok(vec![Diagnostic {
            columns: None,
            line: 2,
            severity: Severity::Warning,
            message: "look".into(),
            source: "Fake".into(),
        }])
    }
}

fn fixture(cx: &mut App, runs: Arc<AtomicUsize>, file: &str) -> Entity<ReviewView> {
    let mut services = services_with(
        Arc::new(|_| Ok(empty_review())),
        Arc::new(|_, _| unreachable!()),
        Arc::new(|_, _, _| unreachable!()),
        Arc::new(|_, _| unreachable!()),
    );
    services.external.linters = vec![LinterInfo {
        id: "fake".into(),
        name: "Fake".into(),
        suffixes: vec![".demo".into()],
    }];
    services.external.lint = Arc::new(move |_| vec![Box::new(Fake(runs.clone()))]);
    let root = Path::new("/lint-workspace");
    let view = cx.new(|cx| test_view(services, root, vec![], cx));
    let file = root.join(file);
    view.update(cx, |v, cx| {
        v.review.source = "one\ntwo\n".into();
        v.new_draft(file, cx);
    });
    view
}

fn glyphs(v: &ReviewView, cx: &App) -> Vec<Option<&'static str>> {
    let mut marks = Vec::new();
    v.lint_marks(v.editor.as_ref().unwrap(), cx, &mut marks);
    marks.into_iter().map(|m| m.map(|m| m.glyph)).collect()
}

/// Lets the background run and its delivery happen, then checks.
fn after(
    cx: &App,
    view: Entity<ReviewView>,
    check: impl FnOnce(&mut App, Entity<ReviewView>) + 'static,
) {
    let timer = cx
        .background_executor()
        .timer(std::time::Duration::from_millis(100));
    cx.spawn(async move |cx| {
        timer.await;
        cx.update(|cx| {
            check(cx, view);
            cx.quit();
        });
    })
    .detach();
}

#[test]
fn a_run_happens_only_when_asked_and_marks_the_saved_text() {
    gpui_platform::headless().run(|cx| {
        let runs = Arc::new(AtomicUsize::new(0));
        let view = fixture(cx, runs.clone(), "a.demo");
        view.update(cx, |v, cx| {
            assert!(v.lintable(&v.editor.as_ref().unwrap().path));
            assert_eq!(runs.load(Ordering::Relaxed), 0);
            v.lint_open(cx);
            assert!(v.lint.report.as_ref().unwrap().running);
        });
        after(cx, view, move |cx, view| {
            view.update(cx, |v, cx| {
                let report = v.lint.report.as_ref().unwrap();
                assert!(!report.running && report.errors.is_empty());
                assert_eq!(report.findings.len(), 1);
                assert_eq!(glyphs(v, cx), [None, Some("!"), None]);
                // An edit hides the marks and a second run is refused until saved.
                let editor = v.editor.as_ref().unwrap().editor.clone();
                editor.update(cx, |e, cx| e.type_text("x", cx));
                assert!(glyphs(v, cx).is_empty());
                v.lint_open(cx);
                assert!(v.notice.is_some());
                assert_eq!(runs.load(Ordering::Relaxed), 1);
            });
        });
    });
}

#[test]
fn a_cancelled_run_never_shows_and_other_files_are_not_linted() {
    gpui_platform::headless().run(|cx| {
        let runs = Arc::new(AtomicUsize::new(0));
        let other = fixture(cx, runs.clone(), "a.rs");
        other.update(cx, |v, _| {
            assert!(!v.lintable(&v.editor.as_ref().unwrap().path));
        });
        let view = fixture(cx, runs, "a.demo");
        view.update(cx, |v, cx| {
            v.lint_open(cx);
            v.cancel_lint();
        });
        after(cx, view, |cx, view| {
            assert!(view.read(cx).lint.report.is_none());
        });
    });
}

/// A linter during whose run the user cancels.
struct Stops;

impl Linter for Stops {
    fn name(&self) -> &str {
        "Stops"
    }
    fn handles(&self, _: &Path) -> bool {
        true
    }
    fn lint(
        &self,
        _: &Path,
        _: &dyn FileReader,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<Diagnostic>, String> {
        cancel.store(true, Ordering::Relaxed);
        Ok(Vec::new())
    }
}

#[test]
fn a_cancelled_run_starts_no_further_linter() {
    gpui_platform::headless().run(|cx| {
        let runs = Arc::new(AtomicUsize::new(0));
        let view = fixture(cx, runs.clone(), "a.demo");
        view.update(cx, |v, cx| {
            let services = Arc::get_mut(&mut v.services).expect("unshared services");
            let next = runs.clone();
            services.external.lint =
                Arc::new(move |_| vec![Box::new(Stops), Box::new(Fake(next.clone()))]);
            v.lint_open(cx);
        });
        after(cx, view, move |_, _| {
            assert_eq!(runs.load(Ordering::Relaxed), 0);
        });
    });
}
