//! The project search gathers one row per file, a batch at a time. The reading is faked.
use super::*;
use crate::ui::editor_regressions::plain_view;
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
            let timers = cx.background_executor().clone();
            let pause = || timers.timer(Duration::from_millis(400));
            view.update(cx, |v, cx| v.index_files(cx));
            pause().await;
            view.update(cx, |v, cx| v.search_code("a".into(), cx));
            pause().await;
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
            let timers = cx.background_executor().clone();
            let pause = || timers.timer(Duration::from_millis(200));
            *service.0.lock().unwrap() = vec!["a".into(), "b".into()];
            view.update(cx, |v, cx| v.index_files(cx));
            pause().await;
            *service.0.lock().unwrap() = vec!["b".into(), "c".into()];
            view.update(cx, |v, cx| v.poll_files(cx));
            pause().await;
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
