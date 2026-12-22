//! The project search gathers one row per file, a batch at a time. The reading is faked.
use super::*;
use crate::ui::editor_regressions::plain_view;
use proofview_core::ports::navigation::{Change, Match, Navigation};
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
                        snippet: "a".into(),
                        at: 0..1,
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
    Application::headless().run(move |cx| {
        let view = cx.new(|cx| {
            let mut v = plain_view(&PathBuf::from("search-workspace"), "x", cx);
            Arc::get_mut(&mut v.services).unwrap().navigation = used;
            v
        });
        cx.spawn(async move |cx| {
            let timers = cx.background_executor().clone();
            let pause = || timers.timer(Duration::from_millis(400));
            view.update(cx, |v, cx| v.index_files(cx)).unwrap();
            pause().await;
            view.update(cx, |v, cx| v.search_code("a".into(), cx))
                .unwrap();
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
            })
            .unwrap();
            cx.update(|cx| cx.quit()).unwrap();
        })
        .detach();
    });
    assert_eq!(*seen.borrow(), Some((70, 70, (72, 70), 140, false)));
    assert_eq!(*service.0.lock().unwrap(), [32, 32, 6]);
}
