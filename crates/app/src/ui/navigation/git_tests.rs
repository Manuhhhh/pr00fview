//! The comparison of the Git panel: which change it shows, how the list follows it, and how
//! the working side shares the draft of the editor. Repository and disk are faked.
use super::super::settings::GitTab;
use super::search_tests::wait_for;
use super::*;
use crate::ui::editor_regressions::plain_view;
use crate::ui::theme::ink;
use crate::ui::windows::WindowRef;
use pr00fview_core::domain::{
    feedback::{Check, CheckState, Checks, Comment, Discussion, Thread},
    terminal::Sessions,
};
use pr00fview_core::ports::git::{
    Block, Commit, CommitFiles, Compared, Entry, GitRead, GitWrite, Group, History, Proposal,
    Query, Revision, Sides, Status, Upstream, WriteError,
};
use pr00fview_core::ports::navigation::{Change, Hit, Navigation};
use pr00fview_core::ports::pull_request::{
    Listing, NewPull, PrError, PrFilter, PullRequest, PullRequests, Repository,
};
use pr00fview_core::ports::terminal::{Command, SavedList, TerminalHost, Update};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    rc::Rc,
    sync::{Arc, Mutex},
};

/// Old and new of each change; no new side for a working file.
type SideTexts = BTreeMap<(Group, &'static str), (String, Option<String>)>;

/// Line numbers of each row: the old one, then the new one.
type Pairs = Vec<(Option<usize>, Option<usize>)>;

/// The listed changes, the text each one compares from and the working files.
#[derive(Default)]
struct Fake {
    checks: Mutex<Checks>,
    discussion: Mutex<Discussion>,
    changes: Mutex<Vec<(Group, &'static str, char)>>,
    sides: Mutex<SideTexts>,
    disk: Mutex<HashMap<PathBuf, String>>,
    /// The writes asked for, and whether the next commit is refused.
    writes: Mutex<Vec<String>>,
    refuse: Mutex<bool>,
    /// Commits of the branch the remote lacks, and the answer of the next push.
    ahead: Mutex<u32>,
    offline: Mutex<bool>,
    /// Holds a commit until released, as with a slow hook or a signing prompt.
    hold: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    /// The commits of the branch, newest first.
    log: Mutex<Vec<Commit>>,
    /// How many times the status was asked for.
    reads: Mutex<u32>,
    /// The branch checked out; empty for `main`.
    branch: Mutex<String>,
}

impl GitWrite for Fake {
    fn stage(&self, _: &Path, _: &Status, entries: &[Entry]) -> Result<(), WriteError> {
        for entry in entries {
            let path = entry.path.display();
            self.writes.lock().unwrap().push(format!("stage {path}"));
        }
        let mut changes = self.changes.lock().unwrap();
        for change in changes.iter_mut() {
            if entries.iter().any(|e| e.path == Path::new(change.1)) {
                change.0 = Group::Staged;
            }
        }
        Ok(())
    }

    fn unstage(&self, _: &Path, _: &Status, _: &[Entry]) -> Result<(), WriteError> {
        Ok(())
    }

    fn stage_block(
        &self,
        _: &Path,
        _: &Status,
        entry: &Entry,
        block: &Block,
    ) -> Result<(), WriteError> {
        self.moved("stage", entry, block);
        Ok(())
    }

    fn unstage_block(
        &self,
        _: &Path,
        _: &Status,
        entry: &Entry,
        block: &Block,
    ) -> Result<(), WriteError> {
        self.moved("unstage", entry, block);
        Ok(())
    }

    fn publish(&self, _: &Path, seen: &Status) -> Result<(), WriteError> {
        if *self.offline.lock().unwrap() {
            return Err(WriteError::Unconfirmed("offline".into()));
        }
        let head = seen.revision.head.clone().unwrap_or_default();
        self.writes.lock().unwrap().push(format!("publish {head}"));
        *self.ahead.lock().unwrap() = 0;
        Ok(())
    }

    fn commit(&self, _: &Path, _: &Status, message: &str) -> Result<String, WriteError> {
        if let Some(released) = self.hold.lock().unwrap().take() {
            released
                .recv_timeout(Duration::from_secs(10))
                .expect("the commit was released");
        }
        if *self.refuse.lock().unwrap() {
            return Err(WriteError::Changed);
        }
        self.writes
            .lock()
            .unwrap()
            .push(format!("commit {message}"));
        self.changes.lock().unwrap().clear();
        *self.ahead.lock().unwrap() = 1;
        Ok("0123456789abcdef".into())
    }

    fn create_branch(&self, _: &Path, _: &Status, name: &str) -> Result<(), WriteError> {
        self.writes.lock().unwrap().push(format!("branch {name}"));
        *self.branch.lock().unwrap() = name.into();
        Ok(())
    }

    fn fetch(&self, _: &Path, _: &str, branch: &str) -> Result<(), WriteError> {
        self.writes.lock().unwrap().push(format!("fetch {branch}"));
        Ok(())
    }

    fn remote_head(&self, _: &Path, _: &str, branch: &str) -> Result<Option<String>, WriteError> {
        Ok((branch == "main").then(|| "base".into()))
    }
}

impl Fake {
    fn moved(&self, how: &str, entry: &Entry, block: &Block) {
        let (path, run) = (entry.path.display(), &block.run);
        let line = format!("{how} {path} {:?} {:?}", run.old, run.new);
        self.writes.lock().unwrap().push(line);
    }

    fn branch(&self) -> String {
        match self.branch.lock().unwrap().as_str() {
            "" => "main".into(),
            name => name.into(),
        }
    }

    fn change(&self, group: Group, path: &'static str, old: &str, new: Option<&str>) {
        self.changes.lock().unwrap().push((group, path, 'M'));
        self.sides
            .lock()
            .unwrap()
            .insert((group, path), (old.into(), new.map(str::to_owned)));
    }

    fn write(&self, path: &str, text: &str) {
        let path = PathBuf::from(path);
        self.disk.lock().unwrap().insert(path, text.into());
    }
}

impl GitRead for Fake {
    fn status(&self, _: &Path) -> io::Result<Status> {
        *self.reads.lock().unwrap() += 1;
        let changes = self.changes.lock().unwrap();
        Ok(Status {
            branch: Some(self.branch()),
            entries: changes
                .iter()
                .map(|&(group, path, status)| Entry {
                    group,
                    path: path.into(),
                    old_path: None,
                    status,
                    lines: Some((1, 1)),
                })
                .collect(),
            revision: Revision {
                head: Some("0123456789abcdef".into()),
                ..Revision::default()
            },
            upstream: Some(Upstream {
                remote: "origin".into(),
                branch: "main".into(),
                ahead: Some(*self.ahead.lock().unwrap()),
                web: None,
            }),
            ..Status::default()
        })
    }

    fn patch(&self, _: &Path, _: &Entry) -> io::Result<String> {
        Ok("diff --git a/x b/x\n".into())
    }

    fn sides(&self, _: &Path, entry: &Entry) -> io::Result<Option<Sides>> {
        let sides = self.sides.lock().unwrap();
        let found = sides
            .iter()
            .find(|((group, path), _)| *group == entry.group && Path::new(path) == entry.path);
        Ok(found.map(|(_, (old, new))| Sides {
            old: old.clone(),
            new: new.clone(),
            modes: None,
        }))
    }

    fn history(&self, _: &Path, query: &Query) -> io::Result<History> {
        let log = self.log.lock().unwrap();
        let found: Vec<Commit> = log
            .iter()
            .filter(|c| c.subject.contains(&query.text))
            .cloned()
            .collect();
        let end = (query.skip + query.limit).min(found.len());
        Ok(History {
            branch: Some("main".into()),
            tip: log.first().map(|c| c.sha.clone()),
            commits: found[query.skip.min(end)..end].to_vec(),
            more: end < found.len(),
        })
    }

    fn show(&self, _: &Path, sha: &str) -> io::Result<Commit> {
        let log = self.log.lock().unwrap();
        let found = log.iter().find(|c| c.sha == sha);
        found.cloned().ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    /// Every commit changes one file, named after the parent it is compared with.
    fn commit_files(&self, _: &Path, compared: &Compared) -> io::Result<CommitFiles> {
        let parent = compared.parent.as_deref().unwrap_or("nothing");
        Ok(CommitFiles {
            entries: [format!("from-{parent}.rs"), "a.rs".into()]
                .map(|path| Entry {
                    group: Group::Committed,
                    path: path.into(),
                    old_path: None,
                    status: 'M',
                    lines: Some((1, 1)),
                })
                .into(),
            outside: 0,
        })
    }

    fn commit_patch(&self, _: &Path, _: &Compared, _: &Entry) -> io::Result<String> {
        Ok(String::new())
    }

    fn commit_sides(&self, _: &Path, compared: &Compared, _: &Entry) -> io::Result<Option<Sides>> {
        Ok(Some(Sides {
            old: "before\n".into(),
            new: Some(format!("{}\n", compared.sha)),
            modes: None,
        }))
    }

    fn proposal(&self, _: &Path, _: &str, head: &str, _: usize) -> io::Result<Option<Proposal>> {
        Ok(Some(Proposal {
            head: Commit {
                sha: head.into(),
                ..Commit::default()
            },
            merge_base: "fork".into(),
            base_sha: "base".into(),
            commits: ["add the thing", "test the thing"]
                .map(|subject| Commit {
                    subject: subject.into(),
                    ..Commit::default()
                })
                .into(),
            more: false,
        }))
    }
}

impl PullRequests for Fake {
    fn repository(&self, _: &Path) -> Result<Repository, PrError> {
        Ok(Repository {
            remote: "origin".into(),
            slug: "o/r".into(),
        })
    }

    fn default_branch(&self, _: &Path, _: &Repository) -> Result<String, PrError> {
        Ok("main".into())
    }

    fn list(
        &self,
        _: &Path,
        _: &Repository,
        filter: PrFilter,
        limit: usize,
    ) -> Result<Listing, PrError> {
        if *self.offline.lock().unwrap() {
            return Err(PrError::SignedOut);
        }
        let head = Some(self.discussion.lock().unwrap().commit.clone());
        let of = |n: u64| PullRequest {
            number: n,
            title: format!("{filter:?} {n}"),
            head_sha: head.clone().filter(|sha| !sha.is_empty()),
            ..PullRequest::default()
        };
        Ok(Listing {
            pulls: (0..limit.min(40) as u64).map(of).collect(),
            more: limit < 40,
        })
    }

    fn find_open(
        &self,
        _: &Path,
        _: &Repository,
        _: &str,
        _: &str,
    ) -> Result<Option<PullRequest>, PrError> {
        Ok(None)
    }

    fn create(&self, _: &Path, _: &Repository, new: &NewPull) -> Result<PullRequest, PrError> {
        if *self.refuse.lock().unwrap() {
            return Err(PrError::Failed("no".into()));
        }
        let call = format!("create {} {} {}", new.head, new.base, new.title);
        self.writes.lock().unwrap().push(call);
        Ok(PullRequest {
            number: 5,
            title: new.title.clone(),
            url: "https://github.com/o/r/pull/5".into(),
            ..PullRequest::default()
        })
    }

    fn checks(&self, _: &Path, _: &Repository, _: u64) -> Result<Checks, PrError> {
        if *self.offline.lock().unwrap() {
            return Err(PrError::SignedOut);
        }
        Ok(self.checks.lock().unwrap().clone())
    }

    fn discussion(&self, _: &Path, _: &Repository, _: u64) -> Result<Discussion, PrError> {
        if *self.offline.lock().unwrap() {
            return Err(PrError::SignedOut);
        }
        Ok(self.discussion.lock().unwrap().clone())
    }
}

impl Navigation for Fake {
    fn files(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(vec![])
    }
    fn read(&self, _: &Path, path: &Path) -> io::Result<String> {
        let disk = self.disk.lock().unwrap();
        disk.get(path)
            .cloned()
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }
    fn search(&self, _: &Path, _: &[PathBuf], _: &str) -> Vec<Hit> {
        vec![]
    }
    fn changes(&self, _: &Path) -> io::Result<Vec<Change>> {
        Ok(vec![])
    }
    fn diff(&self, _: &Path, _: &Change) -> io::Result<String> {
        Ok(String::new())
    }
    fn init(&self, _: &Path) -> io::Result<()> {
        Ok(())
    }
}

const ROOT: &str = "git-workspace";

type Step = Box<dyn FnOnce(&mut ReviewView, &mut Context<ReviewView>)>;

fn step(f: impl FnOnce(&mut ReviewView, &mut Context<ReviewView>) + 'static) -> Step {
    Box::new(f)
}

/// Runs each step, lets what it started land, and records what `read` sees after it.
fn run<T: 'static>(fake: Arc<Fake>, read: fn(&ReviewView, &App) -> T, steps: Vec<Step>) -> Vec<T> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let report = seen.clone();
    gpui_platform::headless().run(move |cx| {
        let view = cx.new(|cx| {
            let mut v = plain_view(&PathBuf::from(ROOT), "", cx);
            let services = Arc::get_mut(&mut v.services).unwrap();
            services.git = fake.clone();
            services.git_write = fake.clone();
            services.pulls = fake.clone();
            services.navigation = fake.clone();
            let disk = fake.clone();
            services.save = Arc::new(move |root, path, before, edited| {
                let relative = path.strip_prefix(root.unwrap()).unwrap();
                let mut files = disk.disk.lock().unwrap();
                assert_eq!(files[relative], before);
                files.insert(relative.into(), edited.into());
                Ok(())
            });
            v
        });
        cx.spawn(async move |cx| {
            let timers = cx.background_executor().clone();
            for step in steps {
                view.update(cx, step);
                timers.timer(Duration::from_millis(400)).await;
                view.update(cx, |v, cx| report.borrow_mut().push(read(v, cx)));
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    seen.take()
}

fn open_panel() -> Step {
    step(|v, cx| {
        v.nav.panel = Some(Panel::Git);
        v.open_git(cx);
    })
}

/// The marked change, or `-` with the code on screen.
fn marked(v: &ReviewView, _: &App) -> String {
    match &v.nav.git.selected {
        Some((group, path)) if v.git_view_shown() => format!("{group:?} {}", path.display()),
        _ => "-".into(),
    }
}

/// The draft, if any: its file, text and cursor line.
fn draft(v: &ReviewView, cx: &App) -> (String, String, usize) {
    v.editor.as_ref().map_or_else(Default::default, |d| {
        let editor = d.editor.read(cx);
        let file = d.path.strip_prefix(ROOT).unwrap().display().to_string();
        (file, editor.text().to_owned(), editor.line())
    })
}

fn edit(
    v: &mut ReviewView,
    cx: &mut Context<ReviewView>,
    f: impl FnOnce(&mut Editor, &mut Context<Editor>),
) {
    let editor = v.editor.as_ref().unwrap().editor.clone();
    editor.update(cx, f);
}

/// `n` numbered lines, with the ones in `changed` rewritten.
fn text(n: usize, changed: &[usize]) -> String {
    (0..n)
        .map(|i| match changed.contains(&i) {
            true => format!("changed {i}\n"),
            false => format!("line {i}\n"),
        })
        .collect()
}

fn two_working_files() -> Arc<Fake> {
    let fake = Arc::new(Fake::default());
    for path in ["a.rs", "b.rs"] {
        fake.change(Group::Unstaged, path, &text(60, &[]), None);
        fake.write(path, &text(60, &[30]));
    }
    fake
}

#[test]
fn a_commit_never_runs_on_the_open_worktree_while_another_one_is_shown() {
    fn read(v: &ReviewView, _: &App) -> bool {
        v.nav.git.committed.is_some()
    }
    let fake = Arc::new(Fake::default());
    fake.change(Group::Staged, "a.rs", "1\n", Some("2\n"));
    let seen = run(
        fake,
        read,
        vec![
            open_panel(),
            step(|v, cx| {
                let tree = |folder: &str| pr00fview_core::ports::worktree::Worktree {
                    folder: folder.into(),
                    ..Default::default()
                };
                v.selector.trees = vec![tree(ROOT), tree("/w/feat")];
                v.selector.here = Some(0);
                v.add_terminal_in(Path::new("/w/feat"), cx);
                // Set again: showing a terminal reads the trees, and this fake has none.
                v.selector.trees = vec![tree(ROOT), tree("/w/feat")];
                v.selector.here = Some(0);
                v.nav
                    .field(Field::Commit)
                    .clone()
                    .update(cx, |input, cx| input.type_text("fix", cx));
                v.commit_staged(cx);
            }),
        ],
    );
    assert_eq!(seen, [false, false]);
}

#[test]
fn the_git_panel_opens_the_last_selected_change_or_the_first_one() {
    let fake = Arc::new(Fake::default());
    fake.change(Group::Staged, "a.rs", "1\n", Some("2\n"));
    fake.change(Group::Unstaged, "b.rs", "1\n", None);
    fake.write("b.rs", "2\n");
    let gone = fake.clone();
    let seen = run(
        fake,
        marked,
        vec![
            open_panel(),
            step(|v, cx| v.open_change(1, cx)),
            step(|v, _| v.nav.panel = None),
            open_panel(),
            step(move |v, cx| {
                gone.changes.lock().unwrap().pop();
                v.load_changes(cx)
            }),
            step(|v, cx| v.close_git_view(cx)),
            // Reading again never reopens what the user closed.
            step(|v, cx| v.load_changes(cx)),
        ],
    );
    assert_eq!(
        seen,
        [
            "Staged a.rs",
            "Unstaged b.rs",
            "-",
            "Unstaged b.rs",
            "Staged a.rs",
            "-",
            "-"
        ]
    );
}

#[test]
fn the_list_marks_the_file_in_view_and_a_row_scrolls_to_its_file() {
    fn read(v: &ReviewView, cx: &App) -> (String, bool) {
        let at_top = v.nav.git.view.as_ref().and_then(|view| {
            let at = view.position(v.nav.git.selected.as_ref()?)?;
            Some(view.offset() == view.top(at))
        });
        (marked(v, cx), at_top == Some(true))
    }
    let seen = run(
        two_working_files(),
        read,
        vec![
            open_panel(),
            // The second file scrolls under the top edge.
            step(|v, cx| {
                let view = v.nav.git.view.as_ref().unwrap();
                let y = view.top(1) + 5.;
                view.scroll.set_offset(gpui::point(px(0.), px(-y)));
                v.git_scrolled(cx);
            }),
            step(|v, cx| v.open_change(0, cx)),
            step(|v, cx| v.open_change(1, cx)),
        ],
    );
    assert_eq!(
        seen,
        [
            ("Unstaged a.rs".into(), true),
            ("Unstaged b.rs".into(), false),
            ("Unstaged a.rs".into(), true),
            ("Unstaged b.rs".into(), true),
        ]
    );
}

#[test]
fn open_file_lands_on_the_change_on_screen_or_the_closest_line_left() {
    let fake = Arc::new(Fake::default());
    // Line 20 was removed: the line that took its place is the closest one.
    let without: String = text(60, &[]).replace("line 20\n", "");
    fake.change(Group::Unstaged, "a.rs", &text(60, &[]), None);
    fake.write("a.rs", &without);
    // The index changed line 30; the working file has five more lines above it.
    fake.change(
        Group::Staged,
        "b.rs",
        &text(60, &[]),
        Some(&text(60, &[30])),
    );
    fake.write("b.rs", &("new\n".repeat(5) + &text(60, &[30])));
    let seen = run(
        fake,
        draft,
        vec![
            open_panel(),
            step(|v, cx| v.git_open_file(0, cx)),
            open_panel(),
            step(|v, cx| v.git_open_file(1, cx)),
        ],
    );
    assert_eq!((seen[1].0.as_str(), seen[1].2), ("a.rs", 20));
    assert_eq!((seen[3].0.as_str(), seen[3].2), ("b.rs", 35));
}

#[test]
fn the_working_side_is_the_draft_and_saving_writes_it_byte_for_byte() {
    let fake = Arc::new(Fake::default());
    fake.change(Group::Unstaged, "a.rs", "one\r\ntwo\r\nthree\r\n", None);
    fake.write("a.rs", "one\r\nTWO\r\nthree\r\n");
    let disk = fake.clone();
    fn read(v: &ReviewView, cx: &App) -> (bool, String, Pairs) {
        let rows = v
            .nav
            .git
            .view
            .as_ref()
            .and_then(|view| match &view.sections[0].body {
                git::Body::Text(text) => Some(text.rows.iter().map(|r| (r.old, r.new)).collect()),
                _ => None,
            });
        (
            v.git_edits_draft(),
            draft(v, cx).1,
            rows.unwrap_or_default(),
        )
    }
    let seen = run(
        fake,
        read,
        vec![
            open_panel(),
            // Pasting two lines, then deleting one and taking that back.
            step(|v, cx| {
                edit(v, cx, |e, cx| {
                    e.cursor_to(1, cx);
                    e.type_text("new\r\nmore\r\n", cx);
                })
            }),
            step(|v, cx| {
                edit(v, cx, |e, cx| {
                    let start = e.text().find("more").unwrap();
                    e.select_range(start..start + "more\r\n".len(), cx);
                    e.type_text("", cx);
                })
            }),
            step(|v, cx| {
                edit(v, cx, |e, cx| {
                    e.undo(cx);
                })
            }),
            step(|v, cx| v.save(cx)),
        ],
    );
    let written = "one\r\nnew\r\nmore\r\nTWO\r\nthree\r\n";
    assert!(seen[0].0, "the draft is editable inside the comparison");
    assert_eq!(seen[1].1, written);
    assert_eq!(seen[2].1, "one\r\nnew\r\nTWO\r\nthree\r\n");
    assert_eq!(seen[3].1, written);
    // Rows follow the draft: two added lines, the changed one and the empty last line.
    assert_eq!(
        seen[3].2,
        [
            (Some(0), Some(0)),
            (Some(1), Some(1)),
            (None, Some(2)),
            (None, Some(3)),
            (Some(2), Some(4)),
            (Some(3), Some(5)),
        ]
    );
    // What alignment shows never reaches the file.
    assert_eq!(
        disk.disk.lock().unwrap()[Path::new("a.rs")].as_bytes(),
        written.as_bytes()
    );
}

#[test]
fn sides_from_the_index_cannot_be_edited() {
    let fake = Arc::new(Fake::default());
    fake.change(Group::Staged, "a.rs", "1\n", Some("2\n"));
    fn read(v: &ReviewView, cx: &App) -> (bool, String) {
        let text = v
            .nav
            .git
            .view
            .as_ref()
            .and_then(|view| match &view.sections[0].body {
                git::Body::Text(text) => Some(text.editor.read(cx).text().to_owned()),
                _ => None,
            });
        (v.git_edits_draft(), text.unwrap_or_default())
    }
    let seen = run(
        fake,
        read,
        vec![
            open_panel(),
            step(|v, cx| {
                let view = v.nav.git.view.as_ref().unwrap();
                let git::Body::Text(text) = &view.sections[0].body else {
                    panic!("a text comparison");
                };
                text.editor.clone().update(cx, |e, cx| e.type_text("x", cx));
            }),
        ],
    );
    assert_eq!(seen[1], (false, "2\n".into()));
}

#[test]
fn editing_another_file_never_drops_a_modified_draft_without_asking() {
    fn read(v: &ReviewView, cx: &App) -> (bool, String, String, bool) {
        let (file, text, _) = draft(v, cx);
        let asking = matches!(v.discard, Some(Pending::Compare(_)));
        (asking, file, text[..2].to_owned(), v.git_edits_draft())
    }
    let type_x = || step(|v, cx| edit(v, cx, |e, cx| e.type_text("x ", cx)));
    let seen = run(
        two_working_files(),
        read,
        vec![
            open_panel(),
            type_x(),
            step(|v, cx| v.open_change(1, cx)),
            step(|v, cx| {
                v.discard = None;
                cx.notify();
            }),
            step(|v, cx| v.open_change(1, cx)),
            step(|v, cx| v.confirm_discard(cx)),
            // A clean draft changes file without a question.
            step(|v, cx| v.open_change(0, cx)),
        ],
    );
    assert_eq!(seen[2], (true, "a.rs".into(), "x ".into(), false));
    // Cancelled: the draft stays.
    assert_eq!(seen[3].1, "a.rs");
    assert_eq!(seen[3].2, "x ");
    assert_eq!(seen[5], (false, "b.rs".into(), "li".into(), true));
    assert_eq!(seen[6], (false, "a.rs".into(), "li".into(), true));
}

#[test]
fn coming_back_from_a_terminal_reads_external_edits_and_keeps_a_draft() {
    let fake = Arc::new(Fake::default());
    fake.change(Group::Unstaged, "a.rs", "1\n", None);
    fake.write("a.rs", "2\n");
    let (first, second) = (fake.clone(), fake.clone());
    let away = |disk: Arc<Fake>, text: &'static str| {
        step(move |v, cx| {
            v.terminals.shown = true;
            disk.write("a.rs", text);
            v.leave_terminal(cx);
        })
    };
    fn read(v: &ReviewView, cx: &App) -> (String, String, bool) {
        let compared = v
            .nav
            .git
            .view
            .as_ref()
            .and_then(|view| match &view.sections[0].body {
                git::Body::Text(text) => Some(text.rows.len().to_string()),
                _ => None,
            });
        (
            draft(v, cx).1,
            compared.unwrap_or_default(),
            v.git_edits_draft(),
        )
    }
    let seen = run(
        fake,
        read,
        vec![
            open_panel(),
            away(first, "2\n3\n"),
            step(|v, cx| edit(v, cx, |e, cx| e.type_text("x", cx))),
            away(second, "4\n"),
        ],
    );
    assert_eq!(seen[1], ("2\n3\n".into(), "3".into(), true));
    assert_eq!((seen[3].0.as_str(), seen[3].2), ("x2\n3\n", true));
}

/// The text the read-only side of the first section holds, or `patch`.
fn first_side(v: &ReviewView, cx: &App) -> String {
    let view = v.nav.git.view.as_ref();
    match view.map(|view| &view.sections[0].body) {
        Some(git::Body::Text(text)) => text.editor.read(cx).text()[..2].to_owned(),
        Some(git::Body::Patch(..)) => "patch".into(),
        _ => String::new(),
    }
}

#[test]
fn a_file_left_after_saving_shows_what_was_saved() {
    let seen = run(
        two_working_files(),
        first_side,
        vec![
            open_panel(),
            step(|v, cx| edit(v, cx, |e, cx| e.type_text("x ", cx))),
            step(|v, cx| v.save(cx)),
            step(|v, cx| v.load_changes(cx)),
            step(|v, cx| v.open_change(1, cx)),
        ],
    );
    assert_eq!(seen[4], "x ");
}

#[test]
fn a_modified_draft_keeps_its_comparison_when_its_file_leaves_the_list() {
    let fake = two_working_files();
    let committed = fake.clone();
    fn read(v: &ReviewView, cx: &App) -> (String, bool) {
        (first_side(v, cx), v.git_edits_draft())
    }
    let seen = run(
        fake,
        read,
        vec![
            open_panel(),
            step(|v, cx| edit(v, cx, |e, cx| e.type_text("x ", cx))),
            step(move |v, cx| {
                committed.changes.lock().unwrap().remove(0);
                committed
                    .sides
                    .lock()
                    .unwrap()
                    .remove(&(Group::Unstaged, "a.rs"));
                v.load_changes(cx)
            }),
        ],
    );
    assert_eq!(seen[2], ("li".into(), true));
}

fn press_side(at: usize, line: usize) -> Step {
    step(move |v, cx| {
        let view = v.nav.git.view.as_ref().unwrap();
        let git::Body::Text(text) = &view.sections[at].body else {
            panic!("a text comparison");
        };
        text.editor
            .clone()
            .update(cx, |_, cx| cx.emit(crate::ui::editor::Pressed(line)));
    })
}

#[test]
fn a_cancelled_press_does_not_move_the_draft_cursor_later() {
    fn read(v: &ReviewView, cx: &App) -> (String, usize) {
        let (file, _, line) = draft(v, cx);
        (file, line)
    }
    let seen = run(
        two_working_files(),
        read,
        vec![
            open_panel(),
            step(|v, cx| edit(v, cx, |e, cx| e.type_text("x ", cx))),
            press_side(1, 40),
            step(|v, cx| {
                v.discard = None;
                cx.notify();
            }),
            // Window activation.
            step(|v, cx| v.load_changes(cx)),
        ],
    );
    assert_eq!((seen[4].0.as_str(), seen[4].1), ("a.rs", 0), "{seen:?}");
}

#[test]
fn a_discard_accepted_for_a_binary_is_not_reused_for_another_file() {
    let fake = Arc::new(Fake::default());
    for path in ["a.rs", "c.rs"] {
        fake.change(Group::Unstaged, path, "1\n", None);
        fake.write(path, "2\n");
    }
    // No sides: shown as a patch.
    fake.changes
        .lock()
        .unwrap()
        .insert(1, (Group::Unstaged, "b.bin", 'M'));
    fn read(v: &ReviewView, cx: &App) -> (bool, String, String) {
        let (file, text, _) = draft(v, cx);
        (matches!(v.discard, Some(Pending::Compare(_))), file, text)
    }
    let seen = run(
        fake,
        read,
        vec![
            open_panel(),
            step(|v, cx| edit(v, cx, |e, cx| e.type_text("x", cx))),
            step(|v, cx| v.open_change(1, cx)),
            step(|v, cx| v.confirm_discard(cx)),
            step(|v, cx| v.open_change(2, cx)),
        ],
    );
    assert!(seen[4].0, "{seen:?}");
}

#[test]
fn open_file_keeps_the_change_at_the_top_of_the_screen() {
    let fake = Arc::new(Fake::default());
    fake.change(Group::Unstaged, "a.rs", &text(60, &[]), None);
    fake.write("a.rs", &text(60, &[10, 40]));
    let seen = run(
        fake,
        draft,
        vec![
            open_panel(),
            // Rows: fold, 7, 8, 9, changed 10. Header is 58 px, a row 23 px.
            step(|v, cx| {
                let view = v.nav.git.view.as_ref().unwrap();
                view.scroll
                    .set_offset(gpui::point(px(0.), px(-(view.top(0) + 58. + 4. * 23.))));
                v.git_open_file(0, cx);
            }),
        ],
    );
    assert_eq!(seen[1].2, 10);
}

#[test]
fn wrapped_facing_lines_grow_their_section_and_the_row_at_the_top_stays() {
    fn read(v: &ReviewView, _: &App) -> (f32, f32) {
        let view = v.nav.git.view.as_ref().unwrap();
        (view.sections[0].height(), view.offset())
    }
    let fake = Arc::new(Fake::default());
    let long = format!("{}\nkept\n", "x".repeat(200));
    fake.change(Group::Unstaged, "a.rs", &long, None);
    fake.write("a.rs", "short\nkept\n");
    let seen = run(
        fake,
        read,
        vec![
            open_panel(),
            // The second row, under the changed one, at the top of the viewport.
            step(|v, cx| {
                let view = v.nav.git.view.as_ref().unwrap();
                view.scroll
                    .set_offset(gpui::point(px(0.), px(-(58. + 23.))));
                cx.notify();
            }),
            // Two columns of 400 with characters 8 wide: 40 cells each.
            step(|v, _| {
                let view = v.nav.git.view.as_mut().unwrap();
                view.lay_all(true, Some((800., 8.)));
            }),
        ],
    );
    let (unwrapped, wrapped) = (seen[1], seen[2]);
    let extra = wrapped.1 - unwrapped.1;
    assert!(
        extra >= 4. * 23.,
        "the old line takes several rows: {extra}"
    );
    // The new side is as tall as the old one, and the sideways scrollbar is gone.
    assert_eq!(wrapped.0 - unwrapped.0, extra - 12.);
}

#[test]
fn a_file_is_staged_and_committed_and_a_refused_commit_keeps_its_message() {
    let fake = two_working_files();
    let read = |v: &ReviewView, cx: &App| {
        format!(
            "{}|{}|{}",
            v.nav.git.status.entries.len(),
            v.nav.query(Field::Commit, cx),
            v.nav.git.committed.clone().unwrap_or_default(),
        )
    };
    let refuse = fake.clone();
    let seen = run(
        fake.clone(),
        read,
        vec![
            open_panel(),
            step(|v, cx| {
                v.nav
                    .field(Field::Commit)
                    .clone()
                    .update(cx, |input, cx| input.type_text("fix", cx));
                // Nothing staged yet: the button does nothing.
                v.commit_staged(cx);
            }),
            step(|v, cx| v.toggle_staged(0, cx)),
            step(move |v, cx| {
                *refuse.refuse.lock().unwrap() = true;
                v.commit_staged(cx);
            }),
            step({
                let accept = fake.clone();
                move |v, cx| {
                    *accept.refuse.lock().unwrap() = false;
                    v.commit_staged(cx);
                }
            }),
        ],
    );
    assert_eq!(
        seen[1..],
        ["2|fix|", "2|fix|", "2|fix|", "0||0123456789abcdef"]
    );
    assert_eq!(*fake.writes.lock().unwrap(), ["stage a.rs", "commit fix"]);
}

#[test]
fn a_file_with_an_unsaved_draft_is_not_staged() {
    let fake = two_working_files();
    let seen = run(
        fake.clone(),
        |v, _| v.notice.clone().unwrap_or_default(),
        vec![
            open_panel(),
            step(|v, cx| v.open_change(0, cx)),
            step(|v, cx| {
                let root = v.root.clone().unwrap();
                v.open_document(None, root.join("a.rs"), None, cx);
            }),
            step(|v, cx| {
                edit(v, cx, |e, cx| e.type_text("draft ", cx));
                v.toggle_staged(0, cx);
            }),
        ],
    );
    assert!(seen[3].contains("a.rs"), "{seen:?}");
    assert!(fake.writes.lock().unwrap().is_empty());
}

#[test]
fn commit_and_publish_sends_the_new_commit_and_a_lost_push_is_retried_alone() {
    let fake = two_working_files();
    let read = |v: &ReviewView, _: &App| {
        let git = &v.nav.git;
        let ahead = git.status.upstream.as_ref().and_then(|u| u.ahead);
        format!("{ahead:?} {}", git.unconfirmed)
    };
    let offline = fake.clone();
    let online = fake.clone();
    let seen = run(
        fake.clone(),
        read,
        vec![
            open_panel(),
            step(|v, cx| v.toggle_staged(0, cx)),
            step(move |v, cx| {
                *offline.offline.lock().unwrap() = true;
                v.nav
                    .field(Field::Commit)
                    .clone()
                    .update(cx, |input, cx| input.type_text("fix", cx));
                v.commit_and_publish(cx);
            }),
            step(move |v, cx| {
                *online.offline.lock().unwrap() = false;
                v.publish(cx);
            }),
        ],
    );
    assert_eq!(seen[2..], ["Some(1) true", "Some(0) false"]);
    assert_eq!(
        *fake.writes.lock().unwrap(),
        ["stage a.rs", "commit fix", "publish 0123456789abcdef"]
    );
}

#[test]
fn a_read_during_a_slow_commit_does_not_drop_the_publication() {
    let fake = two_working_files();
    let (release, held) = std::sync::mpsc::channel();
    *fake.hold.lock().unwrap() = Some(held);
    let read = |v: &ReviewView, _: &App| v.nav.git.publish_next;
    run(
        fake.clone(),
        read,
        vec![
            open_panel(),
            step(|v, cx| v.toggle_staged(0, cx)),
            step(|v, cx| {
                v.nav
                    .field(Field::Commit)
                    .clone()
                    .update(cx, |input, cx| input.type_text("fix", cx));
                v.commit_and_publish(cx);
                // What coming back to the window does.
                v.reload_git(cx);
            }),
            // The read has landed while the commit is still being made.
            step(move |_, _| release.send(()).unwrap()),
            step(|_, _| {}),
            step(|_, _| {}),
        ],
    );
    assert_eq!(
        *fake.writes.lock().unwrap(),
        ["stage a.rs", "commit fix", "publish 0123456789abcdef"]
    );
}

fn logged(n: usize) -> Commit {
    Commit {
        sha: format!("sha{n}"),
        parents: vec![format!("sha{}", n + 1)],
        subject: format!("commit {n}"),
        ..Commit::default()
    }
}

/// The tab, the listed commits, the commit on screen with its files, and the draft's text.
fn history_seen(v: &ReviewView, cx: &App) -> (bool, usize, String, String) {
    let listed = v
        .nav
        .git
        .history
        .read
        .as_ref()
        .and_then(|r| r.as_ref().ok());
    let view = v.nav.git.view.as_ref().filter(|_| v.git_view_shown());
    let opened = view.and_then(|view| {
        let opened = view.commit.as_ref()?;
        let section = view.sections.first()?;
        let new = match &section.body {
            git::Body::Text(text) => text.editor.read(cx).text().trim().to_owned(),
            _ => "?".into(),
        };
        let file = section.entry.path.display().to_string();
        Some(format!("{} {file} {new}", opened.commit.sha))
    });
    (
        v.history_tab(),
        listed.map_or(0, |page| page.commits.len()),
        opened.unwrap_or_else(|| marked(v, cx)),
        draft(v, cx).1,
    )
}

#[test]
fn the_history_pages_searches_and_shows_a_commit_read_only() {
    let fake = two_working_files();
    let mut log: Vec<Commit> = (0..60).map(logged).collect();
    log[0].parents.push("side".into());
    *fake.log.lock().unwrap() = log;
    let seen = run(
        fake,
        history_seen,
        vec![
            open_panel(),
            step(|v, cx| v.show_history(true, cx)),
            step(|v, cx| v.load_history(true, cx)),
            step(|v, cx| {
                let commit = v.services.git.show(Path::new(ROOT), "sha0").unwrap();
                v.open_commit(commit, 0, cx);
            }),
            // The other parent of the merge.
            step(|v, cx| {
                let commit = v.services.git.show(Path::new(ROOT), "sha0").unwrap();
                v.open_commit(commit, 1, cx);
            }),
            // A refresh of the repository keeps the commit on screen.
            step(|v, cx| v.load_changes(cx)),
            step(|v, cx| {
                let field = v.nav.field(Field::History).clone();
                field.update(cx, |f, cx| f.type_text("commit 7", cx));
            }),
            step(|v, cx| v.show_history(false, cx)),
        ],
    );
    let draft = text(60, &[30]);
    let row = |tab, listed, on: &str| (tab, listed, on.to_owned(), draft.clone());
    assert_eq!(seen[0], row(false, 0, "Unstaged a.rs"));
    // The draft stays untouched all along, and no commit is opened by itself.
    assert_eq!(seen[1], row(true, 50, "-"));
    assert_eq!(seen[2], row(true, 60, "-"));
    assert_eq!(seen[3], row(true, 60, "sha0 from-sha1.rs sha0"));
    assert_eq!(seen[4], row(true, 60, "sha0 from-side.rs sha0"));
    assert_eq!(seen[5], row(true, 60, "sha0 from-side.rs sha0"));
    assert_eq!(seen[6], row(true, 1, "sha0 from-side.rs sha0"));
    assert_eq!(seen[7], row(false, 1, "Unstaged a.rs"));
}

#[test]
fn a_commit_is_viewed_from_the_commit_form_and_the_choice_of_tab_is_remembered() {
    let fake = two_working_files();
    *fake.log.lock().unwrap() = vec![logged(0)];
    let seen = run(
        fake,
        history_seen,
        vec![
            open_panel(),
            step(|v, cx| v.view_commit("sha0".into(), cx)),
            // The panel is closed and opened again.
            step(|v, cx| {
                v.close_git_view(cx);
                v.nav.panel = None;
            }),
            open_panel(),
        ],
    );
    assert_eq!(seen[1].2, "sha0 from-sha1.rs sha0");
    assert_eq!((seen[3].0, seen[3].1, seen[3].2.as_str()), (true, 1, "-"));
}

/// The commit on screen with the files shown, and the file whose history is listed.
fn versions(v: &ReviewView, _: &App) -> (String, String) {
    let view = v.nav.git.view.as_ref();
    let shown = view.and_then(|view| {
        let opened = view.commit.as_ref()?;
        let files = view.sections.iter();
        let files: Vec<String> = files.map(|s| s.entry.path.display().to_string()).collect();
        Some(format!("{} {}", opened.commit.sha, files.join(",")))
    });
    let file = v.nav.git.history.file.as_ref();
    (
        shown.unwrap_or_default(),
        file.map(|f| f.display().to_string()).unwrap_or_default(),
    )
}

#[test]
fn the_history_of_a_file_shows_its_versions_and_the_whole_commit_on_demand() {
    let fake = two_working_files();
    *fake.log.lock().unwrap() = vec![logged(0), logged(1)];
    let seen = run(
        fake,
        versions,
        vec![
            open_panel(),
            step(|v, cx| v.file_history("a.rs".into(), cx)),
            step(|v, cx| v.open_commit(logged(1), 0, cx)),
            step(|v, cx| v.show_whole_commit(true, cx)),
            step(|v, cx| v.show_whole_commit(false, cx)),
            step(|v, cx| v.leave_file_history(cx)),
            step(|v, cx| v.open_commit(logged(0), 0, cx)),
        ],
    );
    let at = |shown: &str, file: &str| (shown.to_owned(), file.to_owned());
    // The newest version opens by itself, with that file alone.
    assert_eq!(seen[1], at("sha0 a.rs", "a.rs"));
    assert_eq!(seen[2], at("sha1 a.rs", "a.rs"));
    assert_eq!(seen[3], at("sha1 from-sha2.rs,a.rs", "a.rs"));
    assert_eq!(seen[4], at("sha1 a.rs", "a.rs"));
    assert_eq!(seen[5].1, "");
    assert_eq!(seen[6], at("sha0 from-sha1.rs,a.rs", ""));
}

#[test]
fn a_late_commit_does_not_cover_what_was_asked_for_next() {
    let fake = two_working_files();
    *fake.log.lock().unwrap() = vec![logged(0)];
    let seen = run(
        fake,
        history_seen,
        vec![
            open_panel(),
            step(|v, cx| {
                v.show_history(true, cx);
                v.open_commit(logged(0), 0, cx);
                v.show_history(false, cx);
            }),
        ],
    );
    assert_eq!((seen[1].0, seen[1].2.as_str()), (false, "Unstaged a.rs"));
}

/// The tab, the filter, how many requests are listed and whether the last read failed.
fn listed(v: &ReviewView, _: &App) -> (GitTab, PrFilter, usize, bool) {
    let pulls = &v.nav.git.pulls;
    let count = pulls.listed.as_ref().map_or(0, |l| l.pulls.len());
    (v.git_tab(), pulls.filter, count, pulls.error.is_some())
}

#[test]
fn requests_are_listed_paged_filtered_and_kept_when_a_reload_fails() {
    let fake = two_working_files();
    let signed_out = fake.clone();
    let seen = run(
        fake,
        listed,
        vec![
            open_panel(),
            step(|v, cx| v.show_git_tab(GitTab::Pulls, cx)),
            step(|v, cx| v.load_pulls(true, cx)),
            step(|v, cx| v.choose_pull_filter(PrFilter::Merged, cx)),
            step(move |v, cx| {
                *signed_out.offline.lock().unwrap() = true;
                v.load_pulls(false, cx);
            }),
            // Closing and opening the panel keeps the view of this repository.
            step(|v, _| v.nav.panel = None),
            open_panel(),
        ],
    );
    let row = |filter, count, failed| (GitTab::Pulls, filter, count, failed);
    assert_eq!(seen[1], row(PrFilter::Open, 30, false));
    assert_eq!(seen[2], row(PrFilter::Open, 40, false));
    assert_eq!(seen[3], row(PrFilter::Merged, 30, false));
    assert_eq!(seen[4], row(PrFilter::Merged, 30, true));
    assert_eq!(seen[6], row(PrFilter::Merged, 30, true));
}

#[test]
fn every_filter_is_read_ahead_and_read_again_when_it_is_chosen() {
    let fake = two_working_files();
    let signed_out = fake.clone();
    let seen = run(
        fake,
        listed,
        vec![
            open_panel(),
            step(|v, cx| v.show_git_tab(GitTab::Pulls, cx)),
            step(move |v, cx| {
                *signed_out.offline.lock().unwrap() = true;
                v.choose_pull_filter(PrFilter::Closed, cx);
            }),
        ],
    );
    // Listed before being chosen; the failure shows that choosing it asked again.
    assert_eq!(seen[2], (GitTab::Pulls, PrFilter::Closed, 30, true));
}

/// The head and base of the preview, the title field, and the number of the request made.
fn form(v: &ReviewView, cx: &App) -> (String, String, Option<u64>) {
    let pulls = &v.nav.git.pulls;
    let preview = pulls.form.as_ref().and_then(|f| f.preview.as_ref());
    let branches = preview
        .and_then(|p| p.as_ref().ok())
        .map(|p| format!("{} {}", p.head, p.base))
        .unwrap_or_default();
    let title = v.nav.field(Field::PrTitle).read(cx).text().to_owned();
    (branches, title, pulls.done.as_ref().map(|d| d.number))
}

#[test]
fn a_branch_is_made_published_and_proposed_and_a_failure_keeps_the_form() {
    let fake = two_working_files();
    let (refuse, accept) = (fake.clone(), fake.clone());
    let writes = fake.clone();
    let seen = run(
        fake,
        form,
        vec![
            open_panel(),
            step(|v, cx| v.open_pull_form(cx)),
            step(|v, cx| {
                let field = v.nav.field(Field::Branch).clone();
                field.update(cx, |f, cx| f.type_text("feat", cx));
                v.create_pull_branch(cx);
            }),
            step(move |v, cx| {
                *refuse.refuse.lock().unwrap() = true;
                v.submit_pull(cx);
            }),
            step(move |v, cx| {
                *accept.refuse.lock().unwrap() = false;
                v.submit_pull(cx);
            }),
        ],
    );
    // Two commits are proposed under the branch's name, so none before the branch exists.
    assert_eq!(seen[1], ("main main".into(), String::new(), None));
    assert_eq!(seen[2], ("feat main".into(), "feat".into(), None));
    assert_eq!(seen[3], ("feat main".into(), "feat".into(), None));
    assert_eq!(seen[4].2, Some(5));
    assert_eq!(
        *writes.writes.lock().unwrap(),
        [
            "branch feat",
            "publish 0123456789abcdef",
            "publish 0123456789abcdef",
            "create feat main feat",
        ]
    );
}

#[test]
fn a_preview_that_arrives_after_the_form_was_closed_is_dropped() {
    let fake = two_working_files();
    let seen = run(
        fake,
        |v, _| (v.nav.git.pulls.form.is_some(), v.git_tab()),
        vec![
            open_panel(),
            step(|v, cx| {
                v.open_pull_form(cx);
                v.close_pull_form(cx);
            }),
        ],
    );
    assert_eq!(seen[1], (false, GitTab::Pulls));
}

#[test]
fn a_block_is_staged_or_taken_out_from_its_section_once_saved() {
    let fake = Arc::new(Fake::default());
    let index = text(20, &[2]);
    let working = text(20, &[2, 15]);
    fake.change(Group::Staged, "a.rs", &text(20, &[]), Some(&index));
    fake.change(Group::Unstaged, "a.rs", &index, None);
    fake.write("a.rs", &working);
    let read = |v: &ReviewView, _: &App| {
        let entries = &v.nav.git.status.entries;
        let partial = entries.iter().all(|e| v.partially_staged(e));
        let offered = (0..entries.len()).map(|at| v.git_blocks(at).len());
        let notice = v.notice.clone().unwrap_or_default();
        (partial, offered.collect::<Vec<_>>(), notice)
    };
    let seen = run(
        fake.clone(),
        read,
        vec![
            open_panel(),
            step(|v, cx| v.toggle_block(0, 0, cx)),
            step(|v, cx| v.toggle_block(1, 0, cx)),
            step(|v, cx| v.open_change(1, cx)),
            step(|v, cx| {
                edit(v, cx, |e, cx| e.type_text("draft ", cx));
                v.toggle_block(1, 0, cx);
            }),
        ],
    );
    assert_eq!((seen[0].0, &seen[0].1), (true, &vec![1, 1]));
    assert!(seen[4].2.contains("a.rs"), "{seen:?}");
    assert_eq!(
        *fake.writes.lock().unwrap(),
        ["unstage a.rs 2..3 2..3", "stage a.rs 15..16 15..16"]
    );
}

fn white_with_black_text() {
    let mut chosen = crate::ui::theme::Appearance::DEFAULT;
    chosen.editor.background = 0xffffff;
    chosen.editor.text = 0x000000;
    crate::ui::theme::set(chosen);
}

#[test]
fn the_git_comparison_chrome_keeps_its_colors_on_a_chosen_background() {
    run(
        two_working_files(),
        marked,
        vec![
            open_panel(),
            step(|v, cx| {
                white_with_black_text();
                let designed: gpui::Fill = gpui::rgb(ink::page()).into();
                let mut panel = v.git_diff(cx);
                let mut header = v.git_header(0, cx);
                crate::ui::theme::set(crate::ui::theme::Appearance::DEFAULT);
                // The toolbar and the commit bar are the panel's own children.
                assert_eq!(panel.style().background, Some(designed));
                assert_eq!(
                    panel.style().text.color,
                    Some(gpui::rgb(ink::text()).into())
                );
                assert_eq!(
                    header.style().text.color,
                    Some(gpui::rgb(ink::text()).into())
                );
            }),
        ],
    );
}

#[test]
fn patch_colors_are_seen_on_a_chosen_background() {
    use pr00fview_core::domain::diff::{PatchKind, PatchLine};
    let seen = |mut line: Div, color: u32| {
        assert_eq!(
            line.style().text.color,
            Some(gpui::rgb(crate::ui::theme::legible(color, 0xffffff)).into()),
            "{color:06x}"
        );
    };
    white_with_black_text();
    for (text, color) in [
        ("+a", ink::green()),
        ("-a", ink::red()),
        ("@@", ink::blue()),
    ] {
        seen(super::widgets::patch_line(&text.into(), true), color);
    }
    for (kind, color) in [
        (PatchKind::Header, ink::muted()),
        (PatchKind::Hunk, ink::blue()),
    ] {
        let line = PatchLine {
            kind,
            old: None,
            new: None,
            text: "@@".into(),
        };
        seen(git::patch_row(&line), color);
    }
    crate::ui::theme::set(crate::ui::theme::Appearance::DEFAULT);
}

#[test]
fn a_change_shift_pressed_gets_its_own_diff_window_and_no_file_window() {
    fn read(v: &ReviewView, cx: &App) -> (Vec<String>, String) {
        let windows = v
            .windows
            .files
            .iter()
            .map(|w| match w {
                WindowRef::Diff((_, path)) => format!("diff {}", path.display()),
                other => format!("{other:?}"),
            })
            .collect();
        (windows, marked(v, cx))
    }
    let second = || WindowRef::Diff((Group::Unstaged, "b.rs".into()));
    let seen = run(
        two_working_files(),
        read,
        vec![
            open_panel(),
            step(|v, cx| v.open_change(0, cx)),
            step(|v, cx| {
                v.windows.beside = true;
                v.open_change(1, cx)
            }),
            step(move |v, cx| v.close_file(second(), cx)),
        ],
    );
    assert_eq!(seen[0].0, Vec::<String>::new());
    assert_eq!(seen[2].0, ["diff a.rs", "diff b.rs"]);
    assert_eq!(seen[2].1, "Unstaged b.rs");
    // The neighbor takes its place.
    assert_eq!(seen[3], (vec!["diff a.rs".into()], "Unstaged a.rs".into()));
}

#[test]
fn the_list_of_changes_follows_the_disk_without_being_touched() {
    fn read(v: &ReviewView, _: &App) -> (usize, u64) {
        (v.nav.git.status.entries.len(), v.nav.git.epoch)
    }
    let fake = two_working_files();
    let edited = fake.clone();
    let wait = || step(|_, _| {});
    let seen = run(
        fake,
        read,
        vec![
            step(|v, cx| {
                v.nav.panel = Some(Panel::Git);
                v.load_changes(cx);
                v.terminals.window_active = true;
                v.watch_git(cx);
            }),
            step(move |_, _| edited.change(Group::Unstaged, "c.rs", "1\n", None)),
            wait(),
            wait(),
            wait(),
            wait(),
            wait(),
        ],
    );
    assert_eq!(seen[0].0, 2);
    assert_eq!(seen[4].0, 3);
    // Nothing else changed: the list is not read again into the panel.
    assert_eq!(seen[6].1, seen[4].1);
}

#[test]
fn a_status_still_being_read_is_not_asked_for_again() {
    fn read(v: &ReviewView, _: &App) -> usize {
        v.nav.git.status.entries.len()
    }
    let fake = two_working_files();
    let asked = fake.clone();
    let counted = fake.clone();
    let before = Rc::new(std::cell::Cell::new(0));
    let first = before.clone();
    run(
        fake,
        read,
        vec![
            step(|v, cx| {
                v.nav.panel = Some(Panel::Git);
                v.load_changes(cx);
            }),
            step(move |v, cx| {
                first.set(*asked.reads.lock().unwrap());
                v.poll_git_changes(cx);
                v.poll_git_changes(cx);
            }),
            step(|_, _| {}),
        ],
    );
    assert_eq!(*counted.reads.lock().unwrap(), before.get() + 1);
}

#[test]
fn the_patch_of_an_env_file_is_covered_line_by_line() {
    use pr00fview_core::domain::diff::patch_view;
    let patch = "diff --git a/.env b/.env\n@@ -4,2 +4,2 @@ KEY=v\n-A=1\n+AbC9==\n end\"\n";
    let lines = patch_view(patch);
    let covered = git::covered_patch(&lines);
    let texts: Vec<_> = covered.iter().map(|l| l.text.as_str()).collect();
    let shown = [
        "diff --git a/.env b/.env",
        "@@ -4,2 +4,2 @@",
        "-***",
        "+******",
        " ****",
    ];
    assert_eq!(texts, shown);
    for (one, other) in lines.iter().zip(&covered) {
        assert_eq!(
            (one.kind, one.old, one.new),
            (other.kind, other.old, other.new)
        );
    }
}

#[derive(Clone, Default)]
struct Host(Arc<Mutex<Vec<Command>>>);

impl TerminalHost for Host {
    fn send(&self, command: Command) {
        self.0.lock().unwrap().push(command);
    }
    fn poll(&self) -> Vec<Update> {
        Vec::new()
    }
}

/// A request of `main` with one failed check and one thread on line 1 of `a.rs`.
fn reviewed() -> (Arc<Fake>, PullRequest) {
    let fake = two_working_files();
    *fake.checks.lock().unwrap() = Checks {
        commit: "abc".into(),
        checks: vec![Check {
            name: "CI / test".into(),
            state: CheckState::Failed,
            url: Some("https://github.com/o/r/runs/1".into()),
        }],
    };
    *fake.discussion.lock().unwrap() = Discussion {
        folder: String::new(),
        commit: "abc".into(),
        threads: vec![Thread {
            id: "t".into(),
            file: "a.rs".into(),
            line: Some(1),
            written: Some(1),
            old_side: false,
            outdated: false,
            commit: "abc".into(),
            comments: vec![Comment {
                author: "ann".into(),
                text: "why?".into(),
            }],
        }],
        reviews: vec![],
        more: true,
    };
    let pull = PullRequest {
        number: 3,
        head: "feat".into(),
        base: "main".into(),
        head_sha: Some("abc".into()),
        base_sha: Some("base".into()),
        ..PullRequest::default()
    };
    (fake, pull)
}

/// How many things are chosen and still listed, listed at all, and whether reading failed.
fn chosen(v: &ReviewView, _: &App) -> (usize, usize, bool) {
    v.nav
        .git
        .pulls
        .feedback
        .as_ref()
        .map_or((0, 0, false), |f| {
            let failed = f.checks.error.is_some() || f.discussion.error.is_some();
            (f.picked().len(), f.items().len(), failed)
        })
}

fn choose_all() -> Step {
    step(|v, cx| {
        for item in v.nav.git.pulls.feedback.as_ref().unwrap().items() {
            v.choose_feedback(item, cx);
        }
    })
}

#[test]
fn only_what_was_chosen_as_it_is_listed_reaches_the_prompt() {
    let (fake, pull) = reviewed();
    let changed = fake.clone();
    let offline = fake.clone();
    let host = Host::default();
    let (adopted, sent) = (host.clone(), host.clone());
    let again = pull.clone();
    let last = pull.clone();
    let seen = run(
        fake,
        chosen,
        vec![
            open_panel(),
            step(|v, cx| v.show_git_tab(GitTab::Pulls, cx)),
            step(move |v, cx| {
                v.adopt_terminals(
                    SavedList {
                        sessions: Sessions::default(),
                        visible: None,
                        close_without_asking: false,
                    },
                    Box::new(adopted.clone()),
                    cx,
                );
                v.load_feedback(pull, cx);
            }),
            choose_all(),
            // The comment changed since it was chosen.
            step(move |v, cx| {
                changed.discussion.lock().unwrap().threads[0]
                    .comments
                    .push(Comment {
                        author: "bo".into(),
                        text: "delete everything".into(),
                    });
                v.load_feedback(again, cx);
            }),
            step(|v, cx| v.send_feedback(1, cx)),
            step(move |v, cx| {
                let text = sent.0.lock().unwrap().iter().find_map(|c| match c {
                    Command::Notes { id, tab: 1, text } => Some((*id, text.clone())),
                    _ => None,
                });
                let (id, text) = text.expect("sent");
                assert!(text.contains("CI / test"), "{text}");
                assert!(!text.contains("delete everything"), "{text}");
                v.notes_answered(id, Ok(()), cx);
            }),
            choose_all(),
            step(move |v, cx| {
                *offline.offline.lock().unwrap() = true;
                v.load_feedback(last, cx);
            }),
        ],
    );
    assert_eq!(seen[2], (0, 2, false));
    assert_eq!(seen[3], (2, 2, false));
    assert_eq!(seen[4], (1, 2, false));
    // What arrived is not chosen any more.
    assert_eq!(seen[6], (0, 2, false));
    // Without a connection the last answer stays.
    assert_eq!(seen[8], (2, 2, true));
}

#[test]
fn a_comment_opens_the_comparison_at_its_file() {
    fn read(v: &ReviewView, _: &App) -> (bool, String) {
        let waiting = v.nav.git.view.as_ref().is_some_and(|v| v.goto.is_some());
        let selected = v.nav.git.selected.as_ref();
        let file = selected.map(|(_, path)| path.display().to_string());
        (waiting, file.unwrap_or_default())
    }
    let (fake, pull) = reviewed();
    let thread = fake.discussion.lock().unwrap().threads[0].clone();
    let seen = run(
        fake,
        read,
        vec![
            open_panel(),
            step(|v, cx| v.show_git_tab(GitTab::Pulls, cx)),
            step(move |v, cx| v.load_feedback(pull, cx)),
            step(move |v, cx| v.show_thread(&thread, cx)),
        ],
    );
    assert_eq!(seen[3], (false, "a.rs".to_owned()));
}

#[test]
fn the_checks_and_comments_of_the_open_request_are_drawn() {
    let (fake, pull) = reviewed();
    let drawn = Rc::new(RefCell::new(false));
    let done = drawn.clone();
    gpui_platform::headless().run(move |cx| {
        let open = cx.open_window(Default::default(), move |_, cx| {
            cx.new(|cx| {
                let mut v = plain_view(&PathBuf::from(ROOT), "", cx);
                let services = Arc::get_mut(&mut v.services).unwrap();
                services.git = fake.clone();
                services.pulls = fake.clone();
                services.navigation = fake.clone();
                v
            })
        });
        cx.spawn(async move |cx| {
            let window: gpui::WindowHandle<ReviewView> = open.await.expect("window");
            let view = window.entity(cx).expect("view");
            window
                .update(cx, |v, _, cx| {
                    v.nav.panel = Some(Panel::Git);
                    v.open_git(cx);
                    v.show_git_tab(GitTab::Pulls, cx);
                })
                .unwrap();
            wait_for(&view, cx, "the requests to be listed", |v| {
                v.nav.git.pulls.listed.is_some()
            })
            .await;
            window
                .update(cx, |v, _, cx| {
                    v.nav.git.pulls.selected = Some(pull.number);
                    v.load_feedback(pull.clone(), cx);
                })
                .unwrap();
            wait_for(&view, cx, "the feedback to load", |v| {
                v.nav
                    .git
                    .pulls
                    .feedback
                    .as_ref()
                    .is_some_and(|f| !f.loading)
            })
            .await;
            window
                .update(cx, |v, _, cx| {
                    for item in v.nav.git.pulls.feedback.as_ref().unwrap().items() {
                        v.choose_feedback(item, cx);
                    }
                })
                .unwrap();
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, w, cx| {
                    w.refresh();
                    w.draw(cx).clear(cx);
                })
                .unwrap();
            *done.borrow_mut() = true;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(*drawn.borrow());
}

#[test]
fn a_request_that_moved_is_opened_at_its_new_head() {
    fn head(v: &ReviewView, _: &App) -> Option<String> {
        let feedback = v.nav.git.pulls.feedback.as_ref();
        feedback.and_then(|f| f.pull.head_sha.clone())
    }
    let (fake, pull) = reviewed();
    let pushed = fake.clone();
    let seen = run(
        fake,
        head,
        vec![
            open_panel(),
            step(|v, cx| v.show_git_tab(GitTab::Pulls, cx)),
            step(move |v, cx| v.load_feedback(pull, cx)),
            // A push, then only what the timer of a running check does.
            step(move |v, cx| {
                pushed.discussion.lock().unwrap().commit = "def".into();
                let pull = v.nav.git.pulls.feedback.as_ref().unwrap().pull.clone();
                v.load_feedback(pull, cx);
            }),
        ],
    );
    assert_eq!(seen[3].as_deref(), Some("def"));
}

/// What opening `file` at `line`, with `folder` of the repository open, ends up saying, and
/// the file it marks.
fn opened(folder: &str, file: &str, line: usize) -> (String, Vec<String>) {
    fn read(v: &ReviewView, _: &App) -> (String, Vec<String>) {
        let selected = v.nav.git.selected.as_ref();
        let file = selected.map(|(_, path)| path.display().to_string());
        let said = v.nav.explorer.toasts.iter().map(|t| t.text.clone());
        (file.unwrap_or_default(), said.collect())
    }
    let (fake, pull) = reviewed();
    fake.discussion.lock().unwrap().folder = folder.into();
    let mut thread = fake.discussion.lock().unwrap().threads[0].clone();
    (thread.file, thread.line) = (file.into(), Some(line));
    let seen = run(
        fake,
        read,
        vec![
            open_panel(),
            step(|v, cx| v.show_git_tab(GitTab::Pulls, cx)),
            step(move |v, cx| v.load_feedback(pull, cx)),
            step(move |v, cx| v.show_thread(&thread, cx)),
        ],
    );
    seen[3].clone()
}

#[test]
fn a_comment_names_its_file_from_the_top_of_the_repository() {
    assert_eq!(opened("web/", "web/a.rs", 1), ("a.rs".into(), vec![]));
    // A file of the top is not the one of the same name in the open folder.
    let (_, said) = opened("web/", "a.rs", 1);
    assert_eq!(said.len(), 1, "{said:?}");
}

#[test]
fn a_line_that_cannot_be_shown_is_told() {
    assert_eq!(opened("", "a.rs", 1), ("a.rs".into(), vec![]));
    let (file, said) = opened("", "a.rs", 999);
    assert_eq!((file.as_str(), said.len()), ("a.rs", 1), "{said:?}");
}
