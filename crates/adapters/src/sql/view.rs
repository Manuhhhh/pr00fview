//! What the SQL panel shows for the state it is in.
use pr00fview_core::domain::surface::{Block, Button, Glyph, Input, Item, Table, Tone, View};

use super::{
    Desk, MAX_ROWS, Open, PAGE, Page, Query, Showing, Shown,
    database::{Answer, Kind, Row},
    saved::Connection,
};

/// Characters of a cell in a table; the whole value is shown apart.
const MAX_SHOWN: usize = 300;
/// Answers of one run that are shown.
const MAX_ANSWERS: usize = 6;

fn button(id: &str, label: String) -> Block {
    Block::Button(Button {
        id: id.into(),
        label,
        enabled: true,
        ..Button::default()
    })
}

fn main_button(id: &str, label: String, enabled: bool) -> Block {
    Block::Button(Button {
        id: id.into(),
        label,
        enabled,
        primary: true,
        ..Button::default()
    })
}

fn risky(id: &str, label: String, confirm: String) -> Block {
    Block::Button(Button {
        id: id.into(),
        label,
        enabled: true,
        confirm: Some(confirm),
        ..Button::default()
    })
}

/// The same button with a drawing before its label.
fn with(icon: Glyph, block: Block) -> Block {
    match block {
        Block::Button(button) => Block::Button(Button {
            icon: Some(icon),
            ..button
        }),
        block => block,
    }
}

/// Only a drawing, for what is always at hand.
fn tool(icon: Glyph, id: &str, label: String, confirm: Option<String>) -> Button {
    Button {
        id: id.into(),
        label,
        enabled: true,
        confirm,
        icon: Some(icon),
        compact: true,
        ..Button::default()
    }
}

fn tab(id: &str, label: String, on: bool) -> Block {
    Block::Button(Button {
        id: id.into(),
        label,
        enabled: true,
        on,
        ..Button::default()
    })
}

fn text(text: String, tone: Tone) -> Block {
    Block::Text {
        text,
        tone,
        code: false,
    }
}

fn muted(said: String) -> Block {
    text(said, Tone::Muted)
}

fn code(text: String) -> Block {
    Block::Text {
        text,
        tone: Tone::Normal,
        code: true,
    }
}

fn field(id: String, label: String, value: &str) -> Block {
    Block::Input(Input {
        id,
        label,
        value: value.into(),
        lines: 1,
        ..Input::default()
    })
}

fn short(rows: &[Row]) -> Vec<Row> {
    let cell = |cell: &Option<String>| {
        cell.as_ref()
            .map(|text| match text.char_indices().nth(MAX_SHOWN) {
                Some((end, _)) => format!("{}…", &text[..end]),
                None => text.clone(),
            })
    };
    rows.iter()
        .map(|row| row.iter().map(cell).collect())
        .collect()
}

impl Desk {
    pub(super) fn side_view(&self, revision: u64) -> View {
        let problem = self.problem.clone().map(|p| text(p, Tone::Bad));
        let add = self.t("Agregar conexión", "Add connection");
        let mut blocks: Vec<Block> = problem.into_iter().collect();
        let mut actions = Vec::new();
        if self.entries.is_empty() {
            let none = match self.connecting {
                Some(_) => self.t("Conectando…", "Connecting…"),
                None => self.t("No hay conexiones", "No connections"),
            };
            blocks.push(Block::Center(vec![
                text(none, Tone::Muted),
                with(
                    Glyph::Add,
                    main_button("new", add, self.connecting.is_none()),
                ),
            ]));
        } else {
            actions.push(tool(Glyph::Add, "new", add, None));
            if let Some(open) = &self.open {
                let refresh = self.t("Actualizar", "Refresh");
                actions.push(tool(Glyph::Refresh, "refresh", refresh, None));
                blocks.push(Block::Row(vec![
                    with(Glyph::Console, button("query", self.t("Consulta", "Query"))),
                    with(
                        Glyph::Table,
                        button("new-table", self.t("Nueva tabla", "New table")),
                    ),
                ]));
                blocks.extend(open.problem.clone().map(|p| text(p, Tone::Bad)));
                blocks.push(Block::Input(Input {
                    id: "search".into(),
                    placeholder: self.t("Buscar tablas", "Search tables"),
                    lines: 1,
                    filters: "tree".into(),
                    ..Input::default()
                }));
            }
            blocks.push(Block::List {
                id: "tree".into(),
                items: self.tree(),
                menus: Default::default(),
            });
        }
        View {
            title: "SQL".into(),
            revision,
            blocks,
            actions,
        }
    }

    /// Every connection and, under the one in use, its databases, schemas and tables.
    fn tree(&self) -> Vec<Item> {
        let mut items = Vec::new();
        for (at, entry) in self.entries.iter().enumerate() {
            let id = format!("c{at}");
            let current = self.open.as_ref().filter(|_| self.active == Some(at));
            let connected = current.is_some() || entry.rest.open.is_some();
            let shown = current.filter(|open| !open.folded.contains("c"));
            let (label, detail) = entry.connection.place();
            let mut actions = Vec::new();
            if connected {
                let label = self.t("Desconectar", "Disconnect");
                actions.push(tool(Glyph::Power, &format!("disconnect-{at}"), label, None));
            }
            let (label_of, asks) = self.removing();
            let remove = format!("remove-{at}");
            actions.push(tool(Glyph::Trash, &remove, label_of, Some(asks)));
            items.push(Item {
                // The databases of a server are under it.
                detail: match shown.is_some_and(|open| !open.connection.sqlite()) {
                    true => String::new(),
                    false => self.waiting(&id).unwrap_or(detail),
                },
                id,
                label,
                open: Some(shown.is_some()),
                icon: Some(match entry.connection.sqlite() {
                    true => Glyph::Database,
                    false => Glyph::Server,
                }),
                dim: !connected,
                actions,
                ..Item::default()
            });
            if let Some(open) = shown {
                self.databases(open, &mut items);
            }
        }
        items
    }

    /// What an item says while it is being connected.
    fn waiting(&self, id: &str) -> Option<String> {
        let this = self.connecting.as_deref() == Some(id);
        this.then(|| self.t("Conectando…", "Connecting…"))
    }

    fn databases(&self, open: &Open, items: &mut Vec<Item>) {
        // A file is its only database.
        if open.connection.sqlite() {
            self.objects(open, 1, items);
            return;
        }
        let current = &open.connection.database;
        let listed = open.others.contains(current);
        let first = (!listed).then_some(current);
        for name in first.into_iter().chain(&open.others) {
            let id = format!("d:{name}");
            let shown = name == current && !open.folded.contains(&id);
            items.push(Item {
                detail: self.waiting(&id).unwrap_or_default(),
                id,
                label: name.clone(),
                depth: 1,
                open: Some(shown),
                icon: Some(Glyph::Database),
                dim: name != current,
                ..Item::default()
            });
            if shown {
                self.objects(open, 2, items);
            }
        }
    }

    fn objects(&self, open: &Open, depth: usize, items: &mut Vec<Item>) {
        if open.objects.is_empty() {
            items.push(Item {
                id: "none".into(),
                label: self.t("Todavía no hay tablas", "No tables yet"),
                depth,
                dim: true,
                ..Item::default()
            });
        }
        let page = self.page.as_ref().filter(|_| self.shown == Shown::Page);
        let mut schema = "";
        for (at, object) in open.objects.iter().enumerate() {
            let id = format!("s:{}", object.schema);
            let shown = !open.folded.contains(&id);
            if object.schema != schema {
                schema = &object.schema;
                let count = open.objects.iter().filter(|o| o.schema == schema).count();
                items.push(Item {
                    id,
                    label: schema.into(),
                    detail: count.to_string(),
                    depth,
                    open: Some(shown),
                    icon: Some(Glyph::Folder),
                    ..Item::default()
                });
            }
            if shown {
                items.push(Item {
                    id: at.to_string(),
                    label: object.name.clone(),
                    detail: match object.kind {
                        Kind::MaterializedView => self.t("materializada", "materialized"),
                        _ => String::new(),
                    },
                    depth: depth + usize::from(!object.schema.is_empty()),
                    selected: page.is_some_and(|p| p.object == *object),
                    icon: Some(match object.kind {
                        Kind::Table => Glyph::Table,
                        _ => Glyph::View,
                    }),
                    ..Item::default()
                });
            }
        }
    }

    fn form_blocks(&self) -> Vec<Block> {
        let (form, from) = (&self.form, &self.form.from);
        let id = |name: &str| format!("{name}-{}", form.turn);
        let kept = form.entry.is_some_and(|at| self.entries[at].kept);
        let password = Block::Input(Input {
            id: id("password"),
            label: self.t("Contraseña", "Password"),
            placeholder: match kept && form.brief {
                true => self.t("La del llavero", "The one in the keyring"),
                false => String::new(),
            },
            secret: true,
            lines: 1,
            ..Input::default()
        });
        let keep = Block::Toggle {
            id: id("keep"),
            label: self.t(
                "Guardar la contraseña en el llavero",
                "Save the password in the keyring",
            ),
            on: kept,
        };
        let mut blocks = Vec::new();
        // Above the fields: below them it could be out of sight.
        let problem = form.problem.clone().map(|p| text(p, Tone::Bad));
        if form.brief {
            blocks.push(Block::Heading(from.name()));
            blocks.extend(problem);
            let port = if from.port.is_empty() {
                "5432"
            } else {
                &from.port
            };
            blocks.push(muted(format!("{} · {}:{port}", from.user, from.host)));
            blocks.push(password);
            blocks.push(keep);
        } else {
            blocks.push(Block::Heading(match form.entry {
                Some(at) => self.entries[at].connection.name(),
                None => self.t("Nueva conexión", "New connection"),
            }));
            blocks.extend(problem);
            blocks.push(Block::Select {
                id: id("kind"),
                label: self.t("Motor", "Engine"),
                options: vec![
                    ("postgres".into(), "PostgreSQL".into()),
                    ("sqlite".into(), "SQLite".into()),
                ],
                value: if form.sqlite { "sqlite" } else { "postgres" }.into(),
            });
            if form.sqlite {
                blocks.extend(self.file_fields(&id, from));
            } else {
                blocks.extend(self.server_fields(&id, from, password));
                blocks.push(keep);
            }
            if form.entry.is_none() {
                blocks.push(Block::Toggle {
                    id: id("remember"),
                    label: self.t("Recordar la conexión", "Remember the connection"),
                    on: true,
                });
            }
        }
        let label = match (self.connecting.is_some(), form.entry) {
            (true, _) => self.t("Conectando…", "Connecting…"),
            (_, Some(_)) => self.t("Conectar", "Connect"),
            (_, None) => self.t("Agregar", "Add"),
        };
        let mut row = vec![
            main_button("connect", label, self.connecting.is_none()),
            button("cancel-form", self.t("Cancelar", "Cancel")),
        ];
        if form.brief {
            row.push(button("edit", self.t("Editar", "Edit")));
        }
        if form.entry.is_some() {
            let (label, asks) = self.removing();
            row.push(risky("remove", label, asks));
        }
        blocks.push(Block::Row(row));
        vec![Block::Center(blocks)]
    }

    /// The label of what takes a connection away, and what it asks.
    fn removing(&self) -> (String, String) {
        (
            self.t("Quitar", "Remove"),
            self.t(
                "¿Quitarla de la lista? La base no se toca",
                "Remove it from the list? The database is not touched",
            ),
        )
    }

    fn file_fields(&self, id: &dyn Fn(&str) -> String, from: &Connection) -> Vec<Block> {
        vec![
            Block::Input(Input {
                id: id("file"),
                label: self.t("Archivo", "File"),
                value: from.file.clone(),
                placeholder: "data/app.db".into(),
                lines: 1,
                ..Input::default()
            }),
            Block::Toggle {
                id: id("create"),
                label: self.t("Crearlo si no existe", "Create it if missing"),
                on: false,
            },
        ]
    }

    fn server_fields(
        &self,
        id: &dyn Fn(&str) -> String,
        from: &Connection,
        password: Block,
    ) -> Vec<Block> {
        vec![
            Block::Row(vec![
                field(id("host"), self.t("Servidor", "Host"), &from.host),
                field(id("port"), self.t("Puerto", "Port"), &from.port),
            ]),
            field(id("database"), self.t("Base", "Database"), &from.database),
            Block::Row(vec![
                field(id("user"), self.t("Usuario", "User"), &from.user),
                password,
            ]),
            Block::Select {
                id: id("ssl"),
                label: "SSL".into(),
                options: vec![
                    (
                        "prefer".into(),
                        self.t("Si el servidor lo ofrece", "If the server offers it"),
                    ),
                    ("require".into(), self.t("Siempre", "Always")),
                    ("off".into(), self.t("Nunca", "Never")),
                ],
                value: from.ssl.clone(),
            },
        ]
    }

    /// A title that says where it is: with several connections, what is run must not go to
    /// another one by mistake.
    fn on(&self, title: &str) -> String {
        let Some(open) = &self.open else {
            return title.to_owned();
        };
        match (open.connection.sqlite(), open.connection.place()) {
            (true, (file, _)) => format!("{title} · {file}"),
            (false, (server, database)) => format!("{title} · {database} @ {server}"),
        }
    }

    /// `busy`: what it shows while the database works on something slow.
    pub(super) fn main_view(&self, revision: u64, busy: bool) -> Option<View> {
        let shown = match self.shown {
            Shown::Nothing => None,
            Shown::Form => Some((self.t("Conexión", "Connection"), self.form_blocks())),
            Shown::Page => self
                .page
                .as_ref()
                .map(|page| (self.on(&page.object.title()), self.page_blocks(page))),
            Shown::Query => self.query.as_ref().map(|query| {
                (
                    self.on(&self.t("Consulta", "Query")),
                    self.query_blocks(query, busy),
                )
            }),
        };
        let (title, mut blocks) = match (shown, busy) {
            (None, false) => return None,
            (shown, _) => shown.unwrap_or(("SQL".into(), Vec::new())),
        };
        if busy {
            blocks.insert(
                0,
                Block::Row(vec![
                    text(self.t("Trabajando…", "Working…"), Tone::Muted),
                    button("cancel", self.t("Cancelar", "Cancel")),
                ]),
            );
        }
        Some(View {
            title,
            revision,
            blocks,
            ..View::default()
        })
    }

    fn page_blocks(&self, page: &Page) -> Vec<Block> {
        let table = page.object.kind == Kind::Table;
        let structure = page.showing == Showing::Structure;
        let mut row = vec![
            tab("data", self.t("Datos", "Data"), !structure),
            tab("structure", self.t("Estructura", "Structure"), structure),
            with(
                Glyph::Console,
                button("select", self.t("Consultar", "Query it")),
            ),
        ];
        if table {
            row.push(with(
                Glyph::Add,
                button("add", self.t("Nueva fila", "New row")),
            ));
        }
        let mut blocks = vec![Block::Row(row)];
        let problem = page.problem.clone().map(|p| text(p, Tone::Bad));
        match page.showing {
            Showing::Structure => {
                blocks.extend(problem);
                blocks.extend(self.structure(page, table));
            }
            Showing::NewRow => {
                blocks.push(Block::Heading(self.t("Nueva fila", "New row")));
                blocks.push(text(
                    self.t(
                        "Una columna vacía toma su valor por defecto",
                        "An empty column takes its default",
                    ),
                    Tone::Muted,
                ));
                blocks.extend(self.cells(page, None));
                blocks.extend(problem);
                blocks.push(Block::Row(vec![
                    main_button("save", self.t("Agregar", "Add"), true),
                    button("cancel-row", self.t("Volver", "Back")),
                ]));
            }
            Showing::Rows | Showing::Row(_) => {
                let last = page.offset + page.rows.len();
                let range = match page.rows.is_empty() {
                    true => self.t("Sin filas", "No rows"),
                    false => format!("{}–{last}", page.offset + 1),
                };
                let step = |icon, id: &str, label: String, enabled| {
                    Block::Button(Button {
                        enabled,
                        ..tool(icon, id, label, None)
                    })
                };
                let refresh = self.t("Actualizar", "Refresh");
                blocks.push(Block::Row(vec![
                    Block::Input(Input {
                        id: format!("filter-{}", page.turn),
                        value: page.filter.clone(),
                        placeholder: self.t(
                            "Condición, como: id > 10 AND name LIKE 'a%'",
                            "Condition, such as: id > 10 AND name LIKE 'a%'",
                        ),
                        lines: 1,
                        ..Input::default()
                    }),
                    button("filter", self.t("Filtrar", "Filter")),
                    step(
                        Glyph::Previous,
                        "previous",
                        self.t("Anteriores", "Previous"),
                        page.offset > 0,
                    ),
                    text(range, Tone::Muted),
                    step(Glyph::Next, "next", self.t("Siguientes", "Next"), page.more),
                    step(Glyph::Refresh, "reload", refresh, true),
                ]));
                let selected = match page.showing {
                    Showing::Row(at) => Some(at),
                    _ => None,
                };
                let columns = page.columns.iter().enumerate().map(|(at, column)| {
                    let mark = match page.sort {
                        Some((sorted, down)) if sorted == at => {
                            if down {
                                " ↓"
                            } else {
                                " ↑"
                            }
                        }
                        _ => "",
                    };
                    format!("{}{mark}", column.name)
                });
                if selected.is_none() {
                    blocks.extend(problem.clone());
                }
                if !page.columns.is_empty() {
                    blocks.push(Block::Table(Table {
                        // Another page starts at its top.
                        id: format!("rows-{}", page.offset),
                        columns: columns.collect(),
                        rows: short(&page.rows),
                        selected,
                    }));
                }
                if let Some(at) = selected {
                    blocks.push(Block::Heading(self.t("Fila", "Row")));
                    blocks.extend(self.cells(page, page.rows.get(at)));
                    blocks.extend(problem);
                    let mut row = vec![button("cancel-row", self.t("Cerrar", "Close"))];
                    if table && page.this(at).is_some() {
                        row.insert(0, main_button("save", self.t("Guardar", "Save"), true));
                        row.push(risky(
                            "delete",
                            self.t("Borrar fila", "Delete row"),
                            self.t("¿Borrar esta fila?", "Delete this row?"),
                        ));
                    } else if table {
                        blocks.push(text(
                            self.t(
                                "Sin clave primaria: la fila solo se puede ver",
                                "Without a primary key the row can only be read",
                            ),
                            Tone::Muted,
                        ));
                    }
                    blocks.push(Block::Row(row));
                }
            }
        }
        blocks
    }

    /// A field per column, with the values of `row` or empty.
    fn cells(&self, page: &Page, row: Option<&Row>) -> Vec<Block> {
        let each = page.columns.iter().enumerate().map(|(at, column)| {
            let value = row.and_then(|row| row.get(at)).and_then(Option::as_ref);
            let key = if column.key { " · PK" } else { "" };
            let label = format!("{} · {}{key}", column.name, column.kind);
            if !Page::editable(value) {
                let shown = short(&[vec![value.cloned()]]);
                let shown = shown.into_iter().flatten().flatten().next();
                return vec![text(label, Tone::Muted), code(shown.unwrap_or_default())];
            }
            let long = value.is_some_and(|v| v.contains('\n') || v.len() > 200);
            vec![Block::Row(vec![
                Block::Input(Input {
                    id: format!("cell-{}-{at}", page.turn),
                    label,
                    value: value.cloned().unwrap_or_default(),
                    placeholder: match (row, &column.default) {
                        (Some(_), _) if value.is_none() => "NULL".into(),
                        (None, Some(default)) => default.clone(),
                        _ => String::new(),
                    },
                    lines: if long { 5 } else { 1 },
                    ..Input::default()
                }),
                Block::Toggle {
                    id: format!("null-{}-{at}", page.turn),
                    label: "NULL".into(),
                    on: row.is_some() && value.is_none(),
                },
            ])]
        });
        each.flatten().collect()
    }

    fn structure(&self, page: &Page, table: bool) -> Vec<Block> {
        let yes = |is: bool| Some(if is { "✓" } else { "" }.to_owned());
        let columns = page.columns.iter().map(|c| {
            vec![
                Some(c.name.clone()),
                Some(c.kind.clone()),
                yes(c.key),
                yes(c.nullable),
                Some(c.default.clone().unwrap_or_default()),
            ]
        });
        let mut blocks = vec![Block::Table(Table {
            id: "columns".into(),
            columns: vec![
                self.t("Columna", "Column"),
                self.t("Tipo", "Type"),
                self.t("Clave", "Key"),
                self.t("Admite NULL", "Nullable"),
                self.t("Por defecto", "Default"),
            ],
            rows: columns.collect(),
            selected: None,
        })];
        if !page.details.is_empty() {
            blocks.push(Block::Heading(self.t("Definiciones", "Definitions")));
            for (name, definition) in &page.details {
                blocks.push(text(name.clone(), Tone::Muted));
                blocks.push(code(definition.clone()));
            }
        }
        let mut row = Vec::new();
        if table {
            row.push(button(
                "add-column",
                self.t("Agregar columna", "Add column"),
            ));
        }
        let name = page.object.title();
        row.push(risky(
            "drop",
            match page.object.kind {
                Kind::Table => self.t("Borrar tabla", "Delete table"),
                _ => self.t("Borrar vista", "Delete view"),
            },
            match self.spanish {
                true => format!("¿Borrar {name} y todo lo que contiene?"),
                false => format!("Delete {name} and all it holds?"),
            },
        ));
        blocks.push(Block::Row(row));
        blocks
    }

    fn query_blocks(&self, query: &Query, busy: bool) -> Vec<Block> {
        let mut blocks = vec![Block::Input(Input {
            id: format!("sql-{}", query.turn),
            value: query.initial.clone(),
            placeholder: "SELECT …".into(),
            lines: 10,
            ..Input::default()
        })];
        let label = self.t("Ejecutar (Ctrl+Enter)", "Run (Ctrl+Enter)");
        let mut row = vec![with(Glyph::Play, main_button("run", label, !busy))];
        if !self.history.is_empty() {
            let line = |sql: &String| {
                sql.split_whitespace()
                    .take(12)
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let mut options = vec![(String::new(), self.t("Historial", "History"))];
            let past = self.history.iter().enumerate();
            options.extend(past.map(|(at, sql)| (at.to_string(), line(sql))));
            row.push(Block::Select {
                id: format!("history-{}", query.turn),
                label: String::new(),
                options,
                value: String::new(),
            });
        }
        blocks.push(Block::Row(row));
        if query.running {
            return blocks;
        }
        blocks.extend(query.problem.clone().map(|p| text(p, Tone::Bad)));
        if let Some(took) = query.took {
            let ms = took.as_millis();
            let count = query.answers.len();
            blocks.push(text(
                match (self.spanish, count == 1) {
                    (true, true) => format!("1 sentencia en {ms} ms"),
                    (true, false) => format!("{count} sentencias en {ms} ms"),
                    (false, true) => format!("1 statement in {ms} ms"),
                    (false, false) => format!("{count} statements in {ms} ms"),
                },
                Tone::Muted,
            ));
        }
        let skipped = query.answers.len().saturating_sub(MAX_ANSWERS);
        for (at, answer) in query.answers.iter().enumerate().skip(skipped) {
            blocks.push(text(self.outcome(answer), Tone::Good));
            let Some(columns) = &answer.columns else {
                continue;
            };
            let chosen = query.cell.filter(|cell| cell.0 == at);
            blocks.push(Block::Table(Table {
                id: format!("result-{at}"),
                columns: columns.clone(),
                rows: short(&answer.rows),
                selected: chosen.map(|cell| cell.1),
            }));
            let cell = chosen.and_then(|(_, row, column)| answer.rows.get(row)?.get(column));
            if let Some(value) = cell {
                blocks.push(code(value.clone().unwrap_or_else(|| "NULL".into())));
            }
        }
        blocks
    }

    fn outcome(&self, answer: &Answer) -> String {
        let count = answer.count;
        let kept = answer.rows.len();
        let one = count == 1;
        let rows = match (self.spanish, one) {
            (true, true) => "fila",
            (true, false) => "filas",
            (false, true) => "row",
            (false, false) => "rows",
        };
        match (&answer.columns, self.spanish) {
            (None, true) => {
                let changed = if one { "cambiada" } else { "cambiadas" };
                format!("Hecho · {count} {rows} {changed}")
            }
            (None, false) => format!("Done · {count} {rows} changed"),
            (Some(_), true) if count > kept as u64 => {
                format!("{count} {rows} · se ven las primeras {kept}")
            }
            (Some(_), false) if count > kept as u64 => {
                format!("{count} {rows} · the first {kept} are shown")
            }
            (Some(_), _) => format!("{count} {rows}"),
        }
    }
}

const _: () = assert!(PAGE < MAX_ROWS);
