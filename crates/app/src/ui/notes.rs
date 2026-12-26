//! Notes on the lines of a diff, left together in the prompt of an agent. They show under
//! their lines beside a terminal and in a strip below any diff; nothing here sends a prompt
//! or touches a verdict.
use super::drafts::{Order, ordered};
use super::terminals::activity_text;
use super::*;
use crate::ui::theme::ink;
use gpui::{ClickEvent, Pixels, Point};
use pr00fview_core::domain::feedback::Item;
use pr00fview_core::domain::keymap::Command as Keys;
use pr00fview_core::domain::note::{Anchor, Note, Pick, Side, Unpicked, message};
use pr00fview_core::ports::terminal::{Command, Refusal, Undelivered};
use std::{collections::HashSet, time::Duration};

/// A service that knows about notes answers at once.
const ANSWER: Duration = Duration::from_secs(4);

/// The diff a note belongs to: its folder, and the commit when it is not the working changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Place {
    pub(super) folder: PathBuf,
    pub(super) source: Option<String>,
}

#[derive(Default)]
struct Book {
    notes: Vec<Note>,
    /// They were read, so writing them down loses nothing.
    ready: bool,
    /// The last look at where the notes are now: an older one that ends later is dropped.
    follow: u64,
}

enum Subject {
    New {
        file: String,
        /// Its values are covered on screen, whatever its name is now.
        covered: bool,
        pick: Pick,
        /// The text of that side; `None` has it read from the folder.
        content: Option<String>,
    },
    Edit(u64),
}

/// What the box is about.
struct Writing {
    place: Place,
    subject: Subject,
    /// Its lines are being looked for in the file.
    placing: bool,
}

/// What is on its way to a prompt.
pub(in crate::ui) enum Sending {
    /// Notes, with the text each one was sent with.
    Notes {
        folder: PathBuf,
        notes: Vec<(u64, String)>,
    },
    /// What was chosen of a pull request.
    Feedback(Vec<Item>),
}

/// What the open list of agents would send.
#[derive(Clone)]
enum Outgoing {
    Notes(Place),
    Feedback(PathBuf),
}

pub(super) struct Notes {
    books: HashMap<PathBuf, Book>,
    input: Entity<Editor>,
    writing: Option<Writing>,
    /// The open list of agents.
    menu: Option<(Point<Pixels>, Outgoing)>,
    /// Kept until answered, however late: what was left must not look unsent.
    sent: HashMap<u64, Sending>,
    asked: u64,
    /// The request whose answer the strip waits for.
    waiting: Option<u64>,
    notice: Option<String>,
    /// The box closed by itself: the keyboard it had goes back at the next draw.
    closed: bool,
    order: Arc<Order>,
    writes: u64,
    /// Folders whose last change is still being written.
    unwritten: HashMap<PathBuf, u64>,
}

impl Notes {
    pub(super) fn new(cx: &mut Context<ReviewView>) -> Self {
        let input = cx.new(Editor::text_box);
        cx.subscribe(&input, |_, _, _: &editor::TextChanged, cx| cx.notify())
            .detach();
        Self {
            books: HashMap::new(),
            input,
            writing: None,
            menu: None,
            sent: HashMap::new(),
            asked: 0,
            waiting: None,
            notice: None,
            closed: false,
            order: Arc::default(),
            writes: 0,
            unwritten: HashMap::new(),
        }
    }

    /// The notes of a diff, in file and line order.
    pub(super) fn of(&self, place: &Place) -> Vec<&Note> {
        let book = self.books.get(&place.folder);
        let mut notes: Vec<_> = book
            .into_iter()
            .flat_map(|b| &b.notes)
            .filter(|n| n.source == place.source)
            .collect();
        notes.sort_by_key(|n| (&n.anchor.file, n.anchor.first, n.id));
        notes
    }

    fn note_mut(&mut self, folder: &Path, id: u64) -> Option<&mut Note> {
        let book = self.books.get_mut(folder)?;
        book.notes.iter_mut().find(|n| n.id == id)
    }
}

/// The text a note on `side` of `file` is looked for in; `None` when there is no such file.
fn side_text(
    services: &Services,
    folder: &Path,
    file: &str,
    side: Side,
) -> io::Result<Option<String>> {
    match side {
        Side::Old => services.git.committed(folder, Path::new(file)),
        Side::New => match services.navigation.read(folder, Path::new(file)) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        },
    }
}

fn unread() -> String {
    tr(
        "Las notas de esta carpeta todavía no se leyeron.",
        "The notes of this folder have not been read yet.",
    )
    .into()
}

pub(in crate::ui) fn undelivered(why: Undelivered) -> &'static str {
    match why {
        Undelivered::Disconnected => tr(
            "No hay conexión con las terminales",
            "The terminals are not connected",
        ),
        Undelivered::Refused(Refusal::TooLong) => tr(
            "Las notas pasan de 16 KiB: enviá menos",
            "The notes are over 16 KiB: send fewer",
        ),
        Undelivered::Refused(Refusal::AwaitingReply) => tr(
            "Ese agente espera una respuesta tuya",
            "That agent is waiting for your reply",
        ),
        Undelivered::Refused(Refusal::NotReady) => tr(
            "Ese agente no acepta ahora un texto en un solo bloque",
            "That agent does not take a text as one block now",
        ),
        Undelivered::Refused(Refusal::NoAgent | Refusal::Yourself | Refusal::UnknownSender) => {
            tr("Ya no hay un agente ahí", "There is no agent there now")
        }
    }
}

/// Where a note is, such as `src/a.rs:4-6`.
fn location(note: &Note) -> String {
    let anchor = &note.anchor;
    let lines = match anchor.lines.len() {
        1 => anchor.first.to_string(),
        _ => format!("{}-{}", anchor.first, anchor.last()),
    };
    let side = match anchor.side {
        Side::Old => tr(" (antes)", " (before)"),
        Side::New => "",
    };
    format!("{}:{lines}{side}", anchor.file)
}

impl ReviewView {
    /// Reads the notes of `folder` once; again when they could not be read.
    pub(super) fn load_notes(&mut self, folder: &Path, cx: &mut Context<Self>) {
        if self.notes.books.contains_key(folder) {
            return;
        }
        self.notes.books.insert(folder.into(), Book::default());
        let store = self.services.notes.clone();
        let folder = folder.to_path_buf();
        let job = cx.background_executor().spawn({
            let folder = folder.clone();
            async move { store.load(&folder) }
        });
        cx.spawn(async move |this, cx| {
            let read = job.await;
            this.update(cx, |v, cx| {
                let Some(book) = v.notes.books.get_mut(&folder) else {
                    return;
                };
                match read {
                    Ok(notes) => {
                        (book.notes, book.ready) = (notes, true);
                        v.notes.notice = None;
                    }
                    Err(e) => {
                        // Damaged ones were moved aside, so writing again loses nothing.
                        book.ready = e.kind() == io::ErrorKind::InvalidData;
                        if !book.ready {
                            v.notes.books.remove(&folder);
                        }
                        v.notes.notice = Some(localize!(
                            "No se pudieron leer las notas: {e}",
                            "Could not read the notes: {e}"
                        ));
                    }
                }
                v.follow_notes(&folder, cx);
                v.mark_notes();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Looks where the text of each note on the working changes is now.
    pub(super) fn follow_notes(&mut self, folder: &Path, cx: &mut Context<Self>) {
        let Some(book) = self.notes.books.get_mut(folder) else {
            return;
        };
        let before: Vec<(u64, Anchor)> = book
            .notes
            .iter()
            .filter(|n| n.source.is_none())
            .map(|n| (n.id, n.anchor.clone()))
            .collect();
        if before.is_empty() {
            return;
        }
        book.follow += 1;
        let look = book.follow;
        let services = self.services.clone();
        let folder = folder.to_path_buf();
        let job = cx.background_executor().spawn({
            let folder = folder.clone();
            async move {
                let mut texts = HashMap::new();
                let follow = |(id, anchor): (u64, Anchor)| {
                    let text = texts
                        .entry((anchor.file.clone(), anchor.side))
                        .or_insert_with_key(|(file, side)| {
                            side_text(&services, &folder, file, *side).ok()
                        });
                    let mut now = anchor.clone();
                    // What could not be read says nothing about the note.
                    now.follow(text.as_ref()?.as_deref());
                    (now != anchor).then_some((id, anchor, now))
                };
                before.into_iter().filter_map(follow).collect::<Vec<_>>()
            }
        });
        cx.spawn(async move |this, cx| {
            let moved = job.await;
            this.update(cx, |v, cx| {
                let current = v.notes.books.get(&folder).map(|b| b.follow) == Some(look);
                if !current || moved.is_empty() {
                    return;
                }
                for (id, before, now) in moved {
                    if let Some(note) = v.notes.note_mut(&folder, id)
                        && note.anchor == before
                    {
                        note.anchor = now;
                    }
                }
                v.notes_changed(&folder, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Writes the notes of `folder` down and shows them where they are.
    fn notes_changed(&mut self, folder: &Path, cx: &mut Context<Self>) {
        self.mark_notes();
        cx.notify();
        let Some(book) = self.notes.books.get(folder).filter(|b| b.ready) else {
            return;
        };
        let notes = book.notes.clone();
        self.notes.writes += 1;
        let number = self.notes.writes;
        self.notes.unwritten.insert(folder.into(), number);
        let (store, order) = (self.services.notes.clone(), self.notes.order.clone());
        let folder = folder.to_path_buf();
        let job = cx.background_executor().spawn({
            let folder = folder.clone();
            async move { ordered(&order, number, &folder, || store.save(&folder, &notes)) }
        });
        cx.spawn(async move |this, cx| {
            let done = job.await;
            this.update(cx, |v, cx| match done {
                Ok(()) => {
                    if v.notes.unwritten.get(&folder) == Some(&number) {
                        v.notes.unwritten.remove(&folder);
                    }
                }
                Err(e) => {
                    v.notes.notice = Some(localize!(
                        "No se pudieron guardar las notas: {e}",
                        "Could not keep the notes: {e}"
                    ));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The window is closing: what may not be written yet is written on this thread.
    pub(super) fn flush_notes(&mut self) {
        for folder in std::mem::take(&mut self.notes.unwritten).into_keys() {
            let Some(book) = self.notes.books.get(&folder) else {
                continue;
            };
            self.notes.writes += 1;
            let store = &self.services.notes;
            let save = || store.save(&folder, &book.notes);
            if let Err(e) = ordered(&self.notes.order, self.notes.writes, &folder, save) {
                eprintln!("pr00fview: could not keep the notes: {e}");
            }
        }
    }

    /// The diff beside the terminal, when it is the one on screen.
    fn terminal_place(&self) -> Option<Place> {
        let folder = self.terminals.diff.folder()?.to_path_buf();
        Some(Place {
            folder,
            source: None,
        })
    }

    /// Gives the diff beside the terminal the notes that go under its lines.
    pub(super) fn mark_notes(&mut self) {
        let Some(place) = self.terminal_place() else {
            return;
        };
        let marks = self
            .notes
            .of(&place)
            .into_iter()
            .filter(|n| !n.anchor.outdated)
            .map(|n| (n.id, n.anchor.clone()))
            .collect();
        self.terminals.diff.set_notes(marks);
    }

    /// Opens the box for the chosen lines of the diff on screen. False without any, so the key
    /// goes on.
    pub(super) fn start_note(
        &mut self,
        by_key: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (place, chosen) = if self.terminals.shown {
            let diff = &self.terminals.diff;
            let (Some(place), Some(chosen)) = (self.terminal_place(), diff.chosen()) else {
                return false;
            };
            // A click chooses its line without showing it: the key is not taken for that.
            if !diff.open || by_key && !diff.shows_selection() {
                return false;
            }
            (place, chosen.map(|(file, pick)| (file, false, pick, None)))
        } else {
            let Some((place, (file, covered), pick, content)) = self.git_chosen(None, window, cx)
            else {
                return false;
            };
            (place, Ok((file, covered, pick, Some(content))))
        };
        match chosen {
            Ok(_) if self.edit_unsaved(cx) => {}
            Ok((file, covered, pick, content)) => {
                let subject = Subject::New {
                    file,
                    covered,
                    pick,
                    content,
                };
                let text = self.unplaced_text(cx);
                self.write_note(place, subject, &text, window, cx);
            }
            Err(why) => {
                self.notes.notice = Some(
                    match why {
                        Unpicked::Nothing => {
                            tr("Elegí líneas de un archivo", "Choose lines of one file")
                        }
                        Unpicked::Skips => tr(
                            "Entre esas líneas hay otras que el diff no muestra",
                            "The diff leaves lines out between those",
                        ),
                    }
                    .into(),
                );
                cx.notify();
            }
        }
        true
    }

    /// The button of section `at` of a comparison.
    pub(super) fn start_git_note(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.edit_unsaved(cx) {
            return;
        }
        if let Some((place, (file, covered), pick, content)) = self.git_chosen(Some(at), window, cx)
        {
            let content = Some(content);
            let subject = Subject::New {
                file,
                covered,
                pick,
                content,
            };
            let text = self.unplaced_text(cx);
            self.write_note(place, subject, &text, window, cx);
        }
    }

    /// What was written on lines that turned out to have changed goes on with the new ones.
    fn unplaced_text(&self, cx: &App) -> String {
        let new = |w: &Writing| matches!(w.subject, Subject::New { .. });
        match self.notes.writing.as_ref().filter(|w| new(w)) {
            Some(_) => self.notes.input.read(cx).text().to_owned(),
            None => String::new(),
        }
    }

    /// Whether the box holds something that opening it on another note would lose; it says so.
    fn box_unsaved(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(writing) = &self.notes.writing else {
            return false;
        };
        let text = self.notes.input.read(cx).text();
        let unsaved = match writing.subject {
            Subject::New { .. } => writing.placing || !text.trim().is_empty(),
            Subject::Edit(id) => (self.notes.of(&writing.place).iter())
                .any(|note| note.id == id && note.text != text),
        };
        if unsaved {
            self.notes.notice = Some(
                tr(
                    "Guardá o cancelá antes la nota que estás escribiendo.",
                    "Save or cancel the note you are writing first.",
                )
                .into(),
            );
            cx.notify();
        }
        unsaved
    }

    /// A new note takes what was written for another new one, but not the changes to a note.
    fn edit_unsaved(&mut self, cx: &mut Context<Self>) -> bool {
        let editing = |w: &Writing| matches!(w.subject, Subject::Edit(_)) || w.placing;
        self.notes.writing.as_ref().is_some_and(editing) && self.box_unsaved(cx)
    }

    fn write_note(
        &mut self,
        place: Place,
        subject: Subject,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.load_notes(&place.folder, cx);
        self.notes.notice = None;
        self.notes.writing = Some(Writing {
            place,
            subject,
            placing: false,
        });
        self.notes.input.update(cx, |input, cx| {
            input.clear_query(cx);
            input.type_text(text, cx);
        });
        window.focus(&self.notes.input.focus_handle(cx), cx);
        cx.notify();
    }

    fn edit_note(&mut self, place: Place, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.box_unsaved(cx) {
            return;
        }
        if let Some(text) = self
            .notes
            .note_mut(&place.folder, id)
            .map(|n| n.text.clone())
        {
            self.write_note(place, Subject::Edit(id), &text, window, cx);
        }
    }

    fn remove_note(&mut self, folder: &Path, id: u64, cx: &mut Context<Self>) {
        if let Some(book) = self.notes.books.get_mut(folder) {
            book.notes.retain(|n| n.id != id);
        }
        let edited = |w: &Writing| matches!(w.subject, Subject::Edit(e) if e == id);
        self.notes.writing.take_if(|w| edited(w));
        self.notes_changed(folder, cx);
    }

    /// Keeps what is in the box. An empty note is not one.
    fn save_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.notes.input.read(cx).text().trim().to_owned();
        let Some(writing) = self.notes.writing.as_mut().filter(|w| !w.placing) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let folder = writing.place.folder.clone();
        if !self.notes.books.get(&folder).is_some_and(|b| b.ready) {
            self.notes.notice = Some(unread());
            self.load_notes(&folder, cx);
            cx.notify();
            return;
        }
        let (file, covered, pick, content) = match &mut writing.subject {
            Subject::Edit(id) => {
                let id = *id;
                if let Some(note) = self.notes.note_mut(&folder, id)
                    && note.text != text
                {
                    note.text = text;
                    // The agent has the other text.
                    note.sent = false;
                }
                self.end_note(window, cx);
                self.notes_changed(&folder, cx);
                return;
            }
            Subject::New {
                file,
                covered,
                pick,
                content,
            } => (file.clone(), *covered, pick.clone(), content.take()),
        };
        writing.placing = true;
        let place = writing.place.clone();
        let services = self.services.clone();
        let job = cx.background_executor().spawn(async move {
            let content = match content {
                Some(content) => Some(content),
                None => side_text(&services, &folder, &file, pick.side)?,
            };
            io::Result::Ok(content.and_then(|c| Anchor::place(&file, covered, &pick, &c)))
        });
        cx.spawn_in(window, async move |this, cx| {
            let placed = job.await;
            this.update_in(cx, |v, window, cx| {
                v.note_placed(place, text, placed, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn note_placed(
        &mut self,
        place: Place,
        text: String,
        placed: io::Result<Option<Anchor>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Cancelled meanwhile, or the box is about something else.
        let asked = |w: &Writing| w.placing && w.place == place;
        if !self.notes.writing.as_ref().is_some_and(asked) {
            return;
        }
        let anchor = match placed {
            Ok(Some(anchor)) => anchor,
            failed => {
                self.notes.notice = Some(match failed {
                    Err(e) => localize!(
                        "No se pudo leer el archivo: {e}",
                        "Could not read the file: {e}"
                    ),
                    _ => tr(
                        "Esas líneas ya cambiaron: elegilas de nuevo.",
                        "Those lines have changed: choose them again.",
                    )
                    .into(),
                });
                // Only a new choice of lines can succeed; the text waits in the box.
                if let Some(writing) = &mut self.notes.writing {
                    writing.placing = false;
                }
                cx.notify();
                return;
            }
        };
        if let Some(book) = self.notes.books.get_mut(&place.folder) {
            let id = book.notes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
            book.notes.push(Note {
                id,
                source: place.source,
                anchor,
                text,
                sent: false,
            });
        }
        self.end_note(window, cx);
        self.notes_changed(&place.folder, cx);
        self.follow_notes(&place.folder, cx);
    }

    fn end_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.notes.writing = None;
        self.notes.notice = None;
        self.terminals.diff.clear_selection();
        if self.notes.input.focus_handle(cx).is_focused(window) {
            self.focus_after_list_input(window, cx);
        }
        cx.notify();
    }

    /// The file the box is about.
    fn written_file(&self, w: &Writing) -> Option<String> {
        match &w.subject {
            Subject::New { file, .. } => Some(file.clone()),
            Subject::Edit(id) => (self.notes.of(&w.place).into_iter())
                .find(|note| note.id == *id)
                .map(|note| note.anchor.file.clone()),
        }
    }

    /// Closes the box when its file, one of those `before`, has no changes `now`: it was
    /// committed, or left as it was. One that was renamed keeps the box and its text. A note
    /// that was already kept stays.
    pub(super) fn close_settled_box(
        &mut self,
        folder: &Path,
        before: &HashSet<String>,
        now: &HashSet<String>,
        cx: &mut Context<Self>,
    ) {
        let about = |v: &Self| {
            let writing = v.notes.writing.as_ref()?;
            let here = writing.place.source.is_none() && writing.place.folder == folder;
            here.then(|| v.written_file(writing)).flatten()
        };
        let gone = about(self).filter(|file| before.contains(file) && !now.contains(file));
        let Some(file) = gone else {
            return;
        };
        let (git, folder) = (self.services.git.clone(), folder.to_path_buf());
        let job = cx.background_executor().spawn({
            let folder = folder.clone();
            async move { git.status(&folder) }
        });
        cx.spawn(async move |this, cx| {
            // Without an answer the text is not thrown away.
            let Ok(status) = job.await else {
                return;
            };
            this.update(cx, |v, cx| {
                let same = |w: &Writing| {
                    w.place.source.is_none()
                        && w.place.folder == folder
                        && v.written_file(w).as_ref() == Some(&file)
                };
                if !v.notes.writing.as_ref().is_some_and(same) {
                    return;
                }
                let old = Path::new(&file);
                let mut entries = status.entries.iter();
                let renamed = entries.find(|e| e.path == old || e.old_path.as_deref() == Some(old));
                if let Some(entry) = renamed {
                    // The removed lines are still those of the old name.
                    if let Some(Writing {
                        subject: Subject::New { file, pick, .. },
                        ..
                    }) = &mut v.notes.writing
                        && pick.side == Side::New
                    {
                        *file = entry.path.display().to_string();
                    }
                } else {
                    v.notes.writing = None;
                    v.notes.notice = None;
                    v.notes.closed = true;
                    v.terminals.diff.clear_selection();
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Gives back the keyboard of a box that closed by itself.
    pub(super) fn leave_closed_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.notes.closed)
            && self.notes.input.focus_handle(cx).is_focused(window)
        {
            self.focus_after_list_input(window, cx);
        }
    }

    /// The keys of the box. `Some(false)` leaves the key to what is being written.
    pub(super) fn note_box_key(
        &mut self,
        stroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        if self.notes.writing.is_none() || !self.notes.input.focus_handle(cx).is_focused(window) {
            return None;
        }
        match stroke.key.as_str() {
            "enter" if stroke.modifiers.shift => {
                self.notes
                    .input
                    .update(cx, |input, cx| input.type_text("\n", cx));
            }
            "enter" => self.save_note(window, cx),
            "escape" => self.end_note(window, cx),
            _ => return Some(false),
        }
        Some(true)
    }

    /// Every running agent, those in `folder` first: its tab, its name and its state.
    pub(in crate::ui) fn note_agents(&self, folder: &Path) -> Vec<(u64, String)> {
        let mut agents = Vec::new();
        for session in self.terminals.sessions.all() {
            for tab in &session.tabs {
                // An integrated one takes no text left in a terminal.
                let listed = self.terminals.agent(tab.id);
                let Some(presence) =
                    listed.filter(|_| !self.terminals.sessions.is_integrated(tab.id))
                else {
                    continue;
                };
                let name = presence.agent.name();
                let named = session.tab_name(tab.id).unwrap_or("Terminal");
                let state = activity_text(presence.activity);
                let label = format!("{name} · {} · {named} · {state}", session.name);
                agents.push((session.cwd != folder, tab.id, label));
            }
        }
        agents.sort_by_key(|(elsewhere, ..)| *elsewhere);
        agents
            .into_iter()
            .map(|(_, tab, label)| (tab, label))
            .collect()
    }

    /// Leaves every unsent note of `place` in the prompt of the agent in `tab`.
    fn send_notes(&mut self, place: &Place, tab: u64, cx: &mut Context<Self>) {
        self.notes.menu = None;
        let unsent: Vec<_> = self
            .notes
            .of(place)
            .into_iter()
            .filter(|n| !n.sent)
            .collect();
        if unsent.is_empty() || self.notes.waiting.is_some() {
            return;
        }
        let text = message(&place.folder, &unsent);
        let notes = unsent.iter().map(|n| (n.id, n.text.clone())).collect();
        let folder = place.folder.clone();
        self.deliver(tab, text, Sending::Notes { folder, notes }, cx);
    }

    pub(in crate::ui) fn notes_waiting(&self) -> bool {
        self.notes.waiting.is_some()
    }

    pub(in crate::ui) fn open_feedback_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(root) = &self.root {
            self.notes.menu = Some((at, Outgoing::Feedback(root.clone())));
            cx.notify();
        }
    }

    /// The one way into a prompt: the terminal service leaves it there and submits nothing.
    pub(in crate::ui) fn deliver(
        &mut self,
        tab: u64,
        text: String,
        sending: Sending,
        cx: &mut Context<Self>,
    ) {
        self.notes.asked += 1;
        let id = self.notes.asked;
        let pull = matches!(sending, Sending::Feedback(_));
        self.notes.sent.insert(id, sending);
        self.notes.waiting = Some(id);
        self.notes.notice = None;
        self.terminals.command(Command::Notes { id, tab, text });
        let timer = cx.background_executor().timer(ANSWER);
        cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |v, cx| {
                if v.notes.waiting.take_if(|w| *w == id).is_some() {
                    let said = tr(
                        "El servicio de terminales no contestó: mirá el prompt del agente antes de reenviar. Si es de una versión anterior, cerrá sus terminales para actualizarlo.",
                        "The terminal service did not answer: look at the agent's prompt before sending again. If it is from an earlier version, close its terminals to update it.",
                    );
                    match pull {
                        true => v.fail(said.into(), cx),
                        false => v.notes.notice = Some(said.into()),
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// What the service answered about request `id`.
    pub(super) fn notes_answered(
        &mut self,
        id: u64,
        told: Result<(), Undelivered>,
        cx: &mut Context<Self>,
    ) {
        let Some(sending) = self.notes.sent.remove(&id) else {
            return;
        };
        self.notes.waiting.take_if(|w| *w == id);
        let (folder, notes) = match sending {
            Sending::Notes { folder, notes } => (folder, notes),
            Sending::Feedback(items) => return self.feedback_answered(items, told, cx),
        };
        self.notes.notice = told.err().map(|why| {
            let why = undelivered(why);
            localize!("Notas sin enviar: {why}.", "Notes not sent: {why}.")
        });
        if told.is_ok() {
            for (note, text) in notes {
                if let Some(note) = self.notes.note_mut(&folder, note)
                    && note.text == text
                {
                    note.sent = true;
                }
            }
            self.notes_changed(&folder, cx);
        }
        cx.notify();
    }

    pub(super) fn notes_menu_open(&self) -> bool {
        self.notes.menu.is_some()
    }

    pub(in crate::ui) fn close_notes_menu(&mut self) {
        self.notes.menu = None;
    }

    /// The agents the notes can be left to.
    pub(super) fn notes_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (at, out) = self.notes.menu.as_ref()?;
        let folder = match out {
            Outgoing::Notes(place) => &place.folder,
            Outgoing::Feedback(folder) => folder,
        };
        let agents = self.note_agents(folder);
        let none = agents.is_empty().then(|| {
            let text = tr("Ningún agente corriendo", "No agent is running");
            menu_entry("notes-nobody", text, false)
        });
        let entries = agents.into_iter().map(|(tab, label)| {
            let out = out.clone();
            menu_entry(("notes-agent", tab as usize), label, true).on_click(cx.listener(
                move |v, _, _, cx| match &out {
                    Outgoing::Notes(place) => v.send_notes(place, tab, cx),
                    Outgoing::Feedback(_) => v.send_feedback(tab, cx),
                },
            ))
        });
        let panel = menu_panel("notes-menu")
            .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                v.notes.menu = None;
                cx.notify();
            }))
            .children(entries)
            .children(none);
        Some(context_menu(*at, panel))
    }

    /// One note: where it is, unless it shows under its lines, its text and what can be done.
    fn note_card(&self, place: &Place, note: &Note, inline: bool, cx: &mut Context<Self>) -> Div {
        let id = note.id;
        let key = id as usize;
        let state = if note.sent {
            (tr("Enviada", "Sent"), ink::green())
        } else {
            (tr("Sin enviar", "Unsent"), ink::muted())
        };
        let outdated = note
            .anchor
            .outdated
            .then(|| (tr("Desactualizada", "Outdated"), ink::amber()));
        let tag = |(text, color): (&'static str, u32)| {
            div().flex_none().text_color(rgb(color)).child(text)
        };
        let (edited, folder) = (place.clone(), place.folder.clone());
        let file = note.anchor.file.clone();
        let source = place.source.clone();
        let removal = if note.sent {
            tr("Resolver", "Resolve")
        } else {
            tr("Borrar", "Delete")
        };
        let original = note.anchor.outdated.then(|| {
            div()
                .font_family(self.mono)
                .text_color(rgb(ink::muted()))
                .child(note.anchor.lines.join("\n"))
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .px(zpx(10.))
            .py(zpx(6.))
            .gap(zpx(3.))
            .bg(rgb(ink::selected()))
            .border_l_2()
            .border_color(rgb(ink::blue()))
            .text_size(zpx(12.))
            .text_color(rgb(ink::text()))
            .when(!inline, |el| {
                el.child(
                    div()
                        .id(("note-place", key))
                        .truncate()
                        .cursor_pointer()
                        .text_color(rgb(ink::blue()))
                        .child(location(note))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.go_to_note(&file, source.is_some(), cx)
                        })),
                )
            })
            .child(
                row()
                    .flex_wrap()
                    .justify_end()
                    .gap(zpx(8.))
                    .children(outdated.map(tag))
                    .child(tag(state))
                    .child(
                        small_button(("note-edit", key), tr("Editar", "Edit").into(), true)
                            .on_click(cx.listener(move |v, _, w, cx| {
                                v.edit_note(edited.clone(), id, w, cx)
                            })),
                    )
                    .child(
                        small_button(("note-remove", key), removal.into(), true).on_click(
                            cx.listener(move |v, _, _, cx| v.remove_note(&folder, id, cx)),
                        ),
                    ),
            )
            .children(original)
            .child(div().child(note.text.clone()))
    }

    /// The note `id` of the diff beside the terminal, for the row under its lines.
    pub(super) fn inline_note(&self, id: u64, cx: &mut Context<Self>) -> Option<Div> {
        let place = self.terminal_place()?;
        let notes = self.notes.of(&place);
        let note = notes.into_iter().find(|n| n.id == id)?;
        Some(self.note_card(&place, note, true, cx))
    }

    fn go_to_note(&mut self, file: &str, stored: bool, cx: &mut Context<Self>) {
        if self.terminals.shown && !stored {
            self.jump_to_path(file, cx);
        } else {
            self.git_show_path(Path::new(file), cx);
        }
    }

    pub(super) fn terminal_notes(&self, cx: &mut Context<Self>) -> Option<Div> {
        let place = self.terminal_place()?;
        let can_add = self.terminals.diff.has_selection();
        self.notes_strip(&place, self.terminals.diff.placed(), can_add, cx)
    }

    /// Below a diff: the box, the notes that are not in `placed` and how to send them.
    /// Nothing without notes or lines to write one on.
    pub(super) fn notes_strip(
        &self,
        place: &Place,
        placed: &HashSet<u64>,
        can_add: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let notes = self.notes.of(place);
        let writing = self.notes.writing.as_ref().filter(|w| w.place == *place);
        let notice = self.notes.notice.as_ref();
        if notes.is_empty() && writing.is_none() && !can_add && notice.is_none() {
            return None;
        }
        let unsent = notes.iter().filter(|n| !n.sent).count();
        let listed: Vec<_> = notes
            .iter()
            .filter(|n| !placed.contains(&n.id))
            .map(|n| self.note_card(place, n, false, cx))
            .collect();
        let total = notes.len();
        let sendable = unsent > 0 && self.notes.waiting.is_none();
        let target = place.clone();
        let foot = row()
            .flex_wrap()
            .justify_end()
            .flex_none()
            .px(zpx(12.))
            .py(zpx(6.))
            .gap(zpx(8.))
            .when(total > 0, |el| {
                el.child(
                    div()
                        .flex_none()
                        .mr_auto()
                        .text_color(rgb(ink::muted()))
                        .child(localize!(
                            "{total} notas · {unsent} sin enviar",
                            "{total} notes · {unsent} unsent"
                        )),
                )
            })
            .when(can_add && writing.is_none(), |el| {
                let keys = super::keys::hint(Keys::AddNote);
                let label = format!("{}{keys}", tr("Agregar nota", "Add note"));
                el.child(small_button("note-add", label, true).on_click(cx.listener(
                    |v, _, w, cx| {
                        v.start_note(false, w, cx);
                    },
                )))
            })
            .when(total > 0, |el| {
                let label = tr("Enviar notas a…", "Send notes to…");
                el.child(
                    small_button("notes-send", label.into(), sendable).when(sendable, |el| {
                        el.on_click(cx.listener(move |v, e: &ClickEvent, _, cx| {
                            v.notes.menu = Some((e.position(), Outgoing::Notes(target.clone())));
                            cx.notify();
                        }))
                    }),
                )
            });
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .font_family(self.mono)
                .text_size(zpx(12.))
                .text_color(rgb(ink::text()))
                .bg(rgb(ink::panel()))
                .border_t_1()
                .border_color(rgb(ink::line()))
                .when(!listed.is_empty(), |el| {
                    el.child(
                        div()
                            .id("notes-list")
                            .flex()
                            .flex_col()
                            .gap(zpx(4.))
                            .p(zpx(6.))
                            .max_h(zpx(200.))
                            .overflow_y_scroll()
                            .children(listed),
                    )
                })
                .children(writing.map(|w| self.note_box(w, cx)))
                .children(notice.map(|text| {
                    div()
                        .px(zpx(12.))
                        .pt(zpx(6.))
                        .text_color(rgb(ink::amber()))
                        .child(text.clone())
                }))
                .child(foot),
        )
    }

    fn note_box(&self, writing: &Writing, cx: &mut Context<Self>) -> Div {
        let about = match &writing.subject {
            Subject::New { file, pick, .. } => {
                let last = pick.first + pick.lines.len().saturating_sub(1);
                match pick.lines.len() {
                    1 => format!("{file}:{last}"),
                    _ => format!("{file}:{}-{last}", pick.first),
                }
            }
            Subject::Edit(id) => {
                let notes = self.notes.of(&writing.place);
                let note = notes.into_iter().find(|n| n.id == *id);
                note.map_or_else(String::new, location)
            }
        };
        let input = &self.notes.input;
        let focus = input.focus_handle(cx);
        let empty = input.read(cx).text().is_empty();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .px(zpx(12.))
            .pt(zpx(6.))
            .gap(zpx(4.))
            .child(div().truncate().text_color(rgb(ink::blue())).child(about))
            .child(
                div()
                    .id("note-text")
                    .relative()
                    .h(zpx(70.))
                    .px(zpx(8.))
                    .py(zpx(4.))
                    .line_height(zpx(20.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(rgb(ink::border()))
                    .rounded(zpx(4.))
                    .bg(rgb(ink::page()))
                    .cursor_text()
                    .on_mouse_down(gpui::MouseButton::Left, move |_, w, cx| w.focus(&focus, cx))
                    .when(empty, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left(zpx(10.))
                                .text_color(rgb(ink::muted()))
                                .child(tr(
                                    "Nota · Enter guarda · Shift+Enter baja de línea · Esc cancela",
                                    "Note · Enter saves · Shift+Enter adds a line · Esc cancels",
                                )),
                        )
                    })
                    .child(input.clone()),
            )
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "notes_tests.rs"]
mod tests;
