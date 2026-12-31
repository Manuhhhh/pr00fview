use super::*;
use crate::ui::{navigation::Panel, preferences_view::Category, windows::WindowRef};
use pr00fview_core::domain::panel::Mode;

#[test]
fn settings_open_as_a_window_of_the_file_bar() {
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("demo");
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("unused"))),
            Arc::new(|_, _| Err("unused".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        let view = cx.new(|cx| test_view(services, &root, vec![], cx));
        view.update(cx, |v, cx| {
            v.show_settings_window(cx);
            v.show_settings_window(cx);
            assert!(v.settings_shown());
            assert_eq!(v.windows.files, [WindowRef::Settings]);
            v.close_file(WindowRef::Settings, cx);
            assert!(!v.settings_shown());
            assert!(v.windows.files.is_empty());
        });
        stop_after(cx, 50, |_| {});
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
}

#[test]
fn the_settings_button_shows_the_categories_and_a_category_opens_the_window() {
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("unused"))),
            Arc::new(|_, _| Err("unused".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
        view.update(cx, |v, cx| {
            v.toggle_settings(cx);
            assert!(v.nav.shows(Panel::Settings));
            assert!(v.windows.files.is_empty(), "no page until a category");
            v.choose_category(Category::Ai, cx);
            assert!(v.settings_shown());
            assert!(v.nav.category == Category::Ai);
            // Pressed again, only the bar goes away.
            v.toggle_settings(cx);
            assert!(v.settings_shown());
            assert!(v.nav.open_panel().is_none());
            v.toggle_settings(cx);
            assert!(v.nav.shows(Panel::Settings));
            // Closing the window brings the bar of before back.
            v.close_file(WindowRef::Settings, cx);
            assert!(v.nav.shows(Panel::Files));
        });
        stop_after(cx, 50, |_| {});
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
}

#[test]
fn an_own_extension_is_installed_from_its_folder_and_a_prompt_creates_one() {
    let chosen: Arc<std::sync::Mutex<Vec<PathBuf>>> = Arc::default();
    let installed = chosen.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("unused"))),
            Arc::new(|_, _| Err("unused".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        services.external.add = Arc::new(move |folder| {
            installed.lock().unwrap().push(folder.to_owned());
            Ok(PathBuf::from("/installed/mine"))
        });
        let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
        view.update(cx, |v, cx| {
            v.copy_extension_prompt(cx);
            assert!(v.nav.banner.is_some());
            assert!(crate::ui::own_extensions::prompt().contains(
                "https://raw.githubusercontent.com/Manuhhhh/pr00fview/main/skills/\
                     pr00fview-extension/SKILL.md"
            ));
            v.add_extension("/mine".into(), cx);
        });
        let after = view.clone();
        let watched = view.clone();
        let added = move |cx: &mut App| watched.read(cx).notice.is_some();
        super::when(cx, "the added extension is reported", added, move |cx| {
            let notice = after.read(cx).notice.clone().unwrap_or_default();
            assert!(notice.contains("/installed/mine"), "{notice}");
        });
        stop_after(cx, 400, |_| {});
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert_eq!(*chosen.lock().unwrap(), [PathBuf::from("/mine")]);
}

#[test]
fn an_extension_link_shows_what_it_brings_and_only_then_installs_it() {
    use crate::ui::{navigation::Field, own_extensions::Found};
    use pr00fview_core::domain::remote::{Offer, OfferedExtension};
    fn write(text: &str, v: &mut ReviewView, w: &mut Window, cx: &mut Context<ReviewView>) {
        v.ask_extension_link(w, cx);
        let field = v.nav.field(Field::ExtensionLink).clone();
        field.update(cx, |f, cx| f.type_text(text, cx));
    }
    fn found(v: &ReviewView) -> &Found {
        &v.ext.linking.as_ref().expect("the window is open").found
    }
    let calls: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let (release, wait) = std::sync::mpsc::channel();
    let wait = std::sync::Mutex::new(wait);
    let (started, pending) = std::sync::mpsc::channel();
    let log = calls.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("unused"))),
            Arc::new(|_, _| Err("unused".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        services.external.appearances = vec![crate::ui::AppearanceInfo {
            folder: "here".into(),
            palettes: true,
            icons: false,
            coloring: false,
            actions: Vec::new(),
        }];
        services.external.fetch_link = Arc::new(move |link| {
            let (log, name) = (log.clone(), link.repository.clone());
            log.lock().unwrap().push(format!("fetch {name}"));
            let folder = name.strip_prefix("o/").unwrap_or_default().to_owned();
            let delayed = (folder == "delayed").then(|| {
                let token = Arc::new(());
                started.send(Arc::downgrade(&token)).unwrap();
                wait.lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap();
                token
            });
            if folder == "gone" {
                return Err(io::Error::other("nothing there"));
            }
            let offer = Offer {
                title: "Tools".into(),
                extensions: vec![OfferedExtension {
                    name: folder.clone(),
                    folder,
                    brings: vec!["icons"],
                    runs: false,
                    logo: None,
                }],
                ..Offer::default()
            };
            let install = move || {
                let _keep_alive = &delayed;
                log.lock().unwrap().push(format!("install {name}"));
                Ok(vec!["/installed/one".into()])
            };
            Ok((offer, Arc::new(install) as _))
        });
        let open = cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window = open.await.expect("window");
let executor = cx.background_executor().clone();
            let pause = |ms| executor.timer(Duration::from_millis(ms));
window.update(cx, |v, w, cx| {
                    write("https://example.org/o/r", v, w, cx);
                    v.confirm_link(w, cx);
                    assert!(v.ext.linking.as_ref().unwrap().bad);
                    write("https://github.com/o/ne", v, w, cx);
                }).unwrap();
// What is still being typed is not looked up.
pause(100).await;
window.update(cx, |v, w, cx| {
                    assert!(matches!(found(v), Found::Loading));
                    v.confirm_link(w, cx);
                    assert!(v.ext.linking.is_some() && !v.ext.downloading);
                    write("https://github.com/o/gone", v, w, cx);
                }).unwrap();
until(cx, "the lookup fails", |cx| {
    window.update(cx, |v, _, _| matches!(found(v), Found::Failed(_))).unwrap()
})
.await;
window.update(cx, |v, w, cx| {
                    assert!(matches!(found(v), Found::Failed(why) if why == "nothing there"));
                    write("https://github.com/o/here", v, w, cx);
                }).unwrap();
until(cx, "the offer is found", |cx| {
    window.update(cx, |v, _, _| matches!(found(v), Found::Offer(..))).unwrap()
})
.await;
window.update(cx, |v, w, cx| {
                    assert!(matches!(found(v), Found::Offer(..)));
                    // It is there already: nothing to install.
                    v.confirm_link(w, cx);
                    assert!(v.ext.linking.is_some() && !v.ext.downloading);
                    write("https://github.com/o/new", v, w, cx);
                }).unwrap();
until(cx, "the new offer is found", |cx| {
    window.update(cx, |v, _, _| matches!(found(v), Found::Offer(s, _) if s.offer.title == "Tools")).unwrap()
})
.await;
window.update(cx, |v, w, cx| {
                    assert!(matches!(found(v), Found::Offer(s, _) if s.offer.title == "Tools"));
                    v.confirm_link(w, cx);
                    assert!(v.ext.linking.is_none() && v.ext.downloading);
                }).unwrap();
until(cx, "the install ends", |cx| {
    window.update(cx, |v, _, _| !v.ext.downloading && v.notice.is_some()).unwrap()
})
.await;
window.update(cx, |v, w, cx| {
                    let said = v.notice.clone().unwrap_or_default();
                    assert!(
                        said.contains("/installed/one") && !v.ext.downloading,
                        "{said}"
                    );
                    write("https://github.com/o/closed", v, w, cx);
                }).unwrap();
// Closed while it is still being typed: it is never looked up.
pause(100).await;
window.update(cx, |v, w, cx| v.close_link(w, cx)).unwrap();
pause(600).await;
window.update(cx, |v, w, cx| write("https://github.com/o/delayed", v, w, cx)).unwrap();
let mut token = None;
until(cx, "the delayed fetch starts", |_| {
    token = pending.try_recv().ok();
    token.is_some()
}).await;
let token = token.unwrap();
window.update(cx, |v, w, cx| {
    v.close_link(w, cx);
    v.ask_extension_link(w, cx);
}).unwrap();
release.send(()).unwrap();
// Wait until the old offer is either discarded or displayed.
until(cx, "the delayed fetch returns", |cx| {
    token.upgrade().is_none() ||
        window.update(cx, |v, _, _| matches!(found(v), Found::Offer(..))).unwrap()
}).await;
window.update(cx, |v, w, cx| {
    assert!(matches!(found(v), Found::Nothing));
    v.confirm_link(w, cx);
    assert!(!v.ext.downloading && v.ext.linking.is_some());
}).unwrap();
cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert_eq!(
        *calls.lock().unwrap(),
        [
            "fetch o/gone",
            "fetch o/here",
            "fetch o/new",
            "install o/new",
            "fetch o/delayed"
        ]
    );
}

#[test]
fn a_later_release_is_offered_on_its_extension_and_gone_once_installed() {
    use pr00fview_core::domain::remote::{NewerRelease, ReleaseCheck};
    let installed: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let asked = installed.clone();
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("unused"))),
            Arc::new(|_, _| Err("unused".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        let pack = |folder: &str| crate::ui::AppearanceInfo {
            folder: folder.into(),
            palettes: true,
            icons: false,
            coloring: false,
            actions: Vec::new(),
        };
        services.external.appearances = vec![pack("mine"), pack("other")];
        services.external.check_releases = Arc::new(|| {
            Ok(ReleaseCheck {
                repositories: 1,
                newer: vec![NewerRelease {
                    repository: "o/r".into(),
                    tag: "v1.1.0".into(),
                    installed: vec!["/extensions/mine".into()],
                }],
                problems: Vec::new(),
            })
        });
        // The first try fails: the release is still offered.
        services.external.install_release = Arc::new(move |newer| {
            let mut asked = asked.lock().unwrap();
            asked.push(newer.tag.clone());
            match asked.len() {
                1 => Err(io::Error::other("no network")),
                _ => Ok(()),
            }
        });
        let offered = |v: &ReviewView| -> Vec<String> {
            let listed = v.listed_extensions("").into_iter();
            let listed = listed.filter(|e| v.newer_release(e).is_some());
            listed.map(|e| e.id).collect()
        };
        let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
        view.update(cx, |v, cx| {
            assert!(offered(v).is_empty());
            v.check_releases(true, cx);
        });
        let press = move |v: &mut ReviewView, cx: &mut Context<ReviewView>| {
            let newer = v.ext.newer[0].clone();
            v.update_extensions(&newer, cx);
            v.update_extensions(&newer, cx);
        };
        let first = view.clone();
        cx.spawn(async move |cx| {
            let said = |cx: &mut App, what: &str| {
                let v = view.read(cx);
                !v.ext.downloading && v.notice.as_ref().is_some_and(|n| n.contains(what))
            };
            until(cx, "the release is offered", |cx| said(cx, "o/r v1.1.0")).await;
            cx.update(|cx| {
                first.update(cx, |v, cx| {
                    let said = v.notice.clone().unwrap_or_default();
                    assert!(said.contains("o/r v1.1.0"), "{said}");
                    assert_eq!(offered(v), ["mine"]);
                    press(v, cx);
                    // Neither belongs to the project that is open.
                    v.enter_workspace(Some("other".into()), Vec::new(), cx);
                    assert_eq!(offered(v), ["mine"]);
                    assert!(v.ext.downloading);
                })
            });
            until(cx, "the failed download is reported", |cx| {
                said(cx, "no network")
            })
            .await;
            cx.update(|cx| {
                view.update(cx, |v, cx| {
                    let said = v.notice.clone().unwrap_or_default();
                    assert!(said.contains("no network"), "{said}");
                    assert_eq!(offered(v), ["mine"]);
                    press(v, cx);
                })
            });
            until(cx, "the release is installed", |cx| {
                view.read(cx).ext.newer.is_empty() && said(cx, "v1.1.0")
            })
            .await;
            cx.update(|cx| {
                let v = view.read(cx);
                let said = v.notice.clone().unwrap_or_default();
                assert!(said.contains("v1.1.0") && !v.ext.downloading, "{said}");
                assert!(offered(v).is_empty());
                cx.quit();
            });
        })
        .detach();
        stop_after(cx, 30_000, |_| {});
    });
    assert_eq!(installed.lock().unwrap().len(), 2, "one download at a time");
}

#[test]
fn the_arrow_hides_the_checks_and_brings_them_back_beside_the_code() {
    gpui_platform::headless().run(|cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("unused"))),
            Arc::new(|_, _| Err("unused".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        services.external.names = vec![("tests".into(), "Tests".into())];
        let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
        view.update(cx, |v, cx| {
            v.ext.pending = false;
            for (from, to) in [
                (View::Both, View::Rust),
                (View::Rust, View::Both),
                // The checks alone, as key 3 leaves them.
                (View::Lean, View::Rust),
            ] {
                v.view = from;
                v.toggle_checks(cx);
                assert!(v.shown_view() == to);
            }
        });
        stop_after(cx, 50, move |_| drop(view));
    });
}

#[test]
fn without_an_open_file_the_checks_stay_beside_when_something_checks() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    gpui_platform::headless().run(move |cx| {
        let services = |external: super::super::extensions::External| {
            let mut services = services_with(
                Arc::new(|_| Err(io::Error::other("unused"))),
                Arc::new(|_, _| Err("unused".into())),
                Arc::new(|_, _, _| Ok(())),
                Arc::new(|_, _| Ok(())),
            );
            services.external = external;
            services
        };
        let checker = super::super::extensions::External {
            names: vec![("tests".into(), "Tests".into())],
            ..Default::default()
        };
        let nothing =
            cx.new(|cx| test_view(services(Default::default()), Path::new("demo"), vec![], cx));
        let checked = cx.new(|cx| test_view(services(checker), Path::new("demo"), vec![], cx));
        for view in [&nothing, &checked] {
            view.update(cx, |v, _| {
                v.ext.pending = false;
                report.borrow_mut().push(v.shown_view() == View::Both);
            });
        }
        stop_after(cx, 50, |_| {});
        cx.on_app_quit(move |_| {
            let _ = (&nothing, &checked);
            async {}
        })
        .detach();
    });
    assert_eq!(*seen.borrow(), [false, true]);
}

#[test]
fn a_folder_picker_that_fails_says_so() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("unused"))),
            Arc::new(|_, _| Err("unused".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
        view.update(cx, |v, cx| {
            v.picked_extension(Err("no portal".into()), cx);
            assert!(v.notice.as_deref().is_some_and(|n| n.contains("no portal")));
        });
        finished.set(true);
        stop_after(cx, 50, |_| {});
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert!(done.get());
}

#[test]
fn closing_the_side_bar_slides_and_then_settles() {
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    gpui_platform::headless().run(move |cx| {
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("unused"))),
            Arc::new(|_, _| Err("unused".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        let view = cx.new(|cx| test_view(services, Path::new("demo"), vec![], cx));
        view.update(cx, |v, cx| {
            // What is there at first does not move.
            v.follow_side(cx);
            assert!(!v.side.sliding);
            v.nav.close_panel();
            v.follow_side(cx);
            assert!(v.side.sliding && !v.side.open);
        });
        let after = view.clone();
        let watched = view.clone();
        let still = move |cx: &mut App| !watched.read(cx).side.sliding;
        super::when(cx, "the side stops sliding", still, move |cx| {
            assert!(!after.read(cx).side.sliding);
            finished.set(true);
        });
        stop_after(cx, 700, |_| {});
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    assert!(done.get());
}

#[test]
fn the_side_panel_lists_extensions_matching_the_search() {
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("demo");
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("unused"))),
            Arc::new(|_, _| Err("unused".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        services.external.natives = vec![crate::ui::NativeInfo {
            id: "rust".into(),
            name: "Rust".into(),
            category: "coloring".into(),
            suffixes: vec![],
        }];
        let view = cx.new(|cx| test_view(services, &root, vec![], cx));
        view.update(cx, |v, _| {
            let names = |query| {
                let found = v.listed_extensions(query);
                found.into_iter().map(|e| e.name).collect::<Vec<_>>()
            };
            assert_eq!(names(""), ["Lean", "Rust"]);
            assert_eq!(names("COLOREADO"), ["Rust"]);
            assert!(names("nothing").is_empty());
            assert_eq!(v.listed_categories(), ["catalog", "coloring"]);
        });
        stop_after(cx, 50, |_| {});
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
}

#[test]
fn only_built_in_extensions_that_are_always_on_are_fixed() {
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("demo");
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("unused"))),
            Arc::new(|_, _| Err("unused".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        let ids = [
            "rust",
            "dotenv",
            "file-icons",
            "markdown",
            "monochrome",
            "themes",
        ];
        services.external.natives = ids
            .map(|id| crate::ui::NativeInfo {
                id: id.into(),
                name: id.into(),
                category: "icons".into(),
                suffixes: vec![],
            })
            .into();
        // An installed pack may be called like a built-in one: it can be removed.
        services.external.appearances = vec![crate::ui::AppearanceInfo {
            folder: "themes".into(),
            palettes: true,
            icons: false,
            coloring: false,
            actions: vec![],
        }];
        let view = cx.new(|cx| test_view(services, &root, vec![], cx));
        view.update(cx, |v, _| {
            let fixed: Vec<_> = v
                .listed_extensions("")
                .into_iter()
                .filter(|e| e.fixed())
                .map(|e| (e.id, e.built_in))
                .collect();
            assert_eq!(
                fixed,
                ids[1..]
                    .iter()
                    .map(|id| ((*id).into(), true))
                    .collect::<Vec<_>>()
            );
        });
        stop_after(cx, 50, |_| {});
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
}

#[test]
fn a_language_is_one_entry_that_answers_for_its_parts() {
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("demo");
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("unused"))),
            Arc::new(|_, _| Err("unused".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        services.external.natives = vec![crate::ui::NativeInfo {
            id: "rust".into(),
            name: "Rust".into(),
            category: "coloring".into(),
            suffixes: vec![],
        }];
        services.external.servers = vec![crate::ui::ServerInfo {
            id: "rust-lsp".into(),
            name: "rust-analyzer".into(),
            suffixes: vec![".rs".into()],
        }];
        let view = cx.new(|cx| test_view(services, &root, vec![], cx));
        view.update(cx, |v, _| {
            let names = |query| {
                let found = v.listed_extensions(query);
                found.into_iter().map(|e| e.name).collect::<Vec<_>>()
            };
            assert_eq!(names(""), ["Lean", "Rust"]);
            assert_eq!(names("analyzer"), ["Rust"]);
            assert_eq!(v.listed_categories(), ["catalog", "coloring", "lsp"]);
        });
        stop_after(cx, 50, |_| {});
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
}

#[test]
fn switching_the_native_contracts_off_hides_them() {
    gpui_platform::headless().run(move |cx| {
        let root = PathBuf::from("demo");
        let target = Target {
            lean: vec![root.join("a.lean")],
            ..target_at(&root, "src/a.rs")
        };
        let services = services_with(
            Arc::new(|_| Err(io::Error::other("unused"))),
            Arc::new(|_, _| Err("unused".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        let view = cx.new(|cx| test_view(services, &root, vec![target], cx));
        view.update(cx, |v, _| {
            v.current = Some(0);
            assert!(v.contracts_shown());
            v.ext
                .settings
                .insert("native-aeneas".into(), (Mode::Off, vec![]));
            assert!(!v.contracts_shown());
        });
        stop_after(cx, 50, |_| {});
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
}
