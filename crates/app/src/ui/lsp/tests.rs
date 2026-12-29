use super::*;
use crate::ui::{
    lsp::{CHOICE, ServerInfo, set_stored},
    windows::WindowRef,
};
use pr00fview_core::{
    domain::diagnostic::{Diagnostic, Severity},
    ports::lsp::{LanguageServer, LanguageSession, Location, Position, SyncError},
};
use std::{
    sync::{Mutex, atomic::AtomicUsize},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Log {
    starts: AtomicUsize,
    stops: AtomicUsize,
    synced: Mutex<Vec<(PathBuf, String)>>,
    closed: Mutex<Vec<PathBuf>>,
    target: Mutex<Option<Location>>,
    problem: Mutex<Option<String>>,
    /// The server takes no text while set.
    busy: std::sync::atomic::AtomicBool,
    /// Texts refused while busy.
    refused: AtomicUsize,
    /// Hovers and definitions answered.
    answered: AtomicUsize,
    /// Holds the next start or question until released.
    hold: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
}

impl Log {
    fn wait(&self) {
        // Taken on its own line: the lock must be free while the call is held.
        let held = self.hold.lock().unwrap().take();
        if let Some(released) = held {
            released
                .recv_timeout(Duration::from_secs(10))
                .expect("released");
        }
    }
    fn starts(&self) -> usize {
        self.starts.load(Ordering::Relaxed)
    }
    fn stops(&self) -> usize {
        self.stops.load(Ordering::Relaxed)
    }
}

struct Server(&'static str, Arc<Log>);

impl LanguageServer for Server {
    fn id(&self) -> &str {
        self.0
    }
    fn name(&self) -> &str {
        "Fake"
    }
    fn handles(&self, file: &Path) -> bool {
        file.extension().is_some_and(|e| e == "demo")
    }
    fn start(&self, _: &std::sync::atomic::AtomicBool) -> Result<Box<dyn LanguageSession>, String> {
        self.1.starts.fetch_add(1, Ordering::Relaxed);
        self.1.wait();
        Ok(Box::new(Session(self.1.clone())))
    }
}

struct Session(Arc<Log>);

impl LanguageSession for Session {
    fn sync(&self, file: &Path, text: &str) -> Result<(), SyncError> {
        if self.0.busy.load(Ordering::Relaxed) {
            self.0.refused.fetch_add(1, Ordering::Relaxed);
            return Err(SyncError::Busy);
        }
        if let Some(why) = self.problem() {
            return Err(SyncError::Refused(why));
        }
        let mut synced = self.0.synced.lock().unwrap();
        synced.push((file.to_owned(), text.to_owned()));
        Ok(())
    }
    fn saved(&self, _: &Path) {}
    fn close(&self, file: &Path) {
        self.0.closed.lock().unwrap().push(file.to_owned());
    }
    fn diagnostics(&self, _: &Path) -> Vec<Diagnostic> {
        vec![Diagnostic {
            columns: None,
            line: 2,
            severity: Severity::Error,
            message: "broken".into(),
            source: "Fake".into(),
        }]
    }
    fn problem(&self) -> Option<String> {
        self.0.problem.lock().unwrap().clone()
    }
    fn hover(&self, _: &Path, at: Position) -> Result<Option<String>, String> {
        self.0.wait();
        self.0.answered.fetch_add(1, Ordering::Relaxed);
        Ok(Some(format!("hover {}:{}", at.line, at.column)))
    }
    fn definition(&self, _: &Path, _: Position) -> Result<Option<Location>, String> {
        self.0.wait();
        self.0.answered.fetch_add(1, Ordering::Relaxed);
        Ok(self.0.target.lock().unwrap().clone())
    }
    fn stop(&self) {
        self.0.stops.fetch_add(1, Ordering::Relaxed);
    }
}

const ROOT: &str = "/lsp-workspace";

fn fixture(cx: &mut App, log: Arc<Log>, allowed: bool, file: &str) -> Entity<ReviewView> {
    fixture_of(cx, vec![("fake", log)], allowed, file)
}

fn fixture_of(
    cx: &mut App,
    servers: Vec<(&'static str, Arc<Log>)>,
    allowed: bool,
    file: &str,
) -> Entity<ReviewView> {
    let mut services = services_with(
        Arc::new(|_| Ok(empty_review())),
        Arc::new(|_, _| Err("not under test".into())),
        Arc::new(|_, _, _| unreachable!()),
        Arc::new(|_, _| unreachable!()),
    );
    services.external.servers = servers
        .iter()
        .map(|(id, _)| ServerInfo {
            id: (*id).into(),
            name: (*id).into(),
            suffixes: vec![".demo".into()],
        })
        .collect();
    let ids: Vec<String> = servers.iter().map(|(id, _)| (*id).into()).collect();
    services.external.serve = Arc::new(move |_| {
        servers
            .iter()
            .map(|(id, log)| Box::new(Server(id, log.clone())) as Box<dyn LanguageServer>)
            .collect()
    });
    if allowed {
        services.external.allowed = Arc::new(move |_| ids.iter().cloned().collect());
    }
    let view = cx.new(|cx| test_view(services, Path::new(ROOT), vec![], cx));
    open(&view, file, cx);
    view
}

fn open(view: &Entity<ReviewView>, file: &str, cx: &mut App) {
    let path = Path::new(ROOT).join(file);
    view.update(cx, |v, cx| {
        v.drop_draft(cx);
        v.review.source = "one\ntwo\n".into();
        v.new_draft(path, cx);
    });
}

fn editor(v: &ReviewView) -> Entity<crate::ui::editor::Editor> {
    v.editor.as_ref().unwrap().editor.clone()
}

fn glyphs(v: &ReviewView, cx: &App) -> Vec<Option<&'static str>> {
    let mut marks = Vec::new();
    v.lsp_marks(v.editor.as_ref().unwrap(), cx, &mut marks);
    marks.into_iter().map(|m| m.map(|m| m.glyph)).collect()
}

fn after(cx: &App, ms: u64, then: impl FnOnce(&mut App) + 'static) {
    let timer = cx.background_executor().timer(Duration::from_millis(ms));
    cx.spawn(async move |cx| {
        timer.await;
        cx.update(then);
    })
    .detach();
}

/// Runs `then` once `ready` holds, and fails the test when it never does.
fn until(
    cx: &App,
    what: &'static str,
    ready: impl Fn(&App) -> bool + 'static,
    then: impl FnOnce(&mut App) + 'static,
) {
    let clock = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !cx.update(|cx| ready(cx)) {
            assert!(Instant::now() < deadline, "timed out waiting until {what}");
            clock.timer(Duration::from_millis(10)).await;
        }
        cx.update(then);
    })
    .detach();
}

/// Whether no server of `view` is still starting.
fn settled(view: &Entity<ReviewView>, cx: &App) -> bool {
    let status = view.read(cx).lsp_status();
    !status.is_some_and(|status| status.contains('…'))
}

/// Runs `then` once no server of `view` is still starting.
fn once_settled(cx: &App, view: &Entity<ReviewView>, then: impl FnOnce(&mut App) + 'static) {
    let view = view.clone();
    until(
        cx,
        "the servers started",
        move |cx| settled(&view, cx),
        then,
    );
}

/// Whether the last text a server got is `text`.
fn sent(log: &Log, text: &str) -> bool {
    let synced = log.synced.lock().unwrap();
    synced.last().is_some_and(|(_, last)| last == text)
}

#[test]
fn a_server_starts_only_when_allowed_for_a_file_it_handles() {
    gpui_platform::headless().run(|cx| {
        let (denied, other) = (Arc::new(Log::default()), Arc::new(Log::default()));
        let first = fixture(cx, denied.clone(), false, "a.demo");
        let second = fixture(cx, other.clone(), true, "a.rs");
        let refused = first.clone();
        once_settled(cx, &refused, move |cx| {
            assert_eq!((denied.starts(), other.starts()), (0, 0));
            assert!(glyphs(first.read(cx), cx).is_empty());
            let _ = second;
            cx.quit();
        });
    });
}

#[test]
fn the_footer_names_the_servers_that_run_and_none_otherwise() {
    gpui_platform::headless().run(|cx| {
        let log = Arc::new(Log::default());
        let idle = fixture(cx, Arc::new(Log::default()), true, "a.rs");
        let view = fixture(cx, log, true, "a.demo");
        let starting = view.clone();
        once_settled(cx, &starting, move |cx| {
            assert_eq!(idle.read(cx).lsp_status(), None);
            assert_eq!(view.read(cx).lsp_status().as_deref(), Some("LSP: fake"));
            cx.quit();
        });
    });
}

#[test]
fn findings_are_marked_and_follow_the_unsaved_draft() {
    gpui_platform::headless().run(|cx| {
        let log = Arc::new(Log::default());
        let view = fixture(cx, log.clone(), true, "a.demo");
        let starting = view.clone();
        once_settled(cx, &starting, move |cx| {
            view.update(cx, |v, cx| {
                assert_eq!(glyphs(v, cx), [None, Some("✕"), None]);
                assert_eq!(v.lsp.document.as_ref().unwrap().findings.len(), 1);
                editor(v).update(cx, |e, cx| e.type_text("x", cx));
            });
            assert!(glyphs(view.read(cx), cx).is_empty(), "not sent yet");
            let log_sent = log.clone();
            let edited = move |_: &App| sent(&log_sent, "xone\ntwo\n");
            until(cx, "the edit was sent", edited, move |cx| {
                let synced = log.synced.lock().unwrap().clone();
                assert_eq!(synced.last().unwrap().1, "xone\ntwo\n");
                assert_eq!(synced.len(), 2);
                assert_eq!(glyphs(view.read(cx), cx), [None, Some("✕"), None]);
                // A second file of the language reuses the session and closes the first.
                open(&view, "b.demo", cx);
                assert_eq!(log.starts(), 1);
                assert_eq!(*log.closed.lock().unwrap(), [PathBuf::from("a.demo")]);
                *log.problem.lock().unwrap() = Some("Fake: the server exited".into());
                let failing = view.clone();
                let reported = move |cx: &App| {
                    let document = failing.read(cx).lsp.document.as_ref().unwrap();
                    !document.problems.is_empty()
                };
                until(cx, "the problem was reported", reported, move |cx| {
                    let document = view.read(cx).lsp.document.as_ref().unwrap();
                    assert_eq!(document.problems, ["Fake: the server exited"]);
                    cx.quit();
                });
            });
        });
    });
}

#[test]
fn revoking_or_switching_workspace_stops_the_session() {
    gpui_platform::headless().run(|cx| {
        let (revoked, switched) = (Arc::new(Log::default()), Arc::new(Log::default()));
        let first = fixture(cx, revoked.clone(), true, "a.demo");
        let second = fixture(cx, switched.clone(), true, "a.demo");
        let (one, other) = (first.clone(), second.clone());
        let started = move |cx: &App| settled(&one, cx) && settled(&other, cx);
        until(cx, "both servers started", started, move |cx| {
            first.update(cx, |v, cx| {
                v.set_permission("fake", false, cx);
                assert!(glyphs(v, cx).is_empty());
            });
            second.update(cx, |v, cx| v.open_workspace(PathBuf::from("/another"), cx));
            let (one, other) = (revoked.clone(), switched.clone());
            let stopped = move |_: &App| one.stops() > 0 && other.stops() > 0;
            until(cx, "both sessions stopped", stopped, move |cx| {
                assert_eq!((revoked.stops(), switched.stops()), (1, 1));
                let _ = (first, second);
                cx.quit();
            });
        });
    });
}

#[test]
fn a_session_that_arrives_late_is_stopped() {
    gpui_platform::headless().run(|cx| {
        let late = Arc::new(Log::default());
        let (release, held) = std::sync::mpsc::channel();
        *late.hold.lock().unwrap() = Some(held);
        let first = fixture(cx, late.clone(), true, "a.demo");
        let asked = late.clone();
        let starting = move |_: &App| asked.starts() == 1;
        until(cx, "the server was starting", starting, move |cx| {
            first.update(cx, |v, cx| v.stop_servers(cx));
            // Only now does the server finish starting.
            release.send(()).unwrap();
            let ended = late.clone();
            let stopped = move |_: &App| ended.stops() > 0;
            until(cx, "the late session was stopped", stopped, move |cx| {
                assert_eq!((late.starts(), late.stops()), (1, 1));
                drop(first);
                cx.quit();
            });
        });
    });
}

#[test]
fn a_definition_opens_inside_the_workspace_and_is_only_named_outside() {
    gpui_platform::headless().run(|cx| {
        let log = Arc::new(Log::default());
        let view = fixture(cx, log.clone(), true, "a.demo");
        let at = |path: &str| {
            Some(Location {
                path: path.into(),
                at: Position { line: 2, column: 1 },
            })
        };
        let starting = view.clone();
        once_settled(cx, &starting, move |cx| {
            *log.target.lock().unwrap() = at("/elsewhere/lib.demo");
            view.update(cx, |v, cx| v.lsp_definition(0, cx));
            let asked = view.clone();
            let noticed = move |cx: &App| asked.read(cx).notice.is_some();
            until(cx, "the definition was named", noticed, move |cx| {
                let notice = view.read(cx).notice.clone().unwrap();
                assert!(notice.contains("/elsewhere/lib.demo"), "{notice}");
                // In the open file, the cursor goes there.
                *log.target.lock().unwrap() = at("a.demo");
                view.update(cx, |v, cx| v.lsp_definition(0, cx));
                let asked = view.clone();
                let moved = move |cx: &App| editor(asked.read(cx)).read(cx).selection() == (5..5);
                until(cx, "the cursor went to the definition", moved, move |cx| {
                    assert_eq!(editor(view.read(cx)).read(cx).selection(), 5..5);
                    // Another file keeps the edited draft waiting, so nothing is asked.
                    *log.target.lock().unwrap() = at("other.demo");
                    view.update(cx, |v, cx| {
                        editor(v).update(cx, |e, cx| e.type_text("x", cx));
                    });
                    // Asked once the edit was taken in, as a key press after typing is.
                    let typed = view.clone();
                    let taken = move |cx: &App| editor(typed.read(cx)).read(cx).modified();
                    until(cx, "the edit was taken in", taken, move |cx| {
                        view.update(cx, |v, cx| v.lsp_definition(0, cx));
                        after(cx, 100, move |cx| {
                            let pending = view.read(cx).discard.clone();
                            let file = Path::new(ROOT).join("other.demo");
                            assert_eq!(pending, None, "{file:?} opens beside the edited draft");
                            cx.quit();
                        });
                    });
                });
            });
        });
    });
}

#[test]
fn hover_waits_for_a_rest_and_late_answers_are_dropped() {
    gpui_platform::headless().run(|cx| {
        let log = Arc::new(Log::default());
        let view = fixture(cx, log.clone(), true, "a.demo");
        let here = gpui::point(px(10.), px(10.));
        let starting = view.clone();
        once_settled(cx, &starting, move |cx| {
            view.update(cx, |v, cx| v.lsp_pointed(Some((5, here)), cx));
            assert!(view.read(cx).lsp.hover.is_none());
            let pointed = view.clone();
            let shown = move |cx: &App| pointed.read(cx).lsp.hover.is_some();
            until(cx, "the hover was shown", shown, move |cx| {
                let (release_definition, held) = std::sync::mpsc::channel();
                view.update(cx, |v, cx| {
                    assert_eq!(v.lsp.hover.as_ref().unwrap().text, "hover 2:1");
                    // Within the same word it stays; away from it, it goes.
                    v.lsp_pointed(Some((6, here)), cx);
                    assert!(v.lsp.hover.is_some());
                    v.lsp_pointed(None, cx);
                    assert!(v.lsp.hover.is_none());
                    // Answers for a file that was left never show.
                    *log.hold.lock().unwrap() = Some(held);
                    *log.target.lock().unwrap() = Some(Location {
                        path: "/elsewhere/lib.demo".into(),
                        at: Position { line: 1, column: 0 },
                    });
                    v.lsp_definition(0, cx);
                });
                let asked = log.clone();
                let held_up = move |_: &App| asked.hold.lock().unwrap().is_none();
                until(cx, "the definition was asked", held_up, move |cx| {
                    let (release_hover, held) = std::sync::mpsc::channel();
                    *log.hold.lock().unwrap() = Some(held);
                    open(&view, "b.demo", cx);
                    view.update(cx, |v, cx| v.lsp_pointed(Some((0, here)), cx));
                    let asked = log.clone();
                    let held_up = move |_: &App| asked.hold.lock().unwrap().is_none();
                    until(cx, "the hover was asked", held_up, move |cx| {
                        open(&view, "c.demo", cx);
                        release_definition.send(()).unwrap();
                        release_hover.send(()).unwrap();
                        let answered = move |_: &App| log.answered.load(Ordering::Relaxed) == 3;
                        // Nothing may show: the late answers get time to arrive.
                        let dropped = move |cx: &mut App| {
                            after(cx, 500, move |cx| {
                                let v = view.read(cx);
                                assert!(v.lsp.hover.is_none() && v.notice.is_none());
                                cx.quit();
                            })
                        };
                        until(cx, "the late answers were given", answered, dropped);
                    });
                });
            });
        });
    });
}

#[test]
fn nothing_is_applied_to_a_text_the_server_did_not_get_and_it_is_sent_again() {
    gpui_platform::headless().run(|cx| {
        let log = Arc::new(Log::default());
        let view = fixture(cx, log.clone(), true, "a.demo");
        let starting = view.clone();
        once_settled(cx, &starting, move |cx| {
            log.busy.store(true, Ordering::Relaxed);
            *log.target.lock().unwrap() = Some(Location {
                path: "/elsewhere/lib.demo".into(),
                at: Position { line: 1, column: 0 },
            });
            view.update(cx, |v, cx| {
                editor(v).update(cx, |e, cx| e.type_text("x", cx));
            });
            let busy = log.clone();
            let refused = move |_: &App| busy.refused.load(Ordering::Relaxed) > 0;
            until(cx, "the text was refused", refused, move |cx| {
                assert!(glyphs(view.read(cx), cx).is_empty());
                let document = view.read(cx).lsp.document.as_ref().unwrap();
                assert!(document.findings.is_empty());
                view.update(cx, |v, cx| v.lsp_definition(0, cx));
                after(cx, 100, move |cx| {
                    let notice = view.read(cx).notice.clone().unwrap_or_default();
                    assert!(!notice.contains("/elsewhere"), "{notice}");
                    log.busy.store(false, Ordering::Relaxed);
                    let free = log.clone();
                    let taken = move |_: &App| sent(&free, "xone\ntwo\n");
                    until(cx, "the text was sent again", taken, move |cx| {
                        let synced = log.synced.lock().unwrap().clone();
                        assert_eq!(synced.last().unwrap().1, "xone\ntwo\n");
                        assert_eq!(glyphs(view.read(cx), cx), [None, Some("✕"), None]);
                        cx.quit();
                    });
                });
            });
        });
    });
}

/// Opens `a.demo` of `workspace` with the servers of `external`, rests the pointer on it,
/// then closes the window and quits, as the last window does. Returns once the app is over.
pub(crate) fn close_window(external: crate::ui::External, workspace: PathBuf, revoke: bool) {
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Ok(empty_review())),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| unreachable!()),
            Arc::new(|_, _| unreachable!()),
        );
        services.external = external;
        let view = cx.new(|cx| test_view(services, &workspace, vec![], cx));
        view.update(cx, |v, cx| {
            v.guard_servers(cx);
            v.review.source = "one\n".into();
            v.new_draft(workspace.join("a.demo"), cx);
        });
        after(cx, 1_000, move |cx| {
            view.update(cx, |v, cx| {
                v.lsp_pointed(Some((0, gpui::point(px(1.), px(1.)))), cx)
            });
            after(cx, 900, move |cx| {
                if revoke {
                    view.update(cx, |v, cx| v.set_permission("real", false, cx));
                }
                drop(view);
                cx.spawn(async move |cx| cx.update(|cx| cx.quit())).detach();
            });
        });
    });
}

#[test]
fn a_dead_server_does_not_silence_the_one_beside_it() {
    gpui_platform::headless().run(|cx| {
        let (dead, alive) = (Arc::new(Log::default()), Arc::new(Log::default()));
        let view = fixture_of(
            cx,
            vec![("dead", dead.clone()), ("alive", alive.clone())],
            true,
            "a.demo",
        );
        let starting = view.clone();
        once_settled(cx, &starting, move |cx| {
            *dead.problem.lock().unwrap() = Some("dead: the server exited".into());
            view.update(cx, |v, cx| {
                editor(v).update(cx, |e, cx| e.type_text("x", cx));
            });
            let heard = alive.clone();
            let edited = move |_: &App| sent(&heard, "xone\ntwo\n");
            until(cx, "the edit was sent", edited, move |cx| {
                assert_eq!(
                    alive.synced.lock().unwrap().last().unwrap().1,
                    "xone\ntwo\n"
                );
                assert_eq!(glyphs(view.read(cx), cx), [None, Some("✕"), None]);
                let document = view.read(cx).lsp.document.as_ref().unwrap();
                assert_eq!(document.findings.len(), 1, "the dead server's are gone");
                assert_eq!(document.problems, ["dead: the server exited"]);
                cx.quit();
            });
        });
    });
}

#[test]
fn the_server_follows_drafts_between_file_windows() {
    gpui_platform::headless().run(|cx| {
        let log = Arc::new(Log::default());
        let view = fixture(cx, log.clone(), true, "a.demo");
        let starting = view.clone();
        once_settled(cx, &starting, move |cx| {
            let (a, b) = (
                Path::new(ROOT).join("a.demo"),
                Path::new(ROOT).join("b.demo"),
            );
            view.update(cx, |v, cx| {
                v.switch_draft(a.clone(), false, cx);
                v.review.source = "b\n".into();
                v.switch_draft(b.clone(), false, cx);
                v.review.source = "one\ntwo\n".into();
                // The draft that waited comes back.
                v.switch_draft(a.clone(), false, cx);
            });
            let synced = log.synced.lock().unwrap().last().unwrap().0.clone();
            assert_eq!(synced, PathBuf::from("a.demo"));
            assert_eq!(glyphs(view.read(cx), cx), [None, Some("✕"), None]);
            log.closed.lock().unwrap().clear();
            view.update(cx, |v, cx| v.drop_file(&WindowRef::File(a), cx));
            assert_eq!(*log.closed.lock().unwrap(), [PathBuf::from("a.demo")]);
            cx.quit();
        });
    });
}

#[test]
fn the_margin_is_redrawn_once_the_server_has_the_edited_text() {
    gpui_platform::headless().run(|cx| {
        let log = Arc::new(Log::default());
        let view = fixture(cx, log.clone(), true, "a.demo");
        let starting = view.clone();
        once_settled(cx, &starting, move |cx| {
            view.update(cx, |v, cx| {
                editor(v).update(cx, |e, cx| e.type_text("x", cx));
            });
            // Past what the edit itself redraws, before the text is sent.
            let typed = view.clone();
            let taken = move |cx: &App| editor(typed.read(cx)).read(cx).modified();
            until(cx, "the edit was taken in", taken, move |cx| {
                let redrawn = Arc::new(AtomicUsize::new(0));
                let count = redrawn.clone();
                let watch = cx.observe(&view, move |_, _| {
                    count.fetch_add(1, Ordering::Relaxed);
                });
                let edited = move |_: &App| sent(&log, "xone\ntwo\n");
                until(cx, "the edit was sent", edited, move |cx| {
                    assert_eq!(glyphs(view.read(cx), cx), [None, Some("✕"), None]);
                    assert!(redrawn.load(Ordering::Relaxed) > 0, "the marks stay hidden");
                    drop(watch);
                    cx.quit();
                });
            });
        });
    });
}

#[test]
fn a_rename_leaves_the_files_unsaved_and_is_refused_over_other_text() {
    use pr00fview_core::ports::lsp::Renamed;

    gpui_platform::headless().run(|cx| {
        let view = fixture(cx, Arc::new(Log::default()), true, "a.demo");
        let starting = view.clone();
        once_settled(cx, &starting, move |cx| {
            let renamed = |path: &str, before: &str| Renamed {
                path: path.into(),
                before: before.into(),
                after: format!("new {before}"),
            };
            view.update(cx, |v, cx| {
                let stale = vec![
                    renamed("b.demo", "three\n"),
                    renamed("a.demo", "not this\n"),
                ];
                v.apply_rename(stale, cx);
                assert!(v.windows.parked.is_empty());
                assert_eq!(editor(v).read(cx).text(), "one\ntwo\n");

                let fresh = vec![
                    renamed("a.demo", "one\ntwo\n"),
                    renamed("b.demo", "three\n"),
                ];
                v.apply_rename(fresh, cx);
                let open = editor(v);
                assert_eq!(open.read(cx).text(), "new one\ntwo\n");
                assert!(open.read(cx).modified());
                let other = v.windows.parked[0].editor.read(cx);
                assert_eq!(
                    (other.text(), other.persisted()),
                    ("new three\n", "three\n")
                );
            });
            cx.quit();
        });
    });
}

/// A linter alone looks for its program when a file of its opens, with no server for it.
#[test]
fn a_missing_linter_is_offered_for_its_files() {
    gpui_platform::headless().run(|cx| {
        let mut services = services_with(
            Arc::new(|_| Ok(empty_review())),
            Arc::new(|_, _| Err("not under test".into())),
            Arc::new(|_, _, _| unreachable!()),
            Arc::new(|_, _| unreachable!()),
        );
        services.external.linters = vec![crate::ui::LinterInfo {
            id: "docker-lint".into(),
            name: "hadolint".into(),
            suffixes: vec!["Dockerfile".into()],
        }];
        services.external.missing =
            Arc::new(|_| [("docker-lint".to_string(), Some("get it".into()))].into());
        let view = cx.new(|cx| test_view(services, Path::new(ROOT), vec![], cx));
        open(&view, "a.rs", cx);
        after(cx, 100, move |cx| {
            view.update(cx, |v, _| {
                assert!(v.ext.missing.is_empty(), "nothing was looked for");
            });
            open(&view, "api/Dockerfile.dev", cx);
            let looking = view.clone();
            let found = move |cx: &App| !looking.read(cx).ext.missing.is_empty();
            until(cx, "the linter was found missing", found, move |cx| {
                view.update(cx, |v, cx| {
                    let offered = ("docker-lint", "hadolint", "get it", false);
                    assert_eq!(v.lsp_offered(), Some(offered));
                    v.set_extension_mode(
                        "docker-lint",
                        pr00fview_core::domain::panel::Mode::Off,
                        cx,
                    );
                    assert_eq!(v.lsp_offered(), None);
                });
                cx.quit();
            });
        });
    });
}

#[test]
fn a_missing_server_is_offered_only_when_it_can_be_installed_and_not_declined() {
    gpui_platform::headless().run(|cx| {
        let view = fixture(cx, Arc::new(Log::default()), false, "a.demo");
        // Quitting before the loop runs would leave it running.
        let starting = view.clone();
        once_settled(cx, &starting, move |cx| {
            view.update(cx, |v, cx| {
                assert!(v.lsp_offer(cx).is_none(), "nothing is known to be missing");
                v.ext.missing = [("fake".to_string(), None)].into();
                assert!(v.lsp_offer(cx).is_none(), "nothing could install it");
                v.ext.missing = [("fake".to_string(), Some("install fake".into()))].into();
                assert!(v.lsp_offer(cx).is_some());
                v.lsp.declined.insert("fake".into());
                assert!(v.lsp_offer(cx).is_none());
            });
            cx.quit();
        });
    });
}

fn two_servers(cx: &mut App) -> (Entity<ReviewView>, Arc<Log>, Arc<Log>) {
    let (one, two) = (Arc::new(Log::default()), Arc::new(Log::default()));
    let servers = vec![("one", one.clone()), ("two", two.clone())];
    (fixture_of(cx, servers, true, "a.demo"), one, two)
}

fn findings(v: &ReviewView) -> usize {
    v.lsp.document.as_ref().unwrap().findings.len()
}

#[test]
fn a_server_left_out_is_stopped_and_all_brings_it_back() {
    gpui_platform::headless().run(|cx| {
        let (view, one, two) = two_servers(cx);
        let starting = view.clone();
        once_settled(cx, &starting, move |cx| {
            view.update(cx, |v, cx| {
                assert_eq!(v.lsp_choices(), ["one", "two"]);
                assert_eq!(findings(v), 2);
                v.lsp_choose(Some("two".into()), cx);
                assert_eq!(findings(v), 1);
                assert_eq!(v.lsp_status().as_deref(), Some("LSP: two"));
                assert_eq!(v.unsaved[CHOICE], ".demo=two\n");
            });
            let out = one.clone();
            let stopped = move |_: &App| out.stops() > 0;
            until(cx, "the server left out stopped", stopped, move |cx| {
                assert_eq!((one.stops(), two.stops()), (1, 0));
                open(&view, "b.demo", cx);
                let starting = view.clone();
                once_settled(cx, &starting, move |cx| {
                    assert_eq!(one.starts(), 1, "it stays out of other files");
                    view.update(cx, |v, cx| {
                        v.lsp_choose(None, cx);
                        assert_eq!(v.unsaved[CHOICE], "");
                    });
                    let starting = view.clone();
                    once_settled(cx, &starting, move |cx| {
                        assert_eq!((one.starts(), two.starts()), (2, 1));
                        assert_eq!(findings(view.read(cx)), 2);
                        cx.quit();
                    });
                });
            });
        });
    });
}

#[test]
fn a_remembered_choice_never_starts_the_others_unless_it_is_gone() {
    gpui_platform::headless().run(|cx| {
        set_stored(".demo=two\n");
        let (kept, one, two) = two_servers(cx);
        set_stored(".demo=gone\n.other=one\n");
        let (all, first, second) = two_servers(cx);
        set_stored(".demo=two\n");
        let (chosen, gone) = (kept.clone(), all.clone());
        let started = move |cx: &App| settled(&chosen, cx) && settled(&gone, cx);
        until(cx, "the chosen servers started", started, move |cx| {
            assert_eq!((one.starts(), two.starts()), (0, 1));
            set_stored(".demo=gone\n.other=one\n");
            open(&all, "b.demo", cx);
            let reopened = all.clone();
            once_settled(cx, &reopened, move |cx| {
                assert_eq!((first.starts(), second.starts()), (1, 1));
                drop((kept, all));
                cx.quit();
            });
        });
    });
}

#[test]
fn a_single_server_leaves_nothing_to_choose() {
    gpui_platform::headless().run(|cx| {
        let view = fixture(cx, Arc::new(Log::default()), true, "a.demo");
        let starting = view.clone();
        once_settled(cx, &starting, move |cx| {
            assert!(view.read(cx).lsp_choices().is_empty());
            cx.quit();
        });
    });
}
