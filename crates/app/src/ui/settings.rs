//! The interface preferences the GPUI thread owns, like the language: the zoom of the whole
//! interface and whether long lines wrap.
//!
//! GPUI takes the window's scale from the platform and offers no way to change it. The zoom
//! is therefore applied where sizes are written: [`zpx`] for every fixed size and the
//! window's rem size for the ones GPUI counts in rems. Sizes measured from the window are
//! already real pixels and use `px`.
use super::{Context, ReviewView, localize};
use crate::ui::keys;
use gpui::{ListState, Modifiers, Pixels, px};
use pr00fview_core::domain::keymap::Command;
use pr00fview_core::{
    domain::{
        dotenv::is_dotenv,
        files::{DOCKERFILE, is_dockerfile},
    },
    ports::pull_request::PrFilter,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    path::Path,
};

/// Zoom in percent: its bounds, its step and where it starts.
pub const MIN_ZOOM: u16 = 50;
pub const MAX_ZOOM: u16 = 200;
const ZOOM_STEP: u16 = 10;
pub const DEFAULT_ZOOM: u16 = 100;

/// Names under which the preferences are stored.
pub const ZOOM: &str = "zoom";
pub const WRAP: &str = "wrap";
pub const HIDDEN_FILES: &str = "hidden-files";
/// What the panel beside the terminal shows: the diff or the tasks.
pub const BESIDE_VIEW: &str = "beside-view";
/// Where the side bar shows the sessions.
pub const SESSIONS_VIEW: &str = "sessions-view";
/// The native extension that is an interface preference.
/// What the Git panel of each repository was last left showing.
pub const HISTORY: &str = "git-history";
/// Older choices are forgotten past this many.
const REMEMBERED: usize = 50;

thread_local! {
    /// Read and written on the GPUI thread only, like the preferences it mirrors. One line per
    /// repository: its root, then the tab and the pull request filter when not the default ones.
    static GIT_VIEWS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// What the Git panel of a repository shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GitTab {
    #[default]
    Changes,
    History,
    Pulls,
}

const FILTERS: [(PrFilter, &str); 4] = [
    (PrFilter::Open, "open"),
    (PrFilter::Draft, "draft"),
    (PrFilter::Merged, "merged"),
    (PrFilter::Closed, "closed"),
];

pub fn load_git_views(stored: &str) {
    GIT_VIEWS.with_borrow_mut(|views| {
        *views = stored.lines().map(str::to_owned).collect();
    });
}

fn root_of(view: &str) -> &str {
    view.split('\t').next().unwrap_or_default()
}

/// The tab and the pull request filter last chosen for `root`.
pub fn git_view(root: &Path) -> (GitTab, PrFilter) {
    let root = root.to_string_lossy();
    GIT_VIEWS.with_borrow(|views| {
        let Some(view) = views.iter().find(|v| root_of(v) == root) else {
            return Default::default();
        };
        let mut fields = view.split('\t').skip(1);
        // A line with only the root is from when the history was the one other tab.
        let tab = match fields.next() {
            Some("changes") => GitTab::Changes,
            Some("pulls") => GitTab::Pulls,
            _ => GitTab::History,
        };
        let filter = fields.next();
        let filter = FILTERS.iter().find(|f| Some(f.1) == filter);
        (tab, filter.map_or(PrFilter::Open, |f| f.0))
    })
}

/// Remembers the choice for `root` and returns what to store.
fn remember_git_view(root: &Path, tab: GitTab, filter: PrFilter) -> String {
    let root = root.to_string_lossy().into_owned();
    let tab_name = match tab {
        GitTab::Changes => "changes",
        GitTab::History => "history",
        GitTab::Pulls => "pulls",
    };
    GIT_VIEWS.with_borrow_mut(|views| {
        views.retain(|v| root_of(v) != root);
        if (tab, filter) != Default::default() {
            let filter = FILTERS.iter().find(|f| f.0 == filter).map_or("", |f| f.1);
            views.push(format!("{root}\t{tab_name}\t{filter}"));
        }
        let old = views.len().saturating_sub(REMEMBERED);
        views.drain(..old);
        views.join("\n")
    })
}

/// Where the side bar shows the sessions: in their own panel, in the list under the other
/// panels, or both.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SessionsView {
    #[default]
    Panel,
    List,
    Both,
}

impl SessionsView {
    pub const ALL: [Self; 3] = [Self::Panel, Self::List, Self::Both];

    pub fn code(self) -> &'static str {
        match self {
            Self::Panel => "panel",
            Self::List => "list",
            Self::Both => "both",
        }
    }

    pub fn has_panel(self) -> bool {
        self != Self::List
    }

    pub fn has_list(self) -> bool {
        self != Self::Panel
    }
}

thread_local! {
    static SESSIONS: Cell<SessionsView> = const { Cell::new(SessionsView::Panel) };
    static PERCENT: Cell<u16> = const { Cell::new(DEFAULT_ZOOM) };
    static WRAPPED: Cell<bool> = const { Cell::new(false) };
    static REDUCED: Cell<bool> = const { Cell::new(false) };
    static HIDDEN: Cell<bool> = const { Cell::new(false) };
    static BESIDE: Cell<BesideView> = const { Cell::new(BesideView::Diff) };
    static ENV_HIDDEN: Cell<bool> = const { Cell::new(true) };
    static UNLISTED_IDS: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
    static COPY_ON_SELECT: Cell<bool> = const { Cell::new(true) };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zoom {
    In,
    Out,
    Reset,
}

pub fn zoom() -> u16 {
    PERCENT.get()
}

pub fn set_zoom(percent: u16) {
    PERCENT.set(percent.clamp(MIN_ZOOM, MAX_ZOOM));
}

/// How many times its designed size everything is drawn.
pub fn scale() -> f32 {
    f32::from(zoom()) / 100.
}

/// `size` designed pixels at the current zoom.
pub fn zpx(size: f32) -> Pixels {
    px(size * scale())
}

/// `size` designed pixels at the current zoom, for arithmetic with measured ones.
pub fn zf(size: f32) -> f32 {
    size * scale()
}

pub fn zoomed(percent: u16, by: Zoom) -> u16 {
    match by {
        Zoom::In => percent.saturating_add(ZOOM_STEP),
        Zoom::Out => percent.saturating_sub(ZOOM_STEP),
        Zoom::Reset => DEFAULT_ZOOM,
    }
    .clamp(MIN_ZOOM, MAX_ZOOM)
}

/// The zoom a key asks for: Ctrl with +, =, - or 0, also from the keypad, unless changed.
pub fn zoom_key(key: &str, modifiers: &Modifiers) -> Option<Zoom> {
    [
        (Command::ZoomIn, Zoom::In),
        (Command::ZoomOut, Zoom::Out),
        (Command::ZoomReset, Zoom::Reset),
    ]
    .into_iter()
    .find(|(command, _)| keys::runs(*command, key, modifiers))
    .map(|(_, zoom)| zoom)
}

/// A stored zoom; anything unreadable is the default.
pub fn zoom_from(code: &str) -> u16 {
    code.trim()
        .parse()
        .map_or(DEFAULT_ZOOM, |p: u16| p.clamp(MIN_ZOOM, MAX_ZOOM))
}

/// A language whose coloring can be switched off: the id of its native entry, the key its
/// choice is stored under and the file suffixes it covers.
struct Coloring {
    id: &'static str,
    preference: &'static str,
    suffixes: &'static [&'static str],
    on: AtomicBool,
}

impl Coloring {
    const fn new(
        id: &'static str,
        preference: &'static str,
        suffixes: &'static [&'static str],
    ) -> Self {
        Self {
            id,
            preference,
            suffixes,
            on: AtomicBool::new(true),
        }
    }
}

/// The ids the switches of `COLORINGS` are for.
pub const COLORED: [&str; 7] = [
    "rust",
    "typescript",
    "react",
    ANGULAR,
    "lean-coloring",
    "blood",
    "docker",
];

const ANGULAR: &str = "angular";

static COLORINGS: [Coloring; 7] = [
    Coloring::new("rust", "rust-coloring", &["rs"]),
    // The rest of what its grammar colors had colors without it, and keeps them.
    Coloring::new("typescript", "typescript-coloring", &["ts"]),
    Coloring::new("react", "react-coloring", &["tsx", "jsx"]),
    // Off, its files are plain HTML and not plain text: see `read_as`.
    Coloring::new(ANGULAR, "angular-coloring", &[]),
    Coloring::new("lean-coloring", "lean-coloring", &["lean"]),
    Coloring::new("blood", "blood-coloring", &["blood"]),
    Coloring::new("docker", "docker-coloring", &[DOCKERFILE]),
];

fn coloring(id: &str) -> Option<&'static Coloring> {
    COLORINGS.iter().find(|c| c.id == id)
}

/// Whether the native coloring `id` is on; `None` when it is not one.
pub fn coloring_on(id: &str) -> Option<bool> {
    coloring(id).map(|c| c.on.load(Ordering::Relaxed))
}

/// Switches it and says which preference keeps the choice.
pub fn set_coloring(id: &str, on: bool) -> Option<&'static str> {
    let found = coloring(id)?;
    found.on.store(on, Ordering::Relaxed);
    Some(found.preference)
}

/// The name to color a file by: a page is a template while Angular is on.
pub fn read_as(name: &str) -> &str {
    let page = name.rsplit('.').next().is_some_and(|s| s == "html");
    match page && coloring_on(ANGULAR) == Some(true) {
        true => "component.html",
        false => name,
    }
}

/// Whether a file, named whole or by its suffix, is to be colored.
pub fn colored(name: &str) -> bool {
    // `.env.ts` is not TypeScript.
    if is_dotenv(Path::new(name)) {
        return true;
    }
    let suffix = match is_dockerfile(Path::new(name)) {
        true => DOCKERFILE,
        false => name.rsplit('.').next().unwrap_or(name),
    };
    COLORINGS
        .iter()
        .find(|c| c.suffixes.contains(&suffix))
        .is_none_or(|c| c.on.load(Ordering::Relaxed))
}

/// What was stored for each, read once at startup.
pub fn load_colorings(stored: impl Fn(&str) -> Option<String>) {
    for c in &COLORINGS {
        set_coloring(c.id, switched_on(stored(c.preference).as_deref()));
    }
}

pub fn switch_code(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// A stored switch; only an explicit "off" turns it off.
pub fn switched_on(code: Option<&str>) -> bool {
    code.is_none_or(|code| code.trim() != switch_code(false))
}

/// Name under which the choice about the values of `.env` files is stored.
pub const HIDE_ENV: &str = "env-hide-values";

/// Whether the values of `.env` files are covered until asked for.
pub fn env_hidden() -> bool {
    ENV_HIDDEN.get()
}

pub fn set_env_hidden(on: bool) {
    ENV_HIDDEN.set(on);
}

/// What the panel beside the terminal shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BesideView {
    #[default]
    Diff,
    /// The tasks, with the declared commands floating under them.
    Tasks,
}

impl BesideView {
    fn code(self) -> &'static str {
        match self {
            Self::Diff => "diff",
            Self::Tasks => "tasks",
        }
    }
}

/// What the panel beside the terminal was left on.
pub fn beside_view() -> BesideView {
    BESIDE.get()
}

pub fn set_beside_view(stored: Option<&str>) {
    // Commands had a view of their own, which is now part of the tasks.
    let found = match stored.map(str::trim) {
        Some("tasks" | "commands") => BesideView::Tasks,
        _ => BesideView::Diff,
    };
    BESIDE.set(found);
}

pub fn sessions_view() -> SessionsView {
    SESSIONS.get()
}

/// Anything not stored by us is the panel.
pub fn set_sessions_view(stored: Option<&str>) {
    let chosen = SessionsView::ALL
        .into_iter()
        .find(|at| stored.is_some_and(|code| code.trim() == at.code()));
    SESSIONS.set(chosen.unwrap_or_default());
}

pub fn hidden_files() -> bool {
    HIDDEN.get()
}

pub fn set_hidden_files(on: bool) {
    HIDDEN.set(on);
}

pub fn wrapped() -> bool {
    WRAPPED.get()
}

pub fn set_wrapped(on: bool) {
    WRAPPED.set(on);
}

/// Name under which the extensions kept out of the side panel are stored, one per line.
pub const UNLISTED: &str = "hidden-extensions";

/// The preference of the commands hidden from the buttons, one per line: the
/// project and what tells the command apart.
pub const HIDDEN_COMMANDS: &str = "hidden-commands";

/// The same for the commands pinned to the top of their button's list.
pub const PINNED_COMMANDS: &str = "pinned-commands";

thread_local! {
    static PINNED_COMMAND_LINES: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

thread_local! {
    static HIDDEN_COMMAND_LINES: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

fn command_lines(stored: &str) -> BTreeSet<String> {
    let lines = stored.lines().filter(|line| !line.is_empty());
    lines.map(str::to_owned).collect()
}

pub fn set_hidden_commands(stored: &str) {
    HIDDEN_COMMAND_LINES.set(command_lines(stored));
}

pub fn set_pinned_commands(stored: &str) {
    PINNED_COMMAND_LINES.set(command_lines(stored));
}

fn project_line(root: &std::path::Path, command: &str) -> String {
    format!("{}\t{command}", root.display())
}

pub fn command_hidden(root: &std::path::Path, command: &str) -> bool {
    HIDDEN_COMMAND_LINES.with_borrow(|lines| lines.contains(&project_line(root, command)))
}

/// Hides a command of the project at `root` or shows it again, and returns what to store.
pub(super) fn toggle_hidden_command(root: &std::path::Path, command: &str) -> String {
    let line = project_line(root, command);
    HIDDEN_COMMAND_LINES.with_borrow_mut(|lines| toggle_line(lines, line))
}

/// Change all matching commands in a single preference write, preserving other projects.
pub(super) fn set_commands_hidden(root: &std::path::Path, keys: &[String], hide: bool) -> String {
    HIDDEN_COMMAND_LINES.with_borrow_mut(|lines| {
        for key in keys {
            let line = project_line(root, key);
            if hide {
                lines.insert(line);
            } else {
                lines.remove(&line);
            }
        }
        lines.iter().cloned().collect::<Vec<_>>().join("\n")
    })
}

pub fn command_pinned(root: &std::path::Path, command: &str) -> bool {
    PINNED_COMMAND_LINES.with_borrow(|lines| lines.contains(&project_line(root, command)))
}

/// As `toggle_hidden_command`, for the pinned ones.
pub(super) fn toggle_pinned_command(root: &std::path::Path, command: &str) -> String {
    let line = project_line(root, command);
    PINNED_COMMAND_LINES.with_borrow_mut(|lines| toggle_line(lines, line))
}

fn toggle_line(lines: &mut BTreeSet<String>, line: String) -> String {
    if !lines.remove(&line) {
        lines.insert(line);
    }
    lines
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether the extension `id` is only shown in Settings. It works the same.
pub fn unlisted(id: &str) -> bool {
    UNLISTED_IDS.with_borrow(|ids| ids.contains(id))
}

pub fn set_unlisted(stored: &str) {
    let ids = stored.lines().map(str::trim).filter(|id| !id.is_empty());
    UNLISTED_IDS.set(ids.map(str::to_owned).collect());
}

/// Hides an extension or shows it again, and returns what to store.
fn toggle_unlisted(id: &str) -> String {
    UNLISTED_IDS.with_borrow_mut(|ids| {
        if !ids.remove(id) {
            ids.insert(id.to_owned());
        }
        ids.iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n")
    })
}

/// Whether things move at once instead of sliding, spinning or glowing.
pub fn reduced_motion() -> bool {
    REDUCED.get()
}

pub fn set_reduced_motion(on: bool) {
    REDUCED.set(on);
}

/// Name under which the choice about movement is stored.
pub const REDUCED_MOTION: &str = "reduced-motion";

/// Whether text selected in a terminal goes to the clipboard when the button is let go.
pub fn copy_on_select() -> bool {
    COPY_ON_SELECT.get()
}

pub fn set_copy_on_select(on: bool) {
    COPY_ON_SELECT.set(on);
}

/// Name under which that choice is stored.
pub const COPY_ON_SELECT_NAME: &str = "copy-on-select";

pub fn wrap_code(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// A stored choice; long lines wrap unless sideways scrolling was chosen.
pub fn wrap_from(code: Option<&str>) -> bool {
    code.is_none_or(|code| code.trim() != wrap_code(false))
}

/// What a list measured at another size is measured again, without losing its place.
pub(super) fn remeasure(list: &ListState) {
    let top = list.logical_scroll_top();
    list.reset(list.item_count());
    list.scroll_to(top);
}

impl ReviewView {
    /// Zooms the whole window and stores the new zoom.
    pub(super) fn apply_zoom(&mut self, by: Zoom, cx: &mut Context<Self>) {
        let (before, after) = (zoom(), zoomed(zoom(), by));
        if before == after {
            return;
        }
        set_zoom(after);
        // Sizes and positions kept in real pixels follow along.
        let ratio = f32::from(after) / f32::from(before);
        self.layout.rescale(ratio);
        self.terminals.height *= ratio;
        if let Some(draft) = &self.editor {
            draft.editor.update(cx, |e, _| e.rescale(ratio));
        }
        self.nav.rescale(ratio);
        self.remeasure_theorems();
        for list in self
            .nav
            .lists()
            .chain([self.terminals.diff.list(), self.markdown.list()])
        {
            remeasure(list);
        }
        self.persist(ZOOM, after.to_string(), cx);
    }

    pub(super) fn choose_wrap(&mut self, on: bool, cx: &mut Context<Self>) {
        set_wrapped(on);
        self.persist(WRAP, wrap_code(on).into(), cx);
    }

    pub(super) fn choose_sessions_view(&mut self, at: SessionsView, cx: &mut Context<Self>) {
        set_sessions_view(Some(at.code()));
        self.persist(SESSIONS_VIEW, at.code().into(), cx);
    }

    pub(super) fn choose_hidden_files(&mut self, on: bool, cx: &mut Context<Self>) {
        set_hidden_files(on);
        self.persist(HIDDEN_FILES, wrap_code(on).into(), cx);
        self.poll_files(cx);
    }

    pub(super) fn choose_beside_view(&mut self, view: BesideView, cx: &mut Context<Self>) {
        set_beside_view(Some(view.code()));
        self.persist(BESIDE_VIEW, view.code().into(), cx);
        if view != BesideView::Diff {
            // A hidden selection must not take Ctrl+C from the program.
            self.terminals.diff.clear_selection();
        }
        if view == BesideView::Tasks {
            self.place_terminals(cx);
        }
        cx.notify();
    }

    pub(super) fn choose_git_view(
        &mut self,
        root: &Path,
        tab: GitTab,
        filter: PrFilter,
        cx: &mut Context<Self>,
    ) {
        let views = remember_git_view(root, tab, filter);
        self.persist(HISTORY, views, cx);
    }

    /// Takes an extension out of the side panel, or puts it back.
    pub(super) fn toggle_unlisted(&mut self, id: &str, cx: &mut Context<Self>) {
        self.persist(UNLISTED, toggle_unlisted(id), cx);
    }

    /// Stores a preference off the UI thread. One write runs at a time, so the last value
    /// chosen is the one that stays.
    pub(super) fn persist(&mut self, name: &'static str, value: String, cx: &mut Context<Self>) {
        self.unsaved.insert(name, value);
        cx.notify();
        if std::mem::replace(&mut self.persisting, true) {
            return;
        }
        let save = self.services.save_preference;
        cx.spawn(async move |this, cx| {
            loop {
                let next = this.update(cx, |v, _| {
                    let next = v.unsaved.pop_first();
                    v.persisting = next.is_some();
                    next.map(|(name, value)| (name, value, v.nav.preferences.control(name)))
                });
                let Ok(Some((name, value, control))) = next else {
                    return;
                };
                let saved = cx
                    .background_executor()
                    .spawn(async move { save(name, &value) })
                    .await;
                this.update(cx, |v, cx| {
                    if let Some(control) = control {
                        v.nav.preferences.saved(
                            name,
                            control,
                            saved.as_ref().err().map(ToString::to_string),
                        );
                    }
                    if let Err(e) = saved {
                        v.notice = Some(localize!(
                            "No se pudo guardar la preferencia: {e}",
                            "Could not save preference: {e}"
                        ));
                    }
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_steps_within_its_bounds_and_resets() {
        assert_eq!(zoomed(100, Zoom::In), 110);
        assert_eq!(zoomed(100, Zoom::Out), 90);
        assert_eq!(zoomed(MAX_ZOOM, Zoom::In), MAX_ZOOM);
        assert_eq!(zoomed(MIN_ZOOM, Zoom::Out), MIN_ZOOM);
        assert_eq!(zoomed(170, Zoom::Reset), DEFAULT_ZOOM);
    }

    #[test]
    fn control_with_plus_minus_or_zero_zooms_and_other_keys_do_not() {
        let ctrl = Modifiers::control();
        for key in ["+", "=", "add"] {
            assert_eq!(zoom_key(key, &ctrl), Some(Zoom::In), "{key}");
        }
        for key in ["-", "subtract"] {
            assert_eq!(zoom_key(key, &ctrl), Some(Zoom::Out), "{key}");
        }
        assert_eq!(zoom_key("0", &ctrl), Some(Zoom::Reset));
        assert_eq!(zoom_key("_", &ctrl), None);
        assert_eq!(zoom_key("1", &ctrl), None);
        assert_eq!(zoom_key("+", &Modifiers::default()), None);
        let mut alt = ctrl;
        alt.alt = true;
        assert_eq!(zoom_key("-", &alt), None);
    }

    #[test]
    fn a_stored_zoom_is_bounded_and_garbage_is_the_default() {
        assert_eq!(zoom_from("130\n"), 130);
        assert_eq!(zoom_from("900"), MAX_ZOOM);
        assert_eq!(zoom_from("big"), DEFAULT_ZOOM);
    }

    #[test]
    fn fixed_sizes_follow_the_zoom() {
        set_zoom(150);
        assert_eq!(zpx(10.), px(15.));
        set_zoom(DEFAULT_ZOOM);
    }
}

#[cfg(test)]
mod wrap_tests {
    use super::*;

    #[test]
    fn long_lines_wrap_unless_scrolling_was_chosen() {
        assert!(wrap_from(None));
        assert!(wrap_from(Some("unreadable")));
        assert!(wrap_from(Some("on\n")));
        assert!(!wrap_from(Some("off\n")));
    }
}

#[cfg(test)]
mod git_view_tests {
    use super::*;

    #[test]
    fn a_line_stored_before_the_pull_requests_still_means_the_history() {
        load_git_views("/old\n/new\tpulls\tmerged");
        let view = |root: &str| git_view(Path::new(root));
        assert_eq!(view("/old"), (GitTab::History, PrFilter::Open));
        assert_eq!(view("/new"), (GitTab::Pulls, PrFilter::Merged));
        assert_eq!(view("/other"), (GitTab::Changes, PrFilter::Open));
    }
}
