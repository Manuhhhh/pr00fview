//! Reloading windows, extensions, releases and the AI page.

use super::*;

#[test]
fn an_outside_change_reloads_the_clean_files_waiting_in_other_windows() {
    with_open_file(
        PathBuf::from("demo"),
        "before",
        true,
        vec![
            Box::new(|v, _, cx| {
                let clean = v.make_draft("demo/clean".into(), "old".into(), None, cx);
                let edited = v.make_draft("demo/edited".into(), "old".into(), None, cx);
                edited.editor.update(cx, |e, cx| e.type_text("mine ", cx));
                v.windows.parked.extend([clean, edited]);
                true
            }),
            Box::new(|v, _, cx| {
                let text = |at: usize| v.windows.parked[at].editor.read(cx).text().to_owned();
                if text(0) != "before" {
                    return false;
                }
                assert_eq!(text(1), "mine old");
                true
            }),
        ],
    );
}

#[test]
fn an_extension_is_off_until_it_is_turned_on_here_or_everywhere() {
    gpui_platform::headless().run(|cx| {
        let mut services = services_with(
            Arc::new(|_| Ok(empty_review())),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| unreachable!()),
            Arc::new(|_, _| unreachable!()),
        );
        services.activation = Some(crate::ui::Activations {
            load: Arc::new(|_| Default::default()),
            set: Arc::new(|_, _, _| Ok(())),
        });
        let view = cx.new(|cx| test_view(services, Path::new("/activation"), vec![], cx));
        // Quitting before the loop runs would leave it running.
        cx.spawn(async move |cx| {
            until(cx, "the loop runs", |_| true).await;
            cx.update(move |cx| {
                view.update(cx, |v, cx| {
                    assert!(!v.active("bun") && !v.native_contracts_enabled());
                    v.set_activation(vec!["bun".into()], Scope::Project, cx);
                    assert_eq!(
                        v.extension_mode("bun"),
                        pr00fview_core::domain::panel::Mode::Auto
                    );
                    v.set_activation(vec!["bun".into()], Scope::Off, cx);
                    // Dragged or right-clicked to another list it is on there.
                    v.place(vec!["bun".into()], Scope::Global, cx);
                    assert!(v.active("bun"));
                    v.place(vec!["bun".into()], Scope::Off, cx);
                    assert_eq!(
                        v.extension_mode("bun"),
                        pr00fview_core::domain::panel::Mode::Off
                    );
                });
                cx.quit();
            });
        })
        .detach();
    });
}

#[test]
fn a_later_release_is_offered_then_restart_and_a_refused_one_stays_offered() {
    gpui_platform::headless().run(|cx| {
        let mut services = services_with(
            Arc::new(|_| Ok(empty_review())),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| unreachable!()),
            Arc::new(|_, _| unreachable!()),
        );
        services.updates = Some(crate::ui::Updates {
            check: Arc::new(|| Ok(Some("v9.0.0".into()))),
            install: Arc::new(|_| Err(std::io::Error::other("unsigned"))),
        });
        let view = cx.new(|cx| test_view(services, Path::new("/updates"), vec![], cx));
        view.update(cx, |v, cx| v.check_update(cx));
        cx.spawn(async move |cx| {
            until(cx, "the later release is offered", |cx| {
                view.update(cx, |v, cx| v.update_button(cx).is_some())
            })
            .await;
            cx.update(|cx| view.update(cx, |v, cx| v.press_update(cx)));
            until(cx, "the refused install is reported", |cx| {
                let notice = view.read(cx).notice.as_ref();
                notice.is_some_and(|n| n.contains("unsigned"))
            })
            .await;
            cx.update(move |cx| {
                view.update(cx, |v, cx| {
                    assert!(v.update_button(cx).is_some());
                    assert!(v.notice.as_ref().is_some_and(|n| n.contains("unsigned")));
                });
                cx.quit();
            });
        })
        .detach();
    });
}

#[test]
fn the_ai_page_stores_each_switch_and_edits_the_instructions_within_their_limit() {
    use super::ai::For;
    use super::preferences_view::Category;
    use pr00fview_core::domain::agent::AiFeature;
    static STORED: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());
    gpui_platform::headless().run(|cx| {
        let view = cx.new(|cx| {
            let mut view = plain_view(&PathBuf::from("ai-workspace"), "", cx);
            let services = Arc::get_mut(&mut view.services).unwrap();
            services.save_preference = |name, value| {
                STORED.lock().unwrap().push((name.into(), value.into()));
                Ok(())
            };
            services.worker_instructions = || Ok(Some("Skip reviews.".into()));
            services.orchestrator_instructions = || Ok(Some("Ask first.".into()));
            services.ai_choices = |changes| {
                for (feature, on) in changes {
                    let chosen = format!("{feature:?}={on}");
                    STORED.lock().unwrap().push(("choice".into(), chosen));
                }
                Ok(String::new())
            };
            view
        });
        view.update(cx, |v, cx| v.choose_category(Category::Ai, cx));
        let shown = view.clone();
        cx.spawn(async move |cx| {
            until(cx, "both instructions are read", |cx| {
                shown.update(cx, |v, cx| {
                    v.instructions_text(For::Workers, cx).is_some()
                        && v.instructions_text(For::Orchestrators, cx).is_some()
                })
            })
            .await;
            cx.update(|cx| {
                shown.update(cx, |v, cx| {
                    assert_eq!(
                        v.instructions_text(For::Workers, cx).as_deref(),
                        Some("Skip reviews.")
                    );
                    // Reading them writes nothing.
                    assert!(STORED.lock().unwrap().is_empty());
                    v.type_instructions(For::Workers, " Be brief.", cx);
                    let shown = v.instructions_text(For::Orchestrators, cx);
                    assert_eq!(shown.as_deref(), Some("Ask first."));
                    v.type_instructions(For::Orchestrators, " Then plan.", cx);
                    v.toggle_feature(AiFeature::Close, cx);
                });
            });
            // The box tells of its change once an update ends.
            cx.update(|cx| {
                shown.update(cx, |v, cx| {
                    v.type_instructions(For::Workers, &"x".repeat(16 * 1024), cx);
                });
            });
        })
        .detach();
        stop_after(cx, 1500, |_| {});
        cx.on_app_quit(move |_| {
            let _ = &view;
            async {}
        })
        .detach();
    });
    let stored = STORED.lock().unwrap();
    let of = |name: &str| {
        let found = stored.iter().filter(|(n, _)| n == name);
        found.map(|(_, value)| value.clone()).collect::<Vec<_>>()
    };
    assert_eq!(of("choice"), ["Close=false"]);
    // What is over the limit is not written.
    assert!(of("worker-instructions.md").iter().all(|t| t.len() < 100));
    assert_eq!(
        of("worker-instructions.md").last().unwrap(),
        "Skip reviews. Be brief."
    );
    assert_eq!(
        of("orchestrator-instructions.md").last().unwrap(),
        "Ask first. Then plan."
    );
}
