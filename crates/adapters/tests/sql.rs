//! The built-in SQL panel through its port: what it shows and what it does to a database.
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, channel},
    },
    time::{Duration, Instant},
};

use pr00fview_core::{
    domain::surface::{Action, Block, Event, Item, Place, Table, Update, Value, View},
    ports::surface::PanelSession,
};
use verify_core::sql::{self, Login, Vault};

/// A keyring in memory: the one of the user is never touched by a test.
#[derive(Default)]
struct Kept {
    all: Mutex<Vec<(Login, String)>>,
    broken: bool,
}

impl Kept {
    fn passwords(&self) -> Vec<String> {
        let all = self.all.lock().unwrap();
        all.iter().map(|(_, password)| password.clone()).collect()
    }
}

impl Vault for Kept {
    fn read(&self, login: &Login) -> Result<Option<String>, String> {
        let all = self.all.lock().unwrap();
        let found = all.iter().find(|(l, _)| l == login);
        Ok(found.map(|(_, password)| password.clone()))
    }

    fn save(&self, login: &Login, password: &str) -> Result<(), String> {
        if self.broken {
            return Err("locked".into());
        }
        self.forget(login)?;
        let mut all = self.all.lock().unwrap();
        all.push((login.clone(), password.to_owned()));
        Ok(())
    }

    fn forget(&self, login: &Login) -> Result<(), String> {
        self.all.lock().unwrap().retain(|(l, _)| l != login);
        Ok(())
    }
}

struct Panel {
    session: Box<dyn PanelSession>,
    woken: Receiver<()>,
    side: Option<View>,
    main: Option<View>,
    notices: Vec<String>,
}

impl Panel {
    fn new(config: &Path, workspace: &Path) -> Self {
        Self::with(config, workspace, Arc::new(Kept::default()))
    }

    fn with(config: &Path, workspace: &Path, vault: Arc<dyn Vault>) -> Self {
        let (wake, woken) = channel();
        let program = sql::program_in(config, Some(workspace), vault);
        let session = program
            .start(
                "en",
                Box::new(move || {
                    wake.send(()).ok();
                }),
            )
            .unwrap();
        let mut panel = Self {
            session,
            woken,
            side: None,
            main: None,
            notices: Vec::new(),
        };
        panel.until("the form", |p| p.side.is_some());
        panel
    }

    fn until(&mut self, what: &str, ready: impl Fn(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            for update in self.session.poll() {
                match update {
                    Update::Show(Place::Side, view) => self.side = view,
                    Update::Show(Place::Main, view) => self.main = view,
                    Update::Notice(text) => self.notices.push(text),
                    other => panic!("not of the SQL panel: {other:?}"),
                }
            }
            if ready(self) {
                return;
            }
            assert_eq!(self.session.problem(), None);
            assert!(
                Instant::now() < end,
                "no {what}: {:#?} {:#?}",
                self.side,
                self.main
            );
            self.woken.recv_timeout(Duration::from_millis(200)).ok();
        }
    }

    fn view(&self, place: Place) -> &View {
        match place {
            Place::Side => self.side.as_ref().unwrap(),
            Place::Main => self.main.as_ref().expect("nothing in the main place"),
            Place::Bottom | Place::Header => unreachable!("the SQL panel leaves {place:?} alone"),
        }
    }

    /// Acts on the block `id`, with `typed` over what the fields hold,
    /// and waits for the answer.
    fn act(&mut self, place: Place, id: &str, action: Action, typed: &[(&str, Value)]) {
        let view = self.view(place);
        let mut fields = BTreeMap::new();
        let mut whole = None;
        for block in view.each() {
            let (name, value) = match block {
                Block::Input(i) => (&i.id, Some(Value::Text(i.value.clone()))),
                Block::Toggle { id, on, .. } => (id, Some(Value::On(*on))),
                Block::Select { id, value, .. } => (id, Some(Value::Text(value.clone()))),
                Block::Button(b) => (&b.id, None),
                Block::List { id, .. } => (id, None),
                Block::Table(t) => (&t.id, None),
                _ => continue,
            };
            // Ids that end in a dash carry a number.
            let same = name == id || id.ends_with('-') && name.starts_with(id);
            if same && whole.is_none() {
                whole = Some(name.clone());
            }
            if let Some(value) = value {
                let new = typed.iter().find(|(start, _)| name.starts_with(start));
                fields.insert(name.clone(), new.map_or(value, |(_, v)| v.clone()));
            }
        }
        // The small buttons of the title and of the items.
        let small = view.actions.iter().chain(view.each().flat_map(|b| match b {
            Block::List { items, .. } => items.iter().flat_map(|i| &i.actions).collect(),
            _ => Vec::new(),
        }));
        let whole = whole.or_else(|| small.map(|b| &b.id).find(|i| *i == id).cloned());
        let id = whole.unwrap_or_else(|| panic!("no {id} in {view:#?}"));
        let event = Event {
            place,
            revision: view.revision,
            id,
            action,
            fields,
        };
        // Both places are shown again after each action.
        let before = self.view(Place::Side).revision;
        self.session.send(event).unwrap();
        self.until("answer", |p| {
            let side = p.view(Place::Side);
            let shown = format!("{side:?} {:?}", p.main);
            side.revision > before && !shown.contains("Connecting…")
        });
    }

    fn press(&mut self, place: Place, id: &str) {
        self.act(place, id, Action::Press, &[]);
    }

    /// Opens a table of the tree by its name.
    fn open(&mut self, name: &str) {
        let mut found = None;
        for block in self.view(Place::Side).each() {
            if let Block::List { items, .. } = block {
                found = items.iter().find(|i| i.label == name).map(|i| i.id.clone());
            }
        }
        let id = found.unwrap_or_else(|| panic!("no {name} in {:#?}", self.side));
        self.choose(&id);
    }

    fn query(&mut self, sql: &str) {
        self.press(Place::Side, "query");
        self.act(Place::Main, "run", Action::Press, &[("sql-", text(sql))]);
    }

    fn tables(&self) -> Vec<Table> {
        let mut out = Vec::new();
        for block in self.view(Place::Main).each() {
            if let Block::Table(table) = block {
                out.push(table.clone());
            }
        }
        out
    }

    fn rows(&self) -> Vec<String> {
        let row = |row: &Vec<Option<String>>| {
            let cells = row.iter().map(|c| c.as_deref().unwrap_or("NULL"));
            cells.collect::<Vec<_>>().join("|")
        };
        self.tables()[0].rows.iter().map(row).collect()
    }

    fn says(&self, place: Place, wanted: &str) -> bool {
        format!("{:?}", self.view(place)).contains(wanted)
    }

    /// The connections of the tree: the one in use between brackets, and a dot if open.
    fn connections(&self) -> Vec<String> {
        for block in self.view(Place::Side).each() {
            if let Block::List { id, items, .. } = block
                && id == "tree"
            {
                let name = |i: &Item| {
                    let dot = if i.dim { "" } else { "●" };
                    match i.open {
                        Some(true) => format!("[{}{dot}]", i.label),
                        _ => format!("{}{dot}", i.label),
                    }
                };
                return items.iter().filter(|i| i.depth == 0).map(name).collect();
            }
        }
        Vec::new()
    }

    fn choose(&mut self, id: &str) {
        self.act(Place::Side, "tree", Action::Item(id.into()), &[]);
    }

    fn connect_file(&mut self, file: &str, create: bool) {
        self.press(Place::Side, "new");
        self.act(Place::Main, "kind-", Action::Choose("sqlite".into()), &[]);
        self.act(
            Place::Main,
            "connect",
            Action::Press,
            &[("file-", text(file)), ("create-", Value::On(create))],
        );
    }
}

fn text(text: &str) -> Value {
    Value::Text(text.into())
}

/// What both databases must do alike, on an empty one. `serial` is the type of a key that
/// fills itself.
fn everything(panel: &mut Panel, serial: &str) {
    panel.query(&format!(
        "CREATE TABLE people (id {serial}, name text NOT NULL, note text DEFAULT 'none');
         INSERT INTO people (name, note) VALUES ('Ana', NULL), ('O''Hara \\ Ñ', ''), ('Bea', 'x');
         SELECT name, note FROM people ORDER BY id;"
    ));
    assert_eq!(panel.rows(), ["Ana|NULL", "O'Hara \\ Ñ|", "Bea|x"]);
    assert!(panel.says(Place::Main, "3 rows changed"));

    // The tree learned of the new table.
    panel.open("people");
    assert_eq!(panel.tables()[0].columns, ["id", "name", "note"]);
    assert_eq!(panel.rows(), ["1|Ana|NULL", "2|O'Hara \\ Ñ|", "3|Bea|x"]);

    // Sorting, down and then up to nothing, and filtering.
    panel.act(Place::Main, "rows-", Action::Column(1), &[]);
    panel.act(Place::Main, "rows-", Action::Column(1), &[]);
    assert_eq!(panel.rows()[0], "2|O'Hara \\ Ñ|");
    assert_eq!(panel.tables()[0].columns[1], "name ↓");
    panel.act(Place::Main, "rows-", Action::Column(1), &[]);
    let filter = [("filter-", text("note IS NULL -- why"))];
    panel.act(Place::Main, "filter-", Action::Submit, &filter);
    assert_eq!(panel.rows(), ["1|Ana|NULL"]);
    panel.act(
        Place::Main,
        "filter",
        Action::Press,
        &[("filter-", text("nope ="))],
    );
    assert!(panel.says(Place::Main, "Bad"));
    panel.act(
        Place::Main,
        "filter",
        Action::Press,
        &[("filter-", text(""))],
    );
    assert_eq!(panel.rows().len(), 3);

    // Editing: only what changed, with quotes, and NULL apart from empty.
    let edit = |panel: &mut Panel, row, typed: &[(&str, Value)]| {
        panel.act(Place::Main, "rows-", Action::Cell { row, column: 0 }, &[]);
        let turn = {
            let mut turn = String::new();
            for block in panel.view(Place::Main).each() {
                if let Block::Input(input) = block
                    && let Some(rest) = input.id.strip_prefix("cell-")
                {
                    turn = rest.split('-').next().unwrap().to_owned();
                }
            }
            turn
        };
        let typed: Vec<(String, Value)> = typed
            .iter()
            .map(|(id, value)| (id.replace('#', &turn), value.clone()))
            .collect();
        let typed: Vec<(&str, Value)> = typed
            .iter()
            .map(|(id, v)| (id.as_str(), v.clone()))
            .collect();
        panel.act(Place::Main, "save", Action::Press, &typed);
    };
    edit(
        panel,
        0,
        &[("cell-#-1", text("L'Ana \\")), ("cell-#-2", text("hi"))],
    );
    edit(panel, 1, &[("null-#-2", Value::On(true))]);
    edit(panel, 2, &[("cell-#-2", text(""))]);
    assert_eq!(
        panel.rows(),
        ["1|L'Ana \\|hi", "2|O'Hara \\ Ñ|NULL", "3|Bea|"]
    );
    assert_eq!(panel.notices, ["Saved"; 3]);
    // A refused change keeps the form and says why.
    edit(panel, 0, &[("null-#-1", Value::On(true))]);
    assert!(panel.says(Place::Main, "Bad"));
    panel.press(Place::Main, "cancel-row");
    assert_eq!(panel.rows()[0], "1|L'Ana \\|hi");

    // A new row takes the defaults of what is left empty.
    panel.press(Place::Main, "add");
    let mut name = String::new();
    for block in panel.view(Place::Main).each() {
        if let Block::Input(input) = block
            && input.label.starts_with("name")
        {
            name.clone_from(&input.id);
        }
    }
    panel.act(Place::Main, "save", Action::Press, &[(&name, text("Cid"))]);
    assert_eq!(panel.rows()[3], "4|Cid|none");

    // Deleting takes that row alone.
    let cell = Action::Cell { row: 1, column: 0 };
    panel.act(Place::Main, "rows-", cell, &[]);
    panel.press(Place::Main, "delete");
    assert_eq!(panel.rows(), ["1|L'Ana \\|hi", "3|Bea|", "4|Cid|none"]);

    // An error keeps what ran before it.
    panel.query("SELECT 1 AS one; SELECT * FROM missing;");
    assert_eq!(panel.rows(), ["1"]);
    assert!(panel.says(Place::Main, "missing"));

    // Rows without a key are only read.
    panel.query("CREATE TABLE loose (a text); INSERT INTO loose VALUES ('same'), ('same');");
    panel.open("loose");
    panel.act(
        Place::Main,
        "rows-",
        Action::Cell { row: 0, column: 0 },
        &[],
    );
    assert!(!panel.says(Place::Main, "\"delete\""));

    // Pages, and answers longer than what is kept.
    panel.query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1500)
         INSERT INTO people (name) SELECT 'p' FROM n;
         SELECT * FROM people;",
    );
    assert_eq!(panel.tables()[0].rows.len(), 1000);
    assert!(panel.says(Place::Main, "1503 rows · the first 1000 are shown"));
    panel.open("people");
    assert_eq!(panel.rows().len(), 100);
    panel.press(Place::Main, "next");
    assert!(panel.says(Place::Main, "101–200"));

    panel.press(Place::Main, "structure");
    assert_eq!(panel.rows().len(), 3);
    panel.press(Place::Main, "drop");
    assert!(panel.main.is_none());
    assert!(!panel.says(Place::Side, "people"));
    panel.press(Place::Side, "disconnect-0");
    assert!(!panel.says(Place::Side, "loose"));
}

#[test]
fn a_sqlite_file_is_browsed_and_edited() {
    let folder = tempfile::tempdir().unwrap();
    let mut panel = Panel::new(folder.path(), folder.path());
    // Relative to the project, and never created without asking.
    assert!(panel.says(Place::Side, "No connections"));
    panel.connect_file("data.db", false);
    assert!(panel.says(Place::Main, "Bad"));
    assert!(panel.says(Place::Side, "No connections"));
    assert!(!folder.path().join("data.db").exists());
    panel.connect_file("data.db", true);
    everything(&mut panel, "INTEGER PRIMARY KEY");
    assert!(folder.path().join("data.db").exists());

    // Remembered: the next window opens it with a click.
    let mut again = Panel::new(folder.path(), folder.path());
    assert_eq!(again.connections(), ["data.db"]);
    again.choose("c0");
    assert!(again.says(Place::Side, "loose"));
    assert!(again.main.is_none());
}

#[test]
fn several_connections_stay_open_each_with_its_own() {
    let folder = tempfile::tempdir().unwrap();
    let mut panel = Panel::new(folder.path(), folder.path());
    panel.press(Place::Side, "new");
    assert!(panel.says(Place::Main, "New connection"));
    panel.press(Place::Main, "cancel-form");
    assert!(panel.main.is_none());

    panel.connect_file("a.db", true);
    assert_eq!(panel.connections(), ["[a.db●]"]);
    panel.query("CREATE TABLE only_a (x int); SELECT 'in a';");
    assert!(panel.view(Place::Main).title.ends_with("· a.db"));
    panel.connect_file("b.db", true);
    assert_eq!(panel.connections(), ["a.db●", "[b.db●]"]);
    assert!(!panel.says(Place::Side, "only_a") && panel.main.is_none());

    // Each one comes back as it was left, a form over it aside.
    panel.press(Place::Side, "new");
    panel.choose("c0");
    assert_eq!(panel.connections(), ["[a.db●]", "b.db●"]);
    assert!(panel.says(Place::Side, "only_a"));
    assert_eq!(panel.rows(), ["in a"]);
    // Adding one that is there goes to it.
    panel.connect_file("b.db", false);
    assert_eq!(panel.connections(), ["a.db●", "[b.db●]"]);
    // One that cannot be opened leaves the one in use.
    panel.connect_file("missing.db", false);
    assert_eq!(panel.connections(), ["a.db●", "[b.db●]"]);
    assert!(panel.says(Place::Main, "Bad"));

    // Disconnecting keeps it in the list; removing does not, and touches no file.
    panel.press(Place::Side, "disconnect-1");
    assert_eq!(panel.connections(), ["a.db●", "b.db"]);
    panel.choose("c0");
    // What is open folds.
    panel.choose("c0");
    assert!(!panel.says(Place::Side, "only_a"));
    panel.choose("c0");
    assert!(panel.says(Place::Side, "only_a"));
    panel.press(Place::Side, "remove-0");
    assert_eq!(panel.connections(), ["b.db"]);
    assert!(folder.path().join("a.db").exists());
    assert_eq!(
        Panel::new(folder.path(), folder.path()).connections(),
        ["b.db"]
    );
}

#[test]
fn a_known_server_asks_only_for_its_password() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("pr00fview")).unwrap();
    // Port 1 of this machine: nobody answers.
    let stored = r#"{"version":1,"connections":[{"file":"","host":"127.0.0.1","port":"1",
        "user":"ana","database":"shop","ssl":"off"}]}"#;
    std::fs::write(folder.path().join("pr00fview/sql.json"), stored).unwrap();
    let mut panel = Panel::new(folder.path(), folder.path());
    panel.choose("c0");
    let inputs = |panel: &Panel| {
        let blocks = panel.view(Place::Main).each();
        blocks.filter(|b| matches!(b, Block::Input(_))).count()
    };
    assert_eq!(inputs(&panel), 1);
    assert!(panel.says(Place::Main, "ana · 127.0.0.1:1"));
    let typed = [("password-", text("x"))];
    panel.act(Place::Main, "password-", Action::Submit, &typed);
    assert!(panel.says(Place::Main, "Bad"));
    assert_eq!(panel.connections(), ["127.0.0.1:1"]);
    panel.press(Place::Main, "edit");
    assert_eq!(inputs(&panel), 5);
    panel.press(Place::Main, "remove");
    assert!(panel.main.is_none() && panel.says(Place::Side, "No connections"));
}

#[test]
fn a_file_that_is_no_database_says_so() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("a.db"), "x".repeat(4096)).unwrap();
    let mut panel = Panel::new(folder.path(), folder.path());
    panel.connect_file("a.db", false);
    assert!(panel.says(Place::Main, "not a database"));
}

#[test]
fn a_long_statement_can_be_cancelled() {
    let folder = tempfile::tempdir().unwrap();
    let mut panel = Panel::new(folder.path(), folder.path());
    panel.connect_file("long.db", true);
    cancelled(
        &mut panel,
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT max(i) FROM n",
    );
}

fn cancelled(panel: &mut Panel, sql: &str) {
    panel.press(Place::Side, "query");
    let view = panel.view(Place::Main);
    let mut fields = BTreeMap::new();
    for block in view.each() {
        if let Block::Input(input) = block {
            fields.insert(input.id.clone(), text(sql));
        }
    }
    let event = |id: &str, revision, fields| Event {
        place: Place::Main,
        revision,
        id: id.into(),
        action: Action::Press,
        fields,
    };
    panel
        .session
        .send(event("run", view.revision, fields))
        .unwrap();
    panel.until("cancel button", |p| p.says(Place::Main, "\"cancel\""));
    panel
        .session
        .send(event("cancel", 0, BTreeMap::new()))
        .unwrap();
    panel.until("the end", |p| p.says(Place::Main, "Bad"));
    assert!(!panel.says(Place::Main, "\"cancel\""));
}

/// Needs a server that can be written to: `PR00FVIEW_TEST_POSTGRES=port:password`, user and
/// database `postgres`, on this machine.
#[test]
#[ignore = "needs a disposable PostgreSQL server"]
fn a_postgres_server_is_browsed_and_edited() {
    let server = std::env::var("PR00FVIEW_TEST_POSTGRES").expect("PR00FVIEW_TEST_POSTGRES");
    let (port, password) = server.split_once(':').unwrap();
    let folder = tempfile::tempdir().unwrap();
    let mut panel = Panel::new(folder.path(), folder.path());
    let connect = |panel: &mut Panel, password: &str| {
        let typed = [
            ("host-", text("127.0.0.1")),
            ("port-", text(port)),
            ("password-", text(password)),
        ];
        panel.act(Place::Main, "connect", Action::Press, &typed);
    };
    panel.press(Place::Side, "new");
    connect(&mut panel, "wrong");
    assert!(
        panel.says(Place::Main, "password authentication failed"),
        "{:?}",
        panel.main
    );
    connect(&mut panel, password);
    panel.query("DROP TABLE IF EXISTS people, loose;");
    everything(
        &mut panel,
        "bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY",
    );
    let stored = std::fs::read_to_string(folder.path().join("pr00fview/sql.json")).unwrap();
    assert!(stored.contains("127.0.0.1") && !stored.contains(password));

    // Another database of the server, and back.
    panel.choose("c0");
    connect(&mut panel, password);
    panel.query("DROP DATABASE IF EXISTS side_db");
    panel.query("CREATE DATABASE side_db");
    panel.press(Place::Side, "refresh");
    panel.choose("d:side_db");
    assert!(panel.says(Place::Side, "No tables yet"));
    panel.press(Place::Side, "disconnect-0");
    // The tree asks for the password again.
    panel.choose("c0");
    connect(&mut panel, password);
    cancelled(&mut panel, "SELECT pg_sleep(60)");
    // The types of a server are read as it writes them.
    panel.query("SELECT 1.50::numeric, true, ARRAY[1,2], '{\"a\": 1}'::jsonb, NULL::int");
    assert_eq!(panel.rows(), ["1.50|t|{1,2}|{\"a\": 1}|NULL"]);
}

/// One known server at `port`, and whether its password is said to be in the keyring.
fn known(folder: &Path, port: &str, kept: bool) {
    std::fs::create_dir_all(folder.join("pr00fview")).unwrap();
    let stored = format!(
        r#"{{"version":1,"connections":[{{"file":"","host":"127.0.0.1","port":"{port}",
        "user":"postgres","database":"postgres","ssl":"off","keyring":{kept}}}]}}"#
    );
    std::fs::write(folder.join("pr00fview/sql.json"), stored).unwrap();
}

fn login(port: &str) -> Login {
    Login {
        host: "127.0.0.1".into(),
        port: port.into(),
        user: "postgres".into(),
        database: "postgres".into(),
    }
}

#[test]
fn a_kept_password_is_used_and_leaves_with_its_connection() {
    let folder = tempfile::tempdir().unwrap();
    known(folder.path(), "1", true);
    let vault = Arc::new(Kept::default());
    let mut panel = Panel::with(folder.path(), folder.path(), vault.clone());
    // Gone from the keyring: it is asked for, and nothing is tried.
    panel.choose("c0");
    assert!(panel.says(Place::Main, "no longer in the keyring"));
    panel.press(Place::Main, "cancel-form");

    // Nobody answers at port 1, so the one that is there was tried without asking.
    vault.save(&login("1"), "secret").unwrap();
    panel.choose("c0");
    assert!(panel.says(Place::Main, "Bad"));
    assert!(!panel.says(Place::Main, "no longer"));
    assert!(!panel.says(Place::Main, "secret\""));
    // A connection that fails changes nothing in the keyring.
    let off = [("password-", text("other")), ("keep-", Value::On(false))];
    panel.act(Place::Main, "connect", Action::Press, &off);
    assert_eq!(vault.passwords(), ["secret"]);
    panel.press(Place::Main, "remove");
    assert!(vault.passwords().is_empty());
}

/// PR00FVIEW_TEST_POSTGRES=port:password of a server that can be written to.
#[test]
#[ignore = "needs a PostgreSQL server"]
fn a_password_is_kept_only_when_asked() {
    let server = std::env::var("PR00FVIEW_TEST_POSTGRES").unwrap();
    let (port, password) = server.split_once(':').unwrap();
    let folder = tempfile::tempdir().unwrap();
    known(folder.path(), port, false);
    let file = || std::fs::read_to_string(folder.path().join("pr00fview/sql.json")).unwrap();
    let vault = Arc::new(Kept::default());
    let open = |vault: &Arc<Kept>| Panel::with(folder.path(), folder.path(), vault.clone());
    let typed = |keep| [("password-", text(password)), ("keep-", Value::On(keep))];

    let mut panel = open(&vault);
    panel.choose("c0");
    panel.act(Place::Main, "connect", Action::Press, &typed(false));
    assert!(panel.main.is_none() && vault.passwords().is_empty());
    panel.press(Place::Side, "disconnect-0");
    panel.choose("c0");
    panel.act(Place::Main, "connect", Action::Press, &typed(true));
    assert_eq!(vault.passwords(), [password]);
    assert!(file().contains(r#""keyring": true"#) && !file().contains(&format!("\"{password}\"")));

    // The next time it opens with nothing to write.
    let mut panel = open(&vault);
    panel.choose("c0");
    assert!(panel.main.is_none() && panel.connections()[0].contains('●'));
    // Switched off, it leaves the keyring.
    panel.press(Place::Side, "disconnect-0");
    vault.all.lock().unwrap()[0].1 = "wrong".into();
    panel.choose("c0");
    assert!(panel.says(Place::Main, "Bad"));
    panel.act(Place::Main, "connect", Action::Press, &typed(false));
    assert!(vault.passwords().is_empty() && file().contains(r#""keyring": false"#));

    // A keyring that fails does not stop the connection.
    let broken = Arc::new(Kept {
        broken: true,
        ..Kept::default()
    });
    let mut panel = open(&broken);
    panel.choose("c0");
    panel.act(Place::Main, "connect", Action::Press, &typed(true));
    assert!(panel.main.is_none() && panel.notices.iter().any(|n| n.contains("locked")));
    assert!(file().contains(r#""keyring": false"#));
}

/// Writes to the keyring of the session it runs in: use one of its own (`dbus-run-session`).
/// The one of Windows does not answer over SSH: run it in a session with a desktop.
#[test]
#[ignore = "needs a keyring that can be written to"]
fn the_keyring_of_the_system_keeps_a_password() {
    assert!(std::env::var_os("PR00FVIEW_TEST_KEYRING").is_some());
    let (keyring, login) = (sql::Keyring, login("1"));
    assert_eq!(keyring.read(&login), Ok(None));
    keyring.save(&login, "first").unwrap();
    keyring.save(&login, "ñ second").unwrap();
    assert_eq!(keyring.read(&login), Ok(Some("ñ second".into())));
    let others = [
        Login {
            host: "elsewhere".into(),
            ..login.clone()
        },
        // Another user for the database.
        Login {
            user: login.user.to_uppercase(),
            ..login.clone()
        },
    ];
    for other in &others {
        assert_eq!(keyring.read(other), Ok(None));
        // Nothing to forget is not a failure, and takes nothing else away.
        keyring.forget(other).unwrap();
    }
    assert_eq!(keyring.read(&login), Ok(Some("ñ second".into())));
    keyring.forget(&login).unwrap();
    assert_eq!(keyring.read(&login), Ok(None));
}
