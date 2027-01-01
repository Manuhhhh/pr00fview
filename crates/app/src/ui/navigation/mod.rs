//! Workspace tree, quick open, project search and Git diff.
mod commit;
mod explorer;
mod feedback;
mod files;
mod git;
#[cfg(all(test, target_os = "linux"))]
mod git_tests;
mod history;
mod layout;
mod other_files;
mod pulls;
#[cfg(all(test, target_os = "linux"))]
mod search_tests;
mod widgets;

use super::dotenv::touches_env;
use super::keys;
use super::*;
use crate::ui::windows::WindowRef;
pub(super) use explorer::ExplorerState;
use files::{Row, Tree, ranked};
pub(in crate::ui) use git::Key;
use gpui::{Keystroke, KeystrokeEvent, MouseButton, list};
pub(super) use layout::{Divider, HANDLE, Layout, layout_left};
use pr00fview_core::domain::diff::{FileOpen, open_file};
use pr00fview_core::domain::dotenv::{is_dotenv, mask, mask_fragment, mask_patch};
use pr00fview_core::domain::keymap::Command;
use pr00fview_core::ports::navigation::{Change, Hit, Match};
use std::{collections::HashSet, sync::OnceLock, time::Duration};

/// Files read between two updates of the search results.
const SEARCH_BATCH: usize = 64;
/// The window is not drawn again more often than this while a search runs.
const SEARCH_REDRAW: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Panel {
    Projects,
    Files,
    Git,
    Search,
    Extensions,
    Terminals,
    /// The panel of an extension, by its place among those with one.
    Extension(usize),
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Field {
    Files,
    Code,
    Theorems,
    Picker,
    Changes,
    Commit,
    History,
    HistoryFile,
    TaskHistory,
    Branch,
    PrBase,
    PrTitle,
    PrBody,
    /// The hex digits of a color being chosen in Settings.
    Color,
    Extensions,
    /// The search over the settings.
    Settings,
    /// The name of a new palette.
    PaletteName,
    /// The name of a new sound.
    SoundName,
    /// The name of an image being added.
    ImageName,
    /// The number of a slider, typed.
    SliderValue,
    /// The search over the extension cards.
    ExtensionSettings,
    /// The search over the keybinds.
    KeySearch,
    /// The link of a repository to install extensions from.
    ExtensionLink,
    /// The name of the branch of a new worktree.
    Worktree,
    /// The search over the branches it can start from.
    WorktreeStart,
    /// The search over the terminals of every project.
    Terminals,
}

pub(super) fn git_missing_text() -> &'static str {
    tr(
        "Git no está inicializado en esta carpeta",
        "Git is not initialized in this folder",
    )
}

/// What a failed Git read says; on the GPUI thread, which owns the language.
pub(super) fn git_error(error: &io::Error) -> String {
    if error.kind() == io::ErrorKind::Unsupported {
        git_missing_text().to_string()
    } else {
        error.to_string()
    }
}

/// Whether a key is a space of its own. The one that ends a dead key writes that accent instead.
fn is_space(typed: &Keystroke) -> bool {
    typed.key == "space" && typed.key_char.as_deref().is_none_or(|text| text == " ")
}

impl Field {
    const ALL: [Self; 26] = [
        Self::Files,
        Self::Code,
        Self::Theorems,
        Self::Picker,
        Self::Changes,
        Self::Commit,
        Self::History,
        Self::HistoryFile,
        Self::TaskHistory,
        Self::Branch,
        Self::PrBase,
        Self::PrTitle,
        Self::PrBody,
        Self::Color,
        Self::Extensions,
        Self::Settings,
        Self::PaletteName,
        Self::SoundName,
        Self::ImageName,
        Self::SliderValue,
        Self::ExtensionSettings,
        Self::KeySearch,
        Self::ExtensionLink,
        Self::Worktree,
        Self::WorktreeStart,
        Self::Terminals,
    ];
}

struct Preview {
    /// The folder `path` is relative to, not always the open project.
    root: PathBuf,
    /// Lines are a patch; otherwise the file as it is.
    patch: bool,
    path: PathBuf,
    deleted: bool,
    lines: Vec<SharedString>,
    /// The same lines of a `.env` file with its values covered.
    covered: Option<Vec<SharedString>>,
    list: ListState,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct LeftOut {
    /// Top entries the listing skips, each with whether it is a folder.
    entries: Vec<(PathBuf, bool)>,
    /// What the open folders among them hold.
    held: Vec<(PathBuf, bool)>,
}

/// Folders the extensions declare as shown whatever was chosen about hidden files.
static ALWAYS_SHOWN: OnceLock<Vec<String>> = OnceLock::new();

pub fn set_always_shown(names: Vec<String>) {
    let _ = ALWAYS_SHOWN.set(names);
}

/// Reads the folders left out of the listing, and what the open ones hold. Blocks.
fn read_left_out(
    service: &dyn Navigation,
    root: &Path,
    all: bool,
    open: &HashSet<PathBuf>,
) -> LeftOut {
    let mut entries = service.hidden(root);
    entries.retain(|(path, folder)| {
        let mut always = ALWAYS_SHOWN.get().into_iter().flatten();
        all || (*folder && always.any(|name| path.ends_with(name)))
    });
    let mut inside: Vec<&PathBuf> = open
        .iter()
        .filter(|open| {
            entries
                .iter()
                .any(|(path, folder)| *folder && open.starts_with(path))
        })
        .collect();
    inside.sort();
    let held = inside
        .into_iter()
        .flat_map(|folder| service.folder(root, folder))
        .collect();
    LeftOut { entries, held }
}

pub(super) struct Navigator {
    pub(in crate::ui) settings: bool,
    pub(in crate::ui) panel: Option<Panel>,
    /// The first-run screen is over the window.
    pub(in crate::ui) welcome: bool,
    /// The window has yet to be put as the stored choices say.
    pub(in crate::ui) arranging: bool,
    /// The panel the settings categories took the place of.
    pub(in crate::ui) before_settings: Option<Panel>,
    /// The page of settings on screen.
    pub(super) preferences: super::preferences_view::Preferences,
    pub(in crate::ui) category: super::preferences_view::Category,
    pub(in crate::ui) audio: super::sounds::Audio,
    pub(in crate::ui) instructions: [super::ai::Instructions; 2],
    pub(in crate::ui) keys: super::keys::KeySettings,
    /// The brief message at the bottom, and how many have been shown.
    pub(in crate::ui) banner: Option<String>,
    pub(in crate::ui) banners: u64,
    inputs: [Entity<Editor>; Field::ALL.len()],
    pub(super) files: Arc<Vec<PathBuf>>,
    pub(super) catalog: catalog::Catalog,
    pub(super) has_lean: bool,
    targets: HashMap<PathBuf, usize>,
    tree: Tree,
    /// The files of the worktree of the shown terminal, when it is not the open one.
    other: other_files::OtherFiles,
    expanded: HashSet<PathBuf>,
    rows: Vec<Row>,
    tree_list: ListState,
    results: Vec<Hit>,
    results_list: ListState,
    /// What each row of the results shows: a file of `results`, or one of its lines.
    result_rows: Vec<(usize, Option<usize>)>,
    /// Files whose lines are listed.
    open_hits: HashSet<PathBuf>,
    /// The line of the results last clicked, as `(file, line)` of `results`.
    chosen_match: Option<(usize, usize)>,
    /// The word the editor selects when it shows the line of a clicked match.
    /// The line of a definition being opened, to light it when it shows.
    flash: Option<usize>,
    word: Option<(usize, std::ops::Range<usize>)>,
    searching: bool,
    git: git::GitState,
    files_note: String,
    pub(in crate::ui) quick: Option<Vec<PathBuf>>,
    /// What was last listed, to tell when the disk answers otherwise.
    listed: Option<(Vec<PathBuf>, Vec<PathBuf>, LeftOut)>,
    /// What the file list leaves out and the tree still shows.
    left_out: LeftOut,
    /// A listing is being read.
    listing: bool,
    quick_list: ListState,
    chosen: usize,
    preview: Option<Preview>,
    pub(super) space: Option<bool>,
    search_epoch: u64,
    preview_epoch: u64,
    /// The face whose font list is open in Settings.
    pub(super) font_list: Option<crate::ui::appearance::FontList>,
    /// The colors and backgrounds of Settings, and the images read for them.
    pub(super) look: crate::ui::appearance::Look,
    pub(super) theorem_query: String,
    /// What Lean's search showed, untrimmed, while a provider tab borrows the input.
    pub(super) theorem_text: String,
    pub(super) explorer: ExplorerState,
}

impl Navigator {
    /// The comparison stays where it was at another zoom.
    pub(super) fn rescale(&self, ratio: f32) {
        if let Some(view) = &self.git.view {
            view.rescale(ratio);
        }
    }

    /// The lists whose rows are measured once.
    pub(super) fn lists(&self) -> impl Iterator<Item = &ListState> {
        [&self.tree_list, &self.results_list, &self.quick_list]
            .into_iter()
            .chain(self.preview.as_ref().map(|p| &p.list))
    }
}

fn list_state() -> ListState {
    ListState::new(0, ListAlignment::Top, zpx(160.))
}

impl Navigator {
    pub fn new(cx: &mut Context<ReviewView>) -> Self {
        let inputs = Field::ALL.map(|field| {
            let input = match field {
                Field::PrBody => cx.new(Editor::text_box),
                _ => cx.new(Editor::search_input),
            };
            cx.subscribe(&input, move |view, input, _: &editor::TextChanged, cx| {
                let query = input.read(cx).text().to_string();
                match field {
                    Field::Files => {
                        view.nav.rebuild(&query, true);
                        view.nav.other.rebuild(&query);
                        cx.notify();
                    }
                    Field::Settings => {
                        view.nav.preferences.reset_search();
                        cx.notify()
                    }
                    Field::Changes | Field::Commit | Field::Terminals => cx.notify(),
                    Field::PaletteName
                    | Field::SoundName
                    | Field::ImageName
                    | Field::SliderValue
                    | Field::ExtensionSettings
                    | Field::KeySearch => cx.notify(),
                    Field::ExtensionLink => view.link_changed(cx),
                    Field::Worktree => view.plan_worktree(cx),
                    Field::PrBase => view.pull_base_changed(cx),
                    Field::History | Field::HistoryFile => view.search_history(cx),
                    Field::Code => view.search_code(query, cx),
                    Field::Theorems => match view.provider_tab() {
                        // The input belongs to the provider tab on show; Lean's filter stays.
                        Some(category) => {
                            if view.panel.query(category) != query {
                                view.panel.set_query(category, &query);
                            }
                        }
                        None => {
                            view.nav.theorem_text = query.clone();
                            view.search_theorems(&query, cx);
                        }
                    },
                    Field::Picker if view.nav.quick.is_some() => view.nav.rank(&query),
                    _ => {}
                }
                cx.notify();
            })
            .detach();
            input
        });
        Self {
            settings: false,
            panel: Some(Panel::Files),
            welcome: false,
            arranging: false,
            before_settings: None,
            preferences: super::preferences_view::Preferences::new(cx),
            category: Default::default(),
            audio: Default::default(),
            instructions: Default::default(),
            keys: Default::default(),
            banner: None,
            banners: 0,
            inputs,
            files: Arc::default(),
            catalog: catalog::Catalog::default(),
            has_lean: false,
            targets: HashMap::new(),
            tree: Tree::default(),
            other: Default::default(),
            expanded: HashSet::new(),
            rows: vec![],
            tree_list: list_state(),
            results: vec![],
            results_list: list_state(),
            result_rows: vec![],
            open_hits: HashSet::new(),
            chosen_match: None,
            word: None,
            flash: None,
            searching: false,
            git: Default::default(),
            files_note: String::new(),
            quick: None,
            listed: None,
            left_out: LeftOut::default(),
            listing: false,
            quick_list: list_state(),
            chosen: 0,
            preview: None,
            space: None,
            search_epoch: 0,
            preview_epoch: 0,
            font_list: None,
            look: Default::default(),
            theorem_query: String::new(),
            theorem_text: String::new(),
            explorer: ExplorerState::new(cx),
        }
    }

    pub(super) fn field(&self, field: Field) -> &Entity<Editor> {
        &self.inputs[field as usize]
    }
    fn query<'a>(&self, field: Field, cx: &'a App) -> &'a str {
        self.field(field).read(cx).text()
    }
    /// What the project is being searched for, while its panel shows.
    pub(super) fn searched<'a>(&self, cx: &'a App) -> &'a str {
        match self.panel {
            Some(Panel::Search) => self.query(Field::Code, cx),
            _ => "",
        }
    }
    pub(super) fn focused(&self, window: &Window, cx: &App) -> Option<Field> {
        Field::ALL
            .into_iter()
            .find(|f| self.field(*f).focus_handle(cx).is_focused(window))
    }
    pub(super) fn clear(&mut self, field: Field, cx: &mut App) {
        self.field(field)
            .update(cx, |input, cx| input.clear_query(cx));
    }

    fn rebuild(&mut self, query: &str, reset: bool) {
        self.rows.clear();
        if query.trim().is_empty() {
            self.tree.rows(&self.expanded, 0, &mut self.rows);
        } else {
            self.rows = ranked(&self.files, query)
                .into_iter()
                .map(|path| Row {
                    path,
                    depth: 0,
                    folder: false,
                })
                .collect();
        }
        self.insert_naming_row();
        if reset {
            self.tree_list.reset(self.rows.len());
        } else {
            let top = self.tree_list.logical_scroll_top();
            self.tree_list
                .splice(0..self.tree_list.item_count(), self.rows.len());
            self.tree_list.scroll_to(top);
        }
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn folder_open(&self, folder: &Path) -> bool {
        self.expanded.contains(folder)
    }

    pub fn reveal(&mut self, path: &Path, cx: &App) {
        self.expanded
            .extend(path.ancestors().skip(1).map(Path::to_owned));
        let query = self.query(Field::Files, cx);
        self.rebuild(query, false);
        if let Some(row) = self.rows.iter().position(|r| r.path == path) {
            self.tree_list.scroll_to_reveal_item(row);
        }
    }

    fn rank(&mut self, query: &str) {
        let paths = ranked(&self.files, query);
        self.quick_list.reset(paths.len());
        self.chosen = 0;
        self.quick = Some(paths);
    }

    pub(super) fn close_panel(&mut self) {
        self.panel = None;
    }

    pub(super) fn show_terminals(&mut self) {
        self.panel = Some(Panel::Terminals);
    }

    pub(super) fn show_files(&mut self) {
        self.panel = Some(Panel::Files);
    }

    pub(super) fn show_extension(&mut self, at: usize) {
        self.panel = Some(Panel::Extension(at));
    }

    /// Opens the side bar on the files when it is closed.
    pub(super) fn ensure_panel(&mut self) {
        self.panel.get_or_insert(Panel::Files);
    }

    pub(super) fn forget_space(&mut self) {
        self.space = None;
    }

    /// The panel of the side bar, `None` while it is closed.
    pub(super) fn open_panel(&self) -> Option<Panel> {
        self.panel
    }

    pub(super) fn shows(&self, panel: Panel) -> bool {
        self.panel == Some(panel)
    }

    /// Settings, the picker or a preview lies over the window.
    pub(super) fn captures_overlay(&self) -> bool {
        self.settings || self.quick.is_some() || self.preview.is_some()
    }

    pub fn captures(&self, window: &Window, cx: &App) -> bool {
        self.settings
            || self.quick.is_some()
            || self.preview.is_some()
            || self.focused(window, cx).is_some()
            || self
                .explorer
                .name_input()
                .focus_handle(cx)
                .is_focused(window)
    }
}

impl ReviewView {
    pub(super) fn setup_navigation(&mut self, cx: &mut Context<Self>) {
        // The background images belong to the window, not to what it shows.
        let backdrops = std::mem::take(&mut self.nav.look.backdrops);
        // What start-up has yet to show or arrange outlives the project being opened.
        let pending = (self.nav.welcome, self.nav.arranging);
        self.nav = Navigator::new(cx);
        (self.nav.welcome, self.nav.arranging) = pending;
        self.nav.look.backdrops = backdrops;
        if self.root.is_none() {
            return;
        }
        self.index_targets();
        self.nav.files_note = tr("Leyendo archivos…", "Reading files…").into();
        self.index_files(cx);
    }

    fn index_targets(&mut self) {
        let Some(root) = &self.root else {
            return;
        };
        self.nav.targets = self
            .targets
            .iter()
            .enumerate()
            .filter_map(|(i, t)| Some((t.rust.strip_prefix(root).ok()?.to_owned(), i)))
            .collect();
    }

    fn index_files(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let ws = self.session.workspace();
        let service = self.services.navigation.clone();
        let explorer = self.services.explorer.clone();
        let (all, open) = (settings::hidden_files(), self.nav.expanded.clone());
        let job = cx.background_executor().spawn(async move {
            let left_out = read_left_out(service.as_ref(), &root, all, &open);
            (
                service.files(&root),
                explorer.empty_folders(&root),
                left_out,
            )
        });
        cx.spawn(async move |this, cx| {
            let (result, empty, left_out) = job.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() != ws {
                    return;
                }
                v.nav.listed = result
                    .as_ref()
                    .ok()
                    .map(|f| (f.clone(), empty.clone(), left_out.clone()));
                v.nav.explorer.empty = empty;
                v.nav.left_out = left_out;
                v.apply_index(result, cx);
                if v.nav.has_lean && v.using_catalog() {
                    v.load_catalog(cx);
                }
                if !v.nav.query(Field::Code, cx).is_empty() {
                    v.search_code(v.nav.query(Field::Code, cx).to_owned(), cx);
                }
                // Detection reads the inventory, which is only complete now.
                v.load_panel(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Lists the files again, for the ones other programs added or removed.
    pub(super) fn poll_files(&mut self, cx: &mut Context<Self>) {
        // Nothing to compare with yet, or the last read has not answered.
        if self.nav.listed.is_none() || self.nav.listing {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        let ws = self.session.workspace();
        let service = self.services.navigation.clone();
        let explorer = self.services.explorer.clone();
        self.nav.listing = true;
        let (all, open) = (settings::hidden_files(), self.nav.expanded.clone());
        let job = cx.background_executor().spawn(async move {
            let left_out = read_left_out(service.as_ref(), &root, all, &open);
            (
                service.files(&root),
                explorer.empty_folders(&root),
                left_out,
            )
        });
        cx.spawn(async move |this, cx| {
            let (result, empty, left_out) = job.await;
            this.update(cx, |v, cx| {
                v.nav.listing = false;
                let Ok(files) = result else {
                    return;
                };
                let now = Some((files.clone(), empty.clone(), left_out.clone()));
                if v.session.workspace() != ws || v.nav.listed == now {
                    return;
                }
                v.nav.listed = now;
                v.nav.explorer.empty = empty;
                v.nav.left_out = left_out;
                v.apply_index(Ok(files), cx);
                v.load_panel(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Opens or closes a folder of the tree.
    pub(super) fn toggle_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        if !self.nav.expanded.remove(&folder) {
            self.nav.expanded.insert(folder);
        }
        self.nav.rebuild("", false);
        // A folder left out of the listing is read when it opens.
        self.poll_files(cx);
        cx.notify();
    }

    /// Shows a new file inventory, keeping the scroll position of the tree.
    fn apply_index(&mut self, result: io::Result<Vec<PathBuf>>, cx: &mut Context<Self>) {
        let mut paths = match result {
            Ok(paths) => {
                self.nav.files_note.clear();
                paths
            }
            Err(e) => {
                self.nav.files_note = localize!(
                    "No se pudo listar el proyecto: {e}",
                    "Could not list project files: {e}"
                );
                vec![]
            }
        };
        paths.extend(self.nav.targets.keys().cloned());
        // Discovered review inputs remain navigable even when ignored by Git.
        if let (Some(root), Some(target)) = (&self.root, self.targets.first()) {
            paths.extend(
                target
                    .lean
                    .iter()
                    .filter_map(|path| path.strip_prefix(root).ok().map(Path::to_owned)),
            );
        }
        paths.sort();
        paths.dedup();
        self.nav.tree = Tree::new(&paths);
        for folder in &self.nav.explorer.empty {
            self.nav.tree.add_folder(folder);
        }
        let left_out = &self.nav.left_out;
        for (path, folder) in left_out.entries.iter().chain(&left_out.held) {
            if *folder {
                self.nav.tree.add_folder(path);
            } else {
                self.nav.tree.add_file(path);
            }
        }
        self.nav.has_lean = paths
            .iter()
            .any(|p| p.extension().is_some_and(|e| e == "lean"));
        self.nav.files = Arc::new(paths);
        self.nav.rebuild(self.nav.query(Field::Files, cx), false);
        if self.nav.quick.is_some() {
            self.nav.rank(self.nav.query(Field::Picker, cx));
        }
    }

    fn search_code(&mut self, query: String, cx: &mut Context<Self>) {
        self.nav.search_epoch += 1;
        let epoch = self.nav.search_epoch;
        // Freeing a great many matches takes long enough to be felt while typing.
        let old = std::mem::take(&mut self.nav.results);
        cx.background_executor()
            .spawn(async move { drop(old) })
            .detach();
        self.nav.result_rows.clear();
        self.nav.open_hits.clear();
        self.nav.chosen_match = None;
        self.nav.results_list.reset(0);
        self.nav.searching = false;
        let Some(root) = self.root.clone() else {
            return;
        };
        if query.is_empty() {
            return;
        }
        self.nav.searching = true;
        let ws = self.session.workspace();
        let service = self.services.navigation.clone();
        let files = self.nav.files.clone();
        let timer = cx.background_executor().timer(Duration::from_millis(180));
        cx.spawn(async move |this, cx| {
            timer.await;
            if this
                .read_with(cx, |v, _| {
                    v.session.workspace() == ws && v.nav.search_epoch == epoch
                })
                .ok()
                != Some(true)
            {
                return;
            }
            // A batch at a time, so the counts grow on screen and a newer search stops this one.
            let mut gathered = Vec::new();
            let mut drawn = None;
            let mut batches = files.chunks(SEARCH_BATCH).peekable();
            while let Some(batch) = batches.next() {
                let (service, root, query) = (service.clone(), root.clone(), query.clone());
                let batch = batch.to_vec();
                gathered.extend(
                    cx.background_executor()
                        .spawn(async move { service.search(&root, &batch, &query) })
                        .await,
                );
                // The first results at once, then at a pace the window can keep up with.
                let due = drawn.is_none_or(|at: std::time::Instant| at.elapsed() >= SEARCH_REDRAW);
                let last = batches.peek().is_none();
                let found = if (due && !gathered.is_empty()) || last {
                    drawn = Some(std::time::Instant::now());
                    std::mem::take(&mut gathered)
                } else {
                    Vec::new()
                };
                let current = this.update(cx, |v, cx| {
                    let current = v.session.workspace() == ws && v.nav.search_epoch == epoch;
                    if current && !found.is_empty() {
                        let (first, rows) = (v.nav.results.len(), v.nav.result_rows.len());
                        v.nav.results_list.splice(rows..rows, found.len());
                        v.nav
                            .result_rows
                            .extend((first..first + found.len()).map(|i| (i, None)));
                        v.nav.results.extend(found);
                        cx.notify();
                    }
                    current
                });
                if current.ok() != Some(true) {
                    return;
                }
            }
            this.update(cx, |v, cx| {
                if v.session.workspace() == ws && v.nav.search_epoch == epoch {
                    v.nav.searching = false;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Lists or hides the lines under a file of the search results.
    fn toggle_hit(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(hit) = self.nav.results.get(index) else {
            return;
        };
        let Some(row) = self
            .nav
            .result_rows
            .iter()
            .position(|row| *row == (index, None))
        else {
            return;
        };
        let lines = hit.matches.len();
        if self.nav.open_hits.remove(&hit.path) {
            self.nav.result_rows.drain(row + 1..row + 1 + lines);
            self.nav.results_list.splice(row + 1..row + 1 + lines, 0);
        } else {
            self.nav.open_hits.insert(hit.path.clone());
            self.nav
                .result_rows
                .splice(row + 1..row + 1, (0..lines).map(|l| (index, Some(l))));
            self.nav.results_list.splice(row + 1..row + 1, lines);
        }
        cx.notify();
    }

    pub(super) fn refresh_navigation(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.load_panel(cx);
        if path.extension().is_some_and(|e| e == "lean") && self.using_catalog() {
            self.load_catalog(cx);
        }
        match self.nav.panel {
            Some(Panel::Git) => self.load_changes(cx),
            Some(Panel::Search) => self.search_code(self.nav.query(Field::Code, cx).to_owned(), cx),
            _ => {}
        }
    }

    /// `git init` in `folder`, then both Git views are read again.
    pub(super) fn init_git(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        let service = self.services.navigation.clone();
        let job = cx
            .background_executor()
            .spawn(async move { service.init(&folder) });
        cx.spawn(async move |this, cx| {
            let done = job.await;
            this.update(cx, |v, cx| {
                v.load_changes(cx);
                v.load_terminal_diff(cx);
                if let Err(e) = done {
                    v.nav.git.epoch += 1;
                    v.nav.git.read = Some(Err(e.to_string()));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The Git diff of a file of `root`, over whatever is on screen.
    pub(super) fn show_diff_in(&mut self, root: PathBuf, change: Change, cx: &mut Context<Self>) {
        self.preview_file(root, change, true, cx);
    }

    /// Opens a file of a diff folder: in the editor when the project holds it, else to read.
    pub(super) fn open_diff_file(&mut self, root: PathBuf, path: PathBuf, cx: &mut Context<Self>) {
        match open_file(&root, &path, false, self.root.as_deref()) {
            FileOpen::Editor(inside) => {
                self.nav.preview = None;
                self.browse(inside, None, cx);
            }
            _ => self.preview_file(root, Change { path, status: ' ' }, false, cx),
        }
    }

    fn preview_file(&mut self, root: PathBuf, change: Change, patch: bool, cx: &mut Context<Self>) {
        self.nav.preview_epoch += 1;
        let epoch = self.nav.preview_epoch;
        let ws = self.session.workspace();
        let service = self.services.navigation.clone();
        self.nav.preview = Some(Preview {
            root: root.clone(),
            patch,
            path: change.path.clone(),
            deleted: change.status == 'D',
            lines: vec![tr("Cargando…", "Loading…").into()],
            covered: None,
            list: ListState::new(1, ListAlignment::Top, zpx(100.)),
        });
        self.refocus = true;
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            let text = if patch {
                service.diff(&root, &change)
            } else {
                service.read(&root, &change.path)
            };
            text.map(|text| {
                let lines = |t: &str| t.lines().map(SharedString::new).collect::<Vec<_>>();
                let covered = is_dotenv(&change.path).then(|| match patch {
                    true => lines(&mask_patch(&text)),
                    false => lines(&mask(&text)),
                });
                (lines(&text), covered)
            })
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |v, cx| {
                if v.session.workspace() != ws || v.nav.preview_epoch != epoch {
                    return;
                }
                let Some(p) = &mut v.nav.preview else { return };
                (p.lines, p.covered) = match result {
                    Ok((lines, _)) if lines.is_empty() => {
                        (vec![tr("Sin contenido", "Empty file").into()], None)
                    }
                    Ok(read) => read,
                    Err(e) => {
                        let e = localize!("No se pudo abrir: {e}", "Could not open: {e}");
                        (vec![e.into()], None)
                    }
                };
                p.list.reset(p.lines.len());
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn browse(&mut self, path: PathBuf, line: Option<usize>, cx: &mut Context<Self>) {
        self.nav.quick = None;
        self.drop_git_view(cx);
        self.leave_terminal(cx);
        self.refocus = true;
        cx.notify();
        if line.is_none() && (self.open_viewer(&path, cx) || self.open_media(&path, cx)) {
            return;
        }
        let Some(&index) = self.nav.targets.get(&path) else {
            let Some(root) = self.root.as_ref() else {
                return;
            };
            let full = root.join(&path);
            if self.editor.as_ref().is_some_and(|d| d.path == full)
                && (line.is_some() || self.draft_modified(cx))
            {
                self.list_window(WindowRef::File(full), cx);
                self.reveal_line(line, cx);
                self.nav.reveal(&path, cx);
            } else {
                self.open_document(None, full, line.map(Jump::Line), cx);
            }
            return;
        };
        if self.current == Some(index) && (line.is_some() || self.draft_modified(cx)) {
            if let Some(path) = self.editor.as_ref().map(|d| d.path.clone()) {
                self.list_window(WindowRef::File(path), cx);
            }
            self.reveal_line(line, cx);
            self.nav.reveal(&path, cx);
        } else if let Some(line) = line {
            self.open_at(index, Some(Jump::Line(line)), cx);
        } else {
            self.request_open_target(index, cx);
        }
    }

    /// Opens `path` at a definition, which is lit for a moment.
    pub(super) fn browse_definition(
        &mut self,
        path: PathBuf,
        line: usize,
        column: usize,
        cx: &mut Context<Self>,
    ) {
        self.nav.flash = Some(line);
        self.browse_match(path, line, column..column, cx);
    }

    /// Opens `path` with the word of a search match selected.
    pub(super) fn browse_match(
        &mut self,
        path: PathBuf,
        line: usize,
        column: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) {
        self.nav.word = Some((line, column));
        self.browse(path, Some(line), cx);
    }

    pub(super) fn reveal_line(&mut self, line: Option<usize>, cx: &mut Context<Self>) {
        if self.view == View::Lean {
            self.view = View::Both;
        }
        if let Some(line) = line
            && let Some(draft) = &self.editor
        {
            self.markdown.show_text(&draft.path);
            let word = self.nav.word.take().filter(|(at, _)| *at == line);
            let flash = self.nav.flash.take() == Some(line);
            draft.editor.update(cx, |e, cx| {
                let row = line.saturating_sub(1);
                match word {
                    Some((_, column)) => e.go_to_in(row, column, cx),
                    None => e.go_to(row, cx),
                }
                if flash {
                    e.flash(cx);
                }
            });
        }
    }

    pub(super) fn show_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refocus = false;
        self.nav.clear(Field::Picker, cx);
        self.nav.rank("");
        window.focus(&self.nav.field(Field::Picker).focus_handle(cx), cx);
        cx.notify();
    }

    pub(super) fn release_space(&mut self, cx: &mut Context<Self>) {
        match (self.nav.space.take(), &self.editor) {
            (Some(true), Some(d)) => d.editor.update(cx, |ed, cx| ed.type_text(" ", cx)),
            // Tapped outside the text: it plays and pauses a video.
            (Some(false), _) => self.media_space(cx),
            _ => {}
        }
    }

    /// The draft in the comparison has the keyboard and a selection: `Escape` drops it first.
    fn git_selection(&self, window: &Window, cx: &App) -> bool {
        self.git_edits_draft()
            && self.editor.as_ref().is_some_and(|d| {
                d.editor.read(cx).has_selection() && d.editor.focus_handle(cx).is_focused(window)
            })
    }

    // Run before GPUI resolves Editor actions, so even Space followed by an arrow
    // inserts the space at the original cursor, and picker arrows never move it.
    pub(super) fn intercept(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A command that waits for its new keys takes them all, whatever they run now.
        if self.record_key(&event.keystroke, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // The keys chosen for dialogs act as the usual ones, except on a program or a text.
        let writing = self
            .editor
            .as_ref()
            .is_some_and(|d| d.editor.focus_handle(cx).is_focused(window));
        let covered = self.discard.is_some()
            || self.task_popup_open()
            || self.terminals.closing.is_some()
            || self.terminals.to_worker.is_some()
            || self.worktrees.open.is_some()
            || self.ext.scope_menu_open()
            || self.menus_open()
            || self.nav.quick.is_some()
            || self.nav.preview.is_some()
            || self.has_file_menu()
            || self.notes_menu_open()
            || self.explorer_menu_open()
            || self.editor_menu_open();
        let usual = if covered {
            keys::usual(&event.keystroke, None)
        } else if self.terminals.visible() && self.terminals.focus.is_focused(window) {
            event.keystroke.clone()
        } else {
            keys::usual(&event.keystroke, writing.then_some(Command::Cancel))
        };
        let event = &KeystrokeEvent {
            keystroke: usual,
            input_preference: event.input_preference,
            action: None,
            context_stack: Vec::new(),
        };
        // The zoom is the window's: its keys reach no editor, program or dialog.
        let typed = &event.keystroke;
        if let Some(zoom) = settings::zoom_key(&typed.key, &typed.modifiers) {
            // A key like any other to the first-run intro.
            if self.welcome_open() {
                self.end_intro(cx);
            }
            self.apply_zoom(zoom, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // Nothing behind the first-run screen may act.
        if self.welcome_open() {
            self.welcome_key(&typed.key, window, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.task_popup_open() {
            if self.task_popup_key(&typed.key, cx) {
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        if self.ext.scope_menu_open() {
            if !typed.modifiers.modified() {
                self.scope_menu_key(&typed.key, window, cx);
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // Opening from the keyboard: Shift+Enter asks for a new window.
        if typed.key == "enter" {
            self.windows.beside = typed.modifiers.shift;
        }
        let key = event.keystroke.key.as_str();
        let plain = event.keystroke.modifiers == Modifiers::default();
        // A confirmation modal takes every key: nothing behind it may act.
        if self.discard.is_some()
            || self.terminals.closing.is_some()
            || self.terminals.to_worker.is_some()
        {
            self.modal_keystroke(&event.keystroke, window, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.worktrees.open.is_some() {
            if self.worktrees_key(key, window, cx) {
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        if self.terminals.manage.is_some() {
            if self.manage_profiles_key(key, window, cx) {
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        if self.terminals.actions_menu.is_some() {
            if key == "escape" {
                self.close_actions_menu(window, cx);
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            if self.action_search_focused(window, cx) {
                return;
            }
        }
        // The profile search takes what is typed, Space included; chords go on.
        if self.terminals.profile_menu.is_some() {
            if self.profile_menu_key(key, window, cx) {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            if !event.keystroke.modifiers.modified() {
                return;
            }
        }
        // The field of a rename takes what is typed: Enter and Escape decide.
        if self.renaming() {
            match key {
                "enter" => self.confirm_rename(window, cx),
                "escape" => self.cancel_rename(window, cx),
                _ => return,
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // Settings keeps its own keys; the rest of this interface has no menus or review.
        if self.only_ai() && !self.chat_in_settings() {
            if self.chat_key(event, window, cx) {
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        if self.menu_keystroke(event, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // A menu or a preview over a terminal: nothing typed goes to what is behind it.
        let covering = self.terminals.shown && self.nav.preview.is_some();
        if self.has_file_menu()
            || self.notes_menu_open()
            || self.explorer_menu_open()
            || self.editor_menu_open()
            || covering
        {
            if key == "escape" {
                self.close_notes_menu();
                self.close_file_menu();
                self.close_explorer_menu();
                self.close_editor_menu();
                if self.nav.preview.take().is_some() {
                    self.refocus = true;
                }
                cx.notify();
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.nav.quick.is_none()
            && self.nav.preview.is_none()
            && self.settings_key(typed, window, cx)
        {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // The picker lies over everything, the terminals included.
        if self.nav.quick.is_none() {
            if self.root.is_some()
                && !self.only_ai()
                && keys::pressed(Command::GoToFile, &event.keystroke)
            {
                self.show_picker(window, cx);
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            // The box of a note takes what is typed: Enter and Escape decide.
            match self.note_box_key(&event.keystroke, window, cx) {
                Some(true) => {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                Some(false) => return,
                None => {}
            }
            if keys::pressed(Command::AddNote, &event.keystroke)
                && self.start_note(true, window, cx)
            {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            if self.window_keystroke(&event.keystroke, window, cx) {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            match self.find_key(event, window, cx) {
                Some(true) => {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                Some(false) => return,
                None => {}
            }
            match self.explorer_key(event, window, cx) {
                Some(true) => {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                Some(false) => return,
                None => {}
            }
            match self.terminal_key(event, window, cx) {
                Some(true) => {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                Some(false) => return,
                None => {}
            }
        }
        if self.nav.quick.is_none() && self.nav.preview.is_none() {
            match self.surface_key(event, window, cx) {
                Some(true) => {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                Some(false) => return,
                None => {}
            }
        }
        let field = self.nav.focused(window, cx);
        // A list of suggestions closes before anything behind it does.
        let suggesting = self
            .editor
            .as_ref()
            .is_some_and(|d| d.editor.read(cx).suggesting());
        if key == "escape" && suggesting && field.is_none() {
            return;
        }
        if self.settings_shown() && field == Some(Field::Color) && matches!(key, "enter" | "escape")
        {
            if key == "enter" {
                self.apply_color_input(window, cx);
            } else {
                self.close_color_input(window, cx);
            }
        } else if self.settings_shown()
            && field == Some(Field::PaletteName)
            && matches!(key, "enter" | "escape")
        {
            if key == "enter" {
                self.save_palette(window, cx);
            } else {
                self.cancel_palette(window, cx);
            }
        } else if self.settings_shown()
            && field == Some(Field::ImageName)
            && matches!(key, "enter" | "escape")
        {
            if key == "enter" {
                self.save_image(cx);
            } else {
                self.cancel_image(cx);
            }
        } else if self.settings_shown()
            && field == Some(Field::SliderValue)
            && matches!(key, "enter" | "escape")
        {
            self.finish_slider_key(key == "enter", window, cx);
        } else if self.ext.linking.is_some() && key == "escape" {
            self.close_link(window, cx);
        } else if self.nav.audio.cutting.is_some() && matches!(key, "enter" | "escape") {
            if key == "enter" {
                self.save_clip(window, cx);
            } else {
                self.cancel_clip(window, cx);
            }
        } else if self.nav.quick.is_some() && matches!(key, "up" | "down" | "enter" | "escape") {
            let files = self.nav.quick.as_ref().unwrap();
            match key {
                "escape" => {
                    self.nav.quick = None;
                    window.focus(&self.focus, cx);
                }
                "enter" => {
                    if let Some(path) = files.get(self.nav.chosen).cloned() {
                        self.browse(path, None, cx);
                    }
                }
                _ => {
                    let step = if key == "up" { -1 } else { 1 };
                    if let Some(i) = neighbor(self.nav.chosen, files.len(), step) {
                        self.nav.chosen = i;
                        self.nav.quick_list.scroll_to_reveal_item(i);
                    }
                }
            }
        } else if let Some(field) = field {
            // A description takes new lines.
            if field == Field::PrBody && key == "enter" {
                return;
            }
            match key {
                "escape" => {
                    // What was written for a pull request is not thrown away with a key.
                    if !matches!(field, Field::PrTitle | Field::PrBody) {
                        self.nav.clear(field, cx);
                    }
                    window.focus(&self.focus, cx);
                }
                "enter" => match field {
                    Field::Files => {
                        if let Some(row) = self.nav.rows.iter().find(|r| !r.folder) {
                            self.browse(row.path.clone(), None, cx);
                        }
                    }
                    Field::Code => {
                        let first = self
                            .nav
                            .results
                            .first()
                            .and_then(|hit| Some((hit.path.clone(), hit.matches.first()?)));
                        if let Some((path, found)) = first {
                            let (number, column) = (found.number, found.column.clone());
                            self.browse_match(path, number, column, cx);
                        }
                    }
                    Field::Theorems => {
                        window.focus(&self.focus, cx);
                        if self.provider_tab().is_some() {
                            self.open_selected_row(cx);
                        } else if self.using_catalog() {
                            self.open_declaration(self.nav.catalog.selected, cx);
                        } else if let Some(&i) = self.visible.first() {
                            self.select(i, View::Both, cx);
                        }
                    }
                    Field::Extensions => self.first_extension(cx),
                    Field::Commit => self.commit_staged(cx),
                    Field::Branch => self.create_pull_branch(cx),
                    Field::PrBase => self.prepare_pull(cx),
                    Field::ExtensionLink => self.confirm_link(window, cx),
                    Field::Picker
                    | Field::Changes
                    | Field::History
                    | Field::HistoryFile
                    | Field::TaskHistory
                    | Field::PrTitle
                    | Field::PrBody
                    | Field::Color
                    | Field::Settings
                    | Field::PaletteName
                    | Field::SoundName
                    | Field::ImageName
                    | Field::SliderValue
                    | Field::ExtensionSettings
                    | Field::KeySearch
                    | Field::Worktree
                    | Field::WorktreeStart
                    | Field::Terminals => {}
                },
                _ => return,
            }
        } else if self.nav.preview.is_some() {
            if key != "escape" {
                return;
            }
            self.nav.preview = None;
        } else if key == "escape" && self.git_view_shown() && !self.git_selection(window, cx) {
            self.close_git_view(cx);
        } else {
            let selected = self
                .editor
                .as_ref()
                .is_some_and(|d| d.editor.read(cx).has_selection());
            // Escape drops the selection and leaves the text: the arrows with Ctrl are
            // the file windows' again.
            let writing = self
                .editor
                .as_ref()
                .is_some_and(|d| d.editor.focus_handle(cx).contains_focused(window, cx));
            if key == "escape" && (selected || writing) {
                if let Some(d) = &self.editor {
                    d.editor.update(cx, |ed, cx| ed.deselect(cx));
                }
                window.focus(&self.focus, cx);
            } else if self.root.is_some()
                && plain
                && !selected
                && keys::space_waits()
                && is_space(&event.keystroke)
            {
                self.nav.space = Some(
                    self.editor
                        .as_ref()
                        .is_some_and(|d| d.editor.focus_handle(cx).is_focused(window)),
                );
            } else if self.nav.space.is_some() && !selected && keys::after_space(&event.keystroke) {
                self.nav.space = None;
                self.show_picker(window, cx);
            } else {
                self.release_space(cx);
                return;
            }
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_space_that_ends_a_dead_key_is_not_the_start_of_a_shortcut() {
        let typed = |key: &str, text: Option<&str>| Keystroke {
            key: key.into(),
            key_char: text.map(Into::into),
            ..Default::default()
        };
        assert!(is_space(&typed("space", Some(" "))) && is_space(&typed("space", None)));
        for accent in ["´", "`", "^", "~"] {
            assert!(!is_space(&typed("space", Some(accent))), "{accent}");
        }
        assert!(!is_space(&typed("e", Some("e"))));
    }
}
