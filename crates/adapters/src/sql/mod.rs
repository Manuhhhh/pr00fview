//! The built-in SQL panel: connects to PostgreSQL or SQLite, lists what there is, shows and
//! edits rows and runs statements. It works in a thread of its own and nothing connects
//! until the user asks. A password stays in memory, or in the keyring of the system
//! when the user asks to keep it: never in a file of the program.
mod database;
mod postgres;
mod saved;
mod sqlite;
mod vault;
mod view;

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use pr00fview_core::{
    domain::surface::{Action, Event, Place, Update, Value},
    ports::surface::{PanelProgram, PanelSession, Woken},
};

use crate::{lsp::lock, panels::Mailbox, preferences};
use database::{Answer, Cancel, Column, Database, Object, Row, quoted};
use postgres::{Postgres, Server};
use saved::Connection;
use sqlite::Sqlite;
pub use vault::{Keyring, Login, Vault};

pub const ID: &str = "sql";
/// Rows of a table read at once.
const PAGE: usize = 100;
/// Rows kept of each answer of a query.
const MAX_ROWS: usize = 1_000;
const MAX_HISTORY: usize = 30;
/// Work that takes longer says so and can be cancelled.
const SLOW: Duration = Duration::from_millis(400);
/// A longer value is shown but not edited: it may have been cut.
const MAX_EDITED: usize = 20_000;

/// The panel for a window on `workspace`, where relative paths start.
pub fn program(workspace: Option<&Path>) -> Option<Box<dyn PanelProgram>> {
    let config = preferences::config_dir().ok()?;
    Some(program_in(&config, workspace, Arc::new(Keyring)))
}

pub fn program_in(
    config: &Path,
    workspace: Option<&Path>,
    vault: Arc<dyn Vault>,
) -> Box<dyn PanelProgram> {
    Box::new(Sql {
        store: config.join("pr00fview/sql.json"),
        workspace: workspace.map(Path::to_owned),
        vault,
    })
}

struct Sql {
    store: PathBuf,
    workspace: Option<PathBuf>,
    vault: Arc<dyn Vault>,
}

impl PanelProgram for Sql {
    fn id(&self) -> &str {
        ID
    }

    fn start(&self, language: &str, woken: Woken) -> Result<Box<dyn PanelSession>, String> {
        let (events, asked) = mpsc::channel();
        let shared = Arc::new(Shared {
            mailbox: Mailbox::default(),
            cancel: Mutex::default(),
            stopped: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            woken,
        });
        let mut desk = Desk::new(self, language == "es", shared.clone());
        thread::Builder::new()
            .name("sql".into())
            .spawn(move || {
                // Dropped also by a panic: the window learns that nobody answers.
                let _ending = Ending(desk.shared.clone());
                desk.begin();
                for event in asked {
                    if desk.shared.stopped.load(Ordering::Acquire) {
                        break;
                    }
                    desk.handle(event);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Box::new(Session {
            shared,
            events: Mutex::new(Some(events)),
        }))
    }
}

struct Shared {
    mailbox: Mailbox,
    /// Stops what the connection is running.
    cancel: Mutex<Option<Cancel>>,
    stopped: AtomicBool,
    ended: AtomicBool,
    woken: Woken,
}

struct Ending(Arc<Shared>);

impl Drop for Ending {
    fn drop(&mut self) {
        self.0.ended.store(true, Ordering::Release);
        if !self.0.stopped.load(Ordering::Acquire) {
            (self.0.woken)();
        }
    }
}

impl Shared {
    fn push(&self, update: Update) {
        self.mailbox.push(update);
        (self.woken)();
    }

    /// Asking a server to stop is a connection of its own: never on the caller's thread.
    fn cancel(&self) {
        if let Some(cancel) = lock(&self.cancel).clone() {
            thread::spawn(move || cancel());
        }
    }
}

struct Session {
    shared: Arc<Shared>,
    events: Mutex<Option<Sender<Event>>>,
}

impl PanelSession for Session {
    fn send(&self, event: Event) -> Result<(), String> {
        // The thread is busy with what this stops.
        if event.id == "cancel" {
            self.shared.cancel();
            return Ok(());
        }
        lock(&self.events)
            .as_ref()
            .and_then(|events| events.send(event).ok())
            .ok_or_else(|| "SQL stopped".into())
    }

    fn poll(&self) -> Vec<Update> {
        self.shared.mailbox.take()
    }

    fn problem(&self) -> Option<String> {
        let ended = self.shared.ended.load(Ordering::Acquire);
        ended.then(|| "SQL stopped unexpectedly".into())
    }

    fn stop(&self) {
        self.shared.stopped.store(true, Ordering::Release);
        self.shared.cancel();
        lock(&self.events).take();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The form of a connection.
struct Form {
    /// Part of the ids of its fields: another one starts them again.
    turn: usize,
    sqlite: bool,
    from: Connection,
    /// Which one it is about; `None` adds another.
    entry: Option<usize>,
    /// Only the password is asked for: the rest is known.
    brief: bool,
    problem: Option<String>,
    /// What it covers.
    behind: Shown,
}

/// A connection of the list.
struct Entry {
    connection: Connection,
    /// Kept for the next time.
    remembered: bool,
    /// Its password is in the keyring.
    kept: bool,
    /// What it had when another one took its place.
    rest: Rest,
}

#[derive(Default)]
struct Rest {
    open: Option<Open>,
    page: Option<Page>,
    query: Option<Query>,
    shown: Shown,
}

/// What a connection being made is for.
#[derive(Clone, Copy)]
enum Goal {
    New {
        remember: bool,
        /// Whether its password goes to the keyring.
        keep: bool,
    },
    /// `keep` as above; `None` leaves it as it is.
    Entry(usize, Option<bool>),
    /// Another database of the server in use.
    Change,
}

struct Open {
    database: Box<dyn Database>,
    connection: Connection,
    password: String,
    others: Vec<String>,
    objects: Vec<Object>,
    /// Items of the tree whose own are not listed.
    folded: HashSet<String>,
    problem: Option<String>,
}

impl Open {
    fn fold(&mut self, id: &str) {
        if !self.folded.remove(id) {
            self.folded.insert(id.to_owned());
        }
    }
}

/// A table being looked at.
struct Page {
    turn: usize,
    object: Object,
    columns: Vec<Column>,
    rows: Vec<Row>,
    more: bool,
    offset: usize,
    filter: String,
    /// A column and whether it goes down.
    sort: Option<(usize, bool)>,
    showing: Showing,
    details: Vec<(String, String)>,
    problem: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Showing {
    Rows,
    Row(usize),
    NewRow,
    Structure,
}

struct Query {
    turn: usize,
    /// What the field starts with, and what it holds as last heard.
    initial: String,
    text: String,
    running: bool,
    answers: Vec<Answer>,
    problem: Option<String>,
    took: Option<Duration>,
    /// Answer, row and column of the cell shown whole.
    cell: Option<(usize, usize, usize)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Shown {
    #[default]
    Nothing,
    Form,
    Page,
    Query,
}

type Fields = BTreeMap<String, Value>;

fn held<'a>(fields: &'a Fields, id: &str) -> &'a str {
    match fields.get(id) {
        Some(Value::Text(text)) => text,
        _ => "",
    }
}

fn on(fields: &Fields, id: &str) -> bool {
    matches!(fields.get(id), Some(Value::On(true)))
}

struct Desk {
    shared: Arc<Shared>,
    vault: Arc<dyn Vault>,
    store: PathBuf,
    workspace: Option<PathBuf>,
    spanish: bool,
    entries: Vec<Entry>,
    /// The one in use: `open`, `page` and `query` are of it.
    active: Option<usize>,
    form: Form,
    /// The item of the tree it is for, or none when it is new.
    connecting: Option<String>,
    /// Why the remembered ones could not be read.
    problem: Option<String>,
    open: Option<Open>,
    page: Option<Page>,
    query: Option<Query>,
    history: Vec<String>,
    shown: Shown,
    /// Of the side and of the main place.
    revisions: [u64; 2],
    turns: usize,
}

impl Desk {
    fn new(sql: &Sql, spanish: bool, shared: Arc<Shared>) -> Self {
        Self {
            shared,
            vault: sql.vault.clone(),
            store: sql.store.clone(),
            workspace: sql.workspace.clone(),
            spanish,
            entries: Vec::new(),
            active: None,
            form: Form {
                turn: 0,
                sqlite: false,
                from: Connection::local(),
                entry: None,
                brief: false,
                problem: None,
                behind: Shown::Nothing,
            },
            connecting: None,
            problem: None,
            open: None,
            page: None,
            query: None,
            history: Vec::new(),
            shown: Shown::Nothing,
            revisions: [0; 2],
            turns: 0,
        }
    }

    fn t(&self, es: &str, en: &str) -> String {
        if self.spanish { es } else { en }.to_owned()
    }

    fn begin(&mut self) {
        match saved::load(&self.store) {
            Ok(saved) => {
                let entry = |(connection, kept)| Entry {
                    connection,
                    remembered: true,
                    kept,
                    rest: Rest::default(),
                };
                self.entries = saved.into_iter().map(entry).collect();
            }
            Err(e) => self.problem = Some(format!("{}: {e}", self.store.display())),
        }
        self.show();
    }

    /// Both places as they are now.
    fn show(&mut self) {
        let mut revised = |place: usize| {
            self.revisions[place] += 1;
            self.revisions[place]
        };
        let (side, main) = (revised(0), revised(1));
        self.shared.mailbox.push_all([
            Update::Show(Place::Main, self.main_view(main, false)),
            Update::Show(Place::Side, Some(self.side_view(side))),
        ]);
        (self.shared.woken)();
    }

    fn notice(&self, es: &str, en: &str) {
        self.shared.push(Update::Notice(self.t(es, en)));
    }

    fn turn(&mut self) -> usize {
        self.turns += 1;
        self.turns
    }

    /// Does `work` with the database. When it takes long the main place says so and offers to
    /// cancel it.
    fn working<T>(&mut self, work: impl FnOnce(&mut Self) -> T) -> T {
        self.revisions[1] += 1;
        let view = self.main_view(self.revisions[1], true);
        let (done, waiting) = mpsc::channel::<()>();
        let shared = self.shared.clone();
        let telling = thread::spawn(move || {
            if waiting.recv_timeout(SLOW) == Err(RecvTimeoutError::Timeout) {
                shared.push(Update::Show(Place::Main, view));
            }
        });
        let result = work(self);
        drop(done);
        // What is shown next comes after it.
        telling.join().ok();
        result
    }

    fn handle(&mut self, event: Event) {
        let Event {
            place,
            revision,
            id,
            action,
            fields,
        } = event;
        if let Some(query) = &mut self.query
            && let Some(Value::Text(text)) = fields.get(&format!("sql-{}", query.turn))
        {
            query.text.clone_from(text);
        }
        if action == Action::Close {
            self.shown = Shown::Nothing;
            self.show();
            return;
        }
        // About what is no longer there: a row number would name another row.
        if revision != self.revisions[place as usize] {
            return;
        }
        // The fields themselves are read with whatever is pressed next.
        if matches!(action, Action::Turn(_)) {
            return;
        }
        // The fields carry the turn of their view after the last dash.
        let name = id.trim_end_matches(|c: char| c.is_ascii_digit());
        match (name, action) {
            ("tree", Action::Item(id)) => self.choose_item(&id),
            ("new", Action::Press) => self.open_form(None, Connection::local(), false),
            ("edit", Action::Press) => {
                self.form.brief = false;
                self.form.turn = self.turn();
            }
            ("cancel-form", Action::Press) => self.shown = self.form.behind,
            ("kind-", Action::Choose(kind)) => {
                self.form.sqlite = kind == "sqlite";
                self.form.problem = None;
                self.form.from = Connection::local();
                self.form.turn = self.turn();
            }
            ("remove", Action::Press) => self.remove(self.form.entry),
            ("remove-", Action::Press) => self.remove(id["remove-".len()..].parse().ok()),
            ("connect", Action::Press)
            | ("password-" | "file-" | "host-" | "port-" | "user-" | "database-", Action::Submit) =>
            {
                self.connect(&fields);
            }
            ("disconnect-", Action::Press) => {
                self.disconnect(id["disconnect-".len()..].parse().ok());
            }
            ("refresh", Action::Press) => {
                self.working(Self::list);
                self.reload();
            }
            ("query", Action::Press) => self.open_query(None),
            ("new-table", Action::Press) => {
                let text = match self.connected().is_some_and(Connection::sqlite) {
                    true => {
                        "CREATE TABLE new_table (\n    id INTEGER PRIMARY KEY,\n    name TEXT NOT NULL\n);"
                    }
                    false => {
                        "CREATE TABLE new_table (\n    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n    name text NOT NULL,\n    created_at timestamptz NOT NULL DEFAULT now()\n);"
                    }
                };
                self.open_query(Some(text.into()));
            }
            ("history-", Action::Choose(at)) => {
                let chosen = at.parse().ok().and_then(|at: usize| self.history.get(at));
                if let Some(text) = chosen.cloned() {
                    self.open_query(Some(text));
                }
            }
            ("run" | "sql-", Action::Press | Action::Submit) => self.run(),
            ("result-", Action::Cell { row, column }) => {
                let answer = id["result-".len()..].parse().ok();
                if let (Some(query), Some(answer)) = (&mut self.query, answer) {
                    query.cell = Some((answer, row, column));
                }
            }
            (name, action) if self.page.is_some() => self.on_page(name, action, &fields),
            _ => return,
        }
        self.show();
    }

    fn connected(&self) -> Option<&Connection> {
        self.open.as_ref().map(|open| &open.connection)
    }

    /// An item of the tree: `c` and a number is a connection, `d:` a database, `s:` a schema
    /// and a number a table. What is open folds.
    fn choose_item(&mut self, id: &str) {
        if let Some(at) = id.strip_prefix('c') {
            if let Ok(at) = at.parse() {
                self.choose(at);
            }
            return;
        }
        let current = |open: &Open| id.strip_prefix("d:") == Some(&open.connection.database);
        match (&mut self.open, id.strip_prefix("d:")) {
            (Some(open), Some(name)) if !current(open) => {
                let name = name.to_owned();
                self.change_database(name);
            }
            (Some(open), _) if id.contains(':') => open.fold(id),
            _ => self.choose_object(id),
        }
    }

    /// Goes to a connection of the list, asking for its password when it is not open.
    fn choose(&mut self, at: usize) {
        let Some(entry) = self.entries.get(at) else {
            return;
        };
        if self.active == Some(at) {
            if self.shown == Shown::Form {
                self.shown = self.form.behind;
            } else if let Some(open) = &mut self.open {
                open.fold("c");
            }
            return;
        }
        if entry.rest.open.is_some() {
            self.activate(at);
            return;
        }
        let (connection, kept) = (entry.connection.clone(), entry.kept);
        // A file asks for nothing: its form is only seen if it cannot be opened.
        let before = self.shown;
        self.open_form(Some(at), connection.clone(), !connection.sqlite());
        if connection.sqlite() {
            self.shown = before;
            self.connect_to(connection, String::new(), false, Goal::Entry(at, None));
        } else if kept {
            self.shown = before;
            if let Some(password) = self.kept_password(at) {
                self.connect_to(connection, password, false, Goal::Entry(at, None));
            }
        }
    }

    /// The password in the keyring. Without it, the form says why and asks for it.
    fn kept_password(&mut self, at: usize) -> Option<String> {
        self.connecting = Some(format!("c{at}"));
        self.form.problem = None;
        self.show();
        let read = self.vault.read(&self.entries[at].connection.login());
        self.connecting = None;
        let problem = match read {
            Ok(Some(password)) => return Some(password),
            Ok(None) => self.t(
                "La contraseña ya no está en el llavero",
                "The password is no longer in the keyring",
            ),
            Err(e) => format!("{}: {e}", self.t("Llavero", "Keyring")),
        };
        self.form.problem = Some(problem);
        self.shown = Shown::Form;
        None
    }

    /// Leaves the password of an open connection in the keyring, or takes it out. Whether
    /// the list changed.
    fn keep(&mut self, at: usize, before: &Connection, keep: bool, password: &str) -> bool {
        let entry = &self.entries[at];
        let (login, had) = (entry.connection.login(), entry.kept);
        if had && (!keep || before.login() != login) {
            self.forget(at, before);
        }
        let mut kept = false;
        if keep && !password.is_empty() {
            match self.vault.save(&login, password) {
                Ok(()) => kept = true,
                Err(e) => {
                    let what = self.t("La contraseña no se guardó", "The password was not saved");
                    self.shared.push(Update::Notice(format!("{what}: {e}")));
                }
            }
        }
        self.entries[at].kept = kept;
        had != kept
    }

    /// Takes a password out of the keyring, unless another connection uses the same one.
    fn forget(&mut self, at: usize, connection: &Connection) {
        let login = connection.login();
        let mut others = self.entries.iter().enumerate().filter(|(i, _)| *i != at);
        if others.any(|(_, e)| e.kept && e.connection.login() == login) {
            return;
        }
        if let Err(e) = self.vault.forget(&login) {
            let what = self.t(
                "La contraseña sigue en el llavero",
                "The password is still in the keyring",
            );
            self.shared.push(Update::Notice(format!("{what}: {e}")));
        }
    }

    fn open_form(&mut self, entry: Option<usize>, from: Connection, brief: bool) {
        if self.shown != Shown::Form {
            self.form.behind = self.shown;
        }
        self.form.turn = self.turn();
        self.form.sqlite = from.sqlite();
        self.form.from = from;
        self.form.entry = entry;
        self.form.brief = brief;
        self.form.problem = None;
        self.shown = Shown::Form;
    }

    /// Leaves the connection in use as it is, still open.
    fn rest(&mut self) {
        lock(&self.shared.cancel).take();
        let shown = match std::mem::take(&mut self.shown) {
            Shown::Form => self.form.behind,
            shown => shown,
        };
        let rest = Rest {
            open: self.open.take(),
            page: self.page.take(),
            query: self.query.take(),
            shown,
        };
        if let Some(entry) = self.active.take().and_then(|at| self.entries.get_mut(at)) {
            entry.rest = rest;
        }
    }

    /// Puts a connection in use as it was left.
    fn activate(&mut self, at: usize) {
        self.rest();
        let Some(entry) = self.entries.get_mut(at) else {
            return;
        };
        let rest = std::mem::take(&mut entry.rest);
        self.active = Some(at);
        *lock(&self.shared.cancel) = rest.open.as_ref().map(|open| open.database.cancel());
        (self.open, self.page, self.query) = (rest.open, rest.page, rest.query);
        self.shown = rest.shown;
        // The window forgot the fields when they left the screen.
        let turn = self.turn();
        if let Some(query) = &mut self.query {
            query.turn = turn;
            query.initial.clone_from(&query.text);
        }
        if let Some(page) = &mut self.page {
            page.turn = turn;
        }
    }

    /// Closes a connection. It stays in the list, and so does what was being written.
    fn disconnect(&mut self, at: Option<usize>) {
        if at == self.active {
            self.rest();
        }
        if let Some(entry) = at.and_then(|at| self.entries.get_mut(at)) {
            entry.rest = Rest {
                query: entry.rest.query.take(),
                ..Rest::default()
            };
        }
    }

    fn remove(&mut self, at: Option<usize>) {
        let Some(at) = at.filter(|at| *at < self.entries.len()) else {
            return;
        };
        if self.active == Some(at) {
            self.rest();
        } else if self.shown == Shown::Form {
            self.shown = self.form.behind;
        }
        self.active = self.active.map(|active| active - usize::from(active > at));
        self.form.entry = None;
        if self.entries[at].kept {
            let connection = self.entries[at].connection.clone();
            self.forget(at, &connection);
        }
        if self.entries.remove(at).remembered {
            self.store();
        }
    }

    fn store(&mut self) {
        let kept = self.entries.iter().filter(|entry| entry.remembered);
        let kept: Vec<_> = kept.map(|e| (e.connection.clone(), e.kept)).collect();
        if let Err(e) = saved::save(&self.store, &kept) {
            let text = format!("{}: {e}", self.store.display());
            self.shared.push(Update::Notice(text));
        } else {
            self.problem = None;
        }
    }

    fn connect(&mut self, fields: &Fields) {
        let turn = self.form.turn;
        let mut password = held(fields, &format!("password-{turn}")).to_owned();
        let keep = !self.form.sqlite && on(fields, &format!("keep-{turn}"));
        let goal = match self.form.entry {
            Some(at) => Goal::Entry(at, Some(keep)),
            None => Goal::New {
                remember: on(fields, &format!("remember-{turn}")),
                keep,
            },
        };
        // An empty field stands for the password in the keyring.
        let entry = self.form.entry.filter(|at| self.entries[*at].kept);
        if let Some(at) = entry.filter(|_| password.is_empty() && self.form.brief) {
            let Some(kept) = self.kept_password(at) else {
                return;
            };
            password = kept;
        }
        if self.form.brief {
            self.connect_to(self.form.from.clone(), password, false, goal);
            return;
        }
        let text = |name: &str| held(fields, &format!("{name}-{turn}")).trim().to_owned();
        let wanted = match self.form.sqlite {
            true => Connection {
                file: text("file"),
                ..Connection::default()
            },
            false => Connection {
                file: String::new(),
                host: text("host"),
                port: text("port"),
                user: text("user"),
                database: text("database"),
                ssl: text("ssl"),
            },
        };
        let create = on(fields, &format!("create-{turn}"));
        if self.form.sqlite && wanted.file.is_empty() {
            self.form.problem = Some(self.t("Falta el archivo", "The file is missing"));
            return;
        }
        self.connect_to(wanted, password, create, goal);
    }

    fn connect_to(&mut self, wanted: Connection, password: String, create: bool, goal: Goal) {
        self.connecting = Some(match goal {
            Goal::New { .. } => String::new(),
            Goal::Entry(at, _) => format!("c{at}"),
            Goal::Change => format!("d:{}", wanted.database),
        });
        self.form.problem = None;
        self.show();
        let made = self.database(&wanted, &password, create);
        self.connecting = None;
        let opened = made.and_then(|mut database| {
            // A file that is no database only says so when read.
            let objects = database.objects()?;
            Ok((database, objects))
        });
        let (mut database, objects) = match opened {
            Ok(opened) => opened,
            Err(problem) => {
                // The one in use, if any, stays.
                match (goal, &mut self.open) {
                    (Goal::Change, Some(open)) => open.problem = Some(problem),
                    _ => {
                        self.form.problem = Some(problem);
                        self.shown = Shown::Form;
                    }
                }
                return;
            }
        };
        let open = Open {
            others: database.databases(),
            database,
            connection: wanted.clone(),
            password: password.clone(),
            objects,
            folded: HashSet::new(),
            problem: None,
        };
        let at = match goal {
            Goal::Change => self.active,
            Goal::Entry(at, _) => Some(at),
            // Adding one that is there goes to it.
            Goal::New { .. } => self.entries.iter().position(|e| e.connection == wanted),
        };
        let at = at.unwrap_or_else(|| {
            self.entries.push(Entry {
                connection: wanted.clone(),
                remembered: false,
                kept: false,
                rest: Rest::default(),
            });
            self.entries.len() - 1
        });
        self.rest();
        let entry = &mut self.entries[at];
        entry.rest.open = Some(open);
        entry.rest.page = None;
        entry.rest.shown = Shown::Nothing;
        let before = entry.connection.clone();
        let keep = match goal {
            Goal::New { keep, .. } => Some(keep),
            Goal::Entry(_, keep) => keep,
            Goal::Change => None,
        };
        // A password is kept for the next time, so the connection is too.
        let remember = matches!(goal, Goal::New { remember: true, .. }) || keep == Some(true);
        let mut store = remember && !std::mem::replace(&mut entry.remembered, true);
        if let Goal::Entry(..) = goal {
            entry.connection = wanted;
            store |= entry.connection != before;
        }
        if let Some(keep) = keep {
            store |= self.keep(at, &before, keep, &password);
        }
        if store {
            self.store();
        }
        self.activate(at);
    }

    fn database(
        &self,
        wanted: &Connection,
        password: &str,
        create: bool,
    ) -> Result<Box<dyn Database>, String> {
        if wanted.sqlite() {
            return Ok(Box::new(Sqlite::open(&self.file(&wanted.file), create)?));
        }
        let port = match wanted.port.as_str() {
            "" => 5432,
            port => port
                .parse()
                .map_err(|_| self.t("El puerto no es un número", "The port is not a number"))?,
        };
        Ok(Box::new(Postgres::connect(&Server {
            host: match wanted.host.as_str() {
                "" => "localhost",
                host => host,
            },
            port,
            user: &wanted.user,
            password,
            database: &wanted.database,
            ssl: &wanted.ssl,
        })?))
    }

    /// `~` is the home folder; a relative path starts at the project.
    fn file(&self, written: &str) -> PathBuf {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        match (written.strip_prefix("~/"), home, &self.workspace) {
            (Some(rest), Some(home), _) => home.join(rest),
            (_, _, Some(root)) => root.join(written),
            _ => written.into(),
        }
    }

    fn change_database(&mut self, name: String) {
        let Some(open) = &self.open else {
            return;
        };
        let mut wanted = open.connection.clone();
        wanted.database = name;
        let password = open.password.clone();
        self.connect_to(wanted, password, false, Goal::Change);
    }

    /// Reads again what there is.
    fn list(&mut self) {
        let Some(open) = &mut self.open else {
            return;
        };
        match open.database.objects() {
            Ok(objects) => {
                open.objects = objects;
                open.others = open.database.databases();
                open.problem = None;
            }
            Err(problem) => open.problem = Some(problem),
        }
    }

    fn choose_object(&mut self, at: &str) {
        let Some(open) = &mut self.open else {
            return;
        };
        let Some(object) = at.parse().ok().and_then(|at: usize| open.objects.get(at)) else {
            return;
        };
        let object = object.clone();
        self.page = Some(Page {
            turn: self.turns + 1,
            object,
            columns: Vec::new(),
            rows: Vec::new(),
            more: false,
            offset: 0,
            filter: String::new(),
            sort: None,
            showing: Showing::Rows,
            details: Vec::new(),
            problem: None,
        });
        self.turns += 1;
        self.shown = Shown::Page;
        self.reload();
    }

    /// Reads the page again, its columns included: another program may have changed them.
    fn reload(&mut self) {
        self.working(|desk| {
            let (Some(open), Some(page)) = (&mut desk.open, &mut desk.page) else {
                return;
            };
            page.problem = page.read(&mut *open.database).err();
        });
    }

    fn on_page(&mut self, name: &str, action: Action, fields: &Fields) {
        let turn = self.turn();
        let Some(page) = &mut self.page else {
            return;
        };
        match (name, action) {
            ("filter-", Action::Submit) | ("filter", Action::Press) => {
                page.filter = held(fields, &format!("filter-{}", page.turn)).to_owned();
                page.offset = 0;
            }
            ("previous", Action::Press) => page.offset = page.offset.saturating_sub(PAGE),
            ("next", Action::Press) => page.offset += PAGE,
            ("reload", Action::Press) => {}
            ("rows-", Action::Column(at)) => {
                page.sort = match page.sort {
                    Some((sorted, false)) if sorted == at => Some((at, true)),
                    Some((sorted, true)) if sorted == at => None,
                    _ => Some((at, false)),
                };
                page.offset = 0;
            }
            ("rows-", Action::Cell { row, .. }) => {
                page.showing = Showing::Row(row);
                page.turn = turn;
                page.problem = None;
                return;
            }
            ("data", Action::Press) => page.showing = Showing::Rows,
            ("structure", Action::Press) => {
                page.showing = Showing::Structure;
                page.problem = None;
                return;
            }
            ("add", Action::Press) => {
                page.showing = Showing::NewRow;
                page.turn = turn;
                page.problem = None;
                return;
            }
            ("cancel-row", Action::Press) => {
                page.showing = Showing::Rows;
                page.problem = None;
                return;
            }
            ("select", Action::Press) => {
                let text = format!("SELECT *\nFROM {}\nLIMIT 100;", page.object.sql());
                self.open_query(Some(text));
                return;
            }
            ("add-column", Action::Press) => {
                let table = page.object.sql();
                let text = format!("ALTER TABLE {table}\n    ADD COLUMN new_column text;");
                self.open_query(Some(text));
                return;
            }
            ("save", Action::Press) => {
                let written = match page.showing {
                    Showing::Row(at) => page.update(at, fields),
                    _ => page.insert(fields),
                };
                self.write(written);
                return;
            }
            ("delete", Action::Press) => {
                let Showing::Row(at) = page.showing else {
                    return;
                };
                let this = page.this(at);
                let table = page.object.sql();
                let written = this.map(|this| {
                    let this = this.sql(self.open.as_deref_database());
                    format!("DELETE FROM {table} WHERE {this}")
                });
                self.execute(written);
                return;
            }
            ("drop", Action::Press) => {
                self.drop_object();
                return;
            }
            _ => return,
        }
        self.reload();
    }

    fn drop_object(&mut self) {
        let Some(page) = &self.page else {
            return;
        };
        let word = page.object.kind.word();
        let sql = format!("DROP {} {}", word.to_uppercase(), page.object.sql());
        let problem = self.working(|desk| {
            let database = &mut desk.open.as_mut()?.database;
            let problem = database.run(&sql, 0).1;
            desk.list();
            problem
        });
        match (problem, &mut self.page) {
            (None, _) => {
                self.page = None;
                self.shown = Shown::Nothing;
                self.notice("Borrada", "Deleted");
            }
            (problem, Some(page)) => page.problem = problem,
            _ => {}
        }
    }

    fn write(&mut self, written: Option<Vec<Written>>) {
        let Some(written) = written else {
            self.execute(None);
            return;
        };
        let database = self.open.as_deref_database();
        let sql: String = written.iter().map(|part| part.sql(database)).collect();
        self.execute(Some(sql));
    }

    /// Runs a change of one row. `None` is a row without a key to find it by.
    fn execute(&mut self, sql: Option<String>) {
        let Some(sql) = sql else {
            let text = self.t(
                "Sin clave primaria no se puede ubicar la fila",
                "Without a primary key the row cannot be found",
            );
            if let Some(page) = &mut self.page {
                page.problem = Some(text);
            }
            return;
        };
        if sql.is_empty() {
            self.notice("No hay cambios", "Nothing changed");
            return;
        }
        let done = self.working(|desk| {
            let database = &mut desk.open.as_mut()?.database;
            Some(database.run(&sql, 0))
        });
        let Some((answers, problem)) = done else {
            return;
        };
        let changed: u64 = answers.iter().map(|a| a.count).sum();
        let problem = problem.or_else(|| {
            (changed == 0).then(|| {
                self.t(
                    "La fila ya no está o su clave cambió: nada se modificó",
                    "The row is gone or its key changed: nothing was modified",
                )
            })
        });
        let Some(page) = &mut self.page else {
            return;
        };
        if problem.is_some() {
            page.problem = problem;
            return;
        }
        page.showing = Showing::Rows;
        self.notice("Guardado", "Saved");
        self.reload();
    }

    /// Goes to the query: the one there was, or a new one with `text`.
    fn open_query(&mut self, text: Option<String>) {
        let turn = self.turn();
        self.shown = Shown::Query;
        match (&mut self.query, text) {
            // The window forgot its field when it left the screen.
            (Some(query), None) => {
                query.turn = turn;
                query.initial.clone_from(&query.text);
            }
            (query, text) => {
                let text = text.unwrap_or_default();
                *query = Some(Query {
                    turn,
                    initial: text.clone(),
                    text,
                    running: false,
                    answers: Vec::new(),
                    problem: None,
                    took: None,
                    cell: None,
                });
            }
        }
    }

    fn run(&mut self) {
        let Some(query) = &mut self.query else {
            return;
        };
        if query.text.trim().is_empty() || self.open.is_none() {
            return;
        }
        let sql = query.text.clone();
        self.history.retain(|old| *old != sql);
        self.history.insert(0, sql.clone());
        self.history.truncate(MAX_HISTORY);
        query.running = true;
        query.answers.clear();
        query.problem = None;
        query.took = None;
        query.cell = None;
        let done = self.working(|desk| {
            let open = desk.open.as_mut()?;
            let start = Instant::now();
            let (answers, problem) = open.database.run(&sql, MAX_ROWS);
            let took = start.elapsed();
            // It may have created or deleted tables. In a failed transaction nothing can be
            // read: the list stays as it was.
            if let Ok(objects) = open.database.objects() {
                open.objects = objects;
            }
            Some((answers, problem, took))
        });
        if let (Some(query), Some((answers, problem, took))) = (&mut self.query, done) {
            query.running = false;
            query.answers = answers;
            query.problem = problem;
            query.took = Some(took);
        }
    }
}

trait OpenDatabase {
    fn as_deref_database(&self) -> Option<&dyn Database>;
}

impl OpenDatabase for Option<Open> {
    fn as_deref_database(&self) -> Option<&dyn Database> {
        self.as_ref().map(|open| &*open.database)
    }
}

/// A piece of a statement: as is, or a value still to be quoted.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Written {
    Sql(String),
    Value(Option<String>),
}

impl Written {
    fn sql(&self, database: Option<&dyn Database>) -> String {
        match (self, database) {
            (Self::Sql(sql), _) => sql.clone(),
            (Self::Value(Some(text)), Some(database)) => database.literal(text),
            (Self::Value(_), _) => "NULL".into(),
        }
    }
}

/// How to find one row.
struct This(Vec<(String, String)>);

impl This {
    fn written(&self) -> Vec<Written> {
        let mut out = Vec::new();
        for (at, (name, value)) in self.0.iter().enumerate() {
            let and = if at == 0 { "" } else { " AND " };
            out.push(Written::Sql(format!("{and}{} = ", quoted(name))));
            out.push(Written::Value(Some(value.clone())));
        }
        out
    }

    fn sql(&self, database: Option<&dyn Database>) -> String {
        self.written().iter().map(|w| w.sql(database)).collect()
    }
}

impl Page {
    fn read(&mut self, database: &mut dyn Database) -> Result<(), String> {
        self.columns = database.columns(&self.object)?;
        self.details = database.details(&self.object)?;
        let mut answer = database.rows(&self.sql(), PAGE + 1)?;
        self.more = answer.rows.len() > PAGE;
        answer.rows.truncate(PAGE);
        self.rows = answer.rows;
        if matches!(self.showing, Showing::Row(_)) {
            self.showing = Showing::Rows;
        }
        Ok(())
    }

    fn sql(&self) -> String {
        let mut sql = format!("SELECT * FROM {}", self.object.sql());
        if !self.filter.trim().is_empty() {
            // On its own lines: it may end in a comment.
            sql.push_str(&format!("\nWHERE (\n{}\n)", self.filter));
        }
        let sorted = self.sort.and_then(|(at, down)| {
            let name = quoted(&self.columns.get(at)?.name);
            Some(if down { format!("{name} DESC") } else { name })
        });
        // By the key too, so that no row is in two pages.
        let key = self.columns.iter().filter(|c| c.key);
        let order: Vec<String> = sorted
            .into_iter()
            .chain(key.map(|c| quoted(&c.name)))
            .collect();
        if !order.is_empty() {
            sql.push_str(&format!("\nORDER BY {}", order.join(", ")));
        }
        sql.push_str(&format!("\nLIMIT {} OFFSET {}", PAGE + 1, self.offset));
        sql
    }

    /// `None` without a primary key, or with one too long to be sure of.
    fn this(&self, row: usize) -> Option<This> {
        let row = self.rows.get(row)?;
        let keys = self.columns.iter().zip(row).filter(|(c, _)| c.key);
        let found = keys
            .map(|(c, value)| {
                let value = value.clone().filter(|v| v.len() <= MAX_EDITED)?;
                Some((c.name.clone(), value))
            })
            .collect::<Option<Vec<_>>>()?;
        (!found.is_empty()).then_some(This(found))
    }

    fn editable(value: Option<&String>) -> bool {
        value.is_none_or(|v| v.len() <= MAX_EDITED && !v.starts_with("<blob, "))
    }

    /// What a column of the form says now; `None` is NULL.
    fn said(&self, at: usize, fields: &Fields) -> Option<String> {
        let text = held(fields, &format!("cell-{}-{at}", self.turn));
        let null = on(fields, &format!("null-{}-{at}", self.turn));
        // Something written over a NULL is meant to be the value.
        (!null || !text.is_empty()).then(|| text.to_owned())
    }

    /// Only the columns that changed. Empty when none did.
    fn update(&self, row: usize, fields: &Fields) -> Option<Vec<Written>> {
        let this = self.this(row)?;
        let mut out = Vec::new();
        for (at, (column, old)) in self.columns.iter().zip(self.rows.get(row)?).enumerate() {
            // Turning NULL on over a text that was there empties it.
            let null = on(fields, &format!("null-{}-{at}", self.turn));
            let new = self.said(at, fields).filter(|_| !null || old.is_none());
            if new == *old || !Self::editable(old.as_ref()) {
                continue;
            }
            let before = if out.is_empty() {
                format!("UPDATE {} SET ", self.object.sql())
            } else {
                ", ".into()
            };
            out.push(Written::Sql(format!("{before}{} = ", quoted(&column.name))));
            out.push(Written::Value(new));
        }
        if !out.is_empty() {
            out.push(Written::Sql(" WHERE ".into()));
            out.extend(this.written());
        }
        Some(out)
    }

    /// A column left empty takes its default.
    fn insert(&self, fields: &Fields) -> Option<Vec<Written>> {
        let mut names = Vec::new();
        let mut values = Vec::new();
        for (at, column) in self.columns.iter().enumerate() {
            let value = self.said(at, fields);
            if value.as_deref() != Some("") {
                names.push(quoted(&column.name));
                values.push(value);
            }
        }
        let table = self.object.sql();
        if names.is_empty() {
            let sql = format!("INSERT INTO {table} DEFAULT VALUES");
            return Some(vec![Written::Sql(sql)]);
        }
        let mut out = vec![Written::Sql(format!(
            "INSERT INTO {table} ({}) VALUES (",
            names.join(", ")
        ))];
        for (at, value) in values.into_iter().enumerate() {
            if at > 0 {
                out.push(Written::Sql(", ".into()));
            }
            out.push(Written::Value(value));
        }
        out.push(Written::Sql(")".into()));
        Some(out)
    }
}

impl database::Kind {
    fn word(self) -> &'static str {
        match self {
            Self::Table => "table",
            Self::View => "view",
            Self::MaterializedView => "materialized view",
        }
    }
}
