//! What a running panel holds: its program, its views and its fields.
use super::*;

pub(super) enum State {
    Starting,
    Running(Box<dyn PanelSession>),
    /// Not allowed to run in this project.
    Denied,
    NoProject,
    Stopped(String),
}

pub(super) struct Surface {
    pub(super) run: usize,
    pub(super) state: State,
    pub(super) side: Option<Shown>,
    pub(super) main: Option<Shown>,
    pub(super) bottom: Option<Shown>,
    pub(super) header: Option<Shown>,
    pub(super) fields: HashMap<(Place, String), Field>,
    /// The button whose question is on screen.
    pub(super) confirming: Option<(Place, String)>,
    /// The select whose list is open.
    pub(super) picking: Option<(Place, String)>,
    /// The user did something and its answer is on its way.
    pub(super) asked: bool,
    /// The same for what is under the code.
    pub(super) asked_below: bool,
    /// It was done out of its panel, which opens if the answer goes over the code.
    pub(super) outside: bool,
    /// The file asked for while it was starting.
    pub(super) waiting: Option<Event>,
}

/// A view with what is long taken out of it, to be drawn by rows.
pub(super) struct Shown {
    pub(super) view: View,
    pub(super) items: HashMap<String, Rc<Vec<Item>>>,
    pub(super) tables: HashMap<String, Rc<Grid>>,
    pub(super) scroll: ScrollHandle,
    pub(super) rows: HashMap<String, UniformListScrollHandle>,
    pub(super) across: HashMap<String, ScrollHandle>,
}

pub(super) struct Grid {
    pub(super) table: Table,
    pub(super) widths: Vec<f32>,
}

pub(super) enum Field {
    /// The text it was last given, apart from what was written since.
    Text(String, Entity<Editor>),
    On(bool, bool),
    Choice(String, String, ScrollHandle),
}

pub(super) fn no_permission() -> String {
    tr("no tiene permiso", "it has no permission").into()
}

/// Lines of output that are drawn: all of them are laid out each time.
pub(super) const OUTPUT_LINES: usize = 2_000;

/// The lines of `text` that are drawn, and how many come before them.
pub(super) fn tail(text: &str) -> (usize, Vec<&str>) {
    let hidden = text.lines().count().saturating_sub(OUTPUT_LINES);
    (hidden, text.lines().skip(hidden).collect())
}

/// It is text to be read as it grows, such as that of a build.
pub(super) fn is_output(view: &View) -> bool {
    view.each()
        .any(|block| matches!(block, Block::Text { code: true, .. }))
}

/// The end of the output was in view, or there was none: what comes next is shown too.
pub(super) fn follows(before: Option<&Shown>) -> bool {
    before.is_none_or(|b| {
        let hidden = b.scroll.max_offset().y + b.scroll.offset().y;
        !is_output(&b.view) || hidden < px(4.)
    })
}

impl Surface {
    /// Sends what is about no view.
    /// While it starts, it is kept for when it can.
    pub(super) fn ask(&mut self, event: Event) -> Result<(), String> {
        match &self.state {
            State::Running(session) => return session.send(event),
            State::Stopped(why) => return Err(why.clone()),
            State::Denied => return Err(no_permission()),
            State::NoProject => {
                return Err(tr("no hay un proyecto abierto", "no project is open").into());
            }
            State::Starting => self.waiting = Some(event),
        }
        Ok(())
    }
}

impl Shown {
    pub(super) fn new(mut view: View, before: Option<Self>) -> Self {
        let mut shown = Self {
            items: HashMap::new(),
            tables: HashMap::new(),
            scroll: ScrollHandle::new(),
            rows: HashMap::new(),
            across: HashMap::new(),
            view: View::default(),
        };
        // What keeps its id keeps its scroll.
        if let Some(before) = before {
            shown.scroll = before.scroll;
            shown.rows = before.rows;
            shown.across = before.across;
        }
        for block in view.each_mut() {
            match block {
                Block::List { id, items, .. } => {
                    let items = std::mem::take(items);
                    shown.items.insert(id.clone(), Rc::new(items));
                }
                Block::Table(table) => {
                    let id = table.id.clone();
                    let widths = column_widths(table);
                    let grid = Grid {
                        widths: (widths.into_iter())
                            .map(|w| w as f32 * CHARACTER + 18.)
                            .collect(),
                        table: std::mem::take(table),
                    };
                    table.id.clone_from(&id);
                    shown.tables.insert(id, Rc::new(grid));
                }
                _ => {}
            }
        }
        let (items, tables) = (&shown.items, &shown.tables);
        shown
            .rows
            .retain(|id, _| items.contains_key(id) || tables.contains_key(id));
        shown.across.retain(|id, _| tables.contains_key(id));
        for id in items.keys().chain(tables.keys()) {
            shown.rows.entry(id.clone()).or_default();
        }
        for id in tables.keys() {
            shown.across.entry(id.clone()).or_default();
        }
        shown.view = view;
        shown
    }
}

impl Surface {
    pub(super) fn shown(&self, place: Place) -> Option<&Shown> {
        match place {
            Place::Side => self.side.as_ref(),
            Place::Main => self.main.as_ref(),
            Place::Bottom => self.bottom.as_ref(),
            Place::Header => self.header.as_ref(),
        }
    }

    /// What every field holds; where both places have one id, that of `place` counts.
    pub(super) fn fields(&self, place: Place, cx: &App) -> BTreeMap<String, Value> {
        let mut out = BTreeMap::new();
        for own in [false, true] {
            for ((at, id), field) in &self.fields {
                if (*at == place) != own {
                    continue;
                }
                let value = match field {
                    Field::Text(_, editor) => Value::Text(editor.read(cx).text().to_owned()),
                    Field::On(_, on) => Value::On(*on),
                    Field::Choice(_, value, _) => Value::Text(value.clone()),
                };
                out.insert(id.clone(), value);
            }
        }
        out
    }

    /// The fields of `place` follow `view`: those that stay keep what was written, unless
    /// they are given something else. Returns the new one to write in, of several lines or a
    /// password asked for first, and, for each that
    /// left, the one in its place.
    pub(super) fn follow(
        &mut self,
        place: Place,
        view: Option<&View>,
        cx: &mut Context<ReviewView>,
    ) -> (Option<Entity<Editor>>, Vec<Replaced>) {
        let inputs = |view: &View| -> Vec<String> {
            let inputs = view.each().filter_map(|block| match block {
                Block::Input(input) => Some(input.id.clone()),
                _ => None,
            });
            inputs.collect()
        };
        let before = self.shown(place).map(|s| inputs(&s.view));
        let now = view.map(inputs).unwrap_or_default();
        let mut old = HashMap::new();
        for (key, field) in std::mem::take(&mut self.fields) {
            if key.0 == place {
                old.insert(key.1, field);
            } else {
                self.fields.insert(key, field);
            }
        }
        let mut large = None;
        let first = now.first().cloned();
        for block in view.into_iter().flat_map(View::each) {
            let (id, field) = match block {
                Block::Input(input) => {
                    let several = several_lines(input);
                    let field = match old.remove(&input.id) {
                        Some(Field::Text(given, editor)) => {
                            if given != input.value {
                                editor.update(cx, |e, cx| e.reload(input.value.clone(), cx));
                            }
                            Field::Text(input.value.clone(), editor)
                        }
                        _ => {
                            let editor = cx.new(|cx| {
                                let mut editor = match several {
                                    true => Editor::text_box(cx),
                                    false => Editor::search_input(cx),
                                };
                                editor.set_secret(input.secret);
                                editor.reload(input.value.clone(), cx);
                                editor
                            });
                            cx.subscribe(&editor, |_, _, _: &TextChanged, cx| cx.notify())
                                .detach();
                            if several || input.secret && first.as_ref() == Some(&input.id) {
                                large.get_or_insert(editor.clone());
                            }
                            Field::Text(input.value.clone(), editor)
                        }
                    };
                    (&input.id, field)
                }
                Block::Toggle { id, on, .. } => {
                    let now = match old.remove(id) {
                        Some(Field::On(given, now)) if given == *on => now,
                        _ => *on,
                    };
                    (id, Field::On(*on, now))
                }
                Block::Select { id, value, .. } => {
                    let field = match old.remove(id) {
                        Some(Field::Choice(given, now, handle)) => {
                            let now = if given == *value { now } else { value.clone() };
                            Field::Choice(value.clone(), now, handle)
                        }
                        _ => Field::Choice(value.clone(), value.clone(), ScrollHandle::new()),
                    };
                    (id, field)
                }
                _ => continue,
            };
            self.fields.insert((place, id.clone()), field);
        }
        let pairs = before.unwrap_or_default().into_iter().zip(now);
        let replaced = pairs.filter_map(|(before, now)| {
            match (old.remove(&before)?, self.fields.get(&(place, now))?) {
                (Field::Text(_, gone), Field::Text(_, editor)) => Some((gone, editor.clone())),
                _ => None,
            }
        });
        (large, replaced.collect())
    }
}

pub(super) fn several_lines(input: &Input) -> bool {
    !input.secret && (input.lines > 1 || input.value.contains('\n'))
}
