//! Notes from the keyboard to the prompt of an agent, against a fake folder and service.
use super::*;
use crate::ui::editor_regressions::{services_with, test_view};
use gpui::{InputPreference, Keystroke, KeystrokeEvent, WindowHandle};
use pr00fview_core::{
    domain::{
        agent::{Activity, Agent, Presence},
        terminal::{Sessions, TabState},
    },
    ports::{
        git::{
            Commit, CommitFiles, Compared, Entry, GitRead, Group, History, Proposal, Query, Sides,
            Status,
        },
        navigation::{Change, Hit},
        terminal::{SavedList, TerminalHost, Update},
    },
};
use std::sync::Mutex;

/// One changed file, `a.rs`, that a program can change again.
struct Folder {
    old: &'static str,
    /// Its name now and before.
    names: (&'static str, Option<&'static str>),
    now: Mutex<(String, String)>,
    /// The name a staged rename gave it.
    moved: Mutex<Option<&'static str>>,
}

impl Folder {
    fn new() -> Arc<Self> {
        let folder = Self {
            old: "one\ntwo\nend\n",
            names: ("a.rs", None),
            now: Mutex::default(),
            moved: Mutex::default(),
        };
        folder.write(
            "one\nTWO\nend\n",
            "@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n end\n",
        );
        Arc::new(folder)
    }

    fn write(&self, text: &str, patch: &str) {
        *self.now.lock().unwrap() = (text.into(), patch.into());
    }

    /// Whether the file differs from the last commit.
    fn changed(&self) -> bool {
        self.names.1.is_some() || self.now.lock().unwrap().0 != self.old
    }
}

impl Navigation for Folder {
    fn files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(vec![])
    }
    fn search(&self, _: &Path, _: &[PathBuf], _: &str) -> Vec<Hit> {
        vec![]
    }
    fn read(&self, _: &Path, _: &Path) -> io::Result<String> {
        Ok(self.now.lock().unwrap().0.clone())
    }
    fn changes(&self, _: &Path) -> io::Result<Vec<Change>> {
        let change = Change {
            path: self.moved.lock().unwrap().unwrap_or("a.rs").into(),
            status: 'M',
        };
        Ok(self.changed().then_some(change).into_iter().collect())
    }
    fn diff(&self, _: &Path, _: &Change) -> io::Result<String> {
        Ok(self.now.lock().unwrap().1.clone())
    }
}

impl GitRead for Folder {
    fn status(&self, _: &Path) -> io::Result<Status> {
        let moved = *self.moved.lock().unwrap();
        let old = moved.map(|_| self.names.0).or(self.names.1);
        let entry = Entry {
            group: Group::Unstaged,
            path: moved.unwrap_or(self.names.0).into(),
            old_path: old.map(PathBuf::from),
            status: 'M',
            lines: Some((1, 1)),
        };
        Ok(Status {
            entries: self.changed().then_some(entry).into_iter().collect(),
            ..Status::default()
        })
    }
    fn patch(&self, _: &Path, _: &Entry) -> io::Result<String> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn sides(&self, _: &Path, _: &Entry) -> io::Result<Option<Sides>> {
        Ok(Some(Sides {
            old: self.old.into(),
            new: None,
            modes: None,
        }))
    }
    fn committed(&self, _: &Path, _: &Path) -> io::Result<Option<String>> {
        Ok(Some(self.old.into()))
    }
    fn history(&self, _: &Path, _: &Query) -> io::Result<History> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn show(&self, _: &Path, _: &str) -> io::Result<Commit> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn commit_files(&self, _: &Path, _: &Compared) -> io::Result<CommitFiles> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn commit_patch(&self, _: &Path, _: &Compared, _: &Entry) -> io::Result<String> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn commit_sides(&self, _: &Path, _: &Compared, _: &Entry) -> io::Result<Option<Sides>> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn proposal(&self, _: &Path, _: &str, _: &str, _: usize) -> io::Result<Option<Proposal>> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[derive(Clone, Default)]
struct FakeHost {
    sent: Arc<Mutex<Vec<Command>>>,
    waiting: Arc<Mutex<Vec<Update>>>,
}

impl FakeHost {
    /// What reached a terminal since the last call.
    fn typed(&self) -> Vec<Command> {
        let sent = std::mem::take(&mut *self.sent.lock().unwrap());
        let typed = |c: &Command| matches!(c, Command::Notes { .. } | Command::Key(_));
        sent.into_iter().filter(typed).collect()
    }

    fn answer(&self, v: &mut ReviewView, update: Update, cx: &mut Context<ReviewView>) {
        self.waiting.lock().unwrap().push(update);
        v.poll_terminals(cx);
    }
}

impl TerminalHost for FakeHost {
    fn send(&self, command: Command) {
        self.sent.lock().unwrap().push(command);
    }
    fn poll(&self) -> Vec<Update> {
        std::mem::take(&mut self.waiting.lock().unwrap())
    }
}

type Script = Box<dyn FnOnce(&mut ReviewView, &mut Window, &mut Context<ReviewView>)>;

fn step(
    f: impl FnOnce(&mut ReviewView, &mut Window, &mut Context<ReviewView>) + 'static,
) -> Script {
    Box::new(f)
}

/// Runs each step on a window over `folder` and lets what it started land.
fn run(folder: Arc<Folder>, steps: Vec<Script>) {
    run_with(folder, None, steps);
}

fn run_with(folder: Arc<Folder>, store: Option<Arc<Unreadable>>, steps: Vec<Script>) {
    let ran = Arc::new(Mutex::new(0));
    let (count, total) = (ran.clone(), steps.len());
    gpui_platform::headless().run(move |cx| {
        let mut services = services_with(
            Arc::new(|_| Err(io::Error::other("unused"))),
            Arc::new(|_, _| Err("unused".into())),
            Arc::new(|_, _, _| Ok(())),
            Arc::new(|_, _| Ok(())),
        );
        services.navigation = folder.clone();
        services.git = folder;
        if let Some(store) = store {
            services.notes = store;
        }
        crate::ui::editor::bind_keys(cx);
        let open = cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| test_view(services, Path::new("/w/web"), vec![], cx))
        });
        cx.spawn(async move |cx| {
            let window: WindowHandle<ReviewView> = open.await.expect("window");
            for step in steps {
                window.update(cx, step).expect("view");
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                *count.lock().unwrap() += 1;
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert_eq!(*ran.lock().unwrap(), total, "a step failed");
}

fn press(keys: &'static str, v: &mut ReviewView, w: &mut Window, cx: &mut Context<ReviewView>) {
    let event = KeystrokeEvent {
        keystroke: Keystroke::parse(keys).expect("keystroke"),
        input_preference: InputPreference::KeyBindings,
        action: None,
        context_stack: Vec::new(),
    };
    v.intercept(&event, w, cx);
}

fn write(text: &str, v: &mut ReviewView, cx: &mut Context<ReviewView>) {
    v.notes
        .input
        .update(cx, |input, cx| input.type_text(text, cx));
}

fn web() -> Place {
    Place {
        folder: "/w/web".into(),
        source: None,
    }
}

/// The notes of the open folder: place, text, sent and outdated.
fn notes(v: &ReviewView) -> Vec<(String, String, bool, bool)> {
    let notes = v.notes.of(&web());
    let read = |n: &&Note| (location(n), n.text.clone(), n.sent, n.anchor.outdated);
    notes.iter().map(read).collect()
}

fn one(place: &str, text: &str, sent: bool, outdated: bool) -> Vec<(String, String, bool, bool)> {
    vec![(place.into(), text.into(), sent, outdated)]
}

/// Codex in another folder and Claude Code, on screen, in the one with changes.
fn open_terminals(host: &FakeHost) -> (Script, u64) {
    let mut sessions = Sessions::default();
    let [api, web] = ["/w/api", "/w/web"].map(|folder| {
        let id = sessions.create(Path::new(folder));
        let tab = sessions.get(id).unwrap().active_tab().id;
        sessions.set_state(tab, TabState::Live);
        (id, tab)
    });
    let list = SavedList {
        sessions,
        visible: None,
        close_without_asking: false,
    };
    let host = host.clone();
    let open = step(move |v, w, cx| {
        v.adopt_terminals(list, Box::new(host.clone()), cx);
        host.answer(
            v,
            Update::Link(pr00fview_core::ports::terminal::Link::Connected),
            cx,
        );
        for (tab, agent) in [(api.1, Agent::Codex), (web.1, Agent::ClaudeCode)] {
            let presence = Presence {
                agent,
                activity: Some(Activity::Done),
            };
            host.answer(v, Update::Agent(tab, Some(presence)), cx);
        }
        v.open_terminal(web.0, w, cx);
    });
    (open, web.1)
}

#[test]
fn a_note_goes_from_the_chosen_lines_to_the_prompt_and_says_what_became_of_it() {
    let folder = Folder::new();
    let host = FakeHost::default();
    let (open, tab) = open_terminals(&host);
    let (refused, left, disk) = (host.clone(), host.clone(), folder.clone());
    run(
        folder,
        vec![
            open,
            step(move |v, w, cx| {
                // Without lines chosen the key is the program's.
                press("ctrl-shift-n", v, w, cx);
                assert!(matches!(host.typed()[..], [Command::Key(_)]));

                // Nor does a click, which shows nothing chosen, take it.
                v.terminals.diff.select_from((0, 1, 1), 1);
                press("ctrl-shift-n", v, w, cx);
                assert!(matches!(host.typed()[..], [Command::Key(_)]));

                // From inside `one` to inside `TWO`, across the removed line.
                v.terminals.diff.select_from((0, 1, 1), 1);
                v.terminals.diff.select_to((0, 3, 2));
                press("ctrl-shift-n", v, w, cx);
                write("breaks X", v, cx);
                press("shift-enter", v, w, cx);
                write("see L2", v, cx);
                press("enter", v, w, cx);
                assert_eq!(host.typed(), []);
            }),
            step(|v, _, _| {
                assert_eq!(notes(v), one("a.rs:1-2", "breaks X\nsee L2", false, false));
                // It shows under its lines, and is kept.
                assert_eq!(v.terminals.diff.placed().len(), 1);
                let kept = v.services.notes.load(Path::new("/w/web")).unwrap();
                assert_eq!(kept.len(), 1);
                assert!(v.notes.unwritten.is_empty() && v.notes.writing.is_none());
            }),
            step(move |v, _, cx| {
                // Those of the folder first.
                let agents = v.note_agents(Path::new("/w/web"));
                assert_eq!(agents[0].0, tab);
                assert!(agents[0].1.starts_with("Claude Code") && agents[1].1.starts_with("Codex"));

                v.send_notes(&web(), tab, cx);
                let sent = refused.typed();
                let [Command::Notes { id, tab: to, text }] = &sent[..] else {
                    panic!("{sent:?}");
                };
                assert_eq!(*to, tab);
                assert!(
                    text.ends_with("a.rs, lines 1-2:\n```\none\nTWO\n```\nbreaks X\nsee L2"),
                    "{text}"
                );
                // One at a time.
                v.send_notes(&web(), tab, cx);
                assert_eq!(refused.typed(), []);
                let why = Err(Undelivered::Refused(Refusal::AwaitingReply));
                refused.answer(v, Update::Notes(*id, why), cx);
                assert!(!notes(v)[0].2 && v.notes.notice.is_some());
            }),
            step(move |v, w, cx| {
                v.send_notes(&web(), tab, cx);
                left.answer(v, Update::Notes(2, Ok(())), cx);
                assert!(notes(v)[0].2 && v.notes.notice.is_none());
                // Nothing is left to send.
                left.typed();
                v.send_notes(&web(), tab, cx);
                assert_eq!(left.typed(), []);

                // Another text has not been sent.
                let id = v.notes.of(&web())[0].id;
                v.edit_note(web(), id, w, cx);
                write(".", v, cx);
                press("enter", v, w, cx);
                assert!(!notes(v)[0].2);
            }),
            step(move |v, _, cx| {
                disk.write(
                    "new\none\nTWO\nend\n",
                    "@@ -1,3 +1,4 @@\n+new\n one\n-two\n+TWO\n end\n",
                );
                v.load_terminal_diff(cx);
                disk.write("new\none\nTWO\nend\n", "@@ -1 +1 @@\n+new\n");
            }),
            step(|v, _, _| {
                let seen = notes(v);
                assert_eq!((&*seen[0].0, seen[0].3), ("a.rs:2-3", false));
            }),
        ],
    );
}

#[test]
fn a_note_whose_lines_were_edited_is_outdated_and_one_on_removed_lines_stays() {
    let folder = Folder::new();
    let host = FakeHost::default();
    let (open, _) = open_terminals(&host);
    let disk = folder.clone();
    let note = |line: usize, text: &'static str| {
        step(move |v, w, cx| {
            v.terminals.diff.select_from((0, line, 0), 1);
            v.terminals.diff.select_to((0, line, 1));
            press("ctrl-shift-n", v, w, cx);
            write(text, v, cx);
            press("enter", v, w, cx);
        })
    };
    run(
        folder,
        vec![
            open,
            note(2, "old"),
            note(3, "new"),
            step(move |v, _, cx| {
                assert_eq!(v.terminals.diff.placed().len(), 2);
                disk.write(
                    "one\nother\nend\n",
                    "@@ -1,3 +1,3 @@\n one\n-two\n+other\n end\n",
                );
                v.load_terminal_diff(cx);
            }),
            step(|v, w, cx| {
                let states: Vec<_> = notes(v).into_iter().map(|n| (n.1, n.3)).collect();
                assert_eq!(states, [("old".into(), false), ("new".into(), true)]);
                assert_eq!(v.terminals.diff.placed().len(), 1);

                // Escape keeps nothing, and the lines of a diff from before are refused.
                v.terminals.diff.select_from((0, 3, 0), 1);
                v.start_note(false, w, cx);
                write("x", v, cx);
                press("escape", v, w, cx);
                assert!(v.notes.writing.is_none() && notes(v).len() == 2);
            }),
        ],
    );
}

#[test]
fn lines_that_changed_since_they_were_chosen_take_no_note_and_the_text_waits() {
    let folder = Folder::new();
    let host = FakeHost::default();
    let (open, _) = open_terminals(&host);
    let disk = folder.clone();
    run(
        folder,
        vec![
            open,
            step(move |v, w, cx| {
                v.terminals.diff.select_from((0, 3, 0), 1);
                v.start_note(false, w, cx);
                write("why", v, cx);
                disk.write("one\nother\nend\n", "");
                press("enter", v, w, cx);
            }),
            step(|v, w, cx| {
                assert_eq!(notes(v), []);
                assert!(v.notes.notice.is_some());
                v.terminals.diff.select_from((0, 4, 0), 1);
                v.start_note(false, w, cx);
                assert_eq!(v.notes.input.read(cx).text(), "why");
                press("enter", v, w, cx);
            }),
            step(|v, _, _| assert_eq!(notes(v), one("a.rs:3", "why", false, false))),
        ],
    );
}

#[test]
fn a_comparison_takes_notes_that_the_diff_beside_the_terminal_shows_too() {
    let folder = Folder::new();
    let host = FakeHost::default();
    let (open, _) = open_terminals(&host);
    run(
        folder,
        vec![
            step(|v, _, cx| {
                v.nav.panel = Some(crate::ui::navigation::Panel::Git);
                v.open_git(cx);
            }),
            step(|v, w, cx| {
                v.git_select(0, 4..8, cx);
                v.start_git_note(0, w, cx);
                write("here", v, cx);
                press("enter", v, w, cx);
            }),
            step(|v, _, _| assert_eq!(notes(v), one("a.rs:2", "here", false, false))),
            open,
            step(|v, _, _| assert_eq!(v.terminals.diff.placed().len(), 1)),
        ],
    );
}

#[test]
fn the_box_closes_when_its_file_is_committed_and_stays_while_it_has_changes() {
    let host = FakeHost::default();
    let (open, _) = open_terminals(&host);
    let folder = Folder::new();
    let (edited, committed) = (folder.clone(), folder.clone());
    run(
        folder,
        vec![
            open,
            step(move |v, w, cx| {
                v.terminals.diff.select_from((0, 3, 0), 1);
                v.start_note(false, w, cx);
                write("why", v, cx);
                edited.write(
                    "one\nTWO\nEND\n",
                    "@@ -1,3 +1,3 @@\n one\n-two\n-end\n+TWO\n+END\n",
                );
                v.load_terminal_diff(cx);
            }),
            step(move |v, w, cx| {
                assert!(v.notes.writing.is_some());
                assert!(v.notes.input.focus_handle(cx).is_focused(w));
                committed.write("one\ntwo\nend\n", "");
                v.load_terminal_diff(cx);
            }),
            step(|v, w, cx| {
                assert!(v.notes.writing.is_none());
                assert_eq!(notes(v), []);
                // The keyboard goes back to the terminal when the window is drawn.
                v.leave_closed_box(w, cx);
                assert!(v.terminals.focus.is_focused(w) && !v.terminals.diff.shows_selection());
                assert!(!v.notes.input.focus_handle(cx).is_focused(w));
            }),
        ],
    );

    let folder = Folder::new();
    let committed = folder.clone();
    run(
        folder,
        vec![
            step(|v, _, cx| {
                v.nav.panel = Some(crate::ui::navigation::Panel::Git);
                v.open_git(cx);
            }),
            step(move |v, w, cx| {
                v.git_select(0, 4..8, cx);
                v.start_git_note(0, w, cx);
                assert!(v.notes.writing.is_some());
                committed.write("one\ntwo\nend\n", "");
                v.load_changes(cx);
            }),
            step(|v, _, _| assert!(v.notes.writing.is_none())),
        ],
    );
}

#[test]
fn the_box_stays_with_its_text_when_its_file_is_renamed() {
    // From the panel of the terminal and from that of Git.
    for terminal in [true, false] {
        let host = FakeHost::default();
        let folder = Folder::new();
        let (renamed, committed) = (folder.clone(), folder.clone());
        let look = move |v: &mut ReviewView, cx: &mut Context<ReviewView>| match terminal {
            true => v.load_terminal_diff(cx),
            false => v.load_changes(cx),
        };
        let open = match terminal {
            true => open_terminals(&host).0,
            false => step(|v, _, cx| {
                v.nav.panel = Some(crate::ui::navigation::Panel::Git);
                v.open_git(cx);
            }),
        };
        run(
            folder,
            vec![
                open,
                step(move |v, w, cx| {
                    if terminal {
                        v.terminals.diff.select_from((0, 3, 0), 1);
                        v.start_note(false, w, cx);
                    } else {
                        v.git_select(0, 4..8, cx);
                        v.start_git_note(0, w, cx);
                    }
                    write("why", v, cx);
                    *renamed.moved.lock().unwrap() = Some("b.rs");
                    look(v, cx);
                }),
                step(move |v, _, cx| {
                    let writing = v.notes.writing.as_ref().expect("the box");
                    assert!(
                        matches!(&writing.subject, Subject::New { file, .. } if file == "b.rs")
                    );
                    assert_eq!(v.notes.input.read(cx).text(), "why");
                    committed.write("one\ntwo\nend\n", "");
                    look(v, cx);
                }),
                step(|v, _, _| assert!(v.notes.writing.is_none())),
            ],
        );
    }
}

#[test]
fn a_renamed_dotenv_is_covered_in_its_notes_as_in_the_comparison() {
    let folder = Folder {
        old: "TOKEN=s3cret\n",
        names: ("env.sample", Some(".env")),
        now: Mutex::new(("TOKEN=s3cret\n".into(), String::new())),
        moved: Mutex::default(),
    };
    run(
        Arc::new(folder),
        vec![
            step(|v, _, cx| {
                v.nav.panel = Some(crate::ui::navigation::Panel::Git);
                v.open_git(cx);
            }),
            step(|v, w, cx| {
                v.git_select(0, 0..3, cx);
                v.start_git_note(0, w, cx);
                write("why", v, cx);
                press("enter", v, w, cx);
            }),
            step(|v, _, _| {
                let sent = message(Path::new("/w/web"), &v.notes.of(&web()));
                assert!(sent.contains("TOKEN=******"), "{sent}");
            }),
        ],
    );
}

/// Notes that cannot be read the first time.
#[derive(Default)]
struct Unreadable {
    reads: Mutex<u32>,
    saved: Mutex<Vec<Note>>,
}

impl pr00fview_core::ports::notes::Notes for Unreadable {
    fn load(&self, _: &Path) -> io::Result<Vec<Note>> {
        let mut reads = self.reads.lock().unwrap();
        *reads += 1;
        match *reads {
            1 => Err(io::ErrorKind::PermissionDenied.into()),
            _ => Ok(vec![Note {
                id: 1,
                source: None,
                anchor: Anchor::place(
                    "a.rs",
                    false,
                    &Pick {
                        side: Side::New,
                        first: 1,
                        lines: vec!["one".into()],
                    },
                    "one\n",
                )
                .unwrap(),
                text: "kept".into(),
                sent: false,
            }]),
        }
    }

    fn save(&self, _: &Path, notes: &[Note]) -> io::Result<()> {
        *self.saved.lock().unwrap() = notes.to_vec();
        Ok(())
    }
}

#[test]
fn notes_that_could_not_be_read_are_read_again_and_never_written_over() {
    let host = FakeHost::default();
    let (open, _) = open_terminals(&host);
    let store = Arc::new(Unreadable::default());
    let kept = store.clone();
    run_with(
        Folder::new(),
        Some(store.clone()),
        vec![
            open,
            step(move |v, w, cx| {
                assert!(v.notes.notice.is_some());
                v.terminals.diff.select_from((0, 3, 0), 1);
                v.start_note(false, w, cx);
                write("new", v, cx);
                press("enter", v, w, cx);
                // Still being read: the text waits.
                assert!(kept.saved.lock().unwrap().is_empty());
                assert_eq!(v.notes.input.read(cx).text(), "new");
            }),
            step(|v, w, cx| press("enter", v, w, cx)),
        ],
    );
    let saved = store.saved.lock().unwrap();
    let texts: Vec<_> = saved.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(texts, ["kept", "new"]);
}

#[test]
fn text_in_the_box_is_not_dropped_by_pressing_edit_on_a_note() {
    let host = FakeHost::default();
    let (open, _) = open_terminals(&host);
    run(
        Folder::new(),
        vec![
            open,
            step(|v, w, cx| {
                v.terminals.diff.select_from((0, 3, 0), 1);
                v.start_note(false, w, cx);
                write("first", v, cx);
                press("enter", v, w, cx);
            }),
            step(|v, w, cx| {
                let text = |v: &ReviewView, cx: &App| v.notes.input.read(cx).text().to_owned();
                let id = v.notes.of(&web())[0].id;
                v.terminals.diff.select_from((0, 1, 0), 1);
                v.start_note(false, w, cx);
                write("second", v, cx);
                v.edit_note(web(), id, w, cx);
                assert_eq!(text(v, cx), "second");
                assert!(v.notes.notice.is_some());
                press("escape", v, w, cx);

                // Nor does another note drop the changes to one.
                v.edit_note(web(), id, w, cx);
                write("!", v, cx);
                v.terminals.diff.select_from((0, 1, 0), 1);
                v.start_note(false, w, cx);
                assert_eq!(text(v, cx), "first!");
                assert!(matches!(
                    v.notes.writing.as_ref().unwrap().subject,
                    Subject::Edit(_)
                ));
            }),
        ],
    );
}
