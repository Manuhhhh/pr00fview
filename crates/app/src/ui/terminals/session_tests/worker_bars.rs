//! Tab bars with workers and their worktrees.

use super::*;

/// The two stored workspaces, the second one a worker of the first, which is on screen.
fn with_one_worker(
    v: &mut ReviewView,
    cx: &mut Context<ReviewView>,
) -> (FakeHost, [(u64, u64); 2]) {
    let (host, ids) = connected(v, cx);
    v.terminals.sessions.set_spawner(ids[1].0, ids[0].1);
    v.show_terminal(ids[0].0, cx);
    host.asked();
    (host, ids)
}

#[test]
fn alt_and_a_number_show_a_workers_terminal_from_its_orchestrator() {
    gpui_platform::headless().run(|cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let open = cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
            window
                .update(cx, |v, window, cx| {
                    let (host, [(main, first), (worker, second)]) = with_one_worker(v, cx);
                    let mut press = |v: &mut ReviewView, keys: &'static str| {
                        let stroke = gpui::Keystroke::parse(keys).expect("keystroke");
                        assert!(v.window_keystroke(&stroke, window, cx), "{keys}");
                    };
                    let shown = |v: &ReviewView| {
                        let tab = v.terminals.current_tab().expect("tab").id;
                        (v.terminals.selected, tab)
                    };

                    press(v, "alt-2");
                    assert_eq!(shown(v), (Some(worker), second));
                    assert!(host.asked().contains(&Command::Show(Some(second))));
                    // The bar stays the same from a worker, so the numbers do not move.
                    press(v, "alt-1");
                    assert_eq!(shown(v), (Some(main), first));
                    press(v, "alt-left");
                    assert_eq!(shown(v), (Some(worker), second));
                    // A tab never moves into another session.
                    press(v, "alt-shift-1");
                    assert_eq!(tabs_of(v, main), [first]);
                    assert_eq!(tabs_of(v, worker), [second]);
                })
                .expect("view");
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn each_entry_of_a_bar_with_workers_names_its_branch_or_worker() {
    with_view(|v, cx| {
        let (_, [(main, first), (worker, second)]) = connected(v, cx);
        v.show_terminal(main, cx);
        v.selector.trees = vec![pr00fview_core::ports::worktree::Worktree {
            folder: "/w/api".into(),
            branch: Some("refs/heads/develop".into()),
            ..Default::default()
        }];
        // Alone, a session is named as before.
        assert_eq!(v.bar_tabs(), [(main, first)]);
        assert_eq!(v.bar_label(main, first), "Terminal");

        v.terminals.sessions.set_spawner(worker, first);
        v.terminals.sessions.rename(worker, "feat/x");
        assert_eq!(v.bar_tabs(), [(main, first), (worker, second)]);
        assert_eq!(v.bar_label(main, first), "develop");
        assert_eq!(v.bar_label(worker, second), "feat/x");

        let third = v.terminals.sessions.open_tab(worker).unwrap();
        v.terminals.sessions.rename_tab(third, "tests");
        assert_eq!(v.bar_label(worker, second), "feat/x · 1");
        assert_eq!(v.bar_label(worker, third), "feat/x · tests");
    });
}

#[test]
fn closing_a_workers_terminal_from_the_bar_asks_as_its_row_does() {
    with_view(|v, cx| {
        let (host, [(main, first), (worker, second)]) = with_one_worker(v, cx);

        v.close_tab(second, cx);

        assert_eq!(v.terminals.closing, Some(worker));
        assert!(v.terminals.closing_tabs.is_empty());
        assert!(v.terminals.sessions.tab(second).is_some());
        assert_eq!(host.asked(), []);
        v.answer_close(CloseAnswer::Cancel, cx);

        // «Close others» stays within the session of the tab it was asked on.
        v.close_others(WindowRef::Tab(first), cx);
        assert!(v.terminals.sessions.get(worker).is_some());
        assert_eq!(v.terminals.selected, Some(main));
        assert_eq!(v.terminals.closing, None);
    });
}

#[test]
fn dragging_a_tab_on_a_bar_with_workers_reorders_it_within_its_own_session() {
    with_view(|v, cx| {
        let (_, [(main, first), (worker, second)]) = with_one_worker(v, cx);
        let third = v.terminals.sessions.open_tab(worker).unwrap();
        v.show_terminal(main, cx);

        // The worker's tabs are on the bar while the orchestrator is shown.
        v.drop_tab_window(third, second, cx);
        assert_eq!(tabs_of(v, worker), [third, second]);

        // None moves into another session.
        v.drop_tab_window(second, first, cx);
        v.drop_tab_window(first, third, cx);
        assert_eq!(tabs_of(v, main), [first]);
        assert_eq!(tabs_of(v, worker), [third, second]);
        assert_eq!(v.terminals.selected, Some(main));
    });
}

#[test]
fn the_explorer_lists_the_files_of_a_workers_worktree() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.navigation = Arc::new(Listed);
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        view.update(cx, |v, cx| {
            let (_, [(main, first), _]) = connected(v, cx);
            let tree = |folder: &str| pr00fview_core::ports::worktree::Worktree {
                folder: folder.into(),
                ..Default::default()
            };
            v.root = Some("/w/api".into());
            v.selector.trees = vec![tree("/w/api"), tree("/w/web")];
            v.selector.here = Some(0);
            v.nav.panel = Some(Panel::Files);
            v.show_terminal(main, cx);
            assert_eq!(v.nav.other_listing(), None);
            // The worker's terminal was opened in a folder of its worktree.
            let below = v.terminals.sessions.create(Path::new("/w/web/crates/app"));
            v.terminals.sessions.set_spawner(below, first);
            let tab = v.terminals.sessions.get(below).unwrap().tabs[0].id;
            v.select_tab_of(tab, cx);
        });
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            while view.read_with(cx, |v, _| v.nav.other_listing().is_none()) {
                executor.timer(std::time::Duration::from_millis(20)).await;
            }
            view.read_with(cx, |v, _| {
                let (folder, files) = v.nav.other_listing().expect("listing");
                assert_eq!(folder, Path::new("/w/web"));
                assert_eq!(files, [PathBuf::from("src/lib.rs")]);
            });
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
        stop_after(cx, 30_000, |_| {});
    });
    assert!(done.get(), "the script did not finish");
}

#[test]
fn the_diffs_of_the_session_are_preloaded_refreshed_and_dropped_with_their_terminals() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let patches = Folders::default();
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.navigation = Arc::new(patches.clone());
        let prepared = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = prepared.clone();
        services.highlight = Arc::new(move |_, _| {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            vec![]
        });
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        let host = FakeHost::default();
        let (list, [(first, tab), _]) = stored();
        let worker = PathBuf::from("/w/api-worktrees/feat-x");
        let spawned = view.update(cx, |v, cx| {
            v.adopt_terminals(list, Box::new(host.clone()), cx);
            v.show_terminal(first, cx);
            host.answer([Update::Spawn {
                folder: worker.clone(),
                name: "feat/x".into(),
                spawner: Some(tab),
                agent: None,
            }]);
            v.poll_terminals(cx);
            v.terminals.window_active = true;
            v.watch_git(cx);
            v.terminals.sessions.all().last().unwrap().id
        });
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            let wait = async |ms| executor.timer(std::time::Duration::from_millis(ms)).await;
            let asked = || prepared.load(std::sync::atomic::Ordering::SeqCst);
            // The worker's folder is read without ever being on screen.
            until(cx, "the folder of the worker is preloaded", |cx| {
                view.read(cx).terminals.diff.keeps(&worker)
            })
            .await;
            let preloaded = asked();
            view.update(cx, |v, cx| {
                v.show_terminal(spawned, cx);
                assert!(matches!(v.terminals.diff.status, Some(Ok(()))));
                assert_eq!(v.terminals.diff.files[0].added, 1);
            });
            // Unchanged folders are not prepared again, on screen or off it.
            wait(2500).await;
            assert_eq!(asked(), preloaded);

            // The one off screen changes: it is current before it is asked for.
            patches
                .0
                .lock()
                .unwrap()
                .insert("/w/api".into(), "+one\n+two\n");
            wait(1500).await;
            view.update(cx, |v, cx| {
                v.show_terminal(first, cx);
                assert_eq!(v.terminals.diff.files[0].added, 2);
                v.close_terminal(spawned, cx);
                assert!(!v.terminals.diff.keeps(&worker));
            });
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(done.get(), "the script did not finish");
}
