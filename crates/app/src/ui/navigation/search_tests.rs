//! The project search gathers one row per file, a batch at a time. The reading is faked.
use super::*;
use crate::ui::editor_regressions::plain_view;
use gpui::AsyncApp;
use pr00fview_core::ports::navigation::{Change, Match, Navigation};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Mutex},
};

/// Every file matches twice; records the size of each batch asked for.
#[derive(Default)]
struct Twice(Mutex<Vec<usize>>);

impl Navigation for Twice {
    fn files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
        Ok((0..70).map(|i| format!("{i:02}.rs").into()).collect())
    }
    fn search(&self, _: &Path, files: &[PathBuf], _: &str) -> Vec<Hit> {
        self.0.lock().unwrap().push(files.len());
        files
            .iter()
            .map(|path| Hit {
                path: path.clone(),
                matches: [1, 3]
                    .map(|number| Match {
                        number,
                        column: 0..1,
                        line: "a".into(),
                    })
                    .into(),
            })
            .collect()
    }
    fn read(&self, _: &Path, _: &Path) -> io::Result<String> {
        Ok(String::new())
    }
    fn changes(&self, _: &Path) -> io::Result<Vec<Change>> {
        Ok(vec![])
    }
    fn diff(&self, _: &Path, _: &Change) -> io::Result<String> {
        Ok(String::new())
    }
}

/// Returns once `ready` holds, so the next step never runs before what it needs.
pub(super) async fn wait_for(
    view: &Entity<ReviewView>,
    cx: &mut AsyncApp,
    what: &str,
    ready: impl Fn(&ReviewView) -> bool,
) {
    for _ in 0..1000 {
        if view.read_with(cx, |v, _| ready(v)) {
            return;
        }
        cx.background_executor()
            .timer(Duration::from_millis(10))
            .await;
    }
    panic!("timed out waiting for {what}");
}

#[test]
fn every_batch_adds_its_files_to_the_results() {
    let seen = Rc::new(RefCell::new(None));
    let report = seen.clone();
    let service = Arc::new(Twice::default());
    let used = service.clone();
    gpui_platform::headless().run(move |cx| {
        let view = cx.new(|cx| {
            let mut v = plain_view(&PathBuf::from("search-workspace"), "x", cx);
            Arc::get_mut(&mut v.services).unwrap().navigation = used;
            v
        });
        cx.spawn(async move |cx| {
            view.update(cx, |v, cx| v.index_files(cx));
            wait_for(&view, cx, "the file index", |v| v.nav.listed.is_some()).await;
            view.update(cx, |v, cx| v.search_code("a".into(), cx));
            wait_for(&view, cx, "the search to end", |v| !v.nav.searching).await;
            view.update(cx, |v, cx| {
                *report.borrow_mut() = Some((
                    v.nav.results.len(),
                    v.nav.results_list.item_count(),
                    {
                        v.toggle_hit(1, cx);
                        let open = v.nav.results_list.item_count();
                        v.toggle_hit(1, cx);
                        (open, v.nav.results_list.item_count())
                    },
                    v.nav.results.iter().map(|h| h.matches.len()).sum::<usize>(),
                    v.nav.searching,
                ));
            });
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert_eq!(*seen.borrow(), Some((70, 70, (72, 70), 140, false)));
    assert_eq!(*service.0.lock().unwrap(), [64, 6]);
}

/// A project whose files can change behind the window.
#[derive(Default)]
struct Listing(Mutex<Vec<PathBuf>>);

impl Navigation for Listing {
    fn files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn search(&self, _: &Path, _: &[PathBuf], _: &str) -> Vec<Hit> {
        vec![]
    }
    fn read(&self, _: &Path, _: &Path) -> io::Result<String> {
        Ok(String::new())
    }
    fn changes(&self, _: &Path) -> io::Result<Vec<Change>> {
        Ok(vec![])
    }
    fn diff(&self, _: &Path, _: &Change) -> io::Result<String> {
        Ok(String::new())
    }
}

#[test]
fn the_explorer_follows_files_added_and_removed_by_other_programs() {
    let seen = Rc::new(RefCell::new(vec![]));
    let report = seen.clone();
    let service = Arc::new(Listing::default());
    let used = service.clone();
    gpui_platform::headless().run(move |cx| {
        let view = cx.new(|cx| {
            let mut v = plain_view(&PathBuf::from("listing-workspace"), "x", cx);
            Arc::get_mut(&mut v.services).unwrap().navigation = used;
            v
        });
        cx.spawn(async move |cx| {
            *service.0.lock().unwrap() = vec!["a".into(), "b".into()];
            view.update(cx, |v, cx| v.index_files(cx));
            wait_for(&view, cx, "the file index", |v| v.nav.listed.is_some()).await;
            *service.0.lock().unwrap() = vec!["b".into(), "c".into()];
            view.update(cx, |v, cx| v.poll_files(cx));
            wait_for(&view, cx, "the files to be listed again", |v| {
                !v.nav.listing
            })
            .await;
            view.update(cx, |v, _| {
                report
                    .borrow_mut()
                    .extend(v.nav.rows.iter().map(|r| r.path.clone()));
            });
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert_eq!(*seen.borrow(), [PathBuf::from("b"), PathBuf::from("c")]);
}

/// One visible file, a build folder and a secret the listing leaves out.
struct Ignoring;

impl Navigation for Ignoring {
    fn files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(vec!["a".into()])
    }
    fn hidden(&self, _: &Path) -> Vec<(PathBuf, bool)> {
        vec![
            (".blood".into(), true),
            (".env".into(), false),
            ("target".into(), true),
        ]
    }
    fn folder(&self, _: &Path, _: &Path) -> Vec<(PathBuf, bool)> {
        vec![("target/out".into(), false)]
    }
    fn search(&self, _: &Path, _: &[PathBuf], _: &str) -> Vec<Hit> {
        vec![]
    }
    fn read(&self, _: &Path, _: &Path) -> io::Result<String> {
        Ok(String::new())
    }
    fn changes(&self, _: &Path) -> io::Result<Vec<Change>> {
        Ok(vec![])
    }
    fn diff(&self, _: &Path, _: &Change) -> io::Result<String> {
        Ok(String::new())
    }
}

#[test]
fn build_folders_always_show_and_the_rest_of_the_hidden_only_when_chosen() {
    super::set_always_shown(vec![".blood".into(), "target".into()]);
    let seen = Rc::new(RefCell::new(vec![]));
    let report = seen.clone();
    gpui_platform::headless().run(move |cx| {
        let view = cx.new(|cx| {
            let mut v = plain_view(&PathBuf::from("hidden-workspace"), "x", cx);
            Arc::get_mut(&mut v.services).unwrap().navigation = Arc::new(Ignoring);
            v
        });
        cx.spawn(async move |cx| {
            let rows = |v: &mut ReviewView, _: &mut Context<ReviewView>| {
                let shown: Vec<String> = v
                    .nav
                    .rows
                    .iter()
                    .map(|r| r.path.display().to_string())
                    .collect();
                report.borrow_mut().push(shown.join(" "));
            };
            view.update(cx, |v, cx| v.index_files(cx));
            wait_for(&view, cx, "the file index", |v| v.nav.listed.is_some()).await;
            view.update(cx, rows);
            view.update(cx, |v, cx| v.toggle_folder("target".into(), cx));
            wait_for(&view, cx, "the files to be listed again", |v| {
                !v.nav.listing
            })
            .await;
            view.update(cx, rows);
            view.update(cx, |v, cx| v.choose_hidden_files(true, cx));
            wait_for(&view, cx, "the files to be listed again", |v| {
                !v.nav.listing
            })
            .await;
            view.update(cx, rows);
            // The setting outlives the view: leave it as it starts.
            view.update(cx, |v, cx| v.choose_hidden_files(false, cx));
            wait_for(&view, cx, "the files to be listed again", |v| {
                !v.nav.listing
            })
            .await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert_eq!(
        *seen.borrow(),
        [
            ".blood target a",
            ".blood target target/out a",
            ".blood target target/out .env a"
        ]
    );
}
