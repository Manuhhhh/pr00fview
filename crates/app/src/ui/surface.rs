//! Panels and file viewers share permission checks, process lifetime and event delivery.
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Range,
    path::Path,
    rc::Rc,
    sync::Arc,
};

use crate::ui::keys;
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, Focusable as _, FontWeight,
    KeystrokeEvent, ListSizingBehavior, Modifiers, MouseButton, MouseDownEvent, Render,
    ScrollHandle, SharedString, Stateful, UniformListScrollHandle, Window, div, point, prelude::*,
    px, rgb, uniform_list,
};
use pr00fview_core::domain::keymap::Command;
use pr00fview_core::{
    domain::surface::{
        Action, Block, Button, Creation, Event, Glyph, Input, Item, Layout, Place, Strokes, Table,
        Tone, Update, Value, View, column_widths, matching, row_text,
    },
    ports::surface::{PanelProgram, PanelSession},
};

mod around;
mod viewer;
pub use viewer::ViewerInfo;

use super::{
    ReviewView,
    editor::{Editor, Pan, TextChanged},
    extensions::Runs,
    navigation::Panel,
    scrollbar::{Scrolled, scrollbar, sideways},
    settings::{zf, zpx},
    style::*,
    theme::ink,
};
use crate::language::{Language, localize, tr};

/// An extension with a panel of its own.
#[derive(Clone)]
pub struct PanelInfo {
    pub id: String,
    pub name: String,
    pub icon: Strokes,
    /// What it offers to create in the menu of the explorer.
    pub creates: Vec<Creation>,
    /// It fills part of the bar at the top, so it starts with the project.
    pub header: bool,
    /// Shipped with Pr00fview: it asks for no permission and needs no project.
    pub built_in: bool,
}

/// Bind a panel or a viewer. Only a viewer takes a project-relative file.
pub type BindPanel =
    Arc<dyn Fn(Option<&Path>, &str, Option<&Path>) -> Option<Box<dyn PanelProgram>> + Send + Sync>;

const ROW: f32 = 24.;
/// Height of an item of a list.
const ITEM: f32 = 26.;
/// Rows a long list keeps in view when there is little room.
const LEAST_ROWS: f32 = 7.;
/// Width of a character of a table, which is in the font of the code.
const CHARACTER: f32 = 7.4;

#[derive(Default)]
pub(super) struct Surfaces {
    open: HashMap<String, Surface>,
    viewer: Option<viewer::Viewer>,
    /// Starts so far: what an older one says is dropped.
    runs: usize,
    /// The main place covers the code. Opening a file takes it away; acting on the panel
    /// brings it back.
    front: bool,
    /// The field that takes the keyboard when it is drawn.
    focus: Option<Entity<Editor>>,
    /// Fields that left with another in their place, which keeps the keyboard they had.
    replaced: Vec<Replaced>,
    /// What is under the code, and the menu that is open.
    around: around::Around,
}

/// A place of one panel, known by its number among the panels.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Spot {
    panel: usize,
    place: Place,
}

/// The beginning of the names of what is drawn there.
impl std::fmt::Debug for Spot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}{}", self.place, self.panel)
    }
}

/// A field that left and the one in its place.
type Replaced = (Entity<Editor>, Entity<Editor>);

enum State {
    Starting,
    Running(Box<dyn PanelSession>),
    /// Not allowed to run in this project.
    Denied,
    NoProject,
    Stopped(String),
}

struct Surface {
    run: usize,
    state: State,
    side: Option<Shown>,
    main: Option<Shown>,
    bottom: Option<Shown>,
    header: Option<Shown>,
    fields: HashMap<(Place, String), Field>,
    /// The button whose question is on screen.
    confirming: Option<(Place, String)>,
    /// The select whose list is open.
    picking: Option<(Place, String)>,
    /// The user did something and its answer is on its way.
    asked: bool,
    /// The same for what is under the code.
    asked_below: bool,
    /// It was done out of its panel, which opens if the answer goes over the code.
    outside: bool,
    /// The file asked for while it was starting.
    waiting: Option<Event>,
}

/// A view with what is long taken out of it, to be drawn by rows.
struct Shown {
    view: View,
    items: HashMap<String, Rc<Vec<Item>>>,
    tables: HashMap<String, Rc<Grid>>,
    scroll: ScrollHandle,
    rows: HashMap<String, UniformListScrollHandle>,
    across: HashMap<String, ScrollHandle>,
}

struct Grid {
    table: Table,
    widths: Vec<f32>,
}

enum Field {
    /// The text it was last given, apart from what was written since.
    Text(String, Entity<Editor>),
    On(bool, bool),
    Choice(String, String, ScrollHandle),
}

fn no_permission() -> String {
    tr("no tiene permiso", "it has no permission").into()
}

/// Lines of output that are drawn: all of them are laid out each time.
const OUTPUT_LINES: usize = 2_000;

/// The lines of `text` that are drawn, and how many come before them.
fn tail(text: &str) -> (usize, Vec<&str>) {
    let hidden = text.lines().count().saturating_sub(OUTPUT_LINES);
    (hidden, text.lines().skip(hidden).collect())
}

/// It is text to be read as it grows, such as that of a build.
fn is_output(view: &View) -> bool {
    view.each()
        .any(|block| matches!(block, Block::Text { code: true, .. }))
}

/// The end of the output was in view, or there was none: what comes next is shown too.
fn follows(before: Option<&Shown>) -> bool {
    before.is_none_or(|b| {
        let hidden = b.scroll.max_offset().y + b.scroll.offset().y;
        !is_output(&b.view) || hidden < px(4.)
    })
}

impl Surface {
    /// Sends what is about no view.
    /// While it starts, it is kept for when it can.
    fn ask(&mut self, event: Event) -> Result<(), String> {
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
    fn new(mut view: View, before: Option<Self>) -> Self {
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
    fn shown(&self, place: Place) -> Option<&Shown> {
        match place {
            Place::Side => self.side.as_ref(),
            Place::Main => self.main.as_ref(),
            Place::Bottom => self.bottom.as_ref(),
            Place::Header => self.header.as_ref(),
        }
    }

    /// What every field holds; where both places have one id, that of `place` counts.
    fn fields(&self, place: Place, cx: &App) -> BTreeMap<String, Value> {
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
    fn follow(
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

fn several_lines(input: &Input) -> bool {
    !input.secret && (input.lines > 1 || input.value.contains('\n'))
}

/// How a select is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Boxed,
    /// Boxed, as wide as its place.
    Wide,
    /// A line of settings.
    Line,
}

fn drawn(glyph: Glyph) -> Icon {
    match glyph {
        Glyph::Add => Icon::Plus,
        Glyph::Close => Icon::Close,
        Glyph::Refresh => Icon::Refresh,
        Glyph::Search => Icon::Search,
        Glyph::Edit => Icon::Edit,
        Glyph::Trash => Icon::Trash,
        Glyph::Power => Icon::Power,
        Glyph::Play => Icon::Play,
        Glyph::History => Icon::History,
        Glyph::Previous => Icon::Left,
        Glyph::Next => Icon::Right,
        Glyph::File => Icon::File,
        Glyph::Folder => Icon::Folder,
        Glyph::Server => Icon::Server,
        Glyph::Database => Icon::Database,
        Glyph::Table => Icon::Table,
        Glyph::View => Icon::Eye,
        Glyph::Key => Icon::Key,
        Glyph::Console => Icon::Terminal,
        Glyph::Check => Icon::Check,
    }
}

/// The color of a drawing in a list: what is of one kind shares it. None is that of a state.
fn tint(glyph: Glyph) -> u32 {
    let [blue, _, purple, teal, yellow, ..] = ink::variables();
    match glyph {
        Glyph::Table => blue,
        Glyph::View => purple,
        Glyph::Server | Glyph::Database => teal,
        Glyph::Key => yellow,
        Glyph::Console => blue,
        Glyph::Check => purple,
        _ => ink::muted(),
    }
}

/// The tooltip of something named by an extension.
struct Named(SharedString);

impl Render for Named {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(zpx(8.))
            .py(zpx(4.))
            .bg(rgb(ink::selected()))
            .text_color(rgb(ink::white()))
            .text_size(zpx(12.))
            .rounded(zpx(4.))
            .child(self.0.clone())
    }
}

impl ReviewView {
    fn panel_info(&self, at: usize) -> Option<&PanelInfo> {
        self.services.external.panels.get(at)
    }

    /// The extension whose panel is in the side bar.
    fn surface_id(&self) -> Option<&str> {
        match self.nav.open_panel() {
            Some(Panel::Extension(at)) => self.panel_info(at).map(|p| p.id.as_str()),
            _ => None,
        }
    }

    fn surface(&self) -> Option<&Surface> {
        self.surfaces.open.get(self.surface_id()?)
    }

    fn surface_of(&self, panel: usize) -> Option<&Surface> {
        self.surfaces.open.get(&self.panel_info(panel)?.id)
    }

    fn surface_at(&mut self, panel: usize) -> Option<&mut Surface> {
        let id = self.panel_info(panel)?.id.clone();
        self.surfaces.open.get_mut(&id)
    }

    /// A place of the panel in the side bar.
    pub(super) fn spot(&self, place: Place) -> Option<Spot> {
        match self.nav.open_panel() {
            Some(Panel::Extension(panel)) => Some(Spot { panel, place }),
            _ => None,
        }
    }

    /// The main place of an extension covers the code.
    pub(super) fn surface_shown(&self) -> bool {
        self.surfaces.viewer.is_some()
            || self.surfaces.front && self.surface().is_some_and(|s| s.main.is_some())
    }

    /// Something else covers the code: its shortcuts and its bars are not on screen.
    pub(super) fn code_covered(&self) -> bool {
        self.git_view_shown() || self.surface_shown() || self.media_shown()
    }

    /// The draft is not on screen: nothing typed or saved may reach it.
    pub(super) fn draft_hidden(&self) -> bool {
        self.code_covered() && !self.git_edits_draft()
    }

    /// The code comes back. The panel stays, and what it showed too.
    pub(super) fn surface_behind(&mut self, cx: &mut Context<Self>) {
        self.close_media(cx);
        self.close_viewer(cx);
        self.surfaces.front = false;
    }

    /// The buttons of the side bar for the extensions that are on.
    pub(super) fn surface_rail(&self) -> Vec<(usize, &PanelInfo)> {
        let panels = self.services.external.panels.iter().enumerate();
        panels.filter(|(_, p)| self.active(&p.id)).collect()
    }

    pub(super) fn surface_button(
        &self,
        at: usize,
        info: &PanelInfo,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let panel = Panel::Extension(at);
        let active = self.nav.shows(panel);
        let name = SharedString::from(info.name.clone());
        row()
            .id(("extension-panel", at))
            .h(zpx(44.))
            .flex_none()
            .justify_center()
            .border_l_2()
            .border_color(rgb(if active { ink::white() } else { ink::panel() }))
            .when(active, |el| el.bg(rgb(ink::selected())))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::hover())))
            .tooltip(move |_, cx| cx.new(|_| Named(name.clone())).into())
            .on_click(cx.listener(move |v, _, window, cx| v.toggle_panel(panel, window, cx)))
            .child(drawing(
                info.icon.clone(),
                if active { ink::white() } else { ink::muted() },
            ))
    }

    /// Its panel was opened: the program starts, unless it already runs.
    pub(super) fn open_surface(&mut self, at: usize, cx: &mut Context<Self>) {
        self.close_media(cx);
        self.close_viewer(cx);
        self.surfaces.front = true;
        let Some(info) = self.panel_info(at).cloned() else {
            return;
        };
        // One that started with the project may not have drawn its side yet.
        let starts = |s: &Surface| info.header && matches!(s.state, State::Running(_));
        let again = |s: &Surface| {
            matches!(s.state, State::Denied | State::NoProject) || s.side.is_none() && !starts(s)
        };
        match self.surfaces.open.get(&info.id) {
            Some(s) if matches!(s.state, State::Starting) || !again(s) => {}
            _ => self.start_surface(&info, cx),
        }
    }

    fn start_surface(&mut self, info: &PanelInfo, cx: &mut Context<Self>) {
        self.start_program(&info.id, info.built_in, None, cx);
    }

    fn start_program(
        &mut self,
        id: &str,
        built_in: bool,
        file: Option<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.stop_surface(id, cx);
        self.surfaces.runs += 1;
        let run = self.surfaces.runs;
        let root = self.root.clone();
        let waiting = !built_in && root.is_none();
        self.surfaces.open.insert(
            id.to_owned(),
            Surface {
                run,
                state: match waiting {
                    true => State::NoProject,
                    false => State::Starting,
                },
                side: None,
                main: None,
                fields: HashMap::new(),
                confirming: None,
                picking: None,
                bottom: None,
                header: None,
                asked: false,
                asked_below: false,
                outside: false,
                waiting: None,
            },
        );
        cx.notify();
        if waiting {
            return;
        }
        let external = &self.services.external;
        let (bind, allowed) = (external.panel.clone(), external.allowed.clone());
        let id = id.to_owned();
        let language = match Language::current() {
            Language::Spanish => "es",
            Language::English => "en",
        };
        let (wake, woken) = smol::channel::bounded(1);
        let job = cx.background_executor().spawn({
            let id = id.clone();
            async move {
                let root = root.as_deref();
                if !built_in && !root.is_some_and(|root| allowed(root).contains(&id)) {
                    return Ok(None);
                }
                let program =
                    bind(root, &id, file.as_deref()).ok_or_else(|| "not found".to_owned())?;
                // One pending wake is enough: `poll` takes everything.
                let woken = Box::new(move || {
                    wake.try_send(()).ok();
                });
                program.start(language, woken).map(Some)
            }
        });
        cx.spawn(async move |this, cx| {
            let started = job.await;
            let running = this.update(cx, |v, cx| {
                cx.notify();
                let Some(surface) = v.surfaces.open.get_mut(&id).filter(|s| s.run == run) else {
                    // Closed meanwhile.
                    if let Ok(Some(session)) = started {
                        cx.background_executor()
                            .spawn(async move { session.stop() })
                            .detach();
                    }
                    return false;
                };
                surface.state = match started {
                    Ok(Some(session)) => State::Running(session),
                    Ok(None) => State::Denied,
                    Err(why) => State::Stopped(why),
                };
                if let Some(event) = surface.waiting.take() {
                    let ticket = event.revision;
                    if let Err(why) = surface.ask(event) {
                        v.creation_answered(ticket, Err(why), cx);
                    }
                }
                v.poll_surface(&id, run, cx)
            });
            if !running.unwrap_or(false) {
                return;
            }
            while woken.recv().await.is_ok() {
                let running = this.update(cx, |v, cx| v.poll_surface(&id, run, cx));
                if !running.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Takes what the program sent; false once it is over.
    fn poll_surface(&mut self, id: &str, run: usize, cx: &mut Context<Self>) -> bool {
        let mut shown = self.surface_id() == Some(id);
        let Some(surface) = self.surfaces.open.get_mut(id).filter(|s| s.run == run) else {
            return false;
        };
        let State::Running(session) = &surface.state else {
            return false;
        };
        let (updates, problem) = (session.poll(), session.problem());
        let mut said = None;
        let mut arrived = false;
        let mut created = Vec::new();
        let (mut called, mut below) = (false, None);
        let mut opened = None;
        for update in updates {
            match update {
                Update::Frame {
                    width,
                    height,
                    bgra,
                } => {
                    if let Some(viewer) = self.surfaces.viewer.as_mut().filter(|v| v.id == id) {
                        viewer.frame(width, height, bgra, cx);
                    }
                }
                Update::Notice(text) => said = Some(text),
                Update::Created(ticket, answer) => created.push((ticket, answer)),
                Update::Open(path, at) => opened = Some((path, at)),
                Update::Show(place, view) => {
                    surface.confirming = surface.confirming.take().filter(|c| c.0 != place);
                    surface.picking = surface.picking.take().filter(|p| p.0 != place);
                    let (large, replaced) = surface.follow(place, view.as_ref(), cx);
                    if shown {
                        self.surfaces.replaced.extend(replaced);
                    }
                    let slot = match place {
                        Place::Side => &mut surface.side,
                        Place::Main => &mut surface.main,
                        Place::Bottom => &mut surface.bottom,
                        Place::Header => &mut surface.header,
                    };
                    let before = slot.take();
                    if place == Place::Bottom {
                        let asked = std::mem::take(&mut surface.asked_below);
                        below = match &view {
                            Some(_) => (asked || before.is_none()).then_some(Some(asked)),
                            None => Some(None),
                        };
                    }
                    let last = place == Place::Bottom && follows(before.as_ref());
                    *slot = view.map(|view| Shown::new(view, before));
                    if let Some(shown) = slot.as_ref().filter(|s| last && is_output(&s.view)) {
                        shown.scroll.scroll_to_bottom();
                    }
                    if place == Place::Main && surface.main.is_some() {
                        let asked = std::mem::take(&mut surface.asked);
                        arrived |= asked;
                        called |= asked && std::mem::take(&mut surface.outside);
                        shown |= called;
                        if asked && shown && large.is_some() {
                            self.surfaces.focus = large;
                        }
                    }
                }
            }
        }
        let running = problem.is_none();
        let mut ended = None;
        if let Some(problem) = problem {
            surface.state = State::Stopped(problem.clone());
            ended = Some(problem);
            surface.main = None;
            surface.side = None;
            surface.bottom = None;
            surface.header = None;
            surface.fields.clear();
            below = Some(None);
        }
        if opened.is_some() {
            // The code is what was asked for.
            surface.asked = false;
            arrived = false;
        }
        if said.is_some() {
            self.notice = said;
        }
        match below {
            Some(Some(asked)) => self.show_below(id, asked, cx),
            Some(None) => self.surfaces.around.leave(id),
            None => {}
        }
        self.forget_lost_menu();
        if called
            && arrived
            && let Some(at) = self.panel_at(id)
        {
            self.nav.show_extension(at);
        }
        // The answer to what was done in the panel shows itself over the code.
        if arrived && shown && !self.surfaces.front {
            self.close_media(cx);
            self.close_viewer(cx);
            self.surfaces.front = true;
        }
        if arrived && shown {
            self.nav.settings = false;
            self.leave_terminal(cx);
            // What the editor held of the keyboard would write out of sight.
            self.refocus |= self.surfaces.focus.is_none() && self.find.open;
            self.find.open = false;
        }
        for (ticket, answer) in created {
            self.creation_answered(ticket, answer, cx);
        }
        if let Some((path, at)) = opened {
            self.surfaces.front = false;
            self.nav.settings = false;
            match at {
                Some((line, column)) => {
                    self.browse_definition(path.into(), line, column.saturating_sub(1), cx);
                }
                None => self.browse(path.into(), None, cx),
            }
        }
        if let Some(why) = ended
            && let Some(ticket) = self.awaited_creation(id)
        {
            self.creation_answered(ticket, Err(why), cx);
        }
        cx.notify();
        running
    }

    /// What the extensions that are on offer to create in `folder`, each with its panel.
    pub(super) fn creations(&self, folder: &Path) -> Vec<(String, Creation)> {
        let panels = self.surface_rail().into_iter();
        let all = panels.flat_map(|(_, p)| p.creates.iter().map(|c| (p.id.clone(), c.clone())));
        let files = || self.nav.files.iter().map(|file| file.as_path());
        all.filter(|(_, c)| c.offered(folder, files())).collect()
    }

    fn panel_at(&self, id: &str) -> Option<usize> {
        let mut panels = self.services.external.panels.iter();
        panels.position(|p| p.id == id)
    }

    /// Those with a part of the header start with the project, once they are allowed to.
    pub(super) fn start_headers(&mut self, cx: &mut Context<Self>) {
        if self.root.is_none() {
            return;
        }
        let panels = self.surface_rail().into_iter();
        let mine = panels.filter(|(_, p)| p.header && self.ext.allowed.contains(&p.id));
        let waits = mine.filter(|(_, p)| {
            let state = self.surfaces.open.get(&p.id).map(|s| &s.state);
            matches!(state, None | Some(State::Denied | State::NoProject))
        });
        for info in waits.map(|(_, p)| p.clone()).collect::<Vec<_>>() {
            self.start_surface(&info, cx);
        }
    }

    /// Whether the program of `id` may be asked for a file, starting it if it is not running.
    /// Without permission its panel opens, which is where that is given.
    pub(super) fn creation_ready(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.panel_at(id) else {
            return false;
        };
        let info = self.services.external.panels[at].clone();
        if !info.built_in && !self.ext.allowed.contains(id) {
            self.nav.show_extension(at);
            self.open_surface(at, cx);
            let name = &info.name;
            self.notice = Some(localize!(
                "{name} necesita permiso para crear archivos: dáselo en su panel.",
                "{name} needs permission to create files: give it in its panel."
            ));
            return false;
        }
        let state = self.surfaces.open.get(id).map(|s| &s.state);
        if !matches!(state, Some(State::Starting | State::Running(_))) {
            self.start_surface(&info, cx);
        }
        true
    }

    /// The file asked for with `ticket` is not wanted any more: one not sent yet never is.
    pub(super) fn forget_creation(&mut self, ticket: u64) {
        for surface in self.surfaces.open.values_mut() {
            surface.waiting = surface.waiting.take().filter(|e| e.revision != ticket);
        }
    }

    /// Asks the program of `id` for a file. Its answer goes to `creation_answered`, with `ticket`.
    pub(super) fn ask_creation(
        &mut self,
        id: &str,
        ticket: u64,
        creation: String,
        (folder, name): (String, String),
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        // It may have ended since the menu.
        if !self.creation_ready(id, cx) {
            return Err(no_permission());
        }
        let surface = self.surfaces.open.get_mut(id).ok_or_else(no_permission)?;
        surface.ask(Event {
            place: Place::Side,
            revision: ticket,
            id: creation,
            action: Action::Create { folder, name },
            fields: BTreeMap::new(),
        })
    }

    pub(super) fn stop_surface(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.surfaces.viewer.as_ref().is_some_and(|v| v.id == id)
            && let Some(mut viewer) = self.surfaces.viewer.take()
        {
            viewer.release(cx);
        }
        let stopped = self.surfaces.open.remove(id);
        self.surfaces.around.leave(id);
        self.forget_lost_menu();
        if let Some(State::Running(session)) = stopped.map(|s| s.state) {
            // Killing a program waits for it.
            cx.background_executor()
                .spawn(async move { session.stop() })
                .detach();
        }
    }

    /// The project is being left: each panel starts again in the next one.
    pub(super) fn stop_surfaces(&mut self, cx: &mut Context<Self>) {
        for id in self.surfaces.open.keys().cloned().collect::<Vec<_>>() {
            self.stop_surface(&id, cx);
        }
        self.surfaces.front = false;
    }

    /// Those switched off stop, and their panel leaves the side bar.
    pub(super) fn surfaces_apply_activation(&mut self, cx: &mut Context<Self>) {
        if self.surface_id().is_some_and(|id| !self.active(id)) {
            self.nav.show_files();
        }
        for id in self.surfaces.open.keys().cloned().collect::<Vec<_>>() {
            if !self.active(&id) {
                self.stop_surface(&id, cx);
            }
        }
        self.start_headers(cx);
    }

    /// The extensions `ids` are not as they were. The one on screen starts again, which asks
    /// for its permission when that no longer holds.
    pub(super) fn surface_changed(&mut self, ids: &BTreeSet<String>, cx: &mut Context<Self>) {
        let shown = match self.nav.open_panel() {
            Some(Panel::Extension(at)) => self.panel_info(at).cloned(),
            _ => None,
        };
        if let Some(info) = shown.filter(|info| ids.contains(&info.id)) {
            self.start_surface(&info, cx);
        }
    }

    /// The permission of `id` was written: a panel that waits for it starts.
    pub(super) fn surface_permitted(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.viewer_waiting(id)
            && let Some(viewer) = &self.surfaces.viewer
        {
            let path = viewer.path.clone();
            self.close_viewer(cx);
            self.open_viewer(&path, cx);
            return;
        }
        self.stop_surface(id, cx);
        if self.surface_id() == Some(id)
            && let Some(Panel::Extension(at)) = self.nav.open_panel()
        {
            self.open_surface(at, cx);
        }
    }

    fn surface_act(&mut self, spot: Spot, id: &str, action: Action, cx: &mut Context<Self>) {
        let place = spot.place;
        let Some(surface) = self.surface_at(spot.panel) else {
            return;
        };
        surface.confirming = None;
        surface.picking = None;
        let (State::Running(session), Some(shown)) = (&surface.state, surface.shown(place)) else {
            return;
        };
        let sent = session.send(Event {
            place,
            revision: shown.view.revision,
            id: id.to_owned(),
            action,
            fields: surface.fields(place, cx),
        });
        // Closing one place leaves what the other waits for.
        match (id.is_empty(), place) {
            (true, Place::Bottom) => surface.asked_below = false,
            (true, _) => surface.asked = false,
            (false, _) => {
                (surface.asked, surface.asked_below) = (true, true);
                surface.outside = matches!(place, Place::Bottom | Place::Header);
            }
        }
        if let Err(problem) = sent {
            self.notice = Some(problem);
        }
        cx.notify();
    }

    pub(super) fn close_surface(&mut self, cx: &mut Context<Self>) {
        if self.surfaces.viewer.is_some() {
            self.close_viewer(cx);
        } else if let Some(spot) = self.spot(Place::Main) {
            self.surface_act(spot, "", Action::Close, cx);
        }
        self.surfaces.front = false;
        self.refocus = true;
        cx.notify();
    }

    /// The field that has the keyboard.
    fn surface_field(&self, window: &Window, cx: &App) -> Option<(Spot, String)> {
        let spots = [
            self.spot(Place::Side),
            self.spot(Place::Main),
            self.spot_below(),
        ];
        spots.into_iter().flatten().find_map(|spot| {
            let mut fields = self.surface_of(spot.panel)?.fields.iter();
            fields.find_map(|((place, id), field)| match field {
                Field::Text(_, editor)
                    if *place == spot.place && editor.focus_handle(cx).is_focused(window) =>
                {
                    Some((spot, id.clone()))
                }
                _ => None,
            })
        })
    }

    pub(super) fn surface_captures(&self, window: &Window, cx: &App) -> bool {
        self.surface_field(window, cx).is_some()
    }

    /// `Some(true)`: the key was the panel's. `Some(false)`: it is text for one of its fields.
    pub(super) fn surface_key(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let (key, modifiers) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        let Some((spot, id)) = self.surface_field(window, cx) else {
            let closes = key == "escape"
                && modifiers == Modifiers::default()
                && self.surface_shown()
                && !self.settings_shown()
                && !self.terminals.shown
                && self.nav.focused(window, cx).is_none();
            if closes {
                self.close_surface(cx);
            }
            return closes.then_some(true);
        };
        let here = self.surface_of(spot.panel);
        let Some(shown) = here.and_then(|s| s.shown(spot.place)) else {
            return Some(false);
        };
        let inputs = shown.view.each().filter_map(|block| match block {
            Block::Input(input) => Some((input.id.clone(), several_lines(input))),
            _ => None,
        });
        let inputs: Vec<_> = inputs.collect();
        let Some(at) = inputs.iter().position(|(other, _)| *other == id) else {
            return Some(false);
        };
        let several = inputs[at].1;
        match key {
            "escape" => window.focus(&self.focus, cx),
            _ if keys::pressed(Command::Submit, &event.keystroke)
                || key == "enter" && !several && !modifiers.modified() =>
            {
                self.surface_act(spot, &id, Action::Submit, cx);
            }
            "tab" if !several && (!modifiers.modified() || modifiers == Modifiers::shift()) => {
                let step = if modifiers.shift { inputs.len() - 1 } else { 1 };
                let next = &inputs[(at + step) % inputs.len()].0;
                let field = self
                    .surface_of(spot.panel)
                    .and_then(|s| s.fields.get(&(spot.place, next.clone())));
                if let Some(Field::Text(_, editor)) = field {
                    let editor = editor.clone();
                    window.focus(&editor.focus_handle(cx), cx);
                    editor.update(cx, |e, cx| e.select_all(cx));
                }
            }
            _ => return Some(false),
        }
        cx.notify();
        Some(true)
    }

    /// Gives the keyboard to the field that just arrived, and takes it from a hidden draft.
    pub(super) fn surface_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (gone, editor) in std::mem::take(&mut self.surfaces.replaced) {
            if gone.focus_handle(cx).is_focused(window) {
                window.focus(&editor.focus_handle(cx), cx);
            }
        }
        if let Some(editor) = self.surfaces.focus.take()
            && self.surface_shown()
        {
            window.focus(&editor.focus_handle(cx), cx);
        }
        let hidden = |d: &super::Draft| d.editor.focus_handle(cx).is_focused(window);
        if self.surface_shown() && self.editor.as_ref().is_some_and(hidden) {
            window.focus(&self.focus, cx);
        }
    }

    /// The name of the open panel, or the title it gave itself.
    pub(super) fn surface_title(&self, at: usize) -> SharedString {
        let Some(info) = self.panel_info(at) else {
            return SharedString::default();
        };
        let surface = self.surfaces.open.get(&info.id);
        let title = surface.and_then(|s| s.side.as_ref()).map(|s| &s.view.title);
        let title = title.filter(|t| !t.is_empty()).unwrap_or(&info.name);
        SharedString::from(title.clone())
    }

    /// Starts an installed panel again, as after changing its files.
    pub(super) fn surface_restart(
        &self,
        at: usize,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let info = self.panel_info(at).filter(|p| !p.built_in)?.clone();
        Some(
            div()
                .id("restart-panel")
                .p(zpx(4.))
                .rounded(zpx(4.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())))
                .tooltip(|_, cx| cx.new(|_| Hint(tr("Reiniciar", "Restart"))).into())
                .child(icon(Icon::Refresh, ink::muted()))
                .on_click(cx.listener(move |v, _, _, cx| v.start_surface(&info, cx))),
        )
    }

    /// The side place.
    pub(super) fn surface_panel(&self, at: usize, cx: &mut Context<Self>) -> Div {
        let body = div().flex().flex_col().flex_1().min_h_0();
        let Some(info) = self.panel_info(at) else {
            return body;
        };
        let note = |text: String, color| {
            div()
                .px(zpx(12.))
                .py(zpx(6.))
                .text_size(zpx(12.))
                .text_color(rgb(color))
                .child(text)
        };
        let surface = self.surfaces.open.get(&info.id);
        let wait = |text: &str| note(text.to_owned(), ink::muted());
        match surface.map(|s| &s.state) {
            None | Some(State::Starting) => body.child(wait(tr("Abriendo…", "Opening…"))),
            Some(State::NoProject) => body.child(wait(tr(
                "Abrí un proyecto para usar esta extensión",
                "Open a project to use this extension",
            ))),
            Some(State::Denied) => body.child(div().px(zpx(12.)).child(self.permission_line(
                &info.id,
                false,
                Runs::Panel,
                cx,
            ))),
            Some(State::Stopped(why)) => {
                let info = info.clone();
                body.child(note(why.clone(), ink::red())).child(
                    row().px(zpx(12.)).child(
                        small_button("panel-again", tr("Reintentar", "Try again").into(), true)
                            .on_click(cx.listener(move |v, _, _, cx| v.start_surface(&info, cx))),
                    ),
                )
            }
            Some(State::Running(_)) => match surface.filter(|s| s.side.is_some()) {
                Some(surface) => {
                    let spot = Spot {
                        panel: at,
                        place: Place::Side,
                    };
                    body.child(self.surface_blocks(surface, spot, cx))
                }
                None => body.child(wait(tr("Abriendo…", "Opening…"))),
            },
        }
    }

    /// The main place, over the code.
    pub(super) fn surface_view(&self, cx: &mut Context<Self>) -> Div {
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(rgb(ink::panel()));
        if let Some(viewer) = &self.surfaces.viewer {
            return self.viewer_view(body, viewer, cx);
        }
        let shown = self.surface().and_then(|s| Some((s, s.main.as_ref()?)));
        let (Some((surface, shown)), Some(spot)) = (shown, self.spot(Place::Main)) else {
            return body;
        };
        let bar = row()
            .flex_none()
            .h(zpx(36.))
            .px(zpx(12.))
            .gap(zpx(8.))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(shown.view.title.clone()),
            )
            .children(self.surface_actions(spot, cx))
            .child(
                tool_button(
                    "surface-close",
                    Icon::Close,
                    tr("Cerrar · Esc", "Close · Esc"),
                    ink::white(),
                    true,
                )
                .on_click(cx.listener(|v, _, _, cx| v.close_surface(cx))),
            );
        body.child(bar)
            .child(self.surface_blocks(surface, spot, cx))
    }

    fn surface_blocks(&self, surface: &Surface, spot: Spot, cx: &mut Context<Self>) -> Div {
        let room = div().relative().flex().flex_col().flex_1().min_h_0();
        let Some(shown) = surface.shown(spot.place) else {
            return room;
        };
        let name = match spot.place {
            Place::Side => "surface-side",
            Place::Main => "surface-main",
            Place::Bottom => "surface-bottom",
            Place::Header => "surface-header",
        };
        let blocks = shown.view.blocks.iter().enumerate();
        let blocks: Vec<AnyElement> = blocks
            .map(|(at, block)| self.surface_block(surface, shown, spot, (at, 0), block, cx))
            .collect();
        room.child(
            div()
                .id(name)
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .gap(zpx(8.))
                .px(zpx(12.))
                .pb(zpx(12.))
                .when(spot.place == Place::Main, |el| el.pt(zpx(12.)))
                .overflow_y_scroll()
                .track_scroll(&shown.scroll)
                .children(blocks),
        )
        .child(scrollbar(
            SharedString::from(format!("{name}-bar")),
            Scrolled::Area(shown.scroll.clone()),
        ))
    }

    fn surface_block(
        &self,
        surface: &Surface,
        shown: &Shown,
        spot: Spot,
        at: (usize, usize),
        block: &Block,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match block {
            // Closer to what it names than to what is above.
            Block::Heading(text) => div()
                .flex_none()
                .pt(zpx(if at.0 > 0 { 10. } else { 4. }))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(ink::white()))
                .child(text.clone())
                .into_any_element(),
            Block::Text { text, tone, code } => {
                let color = match tone {
                    Tone::Normal => ink::text(),
                    Tone::Muted => ink::muted(),
                    Tone::Good => ink::green(),
                    Tone::Warning => ink::amber(),
                    Tone::Bad => ink::red(),
                };
                let color = super::theme::legible(color, super::theme::surface(ink::panel()));
                match code {
                    true => self.surface_code(spot, at, text, color, cx),
                    false => div()
                        .flex_none()
                        .min_w_0()
                        .text_size(zpx(12.))
                        .when(at.1 > 0, |el| el.line_height(zpx(28.)))
                        .text_color(rgb(color))
                        .child(text.clone())
                        .into_any_element(),
                }
            }
            Block::Input(input) => self.surface_input(surface, spot, input, at.1 > 0, cx),
            Block::Toggle { id, label, .. } => row()
                .flex_none()
                .gap(zpx(8.))
                .when(at.1 > 0, |el| el.h(zpx(28.)))
                .text_size(zpx(12.))
                .child(self.surface_switch(surface, spot, id, cx))
                .child(label.clone())
                .into_any_element(),
            Block::Select {
                id, label, options, ..
            } => {
                // In the column of a form it is as wide as the fields, and at the side as all of it.
                let wide = at.0 >= 1_000 || (spot.place == Place::Side && at.1 == 0);
                let shape = if wide { Shape::Wide } else { Shape::Boxed };
                self.surface_select(surface, spot, (id, label), options, shape, cx)
            }
            // As tall as the fields it is beside.
            Block::Button(button) if button.compact && at.1 > 0 => row()
                .h(zpx(28.))
                .child(self.surface_press(surface, spot, button, None, cx))
                .into_any_element(),
            Block::Button(button) => self.surface_press(surface, spot, button, None, cx),
            Block::Group(layout, inside) => {
                let inside = inside.iter().enumerate().map(|(i, block)| match block {
                    Block::Button(button) => {
                        self.surface_press(surface, spot, button, Some(*layout), cx)
                    }
                    Block::Select {
                        id, label, options, ..
                    } if *layout == Layout::Fields => {
                        let named = (id.as_str(), label.as_str());
                        self.surface_select(surface, spot, named, options, Shape::Line, cx)
                    }
                    Block::Toggle { id, label, .. } if *layout == Layout::Fields => {
                        settings_line(label.clone())
                            .child(div().flex_1())
                            .child(self.surface_switch(surface, spot, id, cx))
                            .into_any_element()
                    }
                    block => div()
                        // As far from its neighbors as the text of a button without a box.
                        .when(*layout == Layout::Quiet, |el| el.px(zpx(6.)))
                        .child(self.surface_block(surface, shown, spot, (at.0, i + 1), block, cx))
                        .into_any_element(),
                });
                let inside: Vec<AnyElement> = inside.collect();
                let group = div().flex().flex_none().min_w_0();
                match layout {
                    Layout::Fill => group.gap(zpx(6.)),
                    // What has no box lines up by its text.
                    Layout::Quiet => group.flex_wrap().items_center().gap(zpx(2.)).mx(zpx(-6.)),
                    Layout::Fields => group.flex_col().mx(zpx(-6.)),
                }
                .children(inside)
                .into_any_element()
            }
            Block::Row(inside) => {
                let inside = inside.iter().enumerate();
                let inside: Vec<AnyElement> = inside
                    .map(|(i, block)| {
                        self.surface_block(surface, shown, spot, (at.0, i + 1), block, cx)
                    })
                    .collect();
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_end()
                    .gap(zpx(6.))
                    .children(inside)
                    .into_any_element()
            }
            Block::Center(inside) => {
                // A form reads from its left; a message, from the middle.
                let form = inside
                    .iter()
                    .any(|b| matches!(b, Block::Input(_) | Block::Row(_) | Block::Group(..)));
                let inside = inside.iter().enumerate().map(|(i, block)| {
                    // Apart from the numbers of the blocks outside.
                    let at = ((at.0 + 1) * 1_000 + i, 0);
                    let drawn = self.surface_block(surface, shown, spot, at, block, cx);
                    match block {
                        Block::Button(_) => row().flex_none().justify_center().child(drawn),
                        Block::Text { code: false, .. } if !form => {
                            div().flex_none().text_center().child(drawn)
                        }
                        _ => div().flex().flex_col().flex_none().child(drawn),
                    }
                });
                let inside: Vec<Div> = inside.collect();
                div()
                    .flex()
                    .flex_col()
                    .flex_grow_1()
                    .flex_shrink_0()
                    .justify_center()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(zpx(10.))
                            .w_full()
                            .max_w(zpx(400.))
                            .children(inside),
                    )
                    .into_any_element()
            }
            Block::List { id, .. } => self.surface_list(surface, shown, spot, id, cx),
            // The header draws its menus by itself, among those of the bar.
            Block::Menu { .. } => div().into_any_element(),
            Block::Table(table) => self.surface_table(shown, spot, &table.id, cx),
        }
    }

    fn surface_switch(
        &self,
        surface: &Surface,
        spot: Spot,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let on = matches!(
            surface.fields.get(&(spot.place, id.to_owned())),
            Some(Field::On(_, true))
        );
        let id = id.to_owned();
        switch(SharedString::from(format!("{spot:?}-{id}")), on).on_click(cx.listener(
            move |v, _, _, cx| {
                if let Some(surface) = v.surface_at(spot.panel)
                    && let Some(Field::On(_, now)) =
                        surface.fields.get_mut(&(spot.place, id.clone()))
                {
                    *now = !on;
                    v.surface_act(spot, &id, Action::Turn(!on), cx);
                }
            },
        ))
    }

    /// Text to be read as it is, with a button to copy it.
    fn surface_code(
        &self,
        spot: Spot,
        at: (usize, usize),
        text: &str,
        color: u32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // All of the room is its own there, and the bar has the button to copy it.
        if spot.place == Place::Bottom {
            let (hidden, lines) = tail(text);
            let earlier = (hidden > 0).then(|| {
                let text = tr(
                    "líneas antes; Copiar las lleva todas",
                    "lines before; Copy takes them all",
                );
                let text = format!("… {hidden} {text}");
                div().text_color(rgb(ink::muted())).child(text)
            });
            return div()
                .flex_none()
                .min_w_0()
                .font_family(self.mono)
                .text_size(zpx(12.))
                .text_color(rgb(color))
                .children(earlier)
                .children(lines.into_iter().map(|line| match line {
                    "" => div().child(" "),
                    line => div().child(line.to_owned()),
                }))
                .into_any_element();
        }
        let copied = text.to_owned();
        let name = format!("{spot:?}-code-{}-{}", at.0, at.1);
        div()
            .flex_none()
            .min_w_0()
            .relative()
            .rounded(zpx(4.))
            .border_1()
            .border_color(rgb(ink::line()))
            .bg(rgb(ink::page()))
            .child(
                div()
                    .id(SharedString::from(name.clone()))
                    .max_h(zpx(260.))
                    .overflow_y_scroll()
                    .p(zpx(8.))
                    .pr(zpx(64.))
                    .font_family(self.mono)
                    .text_size(zpx(12.))
                    .text_color(rgb(color))
                    .children(text.lines().map(|line| match line {
                        "" => div().child(" "),
                        line => div().child(line.to_owned()),
                    })),
            )
            .child(
                div().absolute().top(zpx(6.)).right(zpx(6.)).child(
                    small_button(
                        SharedString::from(format!("{name}-copy")),
                        tr("Copiar", "Copy").into(),
                        true,
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                    })),
                ),
            )
            .into_any_element()
    }

    fn surface_input(
        &self,
        surface: &Surface,
        spot: Spot,
        input: &Input,
        in_row: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(Field::Text(_, editor)) = surface.fields.get(&(spot.place, input.id.clone()))
        else {
            return div().into_any_element();
        };
        let several = several_lines(input);
        let filters = !input.filters.is_empty();
        let empty = editor.read(cx).text().is_empty();
        let focus = editor.focus_handle(cx);
        let height = match several {
            true => input.lines.max(3) as f32 * 20. + 10.,
            false => 28.,
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(zpx(3.))
            .min_w(zpx(120.))
            // In a row it takes what the others leave.
            .when(in_row, |el| el.flex_grow_1())
            .when(!input.label.is_empty(), |el| {
                el.child(
                    div()
                        .text_size(zpx(11.))
                        .text_color(rgb(ink::muted()))
                        .child(input.label.clone()),
                )
            })
            .child(
                div()
                    .id(SharedString::from(format!("{spot:?}-{}", input.id)))
                    .relative()
                    .flex()
                    .h(zpx(height))
                    .px(zpx(7.))
                    .py(zpx(3.))
                    .border_1()
                    .border_color(rgb(ink::border()))
                    .rounded(zpx(4.))
                    .bg(rgb(ink::page()))
                    .overflow_hidden()
                    .cursor_text()
                    .text_size(zpx(12.))
                    .when(several, |el| el.font_family(self.mono))
                    .line_height(zpx(20.))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&focus, cx))
                    .when(filters, |el| {
                        let mark = icon(Icon::Search, ink::muted());
                        el.child(row().flex_none().mr(zpx(6.)).child(mark))
                    })
                    .when(empty, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left(zpx(if filters { 29. } else { 7. }))
                                .right_0()
                                .truncate()
                                .text_color(rgb(ink::muted()))
                                .child(input.placeholder.clone()),
                        )
                    })
                    .child(div().min_w_0().flex_1().child(editor.clone())),
            )
            .into_any_element()
    }

    fn surface_select(
        &self,
        surface: &Surface,
        spot: Spot,
        (id, label): (&str, &str),
        options: &[(String, String)],
        shape: Shape,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = (spot.place, id.to_owned());
        let Some(Field::Choice(_, value, handle)) = surface.fields.get(&key) else {
            return div().into_any_element();
        };
        let chosen = options.iter().find(|(v, _)| v == value);
        let chosen = chosen.map_or(value, |(_, label)| label).clone();
        let choices = (surface.picking.as_ref() == Some(&key)).then(|| {
            let each = options.iter().map(|(option, label)| {
                let (key, picked) = (key.clone(), option.clone());
                let pick = cx.listener(move |v, _: &gpui::ClickEvent, _, cx| {
                    if let Some(surface) = v.surface_at(spot.panel)
                        && let Some(Field::Choice(_, now, _)) = surface.fields.get_mut(&key)
                    {
                        now.clone_from(&picked);
                        v.surface_act(spot, &key.1, Action::Choose(picked.clone()), cx);
                    }
                });
                (label.clone(), option == value, Box::new(pick) as Press)
            });
            each.collect()
        });
        let toggle = cx.listener(move |v, _: &gpui::ClickEvent, _, cx| {
            if let Some(surface) = v.surface_at(spot.panel) {
                surface.picking = match surface.picking.as_ref() == Some(&key) {
                    true => None,
                    false => Some(key.clone()),
                };
                cx.notify();
            }
        });
        let me = cx.entity().downgrade();
        let dismiss: Dismiss = Box::new(move |_, cx| {
            me.update(cx, |v, cx| {
                if let Some(surface) = v.surface_at(spot.panel) {
                    surface.picking = None;
                }
                cx.notify();
            })
            .ok();
        });
        let name = SharedString::from(format!("{spot:?}-{id}"));
        if shape == Shape::Line {
            let label = label.to_owned();
            let toggle = Box::new(toggle);
            return select_line(name, label, chosen, handle, choices, toggle, dismiss)
                .into_any_element();
        }
        div()
            .id(name)
            .flex()
            .flex_col()
            .flex_none()
            .max_w_full()
            .gap(zpx(3.))
            .text_size(zpx(12.))
            .when(!label.is_empty(), |el| {
                el.child(
                    div()
                        .text_size(zpx(11.))
                        .text_color(rgb(ink::muted()))
                        .child(label.to_owned()),
                )
            })
            .child(
                select_box(
                    "surface-select",
                    chosen,
                    handle,
                    choices,
                    Box::new(toggle),
                    dismiss,
                )
                .when(shape == Shape::Wide, |el| el.w_full())
                // A bar has no room to spare.
                .when(spot.place == Place::Header, |el| el.w(zpx(112.)))
                .max_w_full(),
            )
            .into_any_element()
    }

    fn surface_press(
        &self,
        surface: &Surface,
        spot: Spot,
        button: &Button,
        layout: Option<Layout>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fill = layout == Some(Layout::Fill);
        let quiet = layout == Some(Layout::Quiet);
        if button.compact && button.icon.is_some() {
            return self.surface_tool(surface, spot, button, cx);
        }
        let key = (spot.place, button.id.clone());
        let press = |name: &str, label: String, strong: bool| {
            // The two answers to the button's question.
            let reply = match name {
                "sure" => Some(Reply::Accept),
                "no" => Some(Reply::Cancel),
                _ => None,
            }
            .filter(|_| button.enabled)
            .map(Reply::color);
            let color = match (button.enabled, button.on || strong) {
                (false, _) => ink::disabled(),
                (_, true) => ink::white(),
                _ if quiet && spot.place != Place::Header => ink::muted(),
                _ => ink::text(),
            };
            let color = reply.unwrap_or(color);
            let edge = if let Some(color) = reply {
                color
            } else if button.enabled && strong {
                ink::white()
            } else {
                ink::line()
            };
            let mark = button.icon.filter(|_| name != "no");
            // The main actions have the colors of those of the footer.
            let mark_color = match mark {
                Some(Glyph::Play) if (fill || spot.place == Place::Header) && button.enabled => {
                    ink::green()
                }
                _ => color,
            };
            row()
                .id(SharedString::from(format!("{spot:?}-{}-{name}", button.id)))
                .flex_none()
                .when(!quiet, |el| el.self_start())
                .h(zpx(28.))
                .px(zpx(8.))
                .gap(zpx(6.))
                .rounded(zpx(4.))
                .when(fill, |el| el.flex_1().min_w_0().justify_center())
                .when(quiet && !strong, |el| el.h(zpx(24.)).px(zpx(6.)))
                .when(!quiet || strong || reply.is_some(), |el| {
                    el.border_1().border_color(rgb(edge))
                })
                .when(strong || button.on, |el| el.bg(rgb(ink::selected())))
                .text_size(zpx(12.))
                .text_color(rgb(color))
                .when(button.enabled, |el| {
                    el.cursor_pointer().hover(|s| s.bg(rgb(ink::active())))
                })
                .children(mark.map(|mark| sized_icon(drawn(mark), mark_color, 0.85)))
                .child(label)
        };
        let send = cx.listener({
            let id = button.id.clone();
            move |v, _: &gpui::ClickEvent, _, cx| v.surface_act(spot, &id, Action::Press, cx)
        });
        let question = button.confirm.as_ref().filter(|_| button.enabled);
        let Some(question) = question else {
            return press("press", button.label.clone(), button.primary)
                .when(button.enabled, |el| el.on_click(send))
                .into_any_element();
        };
        if surface.confirming.as_ref() != Some(&key) {
            return press("ask", button.label.clone(), button.primary)
                .on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(surface) = v.surface_at(spot.panel) {
                        surface.confirming = Some(key.clone());
                        cx.notify();
                    }
                }))
                .into_any_element();
        }
        row()
            .flex_wrap()
            .gap(zpx(8.))
            .text_size(zpx(12.))
            .child(div().text_color(rgb(ink::amber())).child(question.clone()))
            .child(press("sure", button.label.clone(), true).on_click(send))
            .child(
                press("no", tr("Cancelar", "Cancel").into(), false).on_click(cx.listener(
                    move |v, _, _, cx| {
                        if let Some(surface) = v.surface_at(spot.panel) {
                            surface.confirming = None;
                            cx.notify();
                        }
                    },
                )),
            )
            .into_any_element()
    }

    /// A button that is only an icon. One that asks first turns into its question's answer.
    fn surface_tool(
        &self,
        surface: &Surface,
        spot: Spot,
        button: &Button,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = (spot.place, button.id.clone());
        let asking = surface.confirming.as_ref() == Some(&key);
        let hint = SharedString::from(match &button.confirm {
            Some(question) if asking => question.clone(),
            _ => button.label.clone(),
        });
        let color = match (button.enabled, button.on) {
            (false, _) => ink::disabled(),
            (_, true) => ink::white(),
            _ => ink::muted(),
        };
        let asks = button.confirm.is_some() && !asking;
        let id = button.id.clone();
        row()
            .id(SharedString::from(format!("{spot:?}-{id}-tool")))
            .flex_none()
            .justify_center()
            .h(zpx(22.))
            .min_w(zpx(22.))
            .rounded(zpx(4.))
            .tooltip(move |_, cx| cx.new(|_| Named(hint.clone())).into())
            .when(button.on, |el| el.bg(rgb(ink::selected())))
            .map(|el| match (asking, button.icon) {
                (false, Some(mark)) => el.child(sized_icon(drawn(mark), color, 0.9)),
                _ => el
                    .px(zpx(6.))
                    .border_1()
                    .border_color(rgb(ink::amber()))
                    .text_size(zpx(11.))
                    .text_color(rgb(ink::amber()))
                    .child(format!("{}?", button.label)),
            })
            .when(button.enabled, |el| {
                el.cursor_pointer()
                    .hover(|s| s.bg(rgb(ink::active())))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        // What it stands on is not pressed too.
                        cx.stop_propagation();
                        match v.surface_at(spot.panel) {
                            Some(surface) if asks => {
                                surface.confirming = Some((spot.place, id.clone()));
                                cx.notify();
                            }
                            _ => v.surface_act(spot, &id, Action::Press, cx),
                        }
                    }))
            })
            .when(asking, |el| {
                el.on_hover(cx.listener(move |v, inside: &bool, _, cx| {
                    if !inside && let Some(surface) = v.surface_at(spot.panel) {
                        surface.confirming = None;
                        cx.notify();
                    }
                }))
            })
            .into_any_element()
    }

    /// The buttons beside the title of a place.
    pub(super) fn surface_actions(&self, spot: Spot, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shown = self.surface_of(spot.panel);
        let shown = shown.and_then(|s| Some((s, s.shown(spot.place)?)));
        let Some((surface, shown)) = shown else {
            return Vec::new();
        };
        let actions = shown.view.actions.iter();
        actions
            .map(|button| self.surface_tool(surface, spot, button, cx))
            .collect()
    }

    /// Something of `count` rows and `above` more: as tall as it is, or what room is left.
    fn surface_rows(count: usize, height: f32, above: f32) -> Div {
        let whole = count as f32 * height + above;
        let least = whole.min(LEAST_ROWS * height + above);
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h(zpx(least))
            .max_h(zpx(whole))
    }

    fn surface_list(
        &self,
        surface: &Surface,
        shown: &Shown,
        spot: Spot,
        id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (Some(items), Some(scroll)) = (shown.items.get(id), shown.rows.get(id)) else {
            return div().into_any_element();
        };
        let filter = shown.view.each().find_map(|block| match block {
            Block::Input(input) if input.filters == id => {
                match surface.fields.get(&(spot.place, input.id.clone()))? {
                    Field::Text(_, editor) => Some(editor.read(cx).text().trim().to_owned()),
                    _ => None,
                }
            }
            _ => None,
        });
        let items = match filter.filter(|text| !text.is_empty()) {
            Some(text) => Rc::new(matching(items, &text)),
            None => items.clone(),
        };
        if items.is_empty() {
            return div()
                .flex_none()
                .text_size(zpx(12.))
                .text_color(rgb(ink::muted()))
                .child(tr("Nada coincide", "Nothing matches"))
                .into_any_element();
        }
        let (rows, list) = (items.clone(), id.to_owned());
        // Those that hold nothing line up with those that do.
        let folds = items.iter().any(|item| item.open.is_some());
        let draw = cx.processor(move |v: &mut Self, range: Range<usize>, _, cx| {
            range
                .map(|at| v.surface_item(spot, &list, &rows[at], (at, folds), cx))
                .collect()
        });
        let name = SharedString::from(format!("{spot:?}-{id}"));
        Self::surface_rows(items.len(), ITEM, 0.)
            // The mark of the chosen one goes almost to the edges.
            .mx(zpx(-6.))
            .child(
                uniform_list(name.clone(), items.len(), draw)
                    .with_sizing_behavior(ListSizingBehavior::Auto)
                    .flex_1()
                    .min_h_0()
                    .track_scroll(scroll),
            )
            .child(scrollbar(
                SharedString::from(format!("{name}-bar")),
                Scrolled::Area(scroll.0.borrow().base_handle.clone()),
            ))
            .into_any_element()
    }

    fn surface_item(
        &self,
        spot: Spot,
        list: &str,
        item: &Item,
        (at, folds): (usize, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const STEP: f32 = 14.;
        const EDGE: f32 = 6.;
        let group = SharedString::from(format!("{spot:?}-{list}-{at}"));
        let color = match (item.dim, item.selected) {
            (true, _) => ink::muted(),
            (_, true) => ink::white(),
            _ => ink::text(),
        };
        let surface = self.surface_of(spot.panel);
        let asking = surface.and_then(|s| s.confirming.as_ref());
        let asking =
            asking.is_some_and(|c| c.0 == spot.place && item.actions.iter().any(|a| a.id == c.1));
        let actions: Vec<AnyElement> = surface.map_or_else(Vec::new, |surface| {
            let each = item.actions.iter();
            each.map(|button| self.surface_tool(surface, spot, button, cx))
                .collect()
        });
        let guides = (0..item.depth).map(|depth| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(zpx(EDGE + 7. + depth as f32 * STEP))
                .w(px(1.))
                .bg(rgb(ink::line()))
        });
        let fold = item.open.map(|open| {
            let mark = if open { Icon::Down } else { Icon::Right };
            sized_icon(mark, ink::muted(), 0.85)
        });
        let (list, id) = (list.to_owned(), item.id.clone());
        let menu = item.menu.is_some().then(|| (list.clone(), id.clone()));
        row()
            .id(at)
            .group(group.clone())
            .relative()
            .h(zpx(ITEM))
            .w_full()
            .pl(zpx(EDGE + item.depth as f32 * STEP))
            .pr(zpx(12.))
            .gap(zpx(6.))
            .rounded(zpx(4.))
            .cursor_pointer()
            .text_color(rgb(color))
            .when(item.selected, |el| el.bg(rgb(ink::selected())))
            .hover(|s| s.bg(rgb(ink::hover())))
            .children(guides)
            .when(folds, |el| {
                el.child(row().flex_none().w(zpx(14.)).children(fold))
            })
            .children(item.icon.map(|glyph| {
                let tint = match item.tone {
                    _ if item.dim => ink::muted(),
                    Tone::Bad => ink::red(),
                    Tone::Warning => ink::amber(),
                    Tone::Good => ink::green(),
                    Tone::Muted => ink::muted(),
                    Tone::Normal => tint(glyph),
                };
                sized_icon(drawn(glyph), tint, 0.9)
            }))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .when(item.strong, |el| {
                        el.font_weight(FontWeight::BOLD)
                            .text_color(rgb(ink::white()))
                    })
                    .child(item.label.clone()),
            )
            .when(!item.detail.is_empty(), |el| {
                el.child(
                    div()
                        .flex_none()
                        .text_size(zpx(11.))
                        .text_color(rgb(ink::muted()))
                        .child(item.detail.clone()),
                )
            })
            .when(!actions.is_empty(), |el| {
                el.child(
                    row()
                        .absolute()
                        .right(zpx(8.))
                        .h_full()
                        .pl(zpx(6.))
                        .gap(zpx(2.))
                        .bg(rgb(ink::hover()))
                        .when(!asking, |el| {
                            el.invisible().group_hover(group, |s| s.visible())
                        })
                        .children(actions),
                )
            })
            .when_some(menu, |el, (list, id)| {
                el.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |v, e: &MouseDownEvent, window, cx| {
                        let item = Some(id.clone());
                        v.open_added_menu(spot, list.clone(), item, e.position, window, cx);
                        cx.stop_propagation();
                    }),
                )
            })
            .on_click(cx.listener(move |v, _, _, cx| {
                v.surface_act(spot, &list, Action::Item(id.clone()), cx);
            }))
            .into_any_element()
    }

    /// Only the rows in view are drawn; it scrolls sideways when its columns do not fit.
    fn surface_table(
        &self,
        shown: &Shown,
        spot: Spot,
        id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (Some(grid), Some(scroll), Some(across)) = (
            shown.tables.get(id),
            shown.rows.get(id),
            shown.across.get(id),
        ) else {
            return div().into_any_element();
        };
        let width: f32 = grid.widths.iter().sum();
        let cell = |width: f32| {
            div()
                .flex_none()
                .w(zpx(width))
                .h_full()
                .px(zpx(8.))
                .line_height(zpx(ROW))
                .truncate()
                .border_r_1()
                .border_color(rgb(ink::line()))
        };
        let titles = grid.table.columns.iter().zip(&grid.widths).enumerate();
        let titles = titles.map(|(at, (title, width))| {
            let table = id.to_owned();
            cell(*width)
                .id(("title", at))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())))
                .child(title.clone())
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.surface_act(spot, &table, Action::Column(at), cx);
                }))
        });
        let head = div()
            .flex()
            .flex_none()
            .h(zpx(ROW + 1.))
            .border_b_1()
            .border_color(rgb(ink::border()))
            .text_color(rgb(ink::white()))
            .children(titles.collect::<Vec<_>>());
        let (rows, table) = (grid.clone(), id.to_owned());
        let draw = cx.processor(move |_, range: Range<usize>, _, cx| {
            range
                .map(|at| {
                    let values = &rows.table.rows[at];
                    let copied = rows.clone();
                    let cells = values.iter().zip(&rows.widths).enumerate();
                    let cells = cells.map(|(column, (value, width))| {
                        let table = table.clone();
                        let line = value.as_deref().map(|v| v.lines().next().unwrap_or(""));
                        cell(*width)
                            .id(("cell", column))
                            .when(line.is_none(), |el| {
                                el.italic().text_color(rgb(ink::disabled()))
                            })
                            .child(line.unwrap_or("NULL").to_owned())
                            .on_click(cx.listener(move |v, _, _, cx| {
                                let cell = Action::Cell { row: at, column };
                                v.surface_act(spot, &table, cell, cx);
                            }))
                    });
                    let cells: Vec<_> = cells.collect();
                    div()
                        .id(at)
                        .flex()
                        .h(zpx(ROW))
                        .cursor_pointer()
                        .border_b_1()
                        .border_color(rgb(ink::line()))
                        .when(rows.table.selected == Some(at), |el| {
                            el.bg(rgb(ink::selected()))
                        })
                        .hover(|s| s.bg(rgb(ink::hover())))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |v, _: &MouseDownEvent, _, cx| {
                                let text = row_text(&copied.table.rows[at]);
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                                v.notice = Some(tr("Fila copiada", "Row copied").into());
                                cx.notify();
                            }),
                        )
                        .children(cells)
                })
                .collect()
        });
        let name = SharedString::from(format!("{spot:?}-{id}"));
        let pan = Rc::new(Cell::new(Pan {
            offset: -f32::from(across.offset().x),
            max: across.max_offset().x.into(),
            view: across.bounds().size.width.into(),
        }));
        let me = cx.entity().downgrade();
        let handle = across.clone();
        let jump = Rc::new(move |to: usize, cx: &mut App| {
            handle.set_offset(point(px(-(to as f32)), handle.offset().y));
            me.update(cx, |_, cx| cx.notify()).ok();
        });
        // Room for the bar at the bottom.
        let extra = ROW + 1. + super::scrollbar::WIDTH;
        Self::surface_rows(grid.table.rows.len(), ROW, extra)
            .font_family(self.mono)
            .text_size(zpx(12.))
            .child(
                div()
                    .id(SharedString::from(format!("{name}-across")))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(across)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .w(px(zf(width)))
                            .child(head)
                            .child(
                                uniform_list(name.clone(), grid.table.rows.len(), draw)
                                    .flex_1()
                                    .min_h_0()
                                    .track_scroll(scroll),
                            )
                            .child(div().flex_none().h(zpx(super::scrollbar::WIDTH))),
                    ),
            )
            .child(scrollbar(
                SharedString::from(format!("{name}-bar")),
                Scrolled::Area(scroll.0.borrow().base_handle.clone()),
            ))
            .child(sideways(
                SharedString::from(format!("{name}-pan")),
                Scrolled::Pan(pan, jump),
            ))
            .into_any_element()
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::{cell::RefCell, sync::Mutex, time::Duration};

    use pr00fview_core::{
        domain::activation::{Activation, Scope, data_id},
        domain::surface::{Entry, Menu},
        ports::surface::Woken,
    };

    use super::super::editor_regressions::plain_view;
    use super::*;

    /// A program that says what it is told to and remembers what it hears.
    #[derive(Default)]
    struct Fake {
        waiting: Mutex<Vec<Update>>,
        heard: Mutex<Vec<Event>>,
        stopped: Mutex<usize>,
        woken: Mutex<Option<Woken>>,
        problem: Mutex<Option<String>>,
    }

    impl Fake {
        fn say(&self, update: Update) {
            self.waiting.lock().unwrap().push(update);
            if let Some(woken) = &*self.woken.lock().unwrap() {
                woken();
            }
        }
    }

    struct Handle(Arc<Fake>);

    impl PanelProgram for Handle {
        fn id(&self) -> &str {
            "demo"
        }
        fn start(&self, _: &str, woken: Woken) -> Result<Box<dyn PanelSession>, String> {
            *self.0.woken.lock().unwrap() = Some(woken);
            self.0.say(Update::Show(Place::Side, Some(form("a"))));
            Ok(Box::new(Handle(self.0.clone())))
        }
    }

    impl PanelSession for Handle {
        fn send(&self, event: Event) -> Result<(), String> {
            self.0.heard.lock().unwrap().push(event);
            Ok(())
        }
        fn poll(&self) -> Vec<Update> {
            std::mem::take(&mut self.0.waiting.lock().unwrap())
        }
        fn problem(&self) -> Option<String> {
            self.0.problem.lock().unwrap().clone()
        }
        fn stop(&self) {
            *self.0.stopped.lock().unwrap() += 1;
        }
    }

    fn input(id: &str, value: &str, secret: bool, lines: usize) -> Block {
        Block::Input(Input {
            id: id.into(),
            value: value.into(),
            secret,
            lines,
            ..Input::default()
        })
    }

    fn menu() -> Menu {
        let entry = |id: &str, confirm: Option<&str>, enabled| Entry {
            id: id.into(),
            label: id.into(),
            enabled,
            confirm: confirm.map(Into::into),
        };
        vec![
            vec![entry("rows", None, true), entry("off", None, false)],
            vec![entry("drop", Some("Sure?"), true)],
        ]
    }

    fn form(host: &str) -> View {
        View {
            title: "Demo".into(),
            revision: 4,
            blocks: vec![
                Block::Row(vec![input("host", host, false, 1)]),
                input("password", "", true, 1),
                Block::Toggle {
                    id: "save".into(),
                    label: "Save".into(),
                    on: false,
                },
                Block::Select {
                    id: "kind".into(),
                    label: "Kind".into(),
                    options: vec![("x".into(), "X".into()), ("y".into(), "Y".into())],
                    value: "x".into(),
                },
                Block::Button(Button {
                    id: "go".into(),
                    label: "Go".into(),
                    enabled: true,
                    primary: true,
                    confirm: Some("Sure?".into()),
                    ..Button::default()
                }),
                Block::List {
                    id: "tree".into(),
                    items: (0..500)
                        .map(|at| Item {
                            id: at.to_string(),
                            label: format!("table {at}"),
                            detail: "view".into(),
                            depth: at % 3,
                            open: Some(true),
                            selected: at == 2,
                            icon: Some(Glyph::Table),
                            menu: Some("table".into()),
                            strong: at == 0,
                            actions: vec![Button {
                                id: format!("drop-{at}"),
                                label: "Drop".into(),
                                enabled: true,
                                icon: Some(Glyph::Trash),
                                compact: true,
                                ..Button::default()
                            }],
                            ..Item::default()
                        })
                        .collect(),
                    menus: BTreeMap::from([("table".into(), menu())]),
                },
            ],
            ..View::default()
        }
    }

    fn grid() -> View {
        let row = |at: usize| vec![Some(format!("{at}\nmore")), None, Some("w".repeat(90))];
        View {
            title: "Rows".into(),
            revision: 1,
            blocks: vec![
                input("sql", "SELECT 1", false, 6),
                Block::Text {
                    text: "ok\n\nend".into(),
                    tone: Tone::Good,
                    code: true,
                },
                Block::Table(Table {
                    id: "rows".into(),
                    columns: vec!["a".into(), "b".into(), "c".into()],
                    rows: (0..2_000).map(row).collect(),
                    selected: Some(1),
                }),
            ],
            ..View::default()
        }
    }

    fn side() -> Spot {
        Spot {
            panel: 0,
            place: Place::Side,
        }
    }

    type Step = Box<dyn FnMut(&mut ReviewView, &mut Window, &mut Context<ReviewView>) -> bool>;

    /// Runs `steps` on a window with the panel of `fake`, each repeated until it is true.
    fn with_panel(fake: &Arc<Fake>, built_in: bool, mut steps: Vec<Step>) {
        let (fake, done) = (fake.clone(), Rc::new(RefCell::new(0)));
        let (count, reached) = (steps.len(), done.clone());
        gpui_platform::headless().run(move |cx| {
            let open = cx.open_window(Default::default(), move |_, cx| {
                cx.new(|cx| {
                    let mut view = plain_view(Path::new("demo"), "x", cx);
                    let services = Arc::get_mut(&mut view.services).unwrap();
                    services.external.panels = vec![PanelInfo {
                        id: "demo".into(),
                        name: "Demo".into(),
                        icon: vec![vec![(1, 1), (9, 9)]],
                        creates: vec![Creation {
                            id: "class".into(),
                            label: "New class".into(),
                            spanish: None,
                            beside: vec![".csproj".into()],
                        }],
                        header: false,
                        built_in,
                    }];
                    let program = fake.clone();
                    services.external.panel =
                        Arc::new(move |_, _, _| Some(Box::new(Handle(program.clone()))));
                    services.activation = Some(crate::ui::Activations {
                        load: Arc::new(|_| Default::default()),
                        set: Arc::new(|_, _, _| Ok(())),
                    });
                    view.ext.activation = Activation::default();
                    view.ext.activation.set("demo", Scope::Global);
                    view
                })
            });
            cx.spawn(async move |cx| {
                let window = open.await.expect("window");
                for step in &mut steps {
                    for turn in 0.. {
                        let ready = cx.update(|cx| {
                            let ready = window.update(cx, |v, w, cx| step(v, w, cx)).unwrap();
                            // Drawn after each step: a block that cannot be laid out fails here.
                            gpui::AnyWindowHandle::from(window)
                                .update(cx, |_, w, cx| {
                                    w.refresh();
                                    w.draw(cx).clear(cx);
                                })
                                .unwrap();
                            ready
                        });
                        if ready {
                            break;
                        }
                        assert!(turn < 200, "step {} never happened", reached.borrow());
                        cx.background_executor()
                            .timer(Duration::from_millis(10))
                            .await;
                    }
                    *reached.borrow_mut() += 1;
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        assert_eq!(*done.borrow(), count);
    }

    fn once(
        then: impl Fn(&mut ReviewView, &mut Window, &mut Context<ReviewView>) + 'static,
    ) -> Step {
        Box::new(move |v, w, cx| {
            then(v, w, cx);
            true
        })
    }

    fn written(v: &ReviewView, id: &str) -> Entity<Editor> {
        let fields = &v.surface().unwrap().fields;
        let field = fields.iter().find(|((_, name), _)| name == id).unwrap().1;
        match field {
            Field::Text(_, editor) => editor.clone(),
            _ => panic!("{id} is no text"),
        }
    }

    fn shows(v: &ReviewView, place: Place) -> bool {
        v.surface().is_some_and(|s| s.shown(place).is_some())
    }

    fn open(v: &mut ReviewView, w: &mut Window, cx: &mut Context<ReviewView>) {
        v.toggle_panel(Panel::Extension(0), w, cx);
    }

    #[test]
    fn viewer_opens_only_matching_files_and_stops_on_close() {
        let fake = Arc::new(Fake::default());
        let (start, drawing, end) = (fake.clone(), fake.clone(), fake.clone());
        with_panel(
            &fake,
            false,
            vec![
                once(move |v, _, cx| {
                    let external = &mut Arc::get_mut(&mut v.services).unwrap().external;
                    external.panels.clear();
                    external.viewers.push(ViewerInfo {
                        id: "demo".into(),
                        name: "Models".into(),
                        suffixes: vec![".glb".into()],
                    });
                    let program = start.clone();
                    external.panel = Arc::new(move |_, _, file| {
                        assert_eq!(file, Some(Path::new("models/car.glb")));
                        Some(Box::new(Handle(program.clone())))
                    });
                    assert!(!v.open_viewer(Path::new("note.md"), cx));
                    assert!(!v.open_viewer(Path::new("../car.glb"), cx));
                    v.ext.activation.set("demo", Scope::Off);
                    assert!(!v.open_viewer(Path::new("models/car.glb"), cx));
                    v.ext.activation.set("demo", Scope::Project);
                    v.browse("models/car.glb".into(), None, cx);
                    assert!(v.draft_hidden());
                }),
                Box::new(|v, _, _| v.viewer_waiting("demo")),
                once(move |v, _, cx| {
                    assert!(drawing.woken.lock().unwrap().is_none());
                    Arc::get_mut(&mut v.services).unwrap().external.allowed =
                        Arc::new(|_| ["demo".to_owned()].into());
                    v.surface_permitted("demo", cx);
                    drawing.say(Update::Frame {
                        width: 1,
                        height: 1,
                        bgra: vec![1, 2, 3, 255],
                    });
                }),
                Box::new(|v, _, _| {
                    v.surfaces
                        .viewer
                        .as_ref()
                        .is_some_and(|view| view.image.is_some())
                }),
                once(|v, _, cx| {
                    v.gesture(Action::Reset, cx);
                    v.close_surface(cx);
                    assert!(!v.surface_shown());
                }),
                Box::new(move |_, _, _| {
                    assert_eq!(end.heard.lock().unwrap()[0].action, Action::Reset);
                    *end.stopped.lock().unwrap() == 1
                }),
            ],
        );
    }

    #[test]
    fn a_panel_starts_when_opened_and_hears_what_its_fields_hold() {
        let fake = Arc::new(Fake::default());
        let (saying, hearing, renaming) = (fake.clone(), fake.clone(), fake.clone());
        with_panel(
            &fake,
            true,
            vec![
                once(|v, _, _| {
                    assert_eq!(v.surface_rail().len(), 1);
                    assert!(v.surfaces.open.is_empty());
                }),
                once(open),
                Box::new(|v, _, _| shows(v, Place::Side)),
                once(|v, _, cx| {
                    written(v, "host").update(cx, |e, cx| e.type_text("b", cx));
                    let password = written(v, "password");
                    password.update(cx, |e, cx| {
                        e.type_text("ñ1", cx);
                        e.select_all(cx);
                        cx.write_to_clipboard(ClipboardItem::new_string("before".into()));
                        e.copy(cx);
                        e.cut(cx);
                        assert_eq!((e.text(), e.painted()), ("ñ1", "***"));
                    });
                    let kept = cx.read_from_clipboard().and_then(|c| c.text());
                    assert_ne!(kept.as_deref(), Some("ñ1"));
                    v.surface_act(side(), "go", Action::Press, cx);
                }),
                once(move |_, _, _| {
                    let heard = hearing.heard.lock().unwrap();
                    let event = heard.last().unwrap();
                    assert_eq!((event.revision, event.id.as_str()), (4, "go"));
                    let text = |t: &str| Value::Text(t.into());
                    let fields = [
                        ("host", text("ba")),
                        ("kind", text("x")),
                        ("password", text("ñ1")),
                        ("save", Value::On(false)),
                    ];
                    assert_eq!(event.fields, fields.map(|(k, v)| (k.into(), v)).into());
                    drop(heard);
                    // The same value again keeps what was written; another one replaces it.
                    hearing.say(Update::Show(Place::Side, Some(form("a"))));
                }),
                Box::new(|v, _, cx| written(v, "host").read(cx).text() == "ba"),
                once(move |_, _, _| saying.say(Update::Show(Place::Side, Some(form("c"))))),
                Box::new(|v, _, cx| written(v, "host").read(cx).text() == "c"),
                // A field that takes the place of another keeps the keyboard.
                once(move |v, w, cx| {
                    let host = written(v, "host");
                    w.focus(&host.focus_handle(cx), cx);
                    let mut view = form("c");
                    view.blocks[0] = input("host-2", "", false, 1);
                    renaming.say(Update::Show(Place::Side, Some(view)));
                }),
                Box::new(|v, w, cx| v.surface_field(w, cx) == Some((side(), "host-2".into()))),
            ],
        );
    }

    #[test]
    fn the_main_place_covers_the_code_until_it_is_left() {
        let fake = Arc::new(Fake::default());
        let (saying, again, hearing) = (fake.clone(), fake.clone(), fake.clone());
        with_panel(
            &fake,
            true,
            vec![
                once(open),
                Box::new(|v, _, _| shows(v, Place::Side)),
                once(move |v, _, cx| {
                    v.surface_act(side(), "tree", Action::Item("3".into()), cx);
                    saying.say(Update::Show(Place::Main, Some(grid())));
                }),
                Box::new(|v, _, _| v.surface_shown()),
                // The query that arrived has the keyboard: a space is text, not a shortcut.
                Box::new(|v, w, cx| v.surface_captures(w, cx)),
                once(|v, w, cx| {
                    let mut key = |name: &'static str| {
                        let event = KeystrokeEvent {
                            keystroke: gpui::Keystroke::parse(name).unwrap(),
                            action: None,
                            context_stack: Vec::new(),
                            input_preference: gpui::InputPreference::CharacterInput,
                        };
                        v.surface_key(&event, w, cx)
                    };
                    assert_eq!([key("space"), key("enter")], [Some(false); 2]);
                    assert_eq!(key("ctrl-enter"), Some(true));
                }),
                once(|v, _, cx| {
                    assert!(v.draft_hidden());
                    v.show_view(crate::ui::View::Both, cx);
                    assert!(!v.surface_shown() && shows(v, Place::Main));
                }),
                once(move |v, _, cx| {
                    v.surface_act(side(), "tree", Action::Item("4".into()), cx);
                    again.say(Update::Show(Place::Main, Some(grid())));
                }),
                Box::new(|v, _, _| v.surface_shown()),
                once(move |v, _, cx| {
                    v.close_surface(cx);
                    assert!(!v.surface_shown());
                    let heard = hearing.heard.lock().unwrap();
                    assert_eq!(heard.last().unwrap().action, Action::Close);
                }),
            ],
        );
    }

    #[test]
    fn switching_the_extension_off_stops_it_and_takes_its_button_away() {
        let fake = Arc::new(Fake::default());
        let stopped = fake.clone();
        with_panel(
            &fake,
            true,
            vec![
                once(open),
                Box::new(|v, _, _| shows(v, Place::Side)),
                once(|v, _, cx| {
                    v.set_activation(vec!["demo".into()], Scope::Off, cx);
                    assert!(v.surface_rail().is_empty() && v.nav.shows(Panel::Files));
                    assert!(v.surfaces.open.is_empty());
                }),
                Box::new(move |_, _, _| *stopped.stopped.lock().unwrap() == 1),
            ],
        );
    }

    #[test]
    fn an_installed_panel_waits_for_its_permission_and_says_why_it_ended() {
        let fake = Arc::new(Fake::default());
        let (quiet, ending) = (fake.clone(), fake.clone());
        with_panel(
            &fake,
            false,
            vec![
                once(open),
                Box::new(|v, _, _| matches!(v.surface().unwrap().state, State::Denied)),
                once(move |v, _, cx| {
                    assert!(quiet.woken.lock().unwrap().is_none());
                    let services = Arc::get_mut(&mut v.services).unwrap();
                    services.external.allowed = Arc::new(|_| ["demo".to_owned()].into());
                    v.surface_permitted("demo", cx);
                }),
                Box::new(|v, _, _| shows(v, Place::Side)),
                once(move |_, _, _| {
                    *ending.problem.lock().unwrap() = Some("it exited".into());
                    ending.say(Update::Notice("bye".into()));
                }),
                Box::new(|v, _, _| {
                    let state = &v.surface().unwrap().state;
                    matches!(state, State::Stopped(why) if why == "it exited")
                        && v.notice.as_deref() == Some("bye")
                }),
            ],
        );
    }

    fn named(v: &mut ReviewView, name: &str, w: &mut Window, cx: &mut Context<ReviewView>) {
        let input = v.nav.explorer.name_input().clone();
        input.update(cx, |input, cx| {
            input.clear_query(cx);
            input.type_text(name, cx);
        });
        assert!(input.focus_handle(cx).is_focused(w));
        v.commit_naming(cx);
    }

    #[test]
    fn a_file_named_in_the_explorer_is_made_by_the_extension_and_opened() {
        let fake = Arc::new(Fake::default());
        let (refusing, making, last) = (fake.clone(), fake.clone(), fake.clone());
        let asked = |fake: &Fake| fake.heard.lock().unwrap().len();
        with_panel(
            &fake,
            false,
            vec![
                once(|v, w, cx| {
                    v.nav.files = Arc::new(vec!["src/A.csproj".into(), "b.txt".into()]);
                    let at = point(px(9.), px(9.));
                    v.open_explorer_menu(None, at, w, cx);
                    assert_eq!(v.menu_creations(), [""; 0]);
                    v.open_explorer_menu(Some(("src/A.csproj".into(), false)), at, w, cx);
                    assert_eq!(v.menu_creations(), ["class"]);
                    // Without permission its panel opens, where it is given.
                    v.choose_creation(0, w, cx);
                    assert!(v.nav.explorer.naming.is_none() && v.nav.shows(Panel::Extension(0)));
                }),
                Box::new(|v, _, _| matches!(v.surface().unwrap().state, State::Denied)),
                once(|v, w, cx| {
                    let services = Arc::make_mut(&mut v.services);
                    services.external.allowed = Arc::new(|_| ["demo".to_owned()].into());
                    v.ext.allowed.insert("demo".into());
                    v.nav.show_files();
                    let at = point(px(9.), px(9.));
                    v.open_explorer_menu(Some(("src".into(), true)), at, w, cx);
                    v.choose_creation(0, w, cx);
                }),
                once(|v, w, cx| {
                    // It is still starting: the name waits for it, and one given up is never
                    // sent.
                    named(v, "Dropped", w, cx);
                    v.cancel_naming(cx);
                    let at = point(px(9.), px(9.));
                    v.open_explorer_menu(Some(("src".into(), true)), at, w, cx);
                    v.choose_creation(0, w, cx);
                    named(v, "Order", w, cx);
                    v.commit_naming(cx);
                    assert!(v.nav.shows(Panel::Files) && !v.surface_shown());
                }),
                Box::new(move |_, _, _| asked(&refusing) == 1),
                once(move |_, _, _| {
                    let heard = making.heard.lock().unwrap().remove(0);
                    let (folder, name) = ("src".into(), "Order".into());
                    assert_eq!(heard.id, "class");
                    assert_eq!(heard.action, Action::Create { folder, name });
                    making.say(Update::Created(heard.revision, Err("taken".into())));
                }),
                Box::new(|v, _, _| {
                    let naming = v.nav.explorer.naming.as_ref().unwrap();
                    naming.error.as_deref() == Some("taken")
                }),
                once(move |v, w, cx| {
                    // Given up after it was sent, its answer says nothing about the next one.
                    named(v, "Late", w, cx);
                    v.cancel_naming(cx);
                    let at = point(px(9.), px(9.));
                    v.open_explorer_menu(Some(("src".into(), true)), at, w, cx);
                    v.choose_creation(0, w, cx);
                    named(v, "Other", w, cx);
                    let sent = last.heard.lock().unwrap();
                    let tickets: Vec<u64> = sent.iter().map(|e| e.revision).collect();
                    drop(sent);
                    assert!(tickets.len() == 2 && tickets[0] != tickets[1]);
                    v.creation_answered(tickets[0], Err("late".into()), cx);
                    v.creation_answered(tickets[0], Ok("src/Late.cs".into()), cx);
                    let naming = v.nav.explorer.naming.as_ref().unwrap();
                    assert!(naming.error.is_none() && v.editor.is_none());
                    last.say(Update::Created(tickets[1], Ok("src/Other.cs".into())));
                }),
                Box::new(|v, _, _| {
                    let opened = v.editor.as_ref().map(|d| d.path.ends_with("src/Other.cs"));
                    // The files were listed again: those of this fake project are none.
                    let listed = v.nav.files.is_empty();
                    v.nav.explorer.naming.is_none() && opened == Some(true) && listed
                }),
            ],
        );
    }

    fn at(place: Place) -> Spot {
        Spot { panel: 0, place }
    }

    fn strip(text: &str) -> View {
        View {
            title: "Output".into(),
            revision: 2,
            actions: vec![Button {
                id: "errors".into(),
                label: "Error List".into(),
                enabled: true,
                icon: Some(Glyph::Check),
                on: true,
                ..Button::default()
            }],
            blocks: vec![Block::Text {
                text: text.into(),
                tone: Tone::Normal,
                code: true,
            }],
        }
    }

    fn header() -> View {
        View {
            revision: 3,
            blocks: vec![
                Block::Menu {
                    id: "build".into(),
                    label: "Build".into(),
                    menu: menu(),
                },
                Block::Select {
                    id: "configuration".into(),
                    label: String::new(),
                    options: vec![("Debug".into(), "Debug".into())],
                    value: "Debug".into(),
                },
                Block::Button(Button {
                    id: "start".into(),
                    label: "Shop.Api".into(),
                    enabled: true,
                    icon: Some(Glyph::Play),
                    ..Button::default()
                }),
            ],
            ..View::default()
        }
    }

    #[test]
    fn a_right_click_opens_the_menu_of_an_item_and_a_question_is_answered_first() {
        let fake = Arc::new(Fake::default());
        let hearing = fake.clone();
        let heard = move || hearing.heard.lock().unwrap().clone();
        with_panel(
            &fake,
            true,
            vec![
                once(open),
                Box::new(|v, _, _| shows(v, Place::Side)),
                once(move |v, w, cx| {
                    let place = point(px(9.), px(90.));
                    let mut opens = |v: &mut ReviewView, item: &str| {
                        let item = Some(item.to_owned());
                        v.open_added_menu(side(), "tree".into(), item, place, w, cx);
                    };
                    opens(v, "gone");
                    assert!(!v.added_menu_open());
                    opens(v, "4");
                    assert!(v.menus_open() && v.added_title_open().is_none());
                    // Another place of the bar closes it, and so does Escape.
                    v.close_added_menu();
                    opens(v, "4");
                    v.choose_added(1, cx);
                    assert!(v.added_menu_open() && heard().is_empty());
                    v.choose_added(2, cx);
                    assert!(v.added_menu_open() && heard().is_empty());
                    v.choose_added(2, cx);
                    assert!(!v.added_menu_open());
                    let event = heard().pop().unwrap();
                    assert_eq!((event.id.as_str(), event.revision), ("tree", 4));
                    let entry = "drop".into();
                    let item = Some("4".into());
                    assert_eq!(event.action, Action::Menu { item, entry });
                }),
                once(|v, w, cx| {
                    let place = point(px(9.), px(90.));
                    v.open_added_menu(side(), "tree".into(), Some("5".into()), place, w, cx);
                }),
                once(|v, w, cx| {
                    for key in ["down", "down", "right", "x"] {
                        v.added_menu_key(key, false, w, cx);
                    }
                    assert!(v.added_menu_open());
                    v.added_menu_key("escape", false, w, cx);
                    assert!(!v.menus_open());
                }),
            ],
        );
    }

    #[test]
    fn what_is_under_the_code_leaves_it_in_view_and_shares_its_room_with_a_terminal() {
        let fake = Arc::new(Fake::default());
        let (first, again, asked, gone) = (fake.clone(), fake.clone(), fake.clone(), fake.clone());
        with_panel(
            &fake,
            true,
            vec![
                once(open),
                Box::new(|v, _, _| shows(v, Place::Side)),
                once(move |_, _, _| first.say(Update::Show(Place::Bottom, Some(strip("a"))))),
                Box::new(|v, _, _| v.spot_below() == Some(at(Place::Bottom))),
                once(move |v, _, _| {
                    assert!(!v.surface_shown() && !v.code_covered());
                    v.nav.show_files();
                    assert!(v.spot_below().is_some());
                    // More of the same does not take the room from a terminal.
                    v.terminals.docked = true;
                    assert!(v.spot_below().is_none());
                    again.say(Update::Show(Place::Bottom, Some(strip("a\nb"))));
                }),
                Box::new(|v, _, _| {
                    let shown = v.surface_of(0).unwrap().bottom.as_ref().unwrap();
                    shown.view == strip("a\nb") && v.terminals.docked
                }),
                once(move |v, _, cx| {
                    v.surface_act(side(), "go", Action::Press, cx);
                    asked.say(Update::Show(Place::Bottom, Some(strip("c"))));
                }),
                Box::new(|v, _, _| v.spot_below().is_some() && !v.terminals.docked),
                once(move |v, _, cx| {
                    v.close_below(cx);
                    let heard = gone.heard.lock().unwrap();
                    let last = heard.last().unwrap();
                    assert_eq!((last.place, &last.action), (Place::Bottom, &Action::Close));
                    assert!(v.spot_below().is_none());
                }),
            ],
        );
    }

    #[test]
    fn a_strip_nobody_asked_for_waits_behind_the_terminal() {
        let fake = Arc::new(Fake::default());
        let (first, later) = (fake.clone(), fake.clone());
        with_panel(
            &fake,
            true,
            vec![
                once(open),
                Box::new(|v, _, _| shows(v, Place::Side)),
                once(move |v, _, _| {
                    v.terminals.docked = true;
                    first.say(Update::Show(Place::Bottom, Some(strip("a"))));
                }),
                Box::new(|v, _, _| shows(v, Place::Bottom)),
                once(move |v, w, cx| {
                    assert!(v.terminals.docked && v.spot_below().is_none());
                    // It is there once the terminal leaves.
                    v.terminals.docked = false;
                    assert_eq!(v.spot_below(), Some(at(Place::Bottom)));
                    // The terminal is asked for after what was done in the panel.
                    v.surface_act(side(), "go", Action::Press, cx);
                    v.open_dock(w, cx);
                    later.say(Update::Show(Place::Bottom, Some(strip("b"))));
                }),
                Box::new(|v, _, _| {
                    let shown = v.surface_of(0).unwrap().bottom.as_ref().unwrap();
                    shown.view == strip("b")
                }),
                once(|v, _, _| assert!(v.terminals.docked)),
            ],
        );
    }

    #[test]
    fn closing_the_strip_leaves_what_was_asked_over_the_code() {
        let fake = Arc::new(Fake::default());
        let (first, answer) = (fake.clone(), fake.clone());
        with_panel(
            &fake,
            true,
            vec![
                once(open),
                Box::new(|v, _, _| shows(v, Place::Side)),
                once(move |_, _, _| first.say(Update::Show(Place::Bottom, Some(strip("a"))))),
                Box::new(|v, _, _| v.spot_below().is_some()),
                once(move |v, _, cx| {
                    v.surfaces.front = false;
                    v.surface_act(side(), "go", Action::Press, cx);
                    v.close_below(cx);
                    answer.say(Update::Show(Place::Main, Some(strip("answer"))));
                }),
                Box::new(|v, _, _| shows(v, Place::Main)),
                once(|v, _, _| assert!(v.surface_shown())),
            ],
        );
    }

    #[test]
    fn a_menu_whose_item_left_does_not_come_back_with_it() {
        let fake = Arc::new(Fake::default());
        let (gone, back) = (fake.clone(), fake.clone());
        with_panel(
            &fake,
            true,
            vec![
                once(open),
                Box::new(|v, _, _| shows(v, Place::Side)),
                once(move |v, w, cx| {
                    let place = point(px(9.), px(90.));
                    v.open_added_menu(side(), "tree".into(), Some("4".into()), place, w, cx);
                    assert!(v.added_menu_open());
                    gone.say(Update::Show(Place::Side, Some(strip("loading"))));
                }),
                Box::new(|v, _, _| !v.added_menu_open()),
                once(move |_, _, _| back.say(Update::Show(Place::Side, Some(form("a"))))),
                Box::new(|v, _, _| {
                    let shown = v.surface_of(0).unwrap().side.as_ref().unwrap();
                    shown.items.contains_key("tree")
                }),
                once(|v, _, _| assert!(!v.added_menu_open())),
            ],
        );
    }

    #[test]
    fn long_output_is_drawn_from_its_end() {
        let text = (0..5_000).map(|n| format!("{n}\n")).collect::<String>();
        let (hidden, seen) = tail(&text);
        assert_eq!((hidden, seen.len()), (5_000 - OUTPUT_LINES, OUTPUT_LINES));
        assert_eq!(seen.last(), Some(&"4999"));
        assert_eq!(tail("a\n\nb"), (0, vec!["a", "", "b"]));
    }

    #[test]
    fn a_panel_with_a_header_starts_with_the_project_and_adds_to_the_bar() {
        use crate::ui::menubar::{Menu as Own, Title};
        let fake = Arc::new(Fake::default());
        let (saying, hearing, opening, ending) =
            (fake.clone(), fake.clone(), fake.clone(), fake.clone());
        with_panel(
            &fake,
            false,
            vec![
                once(|v, _, cx| {
                    let services = Arc::get_mut(&mut v.services).unwrap();
                    services.external.panels[0].header = true;
                    services.external.allowed = Arc::new(|_| ["demo".to_owned()].into());
                    v.start_headers(cx);
                    // Nothing runs before it is allowed to.
                    assert!(v.surfaces.open.is_empty() && v.starts_with_project("demo"));
                    v.ext.allowed.insert("demo".into());
                    v.start_headers(cx);
                    v.nav.show_files();
                }),
                Box::new(|v, _, _| {
                    let state = v.surface_of(0).map(|s| &s.state);
                    matches!(state, Some(State::Running(_)))
                }),
                once(move |_, _, _| saying.say(Update::Show(Place::Header, Some(header())))),
                Box::new(|v, _, cx| {
                    v.added_menus() == [(at(Place::Header), "build".into(), "Build".into())]
                        && v.header_tools(cx).len() == 1
                }),
                once(move |v, w, cx| {
                    // It goes before Help, with the mouse and with the keyboard.
                    v.step_title(&Title::Own(Own::Help), -1, w, cx);
                    assert_eq!(v.added_title_open(), Some((at(Place::Header), "build")));
                    v.added_menu_key("right", false, w, cx);
                    assert!(v.added_title_open().is_none() && v.menus_open());
                    v.step_title(&Title::Own(Own::Terminal), 1, w, cx);
                    v.added_menu_key("down", false, w, cx);
                    v.added_menu_key("enter", false, w, cx);
                    assert!(!v.menus_open());
                    let event = hearing.heard.lock().unwrap().pop().unwrap();
                    assert_eq!((event.place, event.revision), (Place::Header, 3));
                    let entry = "rows".into();
                    assert_eq!(event.action, Action::Menu { item: None, entry });
                    // What it asked for over the code brings its panel along.
                    assert!(v.nav.shows(Panel::Files));
                    hearing.say(Update::Show(Place::Main, Some(grid())));
                }),
                Box::new(|v, _, _| v.surface_shown() && v.nav.shows(Panel::Extension(0))),
                once(move |v, _, cx| {
                    v.surface_act(side(), "tree", Action::Item("1".into()), cx);
                    opening.say(Update::Open("src/Other.cs".into(), Some((1, 2))));
                    opening.say(Update::Show(Place::Side, Some(form("a"))));
                }),
                Box::new(|v, _, _| {
                    let opened = v.editor.as_ref().map(|d| d.path.ends_with("src/Other.cs"));
                    opened == Some(true) && !v.surface_shown()
                }),
                once(move |_, _, _| {
                    *ending.problem.lock().unwrap() = Some("it exited".into());
                    ending.say(Update::Notice("bye".into()));
                }),
                Box::new(|v, _, _| v.added_menus().is_empty()),
            ],
        );
    }

    /// Extensions read again as `next` leaves what the window has now.
    fn reloading(
        v: &mut ReviewView,
        stamp: &[(&str, u64)],
        next: impl Fn(&mut crate::ui::External) + Send + Sync + 'static,
    ) {
        let external = v.services.external.clone();
        let stamp: crate::ui::reloading::Stamp = stamp
            .iter()
            .map(|(id, number)| (Path::new("installed").join(id), *number))
            .collect();
        let look = stamp.clone();
        let services = Arc::get_mut(&mut v.services).unwrap();
        services.extensions = Some(crate::ui::ExtensionSource {
            seen: Default::default(),
            off: Default::default(),
            stamp: Arc::new(move || look.clone()),
            load: Arc::new(move |activation| {
                let mut external = external.clone();
                next(&mut external);
                let packs = external.appearances.iter().map(|p| p.folder.clone());
                crate::ui::LoadedExtensions {
                    stamp: stamp.clone(),
                    off: packs.filter(|f| !activation.active(&data_id(f))).collect(),
                    external,
                    execution: None,
                    palettes: Vec::new(),
                    icons: Default::default(),
                    grammars: None,
                }
            }),
        });
    }

    fn demo_in(v: &ReviewView) -> Option<usize> {
        let panels = &v.services.external.panels;
        panels.iter().position(|p| p.id == "demo")
    }

    #[test]
    fn an_extension_installed_meanwhile_leaves_the_open_panel_running() {
        let fake = Arc::new(Fake::default());
        let kept = fake.clone();
        with_panel(
            &fake,
            true,
            vec![
                once(open),
                Box::new(|v, _, _| shows(v, Place::Side)),
                once(|v, _, cx| {
                    v.ext.seen = [("installed/demo".into(), 1)].into();
                    reloading(v, &[("demo", 1), ("another", 1)], |external| {
                        let mut first = external.panels[0].clone();
                        first.id = "another".into();
                        external.panels.insert(0, first);
                    });
                    v.reload_extensions(cx);
                }),
                Box::new(|v, _, _| demo_in(v) == Some(1)),
                once(move |v, _, _| {
                    assert_eq!(v.surface_id(), Some("demo"));
                    assert!(shows(v, Place::Side) && !v.ext.reloading);
                    assert_eq!(*kept.stopped.lock().unwrap(), 0);
                }),
            ],
        );
    }

    #[test]
    fn a_program_that_changed_stops_and_asks_again_and_one_removed_leaves_the_bar() {
        let fake = Arc::new(Fake::default());
        let (again, first, last) = (fake.clone(), fake.clone(), fake.clone());
        with_panel(
            &fake,
            false,
            vec![
                once(|v, w, cx| {
                    let services = Arc::get_mut(&mut v.services).unwrap();
                    services.external.allowed = Arc::new(|_| ["demo".to_owned()].into());
                    open(v, w, cx);
                }),
                Box::new(|v, _, _| shows(v, Place::Side)),
                once(|v, _, cx| {
                    v.ext.seen = [("installed/demo".into(), 1)].into();
                    // Updated and still allowed: the new one takes its place.
                    reloading(v, &[("demo", 2)], |_| {});
                    v.reload_extensions(cx);
                }),
                Box::new(move |v, _, _| {
                    *again.stopped.lock().unwrap() == 1 && shows(v, Place::Side)
                }),
                once(|v, _, cx| {
                    v.ext.confirming = Some("demo".into());
                    // A permission for exact files does not cover others.
                    reloading(v, &[("demo", 3)], |external| {
                        external.allowed = Arc::new(|_| Default::default());
                    });
                    v.reload_extensions(cx);
                }),
                Box::new(|v, _, _| {
                    let denied = v.surface().map(|s| matches!(s.state, State::Denied));
                    denied == Some(true)
                }),
                Box::new(move |_, _, _| *first.stopped.lock().unwrap() == 2),
                once(|v, _, cx| {
                    assert_eq!(v.ext.confirming, None);
                    reloading(v, &[], |external| external.panels.clear());
                    v.reload_extensions(cx);
                }),
                Box::new(|v, _, _| demo_in(v).is_none()),
                once(move |v, _, _| {
                    assert!(v.nav.shows(Panel::Files) && v.surfaces.open.is_empty());
                    assert_eq!(*last.stopped.lock().unwrap(), 2);
                }),
            ],
        );
    }

    #[test]
    fn a_change_on_disk_is_noticed_and_a_data_extension_moves_between_the_lists() {
        with_panel(
            &Arc::default(),
            true,
            vec![
                once(|v, _, cx| {
                    reloading(v, &[("icons", 1)], |external| {
                        external.appearances = vec![crate::ui::AppearanceInfo {
                            folder: "icons".into(),
                            palettes: false,
                            icons: true,
                            coloring: false,
                            actions: Vec::new(),
                        }];
                    });
                    v.watch_extensions(cx);
                }),
                once(|v, _, _| assert!(v.services.external.appearances.is_empty())),
                Box::new(|v, _, _| !v.services.external.appearances.is_empty()),
                once(|v, _, cx| {
                    let listed = v.listed_extensions("");
                    let entry = listed.iter().find(|e| e.id == "icons").unwrap();
                    assert_eq!(v.bucket(entry), Scope::Global);
                    let ids = v.scoped_ids(entry).expect("it can be dragged");
                    v.place(ids, Scope::Project, cx);
                    assert_eq!(v.bucket(entry), Scope::Project);
                    assert!(v.ext.off.is_empty() && !v.ext.reloading);
                    let ids = v.scoped_ids(entry).unwrap();
                    v.place(ids, Scope::Off, cx);
                    assert_eq!(v.bucket(entry), Scope::Off);
                    assert!(v.ext.reloading);
                }),
                Box::new(|v, _, _| v.ext.off.contains("icons") && !v.ext.reloading),
            ],
        );
    }

    #[test]
    fn a_program_that_writes_in_its_folder_holds_back_only_itself() {
        let fake = Arc::new(Fake::default());
        let (meanwhile, last) = (fake.clone(), fake.clone());
        let writing = Arc::new(Mutex::new(10));
        let quiet = writing.clone();
        with_panel(
            &fake,
            true,
            vec![
                once(open),
                Box::new(|v, _, _| shows(v, Place::Side)),
                once(move |v, _, cx| {
                    let demo = || Path::new("installed/demo").to_path_buf();
                    reloading(v, &[("icons", 1), ("demo", 2)], |external| {
                        external.appearances = vec![crate::ui::AppearanceInfo {
                            folder: "icons".into(),
                            palettes: false,
                            icons: true,
                            coloring: false,
                            actions: Vec::new(),
                        }];
                    });
                    let services = Arc::get_mut(&mut v.services).unwrap();
                    let source = services.extensions.as_mut().unwrap();
                    source.seen = [(demo(), 1)].into();
                    let number = writing.clone();
                    // Another number in each look, until it is set to 0.
                    source.stamp = Arc::new(move || {
                        let mut number = number.lock().unwrap();
                        if *number > 0 {
                            *number += 1;
                        }
                        let now = if *number > 0 { *number } else { 2 };
                        [("installed/icons".into(), 1), (demo(), now)].into()
                    });
                    v.watch_extensions(cx);
                }),
                Box::new(|v, _, _| !v.services.external.appearances.is_empty()),
                once(move |v, _, _| {
                    assert!(shows(v, Place::Side));
                    assert_eq!(*meanwhile.stopped.lock().unwrap(), 0);
                    *quiet.lock().unwrap() = 0;
                }),
                Box::new(move |_, _, _| *last.stopped.lock().unwrap() == 1),
            ],
        );
    }

    #[test]
    fn only_the_grammars_asked_for_last_are_used_and_they_are_read_once() {
        let used: Arc<Mutex<Vec<bool>>> = Arc::default();
        let loads: Arc<Mutex<usize>> = Arc::default();
        let (all, times) = (used.clone(), loads.clone());
        with_panel(
            &Arc::default(),
            true,
            vec![
                once(move |v, _, cx| {
                    reloading(v, &[("icons", 1)], |external| {
                        external.appearances = vec![crate::ui::AppearanceInfo {
                            folder: "icons".into(),
                            palettes: false,
                            icons: true,
                            coloring: false,
                            actions: Vec::new(),
                        }];
                    });
                    let services = Arc::get_mut(&mut v.services).unwrap();
                    // Without a list to store in, what is off is still what was read.
                    services.activation = None;
                    let source = services.extensions.as_mut().unwrap();
                    let (read, used, loads) = (source.load.clone(), used.clone(), loads.clone());
                    source.load = Arc::new(move |activation| {
                        let on = activation.active(&data_id("icons"));
                        // The first one asked for ends last.
                        std::thread::sleep(Duration::from_millis(if on { 200 } else { 0 }));
                        *loads.lock().unwrap() += 1;
                        let used = used.clone();
                        crate::ui::LoadedExtensions {
                            grammars: Some(Arc::new(move || used.lock().unwrap().push(on))),
                            ..read(activation)
                        }
                    });
                    v.reload_extensions(cx);
                    v.ext.activation.set(&data_id("icons"), Scope::Off);
                    v.reload_extensions(cx);
                }),
                Box::new(move |_, _, _| *times.lock().unwrap() >= 2),
                once(|_, _, _| std::thread::sleep(Duration::from_millis(100))),
                once(move |v, _, _| {
                    assert!(!v.ext.reloading, "it is read again and again");
                    assert_eq!(*all.lock().unwrap(), [false]);
                }),
            ],
        );
    }

    #[test]
    fn an_extension_read_half_written_is_read_again_once_it_is_gone() {
        // It is being copied while another one is taken up, and then it is deleted.
        let there = Arc::new(Mutex::new(true));
        let (seen, gone, listed) = (there.clone(), there.clone(), there);
        with_panel(
            &Arc::default(),
            true,
            vec![
                once(move |v, _, cx| {
                    let pack = |folder: &str| crate::ui::AppearanceInfo {
                        folder: folder.into(),
                        palettes: false,
                        icons: true,
                        coloring: false,
                        actions: Vec::new(),
                    };
                    let listed = listed.clone();
                    reloading(v, &[("icons", 1), ("half", 5)], move |external| {
                        external.appearances = vec![pack("icons")];
                        if *listed.lock().unwrap() {
                            external.appearances.push(pack("half"));
                        }
                    });
                    let services = Arc::get_mut(&mut v.services).unwrap();
                    let source = services.extensions.as_mut().unwrap();
                    let (seen, number) = (seen.clone(), Mutex::new(10));
                    source.stamp = Arc::new(move || {
                        let mut now: crate::ui::reloading::Stamp =
                            [("installed/icons".into(), 1)].into();
                        if *seen.lock().unwrap() {
                            let mut number = number.lock().unwrap();
                            *number += 1;
                            now.insert("installed/half".into(), *number);
                        }
                        now
                    });
                    v.watch_extensions(cx);
                }),
                Box::new(|v, _, _| v.services.external.appearances.len() == 2),
                once(move |_, _, _| *gone.lock().unwrap() = false),
                Box::new(|v, _, _| v.services.external.appearances.len() == 1),
            ],
        );
    }
}
