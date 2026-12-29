//! The diff beside a terminal, links and project lists.

use super::*;

#[test]
fn the_diff_slides_and_then_settles() {
    gpui_platform::headless().run(|cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        view.update(cx, |v, cx| {
            assert!(!v.terminals.diff.sliding);
            v.toggle_diff(cx);
            assert!(!v.terminals.diff.open && v.terminals.diff.sliding);
        });
        stop_after(cx, 600, move |cx| {
            assert!(!view.read(cx).terminals.diff.sliding);
        });
    });
}

#[test]
fn the_diff_follows_edits_by_itself_only_while_the_window_is_active() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let patch = Edited::default();
        *patch.0.lock().unwrap() = "+one\n";
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.navigation = Arc::new(patch.clone());
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        view.update(cx, |v, cx| {
            let (list, [_, (session, _)]) = stored();
            v.adopt_terminals(list, Box::new(FakeHost::default()), cx);
            v.show_terminal(session, cx);
            v.terminals.window_active = true;
            v.watch_git(cx);
        });
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            let wait = async |ms| executor.timer(std::time::Duration::from_millis(ms)).await;
            let shown =
                |cx: &gpui::AsyncApp| view.read_with(cx, |v, _| v.terminals.diff.files.clone());
            let added = |cx: &mut App| view.read(cx).terminals.diff.files.first().map(|f| f.added);
            until(cx, "the diff is shown", |cx| added(cx) == Some(1)).await;
            assert_eq!(shown(cx)[0].added, 1);

            *patch.0.lock().unwrap() = "+one\n+two\n";
            until(cx, "the outside change is read", |cx| added(cx) == Some(2)).await;
            let second = shown(cx);
            assert_eq!(second[0].added, 2);

            // Nothing changed: what is on screen is left alone.
            wait(1200).await;
            assert!(Arc::ptr_eq(&second, &shown(cx)));

            view.update(cx, |v, _| v.terminals.window_active = false);
            *patch.0.lock().unwrap() = "+one\n+two\n+three\n";
            wait(1500).await;
            assert_eq!(shown(cx)[0].added, 2);
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(done.get(), "the script did not finish");
}

#[test]
fn returning_to_a_terminal_workspace_shows_its_diff_at_once() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let patch = Edited::default();
        *patch.0.lock().unwrap() = "+one\n";
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.navigation = Arc::new(patch);
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        let (list, [(first, _), (second, _)]) = stored();
        view.update(cx, |v, cx| {
            v.adopt_terminals(list, Box::new(FakeHost::default()), cx);
            v.show_terminal(first, cx);
        });
        cx.spawn(async move |cx| {
            let answered =
                |cx: &mut App| matches!(view.read(cx).terminals.diff.status, Some(Ok(())));
            until(cx, "Git answered for the first terminal", answered).await;
            view.update(cx, |v, cx| v.show_terminal(second, cx));
            until(cx, "Git answered for the second terminal", answered).await;
            view.update(cx, |v, cx| {
                v.show_terminal(first, cx);
                // Before Git answers again.
                assert!(matches!(v.terminals.diff.status, Some(Ok(()))));
                assert_eq!(v.terminals.diff.files.len(), 1);
            });
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(done.get(), "the script did not finish");
}

#[test]
fn switching_extensions_colors_the_diff_again() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let patch = Edited::default();
        *patch.0.lock().unwrap() = "+one\n";
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.navigation = Arc::new(patch);
        let colored = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = colored.clone();
        services.highlight = Arc::new(move |_, _| {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            vec![]
        });
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        view.update(cx, |v, cx| {
            let (list, [(first, _), _]) = stored();
            v.adopt_terminals(list, Box::new(FakeHost::default()), cx);
            v.show_terminal(first, cx);
        });
        cx.spawn(async move |cx| {
            let count = || colored.load(std::sync::atomic::Ordering::SeqCst);
            until(cx, "the diff is colored and shown", |cx| {
                count() > 0 && !view.read(cx).terminals.diff.files.is_empty()
            })
            .await;
            let before = count();
            view.update(cx, |v, cx| v.apply_activation(cx));
            until(cx, "the diff is colored again", |_| count() > before).await;
            assert!(colored.load(std::sync::atomic::Ordering::SeqCst) > before);
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(done.get(), "the script did not finish");
}

#[test]
fn what_a_ctrl_click_opens_is_underlined_under_the_pointer() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        let view = cx.new(|cx| test_view(services, Path::new("terminals"), vec![], cx));
        let host = view.update(cx, |v, cx| {
            let (host, [_, (session, tab)]) = connected(v, cx);
            v.show_terminal(session, cx);
            let text = "see Cargo.toml:3, missing.rs https://x.dev.";
            let screen = Screen {
                columns: 80,
                rows: 1,
                lines: vec![vec![Run {
                    column: 2,
                    cells: text.len() as u16,
                    text: text.into(),
                    style: Style::default(),
                }]],
                cwd: Some(env!("CARGO_MANIFEST_DIR").into()),
                ..Screen::default()
            };
            host.answer([Update::Screen(tab, Arc::new(screen))]);
            v.poll_terminals(cx);
            let links = &mut v.terminals.links;
            assert_eq!(links.hovered(), None);
            // The URL needs no look at the disk.
            assert_eq!(links.marked(0), std::slice::from_ref(&(31..44)));
            assert!(links.point(Some((0, 31))));
            assert_eq!(links.hovered(), Some((0, 31..44)));
            // Moving along it changes nothing to draw.
            assert!(!links.point(Some((0, 43))));
            assert!(links.point(Some((0, 44))));
            assert_eq!(links.hovered(), None);
            host
        });
        cx.spawn(async move |cx| {
            until(cx, "the files named on screen are found", |cx| {
                view.update(cx, |v, _| {
                    v.terminals.links.point(None);
                    v.terminals.links.marked(0).len() == 2
                })
            })
            .await;
            view.update(cx, |v, _| {
                let links = &mut v.terminals.links;
                // Colored without the pointer: not the file that is not there.
                links.point(None);
                assert_eq!(links.marked(0), [6..18, 31..44]);
                assert!(links.marked(1).is_empty());
                links.point(Some((0, 6)));
                assert_eq!(links.hovered(), Some((0, 6..18)));
                // A file that is not there, another row, and the pointer gone.
                for elsewhere in [Some((0, 22)), Some((1, 6)), None] {
                    links.point(elsewhere);
                    assert_eq!(links.hovered(), None, "{elsewhere:?}");
                }
            });
            drop(host);
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(done.get(), "the script did not finish");
}

#[test]
fn the_extensions_and_the_commands_stay_the_projects_beside_a_terminal_of_another_workspace() {
    use crate::ui::{Activations, Pending, settings::COLORED, trust::Then};
    use pr00fview_core::domain::{actions::*, activation::*};
    type Stored = Arc<Mutex<Vec<(Option<PathBuf>, Vec<String>, Scope)>>>;
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("not under test"))),
            no_statements().check,
            no_statements().accept,
            no_statements().undo,
        );
        services.navigation = Arc::new(NoFiles);
        services.external.actions = [("bun", "bun start"), ("rust-tests", "cargo run")]
            .map(|(id, command)| {
                let action = Action {
                    kind: ActionKind::Run,
                    label: "Dev".into(),
                    command: command.into(),
                    suffixes: vec![".rs".into()],
                    contains: None,
                    in_package: true,
                    project: false,
                };
                (id.into(), vec![action])
            })
            .into();
        // Two installed ones, whose names no language gathers in one entry.
        services.external.names = ["bun", "rust-tests"]
            .map(|id| (id.into(), id.into()))
            .into();
        let activation = |project: &[&str]| Activation {
            // The switches of the coloring are the process's: every test finds them on.
            global: COLORED.map(String::from).into(),
            project: project.iter().map(|id| id.to_string()).collect(),
            ..Default::default()
        };
        let stored = Stored::default();
        let store = stored.clone();
        services.activation = Some(Activations {
            load: Arc::new(move |root| {
                let on: &[&str] = match root == Some(Path::new("/w/web")) {
                    true => &["rust-tests"],
                    false => &["bun"],
                };
                (activation(on), vec![])
            }),
            set: Arc::new(move |root, ids, scope| {
                let root = root.map(Path::to_owned);
                store.lock().unwrap().push((root, ids.to_vec(), scope));
                Ok(())
            }),
        });
        let view = cx.new(|cx| test_view(services, Path::new("/w/api"), vec![], cx));
        let ids = view.update(cx, |v, cx| {
            v.load_activation(cx);
            connected(v, cx).1
        });
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            let wait = async || executor.timer(std::time::Duration::from_millis(200)).await;
            let lines = |v: &ReviewView, cx: &App| -> Vec<String> {
                v.offered(cx).into_iter().map(|o| o.line).collect()
            };
            // The list of the panel where one is shown.
            let list_of = |v: &ReviewView, id: &str| {
                let mut listed = v.listed_extensions("").into_iter();
                v.bucket(&listed.find(|e| e.id == id).unwrap())
            };
            // Read in the background, however long that takes.
            while !view.update(cx, |v, _| v.active("bun")) {
                wait().await;
            }
            // A gather of the test's own, so that none still running replaces what is set
            // once it is over. It always finds where Flint runs.
            view.update(cx, |v, cx| {
                v.ext.detections.clear();
                v.load_panel(cx);
            });
            while view.update(cx, |v, _| v.ext.detections.is_empty()) {
                wait().await;
            }
            view.update(cx, |v, cx| {
                // What a gather finds in the project, set before the switch it checks.
                for id in ["bun", "rust-tests"] {
                    v.ext.folders.insert(id.into(), vec![PathBuf::new()]);
                }
                v.show_terminal(ids[1].0, cx);
            });
            // Gives a wrong reload time to happen: a slow machine cannot fail here.
            wait().await;
            view.update(cx, |v, cx| {
                assert!(v.active("bun") && !v.active("rust-tests"));
                assert_eq!(list_of(v, "bun"), Scope::Project);
                assert_eq!(list_of(v, "rust-tests"), Scope::Off);
                // The buttons are of the open project, and so is where they type.
                assert_eq!(lines(v, cx), ["bun start"]);
                let then = Then::Command {
                    folder: "/w/api".into(),
                    line: "bun start".into(),
                };
                assert!(v.trusted_for(then.clone(), cx));
                v.folder_trusted = false;
                assert!(!v.trusted_for(then, cx));
                let Some(Pending::Trust(ask)) = v.discard.take() else {
                    panic!("it did not ask");
                };
                assert_eq!(ask.root, Path::new("/w/api"));
                v.remember_trust(&ask, true, cx);
                assert!(v.folder_trusted);
                let (tab, _) = v.command_tab(Path::new("/w/api"), "bun start", cx).unwrap();
                let id = v.terminals.session_of(tab).unwrap();
                let run = v.terminals.sessions.get(id).unwrap();
                assert_eq!(
                    (run.name.as_str(), run.cwd.as_path()),
                    ("api · run", Path::new("/w/api"))
                );
                v.show_terminal(ids[1].0, cx);
                // What is switched beside it is the project's.
                v.place(vec!["rust-tests".into()], Scope::Project, cx);
                assert!(v.active("rust-tests"));
            });
            while stored.lock().unwrap().is_empty() {
                wait().await;
            }
            assert_eq!(
                *stored.lock().unwrap(),
                [(
                    Some(PathBuf::from("/w/api")),
                    vec!["rust-tests".to_owned()],
                    Scope::Project
                )]
            );
            finished.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
        stop_after(cx, 30_000, |_| {});
    });
    assert!(done.get(), "the script did not finish");
}
